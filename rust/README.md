# Thalia (Rust)

The Thalia media server, ported from the Elixir/Phoenix code in `lib/`. It serves the same
JSON API (`priv/openapi.yaml`), the same OAuth/OpenID server and the same database, and a port
of its web UI (see `src/web/ui/`).

## Build

```sh
cd rust
cargo build --release
```

The build links FFmpeg's libraries from the release `native/ffmpeg/fetch-libs.sh` pins
(`libs-9.0.2-5`). If `native/ffmpeg/build/libs/<platform>` is missing, the build downloads
them itself. Set `THALIA_FFMPEG_DIR` to use libraries somewhere else.

The build also makes the web UI's stylesheet and scripts from `assets/`. The first build
downloads the Tailwind and esbuild programs it needs, checksum-pinned, into `native/tools/`.

Linux x86-64 and Windows (GNU) build and run. macOS is untested.

## Run

```sh
SECRET_KEY_BASE=... DATA_DIR=/var/lib/thalia target/release/thalia
```

| Variable | Default | |
|---|---|---|
| `SECRET_KEY_BASE` | required | Signs cookies and derives the media-token key. Reuse the Elixir server's value to keep media URLs it issued working. |
| `DATA_DIR` | `data` in the working directory | See below. |
| `PORT` / `LISTEN_ADDRESS` | `4000` / `::` | |
| `THALIA_ISSUER` | `http://<hostname>:<port>` | The public URL, as it goes in tokens. |
| `POOL_SIZE` | `5` | Database connections. |
| `THALIA_LOCKED_SETTINGS` | none | Comma-separated settings admins can't change. |
| `RUST_LOG` | `info` | Log filter. |

The data directory holds everything the server keeps:

- `thalia.db`: SQLite, migrated on start.
- `logs/`
- `native/`: ffmpeg, its `ffmpeg-cli.properties`, and FFmpeg's libraries (avutil, avcodec,
  avformat), which the server loads on start. Packaging puts them there; for development, copy
  them from `native/ffmpeg/build/`.
- artwork, trickplay, chapter pictures, transcodes, subtitles

Subcommands: `thalia serve` (the default) and `thalia migrate`.

On first start with no accounts, the server logs a one-time setup token. Use it at `/setup`
or `POST /api/v1/setup`.

## Compatibility with the Elixir server

- **Database:** same schema. Migrations are recorded in Ecto's `schema_migrations`, and
  timestamps, booleans and JSON columns are stored the way ecto_sqlite3 stored them. Point the
  Rust server at an existing `thalia.db`.
- **Tokens:** OAuth signing keys, refresh tokens and media tokens carry over. Browser sessions
  don't, so anyone signed in through a browser signs in once more.
- **Passwords:** read and written in pbkdf2_elixir's `$pbkdf2-sha512$` format. This is checked
  against reference test vectors, but not yet against a hash made by the Elixir server.

## Layout

- `src/`: the server, organised by domain (accounts, libraries, scanner, transcode,
  ...) with the HTTP layer in `web/`. Each part is a service struct that owns its dependencies;
  `state.rs` builds them all once at startup and hands them to handlers. See `PORTING.md`.
- `build.rs`: finds (or fetches) the FFmpeg libraries and generates bindings with
  bindgen.
- `src/web/ui/`: the LiveView pages, built on `lv/`, a LiveView server for axum that speaks to
  Phoenix's own JavaScript client. `assets/` holds their stylesheet, hooks and player.
- `src/probe/`: reading media files with FFmpeg. `sys.rs` holds the bindings and
  `native.rs` the only unsafe code (formerly the C NIF `c_src/thalia_probe.c`). Probes run
  in-process on tokio's blocking threads, at most one per core. A panic is caught and fails that
  probe; a call past its deadline is interrupted inside FFmpeg. A segfault in FFmpeg's C code
  takes the server down, as it did the Elixir server.

## Tests

```sh
cargo test --workspace
```

Some tests run the system ffmpeg; it needs libx264 and chromaprint. Fixtures come from
`test/fixtures/media`.

## Known gaps

- **Not ported:** the downloads page and menu items. Metadata providers are managed in the
  admin UI and have no API routes, as in the Elixir server.
- **Untested here:** the hardware encoders (NVENC, Quick Sync, VA-API, AMF) and their
  tone-mapping paths are ported but have no GPU to run on. Only the software paths are tested.
- **Differences in error responses** (status codes and the `{status, title, details}` shape are
  the same):
  - Validation messages are worded differently, and a body with the wrong shape or type (a
    string where a number belongs, an unknown enum value, a missing required field) is a 400
    whose `details.body` holds the parser's message. Values sent as the wrong type are no
    longer coerced, so `"true"` is not accepted for a boolean.
  - Some error texts differ slightly from Elixir's: crashed scans and Sonarr/Radarr errors.
- **Other minor differences:**
  - Images are resized in pure Rust instead of libvips, so output can differ by a pixel.
    16-bit PNGs come out 8-bit, and WebP output is lossless only.
  - An ffmpeg without the `ffmpeg-cli.properties` file next to it runs with a warning instead
    of being refused. A checksum mismatch is still refused.
