#!/usr/bin/env bash
# Builds minimal LGPL shared FFmpeg libraries (avformat, avcodec, avutil) for probing media, for
# the probe NIF (c_src/) to link against.
#
#   native/ffmpeg/build-ffmpeg.sh linux-x86_64     # native build on Linux
#   native/ffmpeg/build-ffmpeg.sh windows-x86_64   # cross-compile with mingw-w64 on Linux
#   native/ffmpeg/build-ffmpeg.sh macos-aarch64    # native build on an Apple-silicon Mac
#
# Output: native/ffmpeg/build/dist/<platform>/
#   <libs>               the shared libraries to ship next to the NIF
#   lib/                 what the NIF links against: import libraries (Windows) or links to <libs>
#   include/             FFmpeg's headers
#   natives.properties   manifest: versions, sha256 of each lib, configure flags, patches
#   LICENSE files
# Run native/ffmpeg/ci/install-deps.sh <platform> first (or use native/ffmpeg/build-in-docker.sh).
set -euo pipefail

PLATFORM=${1:?usage: build-ffmpeg.sh <linux-x86_64|windows-x86_64|macos-aarch64>}
HERE=$(cd "$(dirname "$0")" && pwd)
[[ $PLATFORM == macos-* ]] && source "$HERE/ci/macos-env.sh"
BUILD=$HERE/build
DOWNLOADS=$BUILD/downloads
WORK=${WORK_ROOT:-$BUILD/work}/$PLATFORM
DIST=$BUILD/dist/$PLATFORM
JOBS=${JOBS:-$(nproc)}

prop() { grep -E "^$1=" "$HERE/ffmpeg.properties" | cut -d= -f2- | tr -d '\r'; }
FFMPEG_VERSION=$(prop ffmpeg.version)
FFMPEG_SHA256=$(prop ffmpeg.sha256)
ZLIB_VERSION=$(prop zlib.version)
ZLIB_SHA256=$(prop zlib.sha256)

fetch() { # url sha256 -> path
    local url=$1 sha=$2 file
    file=$DOWNLOADS/$(basename "$url")
    if [[ ! -f $file ]] || ! echo "$sha  $file" | sha256sum -c --status; then
        echo ">> downloading $url" >&2
        curl -fsSL --retry 3 -o "$file.part" "$url"
        mv "$file.part" "$file"
    fi
    echo "$sha  $file" | sha256sum -c --quiet >&2 || { echo "sha256 mismatch for $file" >&2; exit 1; }
    echo "$file"
}

mkdir -p "$DOWNLOADS"
rm -rf "$WORK" "$DIST"
mkdir -p "$WORK" "$DIST"
DEPS=$WORK/deps
PREFIX=$WORK/prefix

FFMPEG_TAR=$(fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz" "$FFMPEG_SHA256")
ZLIB_TAR=$(fetch "https://github.com/madler/zlib/releases/download/v$ZLIB_VERSION/zlib-$ZLIB_VERSION.tar.gz" "$ZLIB_SHA256")

case $PLATFORM in
    linux-x86_64)
        CROSS=()
        CC=gcc
        ;;
    windows-x86_64)
        CROSS=(--enable-cross-compile --target-os=mingw32 --arch=x86_64 --cross-prefix=x86_64-w64-mingw32-)
        CC=x86_64-w64-mingw32-gcc
        ;;
    macos-aarch64)
        CROSS=()
        CC=clang
        ;;
    *) echo "unknown platform $PLATFORM" >&2; exit 1 ;;
esac

# --- zlib (static, folded into the FFmpeg libs so there is no runtime libz dependency) ---
echo ">> building zlib $ZLIB_VERSION"
tar -xzf "$ZLIB_TAR" -C "$WORK"
(
    cd "$WORK/zlib-$ZLIB_VERSION"
    if [[ $PLATFORM == windows-* ]]; then
        make -f win32/Makefile.gcc -j"$JOBS" PREFIX=x86_64-w64-mingw32- libz.a
        install -Dm644 libz.a "$DEPS/lib/libz.a"
        install -Dm644 zlib.h zconf.h -t "$DEPS/include"
    else
        CC=$CC CFLAGS="-O2 -fPIC" ./configure --static --prefix="$DEPS" >/dev/null
        make -j"$JOBS" install >/dev/null
    fi
)

# --- FFmpeg ---
echo ">> building FFmpeg $FFMPEG_VERSION for $PLATFORM"
tar -xJf "$FFMPEG_TAR" -C "$WORK"
cd "$WORK/ffmpeg-$FFMPEG_VERSION"

# Our fixes on top of upstream (native/ffmpeg/patches/*.patch, applied in name order). Each must apply
# cleanly; after an FFmpeg bump, drop patches that upstream has merged.
PATCHES=()
for p in "$HERE"/patches/*.patch; do
    [[ -e $p ]] || continue
    echo ">> applying $(basename "$p")"
    patch -p1 --forward --batch --quiet < "$p" || { echo "!! $(basename "$p") does not apply to FFmpeg $FFMPEG_VERSION" >&2; exit 1; }
    PATCHES+=("$(basename "$p")")
done

# Probe-only build: every demuxer, parser, decoder and bsf (avformat_find_stream_info may decode a
# few frames), but no encoders/muxers/filters/devices/network. No --enable-gpl => LGPL v2.1+.
CONFIGURE=(
    --prefix="$PREFIX"
    --enable-shared --disable-static --enable-pic
    --disable-programs --disable-doc
    --disable-avdevice --disable-avfilter --disable-swscale --disable-swresample
    --disable-encoders --disable-muxers --disable-filters --disable-devices
    --disable-network --disable-protocols --enable-protocol=file
    --disable-autodetect --enable-zlib
    --disable-debug
    --extra-cflags="-I$DEPS/include"
    --extra-ldflags="-L$DEPS/lib -static-libgcc"
    "${CROSS[@]}"
)
# clang has no libgcc; dylib install names are fixed up after the build (see below).
[[ $PLATFORM == macos-* ]] && CONFIGURE=("${CONFIGURE[@]/--extra-ldflags=*/--extra-ldflags=-L$DEPS/lib}")
./configure "${CONFIGURE[@]}" > "$WORK/configure.log" || { tail -50 ffbuild/config.log; exit 1; }
make -j"$JOBS" > "$WORK/make.log" 2>&1 || { tail -40 "$WORK/make.log"; exit 1; }
make install >> "$WORK/make.log" 2>&1

# dylibs are linked with absolute install names under $PREFIX; make them relative to the loading
# library, so the directory they are copied to is all they need.
if [[ $PLATFORM == macos-* ]]; then
    for f in "$PREFIX"/lib/lib{avutil,avcodec,avformat}.*.dylib; do
        [[ -L $f ]] && continue
        install_name_tool -id "@loader_path/$(basename "$f" | sed -E 's/^(lib[a-z]+\.[0-9]+)\..*\.dylib$/\1.dylib/')" "$f"
        for dep in $(otool -L "$f" | tail -n +2 | awk '{print $1}' | grep "^$PREFIX/lib/"); do
            install_name_tool -change "$dep" "@loader_path/$(basename "$dep")" "$f"
        done
    done
fi

# --- collect artifacts ---
# Load order matters: each lib is loaded after its dependencies so the OS loader reuses them.
LOAD_ORDER=(avutil avcodec avformat)
LIBS=()
for name in "${LOAD_ORDER[@]}"; do
    if [[ $PLATFORM == windows-* ]]; then
        file=
        for candidate in "$PREFIX/bin/$name"-*.dll; do
            [[ -f $candidate ]] && { file=$(basename "$candidate"); break; }
        done
        [[ -n $file ]] && cp "$PREFIX/bin/$file" "$DIST/"
    elif [[ $PLATFORM == macos-* ]]; then
        # lib<name>.<major>.dylib: the versioned name is the install name
        file=
        for candidate in "$PREFIX/lib/lib$name".[0-9]*.dylib; do
            [[ -f $candidate && ! -L $candidate ]] && { file=$(basename "$candidate"); break; }
        done
        if [[ -n $file ]]; then   # shipped as lib<name>.<major>.dylib, which is what the install names say
            src=$file; file=$(echo "$file" | sed -E 's/^(lib[a-z]+\.[0-9]+)\..*\.dylib$/\1.dylib/')
            cp "$PREFIX/lib/$src" "$DIST/$file"
        fi
    else
        file=$(readelf -d "$PREFIX/lib/lib$name.so" | sed -n 's/.*SONAME.*\[\(.*\)\]/\1/p')
        cp -L "$PREFIX/lib/$file" "$DIST/"
    fi
    [[ -n $file ]] || { echo "!! $name was not built" >&2; exit 1; }
    LIBS+=("$file")
done
# arm64 refuses unsigned code and install_name_tool invalidated the signatures: sign ad hoc.
# (Before the checksums below are taken.)
if [[ $PLATFORM == macos-* ]]; then
    for file in "${LIBS[@]}"; do codesign --force --sign - "$DIST/$file"; done
fi
# What the NIF links against: mingw's import libraries on Windows, unversioned links elsewhere
# (-lavformat finds lib/libavformat.so, which points at the shipped libavformat.so.<major>).
mkdir -p "$DIST/lib"
for i in "${!LOAD_ORDER[@]}"; do
    name=${LOAD_ORDER[$i]}
    case $PLATFORM in
        windows-*) cp "$PREFIX/lib/lib$name.dll.a" "$DIST/lib/" ;;
        macos-*) ln -s "../${LIBS[$i]}" "$DIST/lib/lib$name.dylib" ;;
        *) ln -s "../${LIBS[$i]}" "$DIST/lib/lib$name.so" ;;
    esac
done
cp -r "$PREFIX/include" "$DIST/include"
cp COPYING.LGPLv2.1 "$DIST/COPYING.LGPLv2.1"
cp "$WORK/zlib-$ZLIB_VERSION/LICENSE" "$DIST/LICENSE.zlib"

# --- verify nothing links against libraries we don't ship ---
echo ">> checking runtime dependencies"
fail=0
for file in "${LIBS[@]}"; do
    if [[ $PLATFORM == windows-* ]]; then
        deps=$(x86_64-w64-mingw32-objdump -p "$DIST/$file" | sed -n 's/.*DLL Name: //p')
        allowed='^(KERNEL32|USER32|ADVAPI32|BCRYPT|bcrypt|OLE32|SHELL32|WS2_32|msvcrt|ucrtbase|api-ms-win-[a-z0-9-]+)\.dll$|^av(util|codec|format)-[0-9]+\.dll$'
    elif [[ $PLATFORM == macos-* ]]; then
        deps=$(otool -L "$DIST/$file" | tail -n +2 | awk '{print $1}' | grep -v "^@loader_path/$file\$" || true)
        allowed='^/usr/lib/libSystem\.B\.dylib$|^/System/Library/Frameworks/[A-Za-z]+\.framework/|^@loader_path/libav(util|codec|format)\.[0-9]+\.dylib$'
    else
        deps=$(readelf -d "$DIST/$file" | sed -n 's/.*NEEDED.*\[\(.*\)\]/\1/p')
        allowed='^(libc|libm|libpthread|libdl)\.so\.[0-9]+$|^ld-linux-x86-64\.so\.2$|^libav(util|codec|format)\.so\.[0-9]+$'
    fi
    for dep in $deps; do
        if [[ ! $dep =~ $allowed ]]; then
            echo "!! $file depends on unexpected library: $dep" >&2
            fail=1
        fi
    done
    echo "   $file -> $(echo $deps | tr '\n' ' ')"
done
[[ $fail == 0 ]] || exit 1

if [[ $PLATFORM == linux-* ]]; then
    glibc=$(for f in "${LIBS[@]}"; do objdump -T "$DIST/$f"; done | grep -oE 'GLIBC_[0-9.]+' | sort -uV | tail -1)
    echo "   max glibc symbol version: $glibc"
fi

# --- manifest read by the runtime loader ---
major() { sed -n "s/#define LIB$1_VERSION_MAJOR *//p" "$PREFIX/include/lib$2/version_major.h" "$PREFIX/include/lib$2/version.h" 2>/dev/null | head -1 | tr -d ' '; }
{
    echo "ffmpeg.version=$FFMPEG_VERSION"
    echo "platform=$PLATFORM"
    echo "libs=$(IFS=,; echo "${LIBS[*]}")"
    echo "avutil.major=$(major AVUTIL avutil)"
    echo "avcodec.major=$(major AVCODEC avcodec)"
    echo "avformat.major=$(major AVFORMAT avformat)"
    for file in "${LIBS[@]}"; do
        echo "sha256.$file=$(sha256sum "$DIST/$file" | cut -d' ' -f1)"
    done
    echo "configure=$(printf '%s ' "${CONFIGURE[@]}" | sed "s|$WORK|<work>|g")"
    echo "source=https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz"
    echo "patches=$(IFS=,; echo "${PATCHES[*]}")"
} > "$DIST/natives.properties"

echo ">> done: $DIST"
cat "$DIST/natives.properties"
