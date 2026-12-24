#!/usr/bin/env bash
# Builds Thalia for linux-x86_64 into one zip, inside a clean Debian container.
# Run by scripts/package-rust-linux.ps1, which mounts the source at /src (read-only) and the
# output folder at /out; not meant to be run by hand.
#
# The source is copied to /build without anything built on the host, then the FFmpeg libraries
# and ffmpeg executable are downloaded (your releases) and the server is built in release mode
# (its build also makes the web UI's CSS and player), and Trunk builds the web UI. The zip holds:
#
#   thalia/
#     thalia      the server
#     web/        the web UI
#     thalia.sh   sets the environment (thalia.env, made on first run) and runs thalia
#     data/       what the server keeps, starting with native/: the ffmpeg executable, its
#                 ffmpeg-cli.properties and FFmpeg's libraries, which the server loads on start
#     licenses/   those of the FFmpeg build
#
# The container's glibc (Debian bookworm, 2.36) is the oldest the zip runs on.
set -euo pipefail

PLATFORM=linux-x86_64
TRUNK=0.22.1
SRC=/src
BUILD=/build
STAGE=/stage/thalia
OUT=/out

echo ">> build tools"
apt-get update -qq
apt-get install -y -qq --no-install-recommends \
    build-essential pkg-config clang libclang-dev \
    curl ca-certificates xz-utils unzip zip >/dev/null

echo ">> clean copy of the source"
mkdir -p "$BUILD"
tar -C "$SRC" -cf - \
    --exclude=./target --exclude=./webapp/dist --exclude=./data --exclude=./dist \
    --exclude=./native/ffmpeg/build --exclude=./native/tools \
    --exclude='./*.db' --exclude='./*.db-*' --exclude=./.git . |
    tar -C "$BUILD" -xf -
cd "$BUILD"

echo ">> ffmpeg libraries and executable"
native/ffmpeg/fetch-libs.sh "$PLATFORM"
native/ffmpeg/cli/fetch-cli.sh "$PLATFORM"

echo ">> server"
cargo build --release --locked

echo ">> web UI"
rustup target add wasm32-unknown-unknown
cargo install --quiet --locked trunk@$TRUNK
(cd webapp && trunk build --release --locked)

echo ">> zip"
rm -rf "$STAGE"
mkdir -p "$STAGE/data/native" "$STAGE/licenses"
install -m 755 target/release/thalia "$STAGE/thalia"
cp -a webapp/dist "$STAGE/web"
install -m 755 scripts/package/thalia-rust.sh "$STAGE/thalia.sh"
cp -a native/ffmpeg/build/libs/$PLATFORM/lib*.so.* "$STAGE/data/native/"
cp -a native/ffmpeg/build/cli/$PLATFORM/ffmpeg native/ffmpeg/build/cli/$PLATFORM/ffmpeg-cli.properties \
    "$STAGE/data/native/"
# The release archive doesn't carry ffmpeg's executable bit.
chmod 755 "$STAGE/data/native/ffmpeg"
cp -a native/ffmpeg/build/cli/$PLATFORM/licenses/. "$STAGE/licenses/"

VERSION=$(grep -m1 '^version' Cargo.toml | sed -E 's/.*"(.*)".*/\1/')
ZIP=$OUT/thalia-rust-$VERSION-$PLATFORM.zip
rm -f "$ZIP"
# -y keeps symlinks as links; unzip on Linux restores the executable bits.
(cd "$(dirname "$STAGE")" && zip -qry "$ZIP" thalia)
chown "${HOST_UID:-0}:${HOST_GID:-0}" "$ZIP" 2>/dev/null || true
echo ">> $ZIP ($(du -h "$ZIP" | cut -f1))"
