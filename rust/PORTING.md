# Porting Thalia to Rust: conventions

The Elixir server in `lib/` is the specification. Port behaviour faithfully: the same routes,
JSON shapes, status codes, error titles, database rows and file layout under the data dir.
`priv/openapi.yaml` is the API contract. The LiveView UI (`lib/thalia_web/live`, components,
`assets/`) is **not** ported.

## Layout

- `crates/thalia`: the server (lib + `thalia` binary). Modules follow the Elixir contexts;
  each stub file names the Elixir sources it ports and which agent owns it (`OWNER:`).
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
- If you need a function from a module another agent owns that isn't there yet, write the
  smallest private helper you need in your own module (plain SQL against `db::models`) and
  say so in your report; the integrator will dedupe.
- Database: `sqlx` with **runtime** queries (`sqlx::query_as::<_, T>(..)`), not the
  compile-time macros. Rows are the structs in `db::models`. Bind timestamps as
  `db::Ts`/`db::TsUsec` (never bare `DateTime<Utc>`): they're stored as text like Ecto's
  `2024-05-01T12:30:00Z` and compared as strings. JSON columns are `sqlx::types::Json<_>`.
  Booleans are 0/1. Embedded schemas (`streams`, `chapters`, `images`, `people`, ...) keep the
  JSON keys Ecto wrote (the Elixir field names).
- Errors: handlers return `error::ApiResult<T>`; use the `ApiError` constructors, which match
  ThaliaWeb.API.FallbackController's statuses and titles. `Option` → 404 with `.or_not_found()`.
- Handlers: `web::auth::Auth` is the caller (`Scope`); `scope.require("library:read")?` and
  `scope.require_admin()?` stand in for the `require_scope`/`require_admin` plugs. Path params
  keep the Phoenix names: `Path(item_id): Path<String>` then `web::params::id(&item_id)?`.
  Paging: `Query<web::params::PageQuery>` then `.page()?`.
- JSON: build response bodies with `serde` structs that mirror the `*JSON` view modules exactly
  (camelCase keys where the views use them, ids as strings, `null`s kept where the view emits
  them). Check against `priv/openapi.yaml`.
- Background work: tokio tasks; queues as an `mpsc` channel plus a worker task; cancellation
  with `tokio_util::sync::CancellationToken`. External programs with `tokio::process`.
  PubSub broadcasts become `state.events.publish(topic, name, payload)`.
- Logging: `tracing`, with the same messages at the same levels where they matter.
- Tests: port the relevant ExUnit tests from `test/` as in-crate `#[cfg(test)] mod tests`.
  `crate::testing` has `app()`, `user(state, name, role)` and `request(..)` through the real
  router (signed in with a test-only header). Media fixtures are in `test/fixtures/media`
  (from the crate: `concat!(env!("CARGO_MANIFEST_DIR"), "/../../../test/fixtures/media")`).
- Keep the Elixir doc comments' intent as Rust doc comments; they explain *why*.
- Before reporting: `cargo build`, `cargo test` (your modules), `cargo clippy` clean for your
  files, `cargo fmt`. Commit on your worktree branch with a clear message.
- sqlx 0.9 refuses dynamic SQL strings: `&'static str` literals are fine; a built `String`
  needs `sqlx::AssertSqlSafe(sql)` (only ever build SQL from fixed fragments, and bind values).
- NUMERIC columns (`item_metadata.rating`, `media_segments.confidence`): SQLite stores 7.0 as
  the INTEGER 7, which `f64` won't decode. Use `db::Numeric` (the models do), or
  `CAST(col AS REAL)` in a SELECT.
