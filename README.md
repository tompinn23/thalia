# Thalia

A media server for films and shows, written in Rust. It scans your folders, reads metadata from
NFO files, Sonarr, Radarr and fanart.tv, and plays to the web UI and the calliope apps: direct
when the device can, remuxed or transcoded over HLS when it can't. Sign-in is its own
OAuth 2 / OpenID Connect server.

Linux x86-64 is the production target. Windows (GNU toolchain) works for development. macOS is
untested.

## Build

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked trunk
cargo build --release
(cd webapp && trunk build --release)
```

[Trunk](https://trunkrs.dev) builds the web UI, into `webapp/dist`. The server build needs
libclang, for the FFmpeg bindings. On first run it downloads, checksum-verified:

- FFmpeg's libraries and headers, pinned by `native/ffmpeg/fetch-libs.sh`, into
  `native/ffmpeg/build/`. Set `THALIA_FFMPEG_DIR` to use a copy elsewhere.
- Tailwind and esbuild, for the web UI's assets, into `native/tools/`.

## Run

The server loads FFmpeg's libraries and runs the ffmpeg program from `native/` inside its data
directory. A packaged install has them there already. For development, put them in place once,
with `windows-x86_64` or `linux-x86_64` as the platform:

```sh
native/ffmpeg/cli/fetch-cli.sh <platform>
mkdir -p data/native
cp native/ffmpeg/build/libs/<platform>/*.dll data/native/     # Linux: *.so.*
cp native/ffmpeg/build/cli/<platform>/ffmpeg* data/native/
```

Then:

```sh
SECRET_KEY_BASE=<64 random bytes> cargo run --release
```

On the first start, with no accounts, the log shows a one-time setup token. Use it at
`http://localhost:4000/setup` to create the admin.

`thalia serve` is the default; `thalia migrate` only migrates the database.

| Variable | Default | |
|---|---|---|
| `SECRET_KEY_BASE` | required | Signs cookies and derives the media-token key. At least 32 bytes. |
| `DATA_DIR` | `data` | Database, logs, caches and `native/`. |
| `PORT` | `4000` | |
| `LISTEN_ADDRESS` | `::` | `127.0.0.1` or `::1` for this machine only. |
| `THALIA_ISSUER` | `http://<hostname>:<port>` | Public URL, as it goes in tokens. Changing it signs apps out. |
| `POOL_SIZE` | `5` | Database connections. |
| `THALIA_LOCKED_SETTINGS` | none | Comma-separated settings admins can't change. |
| `THALIA_TRUSTED_PROXIES` | none | Comma-separated addresses or CIDR ranges of your proxies. |
| `THALIA_WEB_APP_DIR` | `webapp/dist` | The built web UI. |
| `RUST_LOG` | `info` | Log filter. |

The server speaks plain HTTP. For HTTPS, which iOS needs outside the local network, put a proxy
in front of it.

Behind a proxy, list its address in `THALIA_TRUSTED_PROXIES` and have it add `X-Forwarded-For`,
so that sign-in limits and the audit log see each client's address rather than the proxy's.

## Sonarr and Radarr webhooks

To show imports, renames and deletions at once, add a Webhook connection in each, under
Settings, Connect, with the method POST and the URL, username and password shown under Metadata
in the web UI's admin pages. The URL is built from `THALIA_ISSUER`.

## Backups

The server copies its database to `backups/` in the data directory once a day and keeps the
newest 7. To restore, stop the server, delete `thalia.db-wal` and `thalia.db-shm`, and copy a
backup over `thalia.db`. Copy them elsewhere to survive a lost disk, and keep them private: they
hold the accounts and signing keys.

## Package for Linux

```sh
powershell -File scripts\package-rust-linux.ps1
```

Builds in a Debian bookworm container (`wslc`) and writes
`dist/thalia-rust-<version>-linux-x86_64.zip`. On the target, unzip it and run
`thalia/thalia.sh`, which writes `thalia.env` with a new secret on first run. It needs glibc 2.36
or newer.

## Upgrading from the Elixir server

Point `DATA_DIR` at the existing data: the database schema is the same. Keep `SECRET_KEY_BASE`
so media URLs already issued still work. OAuth keys and refresh tokens carry over; browsers sign
in once more.

## Development

```sh
cargo test --workspace
```

Some tests run the `ffmpeg` on the `PATH`, which needs libx264 and chromaprint.
[AGENTS.md](AGENTS.md) has the conventions, the known test failures and links to the
specifications in `docs/`.
