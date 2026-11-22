#!/usr/bin/env bash
# Installs build dependencies inside the build container (see images.properties).
set -euo pipefail
PLATFORM=${1:?usage: install-deps.sh <linux-x86_64|windows-x86_64|macos-aarch64>}

case $PLATFORM in
    linux-x86_64)
        # AlmaLinux 8: glibc 2.28 baseline. nasm lives in PowerTools on EL8.
        dnf install -y -q dnf-plugins-core >/dev/null
        dnf config-manager --set-enabled powertools
        dnf install -y -q gcc make nasm pkgconf-pkg-config binutils diffutils patch xz curl tar gzip >/dev/null
        ;;
    windows-x86_64)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update -qq
        apt-get install -y -qq --no-install-recommends \
            ca-certificates curl xz-utils make nasm pkg-config binutils diffutils patch gcc libc6-dev \
            gcc-mingw-w64-x86-64 binutils-mingw-w64-x86-64 >/dev/null
        ;;
    macos-aarch64)
        # clang comes with the Xcode command line tools; GNU tools and bash 4 for the build scripts.
        brew install bash coreutils gnu-sed gnu-tar grep xz >/dev/null
        ;;
    *) echo "unknown platform $PLATFORM" >&2; exit 1 ;;
esac
