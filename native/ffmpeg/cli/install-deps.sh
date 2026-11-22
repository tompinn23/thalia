#!/usr/bin/env bash
# Installs what build-cli.sh needs inside the build container (same images as the probe natives,
# ../ci/images.properties). git is there for x265, which only reads its version file when git is
# installed; without a version its Windows build fails. clang compiles FFmpeg's CUDA filters to PTX.
set -euo pipefail
PLATFORM=${1:?usage: install-deps.sh <linux-x86_64|windows-x86_64|macos-aarch64>}

case $PLATFORM in
    linux-x86_64)
        # AlmaLinux 8 for the glibc 2.28 baseline, with gcc-toolset-12: x265/SVT-AV1/harfbuzz/libvpl
        # need a newer compiler than EL8's GCC 8. Its libstdc++ is EL8-compatible by design.
        dnf install -y -q dnf-plugins-core >/dev/null
        dnf config-manager --set-enabled powertools
        dnf install -y -q gcc-toolset-12-gcc gcc-toolset-12-gcc-c++ gcc-toolset-12-binutils \
            make cmake nasm autoconf automake libtool gperf pkgconf-pkg-config python39 python39-pip \
            diffutils patch which perl xz bzip2 curl tar gzip file git clang >/dev/null
        python3.9 -m pip install -q 'meson==1.6.1' 'ninja==1.11.1.3' >/dev/null
        ;;
    windows-x86_64)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update -qq
        apt-get install -y -qq --no-install-recommends \
            ca-certificates curl xz-utils bzip2 make cmake ninja-build nasm pkg-config autoconf automake \
            libtool gperf python3 python3-pip diffutils patch file git gcc g++ libc6-dev clang \
            gcc-mingw-w64-x86-64-posix g++-mingw-w64-x86-64-posix binutils-mingw-w64-x86-64 >/dev/null
        # bookworm's meson (1.0) is older than libplacebo needs (1.3); the same pin as the Linux image.
        pip3 install -q --break-system-packages 'meson==1.6.1' >/dev/null
        # x265 uses std::thread, which needs mingw's posix threading model.
        update-alternatives --set x86_64-w64-mingw32-gcc /usr/bin/x86_64-w64-mingw32-gcc-posix >/dev/null
        update-alternatives --set x86_64-w64-mingw32-g++ /usr/bin/x86_64-w64-mingw32-g++-posix >/dev/null
        ;;
    macos-aarch64)
        # clang from the Xcode command line tools. autoconf/automake/libtool for zimg's autogen.sh
        # (and fresh config.sub for lame); nasm for nothing on arm64 but harmless.
        brew install bash coreutils gnu-sed gnu-tar grep xz bzip2 findutils cmake ninja meson pkgconf autoconf automake \
            libtool gperf nasm >/dev/null
        ;;
    *) echo "unknown platform $PLATFORM" >&2; exit 1 ;;
esac
