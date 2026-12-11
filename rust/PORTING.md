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

## Layout

- `crates/thalia`: the server (lib + `thalia` binary).
- `crates/thalia-ffmpeg-sys`, `crates/thalia-probe`: FFmpeg bindings built against the
  libraries `native/ffmpeg/fetch-libs.sh` downloads, and the probe built on them.
- `crates/thalia/migrations`: the Ecto migrations as SQL. The migrator records versions in
  Ecto's `schema_migrations`, so the same database works with both servers. **Don't change the
  schema.**

## Rules

- **Stay in the files you own.** Shared files (`state.rs`, `config.rs`, `error.rs`, `scope.rs`,
  `events.rs`, `db/*`, `web/mod.rs`, `web/api/mod.rs`, `lib.rs`, `Cargo.toml`) belong to the
  integrator. If you need a change there, make the smallest one you can and list it in your
  final report. Adding a dependency to `crates/thalia/Cargo.toml` is fine (report it).
- Each service in `AppState::services` keeps its type name, `new` and `start` signatures;
  fill in their insides.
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
  (from the crate: `concat!(env!("CARGO_MANIFEST_DIR"), "/../../../test/fixtures/media")`).
- Before reporting: `cargo build`, `cargo test` (your modules), `cargo clippy` clean for your
  files, `cargo fmt`. Commit on your worktree branch with a clear message.
- sqlx 0.9 refuses dynamic SQL strings: `&'static str` literals are fine; a built `String`
  needs `sqlx::AssertSqlSafe(sql)` (only ever build SQL from fixed fragments, and bind values).
- NUMERIC columns (`item_metadata.rating`, `media_segments.confidence`): SQLite stores 7.0 as
  the INTEGER 7, which `f64` won't decode. Use `db::Numeric` (the models do), or
  `CAST(col AS REAL)` in a SELECT.
