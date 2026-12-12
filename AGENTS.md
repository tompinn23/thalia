Thalia is a media server written in Rust (axum, tokio, sqlx on SQLite, FFmpeg). It serves a JSON
API, its own OAuth 2 / OpenID Connect server and a server-rendered web UI. The web app calls
itself calliope, and so do the client apps.

## Specifications

Read the one that covers what you're changing, and keep it true:

- [docs/openapi.yaml](docs/openapi.yaml): the JSON API contract; tests check responses against it
- [docs/2026-12-12-server.md](docs/2026-12-12-server.md): process, services, database, data
  directory, background work
- [docs/2026-12-12-api-and-auth.md](docs/2026-12-12-api-and-auth.md): HTTP surface, sign-in,
  tokens, wire conventions, web UI
- [docs/2026-12-12-media-pipeline.md](docs/2026-12-12-media-pipeline.md): scanning, metadata,
  playback, transcoding, subtitles, trickplay, segments
- [docs/connecting.md](docs/connecting.md): how client apps find and sign in to a server
- [lv/docs/spec.md](lv/docs/spec.md): `lv`, the LiveView library the web UI is built on

## Layout

- `src/`: the server (library plus the `thalia` binary), one module or folder per domain;
  `src/web/` is the HTTP layer and `src/web/ui/` the LiveView pages
- `lv/`, `lv/macros/`: workspace crates; `lv` knows nothing about Thalia
- `migrations/`: SQL, listed in `src/db/migrate.rs`
- `assets/`: stylesheet, JS hooks, player and vendored browser libraries, built by `build.rs`
- `templates/`: askama templates for the plain form pages
- `scripts/`: packaging and OAuth client scripts

## Commands

```sh
cargo build
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all
```

Before finishing a code change, run all four and add no new failures. Known ones:

- On Windows with the `E:\kit` mingw toolchain, `lv-macros`' tests do not link (no `libgcc_s`):
  add `--exclude lv-macros`.
- clippy warns in a few places and `cargo fmt --check` differs in `lv/src/`.

`lv`'s differential test runs the client's renderer in Node: `npm install` in `lv/e2e/` first.

The first build downloads FFmpeg's libraries into `native/ffmpeg/build/` and Tailwind and
esbuild into `native/tools/`. Test media is in `test/fixtures/media` and
`test/support/fixtures/images`.

## Architecture rules

- Each part of the server is a **service struct that owns its dependencies**, taken in `new`;
  its operations are methods. No global state bag.
- `state::AppState` is the composition root and a plain `FromRef` struct of services. Only
  `web/`, `state.rs`, `main.rs` and test helpers may name it. Handlers take exactly the services
  they use: `State(scanner): State<Scanner>`.
- Dependencies point one way (see the service table in the server spec). Work that would need a
  cycle, such as cancelling a deleted library's jobs, is done by the caller.
- Take the narrow thing (`Pool`, `Events`, `SharedSettings`, a directory), not all of `Config`.
- Services are cheap to `Clone`. Background loops start from a `spawn` or `start` method called
  once by `AppState::start`.
- Pure logic (parsers, the playback decider, ffmpeg argument building, row mapping) stays in
  free functions.
- All `unsafe` stays in `src/probe/`, with FFmpeg calls in `native.rs`.

## Code conventions

- Requests are `#[derive(Deserialize)]` structs taken with `web::extract::{Json, Query, Form}`,
  so a wrong shape or type is a 400 by itself. Value checks go in `validate()` on the request
  type and collect into `validation::FieldErrors`.
- Domain functions return a `Result` with a domain error enum (`thiserror`), or `anyhow` for
  internal failures. Each error enum maps to `ApiError` in one `From` impl.
- Handlers return `error::ApiResult<T>`; use the `ApiError` constructors and `.or_not_found()`.
- The caller is `web::auth::Auth` (a `Scope`). Authorize in the handler with
  `scope.require("library:read")?` or `scope.require_admin()?`, or in a query that filters by
  user.
- Path ids are `String`, parsed with `web::params::id`. Paging is `web::params::PageQuery`.
- Responses are `serde` structs: camelCase keys, ids as strings, timestamps in ISO 8601 (never
  epoch numbers).
- Background work is tokio tasks: an `mpsc` queue with a worker, `CancellationToken` to stop,
  `events.publish(topic, name, payload)` to tell subscribers. CPU-bound or blocking work goes on
  `spawn_blocking`.
- Log with `tracing`.
- Before writing a helper, look for one in `validation`, `web::params`, `web::extract`,
  `db::types` and `testing`.

## Database

- `sqlx` runtime queries (`sqlx::query_as::<_, T>`), not the compile-time macros. Rows are the
  structs in `db::models`.
- sqlx refuses built SQL strings: wrap them in `sqlx::AssertSqlSafe`, build them only from fixed
  fragments, and bind every value.
- Bind timestamps as `db::Ts` or `db::TsUsec`, never `DateTime<Utc>`: they are stored as text
  and compared as strings.
- JSON columns are `sqlx::types::Json<_>` with snake_case keys. Booleans are 0/1.
- `NUMERIC` columns read a whole number as an integer: use `db::Numeric` or `CAST(col AS REAL)`.
- Schema changes are a new file in `migrations/` plus a line in `db/migrate.rs`. Never edit an
  applied migration.

## Web UI

- A page implements `Page` (`src/web/ui/view.rs`) and is registered in `src/web/ui/mod.rs`. Set
  `ACCESS` for pages that are not for every signed-in user.
- Markup is `lv`'s `html!`. Events are typed enums (`#[derive(Event)]`); a string in `phx-click`
  does not compile. Form fields have flat names.
- Reuse `components.rs` and `media.rs` before adding markup.
- Give forms, buttons and other key elements stable ids; tests select by them.
- Styles are Tailwind v4 classes, with `@import "tailwindcss" source(none)` and `@source` lines
  in `assets/css/app.css`. No `@apply`, no daisyUI.
- Browser code goes in `assets/js/`; hooks are registered on `window.lvHooks` in `app.js`. No
  inline `<script>`, no CDN links: vendor dependencies under `assets/vendor/`.
- No explanatory prose in the UI: labels, values and controls only.
- Aim for polished, consistent design: clear spacing and type, hover and loading states.

## Testing

- Tests live in the crate (`#[cfg(test)]`). `testing::app()` gives a fresh state on an in-memory
  database, and requests go through the real router.
- Assert on statuses, the fields that failed and response shapes, not on message wording.
- Real database, real files, real ffmpeg; no mocks. Some tests need ffmpeg with libx264 and
  chromaprint on the `PATH`.

## Product constraints

- Metadata comes from local NFO files, Sonarr, Radarr and fanart.tv (artwork). No TMDB or TVDB
  providers.
- Probing and images use libraries. Only transcoding, trickplay, segment detection, subtitles
  and chapter pictures run the ffmpeg program.
- The library is mostly Blu-ray and box-set rips in MKV and MP4; optimise for those.
- Production is Linux. Windows only has to work well enough for development.
- Downloads and per-item metadata editing are deliberately not built.
- The server speaks plain HTTP; TLS is a proxy's job.
- Shell scripts keep LF line endings.
