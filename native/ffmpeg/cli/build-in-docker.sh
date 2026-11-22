#!/usr/bin/env bash
# Builds the static ffmpeg executable inside the same image CI uses.
#   native/ffmpeg/cli/build-in-docker.sh linux-x86_64
#   native/ffmpeg/cli/build-in-docker.sh windows-x86_64
#   native/ffmpeg/cli/build-in-docker.sh macos-aarch64   # no container: runs on the Mac itself
set -euo pipefail
PLATFORM=${1:?usage: build-in-docker.sh <linux-x86_64|windows-x86_64|macos-aarch64>}
NATIVES=$(cd "$(dirname "$0")/.." && pwd)
IMAGE=$(grep -E "^$PLATFORM=" "$NATIVES/ci/images.properties" | cut -d= -f2- | tr -d '\r')
[[ -n $IMAGE ]] || { echo "no image for $PLATFORM in ci/images.properties" >&2; exit 1; }

if [[ $IMAGE == native ]]; then
    bash "$NATIVES/cli/install-deps.sh" "$PLATFORM" && exec bash "$NATIVES/cli/build-cli.sh" "$PLATFORM"
fi

docker run --rm -e WORK_ROOT=/tmp/work -e JOBS="${JOBS:-}" -v "$NATIVES:/ffmpeg" -w /ffmpeg "$IMAGE" bash -c "
    bash cli/install-deps.sh $PLATFORM &&
    bash cli/build-cli.sh $PLATFORM;
    status=\$?; chown -R ${SUDO_UID:-$(id -u)}:${SUDO_GID:-$(id -g)} build; exit \$status"
