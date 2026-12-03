#!/usr/bin/env bash
# Builds Thalia for linux-x86_64 into one zip, inside a clean Debian container. Run by
# scripts/package-linux.ps1, which mounts the source at /src (read-only) and the output
# folder at /out; not meant to be run by hand.
#
# The source is copied to /build without anything built on the host (_build, deps, native
# build output), then: the FFmpeg libraries and ffmpeg executable are downloaded (your
# releases), libvips is built from source, and a Mix release is made. The zip holds:
#
#   thalia/
#     thalia.sh   sets the environment (thalia.env, made on first run) and runs bin/thalia start
#     release/    the Mix release: ERTS, the app, the NIFs and their libraries (OpenSSL's
#                 libcrypto and libsctp included, so it needs nothing from the system but glibc)
#     ffmpeg/     the ffmpeg executable and the ffmpeg-cli.properties it's checked against
#
# The container's glibc (Debian bookworm, 2.36) is the oldest the zip runs on.
set -euo pipefail

PLATFORM=linux-x86_64
SRC=/src
BUILD=/build
STAGE=/stage/thalia
OUT=/out

echo ">> build tools"
apt-get update -qq
apt-get install -y -qq --no-install-recommends \
    build-essential binutils cmake ninja-build nasm pkg-config \
    curl ca-certificates xz-utils bzip2 unzip zip git \
    python3 python3-venv patchelf libssl3 libsctp1 >/dev/null
# glib needs a newer meson than bookworm's.
python3 -m venv /opt/meson
/opt/meson/bin/pip install -q meson
export MESON=/opt/meson/bin/meson

echo ">> clean copy of the source"
mkdir -p "$BUILD"
tar -C "$SRC" -cf - \
    --exclude=./_build --exclude=./deps --exclude=./dist --exclude=./tmp --exclude=./data \
    --exclude=./.elixir_ls --exclude=./assets/node_modules --exclude=./priv/static/assets \
    --exclude=./native/ffmpeg/build --exclude=./native/vips/build \
    --exclude='./*.db' --exclude='./*.db-*' --exclude=./erl_crash.dump . |
    tar -C "$BUILD" -xf -
cd "$BUILD"

echo ">> native libraries and ffmpeg"
native/ffmpeg/fetch-libs.sh "$PLATFORM"
native/ffmpeg/cli/fetch-cli.sh "$PLATFORM"
native/vips/build-vips.sh "$PLATFORM"

echo ">> release"
export MIX_ENV=prod
mix local.hex --force --if-missing >/dev/null
mix local.rebar --force --if-missing >/dev/null
mix deps.get --only prod
# The CSS imports what compiling generates, so compile before the assets.
mix compile
mix assets.deploy
mix release --overwrite

# Erlang's crypto NIF links the system's OpenSSL, which a bare system may not have: ship
# Debian's libcrypto beside it, and have the NIF look there first.
CRYPTO_LIB=$(echo _build/prod/rel/thalia/lib/crypto-*/priv/lib)
cp -L "$(dpkg -L libssl3 | grep -m1 '/libcrypto\.so\.3$')" "$CRYPTO_LIB/"
for nif in "$CRYPTO_LIB"/*.so; do patchelf --set-rpath '$ORIGIN' "$nif"; done

# The VM's socket support (mDNS discovery uses it) loads libsctp when it starts, and warns
# ("Failed open sctp dynamic library") on a system without it: ship Debian's beside the VM,
# and have the VM look there.
ERTS_BIN=$(echo _build/prod/rel/thalia/erts-*/bin)
cp -L "$(dpkg -L libsctp1 | grep -m1 '/libsctp\.so\.1$')" "$ERTS_BIN/"
patchelf --add-rpath '$ORIGIN' "$ERTS_BIN/beam.smp"

echo ">> zip"
rm -rf "$STAGE"
mkdir -p "$STAGE"
cp -a _build/prod/rel/thalia "$STAGE/release"
cp -a "native/ffmpeg/build/cli/$PLATFORM" "$STAGE/ffmpeg"
# The release archive doesn't carry ffmpeg's executable bit.
chmod 755 "$STAGE/ffmpeg/ffmpeg"
install -m 755 scripts/package/thalia.sh "$STAGE/thalia.sh"

VERSION=$(grep -m1 'version:' mix.exs | sed -E 's/.*"(.*)".*/\1/')
ZIP=$OUT/thalia-$VERSION-$PLATFORM.zip
rm -f "$ZIP"
# -y keeps symlinks as links; unzip on Linux restores the executable bits.
(cd "$(dirname "$STAGE")" && zip -qry "$ZIP" thalia)
chown "${HOST_UID:-0}:${HOST_GID:-0}" "$ZIP" 2>/dev/null || true
echo ">> $ZIP ($(du -h "$ZIP" | cut -f1))"
