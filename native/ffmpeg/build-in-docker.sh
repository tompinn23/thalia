#!/usr/bin/env bash
# Local equivalent of the CI build: runs build-ffmpeg.sh inside the same Debian image CI uses.
#   native/ffmpeg/build-in-docker.sh linux-x86_64
#   native/ffmpeg/build-in-docker.sh windows-x86_64
#   native/ffmpeg/build-in-docker.sh macos-aarch64   # no container: runs on the Mac itself
set -euo pipefail
PLATFORM=${1:?usage: build-in-docker.sh <linux-x86_64|windows-x86_64|macos-aarch64>}
HERE=$(cd "$(dirname "$0")" && pwd)
IMAGE=$(grep -E "^$PLATFORM=" "$HERE/ci/images.properties" | cut -d= -f2- | tr -d '\r')
[[ -n $IMAGE ]] || { echo "no image for $PLATFORM in ci/images.properties" >&2; exit 1; }

if [[ $IMAGE == native ]]; then
    bash "$HERE/ci/install-deps.sh" "$PLATFORM" && exec bash "$HERE/build-ffmpeg.sh" "$PLATFORM"
fi

docker run --rm -e WORK_ROOT=/tmp/work -v "$HERE:/ffmpeg" -w /ffmpeg "$IMAGE" bash -c "
    bash ci/install-deps.sh $PLATFORM &&
    bash build-ffmpeg.sh $PLATFORM;
    status=\$?; chown -R ${SUDO_UID:-$(id -u)}:${SUDO_GID:-$(id -g)} build; exit \$status"
