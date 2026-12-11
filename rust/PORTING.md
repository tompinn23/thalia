# Thalia in Rust: conventions

The Elixir server in `lib/` was the starting point, but this crate is meant to read as ordinary,
idiomatic Rust, not as Elixir transcribed. Keep what clients and the database see; don't keep
Elixir's machinery.

**Kept (the contract):** routes, JSON response shapes, status codes, the error body shape
(`{"status", "title", "details"}`), the database schema and its stored formats, the data-dir
file layout. `priv/openapi.yaml` is the API contract. Nothing relies on the exact wording of
validation messages: keep them short and sensible, not necessarily Ecto's.

**Not kept (Elixir-isms to avoid):**
- Ecto changesets: no untyped `Map<String, Value>` params, hand-written "cast" functions, or
  per-module error collectors. Requests are `#[derive(Deserialize)]` structs taken with
  `web::extract::Json<T>` / `Form<T>` (bad shapes and types become 400s automatically); use
  `Option<T>` for fields that may be left out of a partial update, enums with
  `#[serde(rename_all = ..)]` for closed sets of strings, and `#[serde(deserialize_with)]` only
  where the wire format really needs it. Value checks go in a `validate(&self) ->
  Result<(), validation::FieldErrors>` on the request type (or a constructor that returns the
  validated domain type). `FieldErrors` converts into `ApiError` with `?`.
- "Context modules" taking a `scope` they don't use. Pass what a function needs. Authorization
  belongs in the handler (`scope.require(..)?`, `scope.require_admin()?`) or in a function that
  genuinely filters by user.
- `{:ok, x} | {:error, atom}` shapes as stringly-typed errors. Domain functions return a
  `Result` with a domain error enum (`thiserror` is fine) or `anyhow` for internal failures;
  handlers map those to `ApiError` in one place (`impl From<DomainError> for ApiError`).
- GenServer-shaped services where a plain struct with a `Mutex`/channel would do.
- Doc comments that narrate which Elixir function something came from. A module doc may say what
  it ports in one line; elsewhere comments explain *why*, as for any Rust code.
- Mirroring Elixir helper modules one-to-one when the Rust standard library, `serde`, or an
  existing crate helper already does the job.

## Architecture: services, not a state bag

Each part of the server is a **service struct that owns its dependencies**, passed in to its
`new`, and its operations are **methods**. There is no global state object that domain code
reaches into.

```rust
#[derive(Clone)]
pub struct Scanner { db: Pool, probe: Probe, libraries: Libraries, events: Events, inner: Arc<Inner> }

impl Scanner {
    pub fn new(db: Pool, probe: Probe, libraries: Libraries, events: Events) -> Self { .. }
    pub async fn queue_scan(&self, library_id: i64) -> Result<Scan, ScanError> { .. }
    /// Background loop(s); called once by the composition root.
    pub fn spawn(&self) { .. }
}
```

Rules:
- **Services are cheap to `Clone`** (a `Pool`, handles, `Arc`s inside). A service holds clones of
  the services it uses; dependencies only point "down" the list below, never in a cycle.
  Cross-cutting work that would need a cycle (deleting a library cancels its scan, trickplay,
  segment and metadata jobs) is orchestrated by the caller, usually the HTTP handler.
- **Dependencies are explicit and minimal.** Take `Pool`, `Events`, `SharedSettings`
  (`config::SharedSettings`, the live settings) or the specific config values you need
  (a directory, a secret); not `Config` as a whole unless you genuinely use most of it, and
  never `AppState`.
- **Pure logic stays pure functions** (parsers, the playback decider, JSON builders, SQL row
  mapping). Only things with dependencies or state become methods. Don't wrap a pure function
  in a struct for the sake of it.
- **Repositories vs services:** a module whose functions only touch the database (e.g. media
  queries) is a struct holding a `Pool` with methods. Keep the method names the old free
  functions had, minus the `state`/`db` argument (`media::get_file(state, id)` becomes
  `media.get_file(id)`), so callers elsewhere convert mechanically.
- **Background work** is started by a `spawn(&self)` (or `start`) method that the composition
  root calls once; the task holds a clone of the service.
- **HTTP handlers** take exactly the services they use: `State(scanner): State<Scanner>`. The
  router's state struct (`state::AppState`) is a plain `#[derive(Clone, FromRef)]` struct of
  services. It is also the composition root: `AppState::new` builds each service once, in the
  order of the table below, and `AppState::start` starts the background work. Nothing outside
  `web/`, `state.rs`, `main.rs` and test helpers may name it.
- **Tests** build the service under test (and its real dependencies) on an in-memory database
  (`db::connect_memory()`); router-level tests keep using `crate::testing`.

The services, bottom to top (a service may depend only on ones above it):

| Service | Module | Depends on |
|---|---|---|
| `Pool`, `Events`, `SharedSettings`, `Config` values | `db`, `events`, `config` | – |
| `Probe` | `probe` | – |
| `Ffmpeg` | `ffmpeg` | ffmpeg path, `SharedSettings` |
| `MediaTokens` | `media_tokens` | secret |
| `Accounts`, `Users`, `Apps`, `Security`, `OAuth`, `DeviceAuth`, `Setup` | accounts area | `Pool`, config values, each other (no cycles) |
| `Media` | `media` | `Pool` |
| `Libraries` | `libraries` | `Pool`, `Events`, `Media` |
| `Lists`, `Preferences` | `lists`, `preferences` | `Pool` (+ `Media`) |
| `NowPlaying` | `now_playing` | – |
| `ServerSettings`, `ServerInfo`, `Health`, `Discovery` | `server`, `health`, `discovery` | `Pool`, `SharedSettings`, config values, `NowPlaying` |
| `Keyframes` | `keyframes` | `Pool`, `Probe` |
| `Metadata` (refresher, providers, images) | `metadata` | `Pool`, `Events`, `Media`, data dir |
| `Scanner` (scans table, queue, timer) | `scanner` | `Pool`, `Events`, `Probe`, `Media`, `Libraries`, `Keyframes`, `Metadata` |
| `Trickplay`, `Segments`, `ChapterImages`, `ImageResizer` | their modules | `Pool`, `Events`, `Ffmpeg`, `Media`, `SharedSettings`, data dir |
| `Subtitles` | `subtitles` | `Ffmpeg`, `Media`, dirs |
| `Capabilities`, `Transcoder` | `transcode` | `Ffmpeg`, `Probe`, `SharedSettings`, dirs |
| `Playback` | `playback` | `Media`, `Preferences`, `Transcoder`, `Subtitles`, `NowPlaying`, `MediaTokens`, `Probe` |
| `Tasks` | `tasks` | `Scanner`, `Metadata`, `Trickplay`, `Segments` |

## Layout

- `rust/`: the server (lib + `thalia` binary). `rust/lv/` is the LiveView library its web UI
  (`src/web/ui/`) is written with.
- `src/probe/{sys,native}.rs`: FFmpeg bindings (generated by `build.rs` against
  the libraries `native/ffmpeg/fetch-libs.sh` downloads) and the probe built on them. All the
  crate's `unsafe` stays in `native.rs`.
- `migrations`: the Ecto migrations as SQL. The migrator records versions in
  Ecto's `schema_migrations`, so the same database works with both servers. **Don't change the
  schema.**

## Rules

- **Stay in the files you own.** Shared files (`state.rs`, `config.rs`, `error.rs`, `scope.rs`,
  `events.rs`, `db/*`, `web/mod.rs`, `web/api/mod.rs`, `lib.rs`, `Cargo.toml`) belong to the
  integrator. If you need a change there, make the smallest one you can and list it in your
  final report. Adding a dependency to `Cargo.toml` is fine (report it).
- Before writing a helper, look for one: `crate::testing` for tests, `validation`, `web::params`,
  `web::extract`, `db::types`. Don't add a second copy of something that exists.
- Database: `sqlx` with **runtime** queries (`sqlx::query_as::<_, T>(..)`), not the
  compile-time macros. Rows are the structs in `db::models`. Bind timestamps as
  `db::Ts`/`db::TsUsec` (never bare `DateTime<Utc>`): they're stored as text like Ecto's
  `2024-05-01T12:30:00Z` and compared as strings. JSON columns are `sqlx::types::Json<_>`.
  Booleans are 0/1. Embedded schemas (`streams`, `chapters`, `images`, `people`, ...) keep the
  JSON keys Ecto wrote (the Elixir field names).
- Errors: handlers return `error::ApiResult<T>`; use the `ApiError` constructors.
  `Option` → 404 with `.or_not_found()`. Validation → `validation::FieldErrors`.
- Handlers: `web::auth::Auth` is the caller (`Scope`); `scope.require("library:read")?` and
  `scope.require_admin()?` stand in for the `require_scope`/`require_admin` plugs. Path params
  keep the Phoenix names: `Path(item_id): Path<String>` then `web::params::id(&item_id)?`.
  Paging: `Query<web::params::PageQuery>` then `.page()?`.
- JSON: response bodies are `serde` structs matching `priv/openapi.yaml` (camelCase keys where
  the spec uses them, ids as strings, `null`s kept where the spec has them).
- Background work: tokio tasks; queues as an `mpsc` channel plus a worker task; cancellation
  with `tokio_util::sync::CancellationToken`. External programs with `tokio::process`.
  PubSub broadcasts become `state.events.publish(topic, name, payload)`.
- Logging: `tracing`, with the same messages at the same levels where they matter.
- Tests: in-crate `#[cfg(test)] mod tests`. `crate::testing` has `app()`, `user(..)`,
  `request`/`send`/`build` through the real router (signed in with a test-only header), the
  `TestApp::{get,post,..}` shortcuts, `fixtures` and `media`. Assert on statuses, fields that
  failed and response shapes, not on exact validation wording. Media fixtures are in `test/fixtures/media`
  (from the crate: `concat!(env!("CARGO_MANIFEST_DIR"), "/../test/fixtures/media")`).
- Before reporting: `cargo build`, `cargo test` (your modules), `cargo clippy` clean for your
  files, `cargo fmt`. Commit on your worktree branch with a clear message.
- sqlx 0.9 refuses dynamic SQL strings: `&'static str` literals are fine; a built `String`
  needs `sqlx::AssertSqlSafe(sql)` (only ever build SQL from fixed fragments, and bind values).
- NUMERIC columns (`item_metadata.rating`, `media_segments.confidence`): SQLite stores 7.0 as
  the INTEGER 7, which `f64` won't decode. Use `db::Numeric` (the models do), or
  `CAST(col AS REAL)` in a SELECT.
