#!/usr/bin/env bash
# Downloads a released build of FFmpeg's shared libraries (avutil, avcodec, avformat; the output
# of build-ffmpeg.sh, from the libs-* releases of tompinn23/ffmpeg) and their headers, checks
# them against the release's SHA256SUMS, and unpacks them where the Makefile builds the probe NIF
# against them.
#
#   native/ffmpeg/fetch-libs.sh windows-x86_64
#   native/ffmpeg/fetch-libs.sh linux-x86_64
#   native/ffmpeg/fetch-libs.sh macos-aarch64
#
# Needs curl, sha256sum, tar, and unzip (Windows).
#
# Output: native/ffmpeg/build/libs/<platform>/
#   <libs>               the DLLs (.so.<major>, .<major>.dylib) the NIF links against and ships with
#   include/             their headers
#   natives.properties   how they were built, and each one's sha256
#   COPYING.LGPLv2.1, LICENSE.zlib
set -euo pipefail

RELEASE=libs-9.0.2-5
REPO=tompinn23/ffmpeg

PLATFORM=${1:?usage: fetch-libs.sh <windows-x86_64|linux-x86_64|macos-aarch64>}
case $PLATFORM in
    windows-x86_64) EXT=zip ;;
    linux-x86_64 | macos-aarch64) EXT=tar.gz ;;
    *) echo "unknown platform: $PLATFORM" >&2; exit 1 ;;
esac

HERE=$(cd "$(dirname "$0")" && pwd)
DOWNLOADS=$HERE/build/downloads
OUT=$HERE/build/libs/$PLATFORM
NAME=ffmpeg-$RELEASE
BASE=https://github.com/$REPO/releases/download/$RELEASE

mkdir -p "$DOWNLOADS"
cd "$DOWNLOADS"
for archive in "$NAME-$PLATFORM.$EXT" "$NAME-headers.tar.gz"; do
    curl -fsSL -o "$archive" "$BASE/$archive"
done
curl -fsSL -o "SHA256SUMS-$RELEASE" "$BASE/SHA256SUMS"
grep -E " ($NAME-$PLATFORM\.$EXT|$NAME-headers\.tar\.gz)\$" "SHA256SUMS-$RELEASE" | sha256sum -c -

# Each archive holds one directory, named like the archive.
rm -rf "$OUT" "$OUT.tmp"
mkdir -p "$OUT.tmp"
case $EXT in
    zip) unzip -q "$NAME-$PLATFORM.$EXT" -d "$OUT.tmp" ;;
    tar.gz) tar -xzf "$NAME-$PLATFORM.$EXT" -C "$OUT.tmp" ;;
esac
tar -xzf "$NAME-headers.tar.gz" -C "$OUT.tmp"
mv "$OUT.tmp/$NAME-$PLATFORM" "$OUT"
mv "$OUT.tmp/$NAME-headers/include" "$OUT/include"
rm -rf "$OUT.tmp"
echo "FFmpeg $RELEASE for $PLATFORM in $OUT"
