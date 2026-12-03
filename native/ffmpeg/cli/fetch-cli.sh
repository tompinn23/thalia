#!/usr/bin/env bash
# Downloads a released build of the static ffmpeg executable (the output of build-cli.sh, from
# the cli-* releases of tompinn23/ffmpeg), checks it against the release's SHA256SUMS, and
# unpacks it where config :thalia, :ffmpeg looks for it.
#
#   native/ffmpeg/cli/fetch-cli.sh windows-x86_64
#   native/ffmpeg/cli/fetch-cli.sh linux-x86_64
#   native/ffmpeg/cli/fetch-cli.sh macos-aarch64
#
# Needs curl, sha256sum, and unzip (Windows) or tar.
#
# Output: native/ffmpeg/build/cli/<platform>/
#   ffmpeg (ffmpeg.exe on Windows), ffmpeg-cli.properties (how it was built), licenses/
set -euo pipefail

RELEASE=cli-9.0.2-3
REPO=tompinn23/ffmpeg

PLATFORM=${1:?usage: fetch-cli.sh <windows-x86_64|linux-x86_64|macos-aarch64>}
case $PLATFORM in
    windows-x86_64) EXT=zip ;;
    linux-x86_64 | macos-aarch64) EXT=tar.gz ;;
    *) echo "unknown platform: $PLATFORM" >&2; exit 1 ;;
esac

HERE=$(cd "$(dirname "$0")" && pwd)
DOWNLOADS=$HERE/../build/downloads
OUT=$HERE/../build/cli/$PLATFORM
ARCHIVE=ffmpeg-$RELEASE-$PLATFORM.$EXT
BASE=https://github.com/$REPO/releases/download/$RELEASE

mkdir -p "$DOWNLOADS"
cd "$DOWNLOADS"
curl -fsSL -o "$ARCHIVE" "$BASE/$ARCHIVE"
curl -fsSL -o "SHA256SUMS-$RELEASE" "$BASE/SHA256SUMS"
grep " $ARCHIVE\$" "SHA256SUMS-$RELEASE" | sha256sum -c -

# The archive holds one directory, named like the archive; its contents are the build.
rm -rf "$OUT" "$OUT.tmp"
mkdir -p "$OUT.tmp"
case $EXT in
    zip) unzip -q "$ARCHIVE" -d "$OUT.tmp" ;;
    tar.gz) tar -xzf "$ARCHIVE" -C "$OUT.tmp" ;;
esac
mv "$OUT.tmp/ffmpeg-$RELEASE-$PLATFORM" "$OUT"
rmdir "$OUT.tmp"
echo "ffmpeg $RELEASE for $PLATFORM in $OUT"
