#!/usr/bin/env bash
# Builds a minimal libvips (JPEG, PNG and WebP only) as shared libraries, for the image NIF
# (c_src/) to link against.
#
#   native/vips/build-vips.sh windows-x86_64   # native build with mingw-w64, from Git Bash
#   native/vips/build-vips.sh linux-x86_64     # native build on Linux
#
# Needs on PATH: gcc/g++ (on Windows a mingw-w64 one, e.g. E:\kit\bin), cmake, ninja, nasm,
# pkg-config, make, objdump (Windows) or readelf (Linux), and meson (or MESON=<path to meson>).
# The first build downloads glib's subprojects, so it needs the network.
#
# The Linux libraries need at least the glibc of the machine that built them.
#
# LGPL libraries (glib, libvips) are shipped as DLLs; everything with a permissive license is
# built static and folded into them:
#   glib (glib, gobject, gio, gmodule) <- libffi, pcre2, proxy-libintl, zlib
#   libvips                            <- expat, libjpeg-turbo, libspng, libwebp, zlib
#
# Output: native/vips/build/dist/<platform>/
#   <libs>               the DLLs (.so.<major> on Linux) to ship next to the NIF
#   lib/                 what the NIF links against: import libraries (Windows) or links to <libs>
#   include/             libvips' and glib's headers (glibconfig.h included)
#   natives.properties   manifest: versions, sha256 of each lib, meson options
#   LICENSE files
set -euo pipefail

PLATFORM=${1:?usage: build-vips.sh <windows-x86_64|linux-x86_64>}
case $PLATFORM in
    windows-x86_64)
        # Windows-form paths (E:/...): meson, cmake and pkg-config are native programs.
        HERE=$(cd "$(dirname "$0")" && pwd -W)
        TARGET=x86_64-w64-mingw32
        INSPECT=objdump
        PATH_SEP=';'
        ;;
    linux-x86_64)
        HERE=$(cd "$(dirname "$0")" && pwd)
        # Any vendor: Debian's gcc is x86_64-linux-gnu, Fedora/RHEL's x86_64-redhat-linux.
        # This only catches a cross compiler for another architecture.
        TARGET='x86_64-*linux*'
        INSPECT=readelf
        PATH_SEP=':'
        ;;
    *) echo "unknown platform $PLATFORM" >&2; exit 1 ;;
esac
BUILD=$HERE/build
DOWNLOADS=$BUILD/downloads
WORK=${WORK_ROOT:-$BUILD/work}/$PLATFORM
DIST=$BUILD/dist/$PLATFORM
JOBS=${JOBS:-$(nproc)}

MESON=${MESON:-$(command -v meson || true)}
[[ -n $MESON ]] || { echo "meson not found: put it on PATH or set MESON=<path to meson.exe>" >&2; exit 1; }
for tool in gcc g++ gcc-ar gcc-ranlib cmake ninja nasm pkg-config make "$INSPECT"; do
    command -v "$tool" >/dev/null || { echo "$tool not found on PATH" >&2; exit 1; }
done
[[ $(gcc -dumpmachine) == $TARGET ]] || { echo "gcc on PATH targets $(gcc -dumpmachine), not $TARGET" >&2; exit 1; }

prop() { grep -E "^$1=" "$HERE/vips.properties" | cut -d= -f2- | tr -d '\r'; }
VIPS_VERSION=$(prop vips.version)
GLIB_VERSION=$(prop glib.version)
EXPAT_VERSION=$(prop expat.version)
JPEG_VERSION=$(prop jpeg-turbo.version)
SPNG_VERSION=$(prop spng.version)
WEBP_VERSION=$(prop webp.version)
ZLIB_VERSION=$(prop zlib.version)

fetch() { # url sha256 [file name] -> path
    local url=$1 sha=$2 file
    file=$DOWNLOADS/${3:-$(basename "$url")}
    if [[ ! -f $file ]] || ! echo "$sha  $file" | sha256sum -c --status; then
        echo ">> downloading $url" >&2
        curl -fsSL --retry 3 -o "$file.part" "$url"
        mv "$file.part" "$file"
    fi
    echo "$sha  $file" | sha256sum -c --quiet >&2 || { echo "sha256 mismatch for $file" >&2; exit 1; }
    echo "$file"
}

# Runs a build step with its output in $WORK/<name>.log, showing the end of it on failure.
logged() { # name command...
    local log=$WORK/$1.log
    shift
    "$@" >> "$log" 2>&1 || { tail -40 "$log"; echo "!! failed, full log: $log" >&2; exit 1; }
}

mkdir -p "$DOWNLOADS"
rm -rf "$WORK" "$DIST"
mkdir -p "$WORK" "$DIST"
DEPS=$WORK/deps
PREFIX=$WORK/prefix

VIPS_TAR=$(fetch "https://github.com/libvips/libvips/releases/download/v$VIPS_VERSION/vips-$VIPS_VERSION.tar.xz" "$(prop vips.sha256)")
GLIB_TAR=$(fetch "https://download.gnome.org/sources/glib/${GLIB_VERSION%.*}/glib-$GLIB_VERSION.tar.xz" "$(prop glib.sha256)")
EXPAT_TAR=$(fetch "https://github.com/libexpat/libexpat/releases/download/R_${EXPAT_VERSION//./_}/expat-$EXPAT_VERSION.tar.xz" "$(prop expat.sha256)")
JPEG_TAR=$(fetch "https://github.com/libjpeg-turbo/libjpeg-turbo/releases/download/$JPEG_VERSION/libjpeg-turbo-$JPEG_VERSION.tar.gz" "$(prop jpeg-turbo.sha256)")
SPNG_TAR=$(fetch "https://github.com/randy408/libspng/archive/refs/tags/v$SPNG_VERSION.tar.gz" "$(prop spng.sha256)" "libspng-$SPNG_VERSION.tar.gz")
WEBP_TAR=$(fetch "https://storage.googleapis.com/downloads.webmproject.org/releases/webp/libwebp-$WEBP_VERSION.tar.gz" "$(prop webp.sha256)")
ZLIB_TAR=$(fetch "https://github.com/madler/zlib/releases/download/v$ZLIB_VERSION/zlib-$ZLIB_VERSION.tar.gz" "$(prop zlib.sha256)")

# Only what this script builds: nothing from the toolchain's own pkgconfig directory.
export PKG_CONFIG_LIBDIR="$DEPS/lib/pkgconfig$PATH_SEP$PREFIX/lib/pkgconfig"
# gcc-ar/gcc-ranlib: a toolchain's plain "ar" may be a busybox applet that can't build libraries.
export CC=gcc CXX=g++ AR=gcc-ar RANLIB=gcc-ranlib
# Linux: each library finds the others in its own directory, and libvips' C++ parts need no
# libstdc++/libgcc_s at run time. (mingw-w64 links those statically already.)
[[ $PLATFORM == linux-* ]] && export LDFLAGS='-Wl,-rpath,$ORIGIN -static-libstdc++ -static-libgcc'

cmake_build() { # name source-dir cmake-options...
    local name=$1 src=$2
    shift 2
    logged "$name" cmake -S "$src" -B "$src/build" -G Ninja -DCMAKE_BUILD_TYPE=Release \
        -DCMAKE_INSTALL_PREFIX="$DEPS" -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_SHARED_LIBS=OFF -DCMAKE_POSITION_INDEPENDENT_CODE=ON \
        -DCMAKE_AR="$(command -v gcc-ar)" -DCMAKE_RANLIB="$(command -v gcc-ranlib)" "$@"
    logged "$name" cmake --build "$src/build" -j "$JOBS"
    logged "$name" cmake --install "$src/build"
}

# --- zlib (static) ---
echo ">> building zlib $ZLIB_VERSION"
tar --force-local -xzf "$ZLIB_TAR" -C "$WORK"
(
    cd "$WORK/zlib-$ZLIB_VERSION"
    if [[ $PLATFORM == windows-* ]]; then
        logged zlib make -f win32/Makefile.gcc -j"$JOBS" AR=gcc-ar libz.a
        install -Dm644 libz.a "$DEPS/lib/libz.a"
        install -Dm644 zlib.h zconf.h -t "$DEPS/include"
        # win32/Makefile.gcc writes no zlib.pc; glib and libspng find zlib through one.
        mkdir -p "$DEPS/lib/pkgconfig"
        printf '%s\n' "prefix=$DEPS" 'Name: zlib' 'Description: zlib compression library' \
            "Version: $ZLIB_VERSION" 'Libs: -L${prefix}/lib -lz' 'Cflags: -I${prefix}/include' \
            > "$DEPS/lib/pkgconfig/zlib.pc"
    else
        CFLAGS="-O2 -fPIC" logged zlib ./configure --static --prefix="$DEPS"
        logged zlib make -j"$JOBS" install
    fi
)

# --- expat (static) ---
echo ">> building expat $EXPAT_VERSION"
tar --force-local -xJf "$EXPAT_TAR" -C "$WORK"
cmake_build expat "$WORK/expat-$EXPAT_VERSION" \
    -DEXPAT_SHARED_LIBS=OFF -DEXPAT_BUILD_TOOLS=OFF -DEXPAT_BUILD_EXAMPLES=OFF \
    -DEXPAT_BUILD_TESTS=OFF -DEXPAT_BUILD_DOCS=OFF -DEXPAT_BUILD_FUZZERS=OFF

# --- libjpeg-turbo (static, with nasm SIMD) ---
echo ">> building libjpeg-turbo $JPEG_VERSION"
tar --force-local -xzf "$JPEG_TAR" -C "$WORK"
cmake_build jpeg-turbo "$WORK/libjpeg-turbo-$JPEG_VERSION" \
    -DENABLE_SHARED=OFF -DENABLE_STATIC=ON -DWITH_TURBOJPEG=OFF -DWITH_TOOLS=OFF -DWITH_TESTS=OFF \
    -DREQUIRE_SIMD=ON -DCMAKE_ASM_NASM_COMPILER=nasm

# --- libwebp (static) ---
echo ">> building libwebp $WEBP_VERSION"
tar --force-local -xzf "$WEBP_TAR" -C "$WORK"
cmake_build webp "$WORK/libwebp-$WEBP_VERSION" \
    -DWEBP_BUILD_ANIM_UTILS=OFF -DWEBP_BUILD_CWEBP=OFF -DWEBP_BUILD_DWEBP=OFF \
    -DWEBP_BUILD_GIF2WEBP=OFF -DWEBP_BUILD_IMG2WEBP=OFF -DWEBP_BUILD_VWEBP=OFF \
    -DWEBP_BUILD_WEBPINFO=OFF -DWEBP_BUILD_WEBPMUX=OFF -DWEBP_BUILD_EXTRAS=OFF \
    -DWEBP_BUILD_LIBWEBPMUX=ON

meson_build() { # name source-dir meson-options...
    local name=$1 src=$2
    shift 2
    logged "$name" "$MESON" setup "$src/build" "$src" --buildtype=release --libdir=lib "$@"
    logged "$name" "$MESON" compile -C "$src/build" -j "$JOBS"
    # Subprojects too: glib's .pc names its static pcre2/libffi/proxy-libintl as private
    # requirements, and pkg-config wants their .pc files even when only asked for cflags.
    logged "$name" "$MESON" install -C "$src/build"
}

# --- libspng (static) ---
echo ">> building libspng $SPNG_VERSION"
tar --force-local -xzf "$SPNG_TAR" -C "$WORK"
meson_build spng "$WORK/libspng-$SPNG_VERSION" --prefix="$DEPS" \
    -Ddefault_library=static -Dbuild_examples=false

# --- glib (shared; its own dependencies static, from the wrap files in its tarball) ---
echo ">> building glib $GLIB_VERSION"
# Its two symlinks are both COPYING files, which Windows can't create from a tarball.
tar --force-local -xJf "$GLIB_TAR" -C "$WORK" --exclude="glib-$GLIB_VERSION/COPYING" --exclude="glib-$GLIB_VERSION/gmodule/COPYING"
GLIB_OPTIONS=(
    -Ddefault_library=shared
    --force-fallback-for=libpcre2-8,libffi,intl
    -Dpcre2:default_library=static -Dlibffi:default_library=static -Dproxy-libintl:default_library=static
    -Dtests=false -Dintrospection=disabled -Dnls=disabled -Ddocumentation=false
    -Dman-pages=disabled -Dsysprof=disabled -Dglib_debug=disabled
    -Dlibmount=disabled -Dselinux=disabled -Dxattr=false
)
meson_build glib "$WORK/glib-$GLIB_VERSION" --prefix="$PREFIX" "${GLIB_OPTIONS[@]}"

# --- libvips (shared) ---
echo ">> building libvips $VIPS_VERSION"
# The static libraries' private flags and requirements (expat's -DXML_STATIC, libwebp's
# libsharpyuv, ...) made public: libvips links them in, but pkg-config only gives private ones
# with --static, which would also make meson take any static glib it finds on the system over
# the shared one built here.
for pc in "$DEPS"/lib/pkgconfig/*.pc; do
    awk '
        /^(Libs|Cflags|Requires)\.private:/ { split($0, kv, ".private:"); extra[kv[1]] = extra[kv[1]] " " kv[2]; next }
        { lines[++n] = $0 }
        END {
            for (i = 1; i <= n; i++) {
                line = lines[i]
                for (k in extra) if (index(line, k ":") == 1) { line = line extra[k]; used[k] = 1 }
                print line
            }
            for (k in extra) if (!(k in used)) print k ":" extra[k]
        }' "$pc" > "$pc.tmp"
    mv "$pc.tmp" "$pc"
done
tar --force-local -xJf "$VIPS_TAR" -C "$WORK"
# Every optional feature off, then only the loaders/savers artwork needs.
VIPS_OPTIONS=(
    -Ddefault_library=shared
    --auto-features=disabled
    -Djpeg=enabled -Dspng=enabled -Dwebp=enabled
    -Dnsgif=false -Dppm=false -Danalyze=false -Dradiance=false
    -Dmodules=disabled -Dintrospection=disabled -Dcplusplus=false -Dexamples=false
    -Ddeprecated=false -Ddocs=false -Dcpp-docs=false -Dvapi=false
)
meson_build vips "$WORK/vips-$VIPS_VERSION" --prefix="$PREFIX" "${VIPS_OPTIONS[@]}"

# --- collect artifacts ---
soname() { readelf -d "$1" | sed -n 's/.*SONAME.*\[\(.*\)\]/\1/p'; }
LIBS=()
mkdir -p "$DIST/lib"
for name in glib-2.0 gobject-2.0 gmodule-2.0 gio-2.0 vips; do
    if [[ $PLATFORM == windows-* ]]; then
        file=
        for candidate in "$PREFIX/bin/lib$name"-*.dll; do
            [[ -f $candidate ]] && { file=$(basename "$candidate"); break; }
        done
        [[ -n $file ]] || { echo "!! lib$name was not built" >&2; exit 1; }
        cp "$PREFIX/bin/$file" "$DIST/"
    else
        [[ -f $PREFIX/lib/lib$name.so ]] || { echo "!! lib$name was not built" >&2; exit 1; }
        file=$(soname "$PREFIX/lib/lib$name.so")
        cp -L "$PREFIX/lib/$file" "$DIST/"
    fi
    LIBS+=("$file")
done
# What the NIF links against (-lvips -lgobject-2.0 -lglib-2.0): mingw's import libraries on
# Windows, unversioned links to the shipped libraries elsewhere.
for name in vips gobject-2.0 glib-2.0; do
    if [[ $PLATFORM == windows-* ]]; then
        cp "$PREFIX/lib/lib$name.dll.a" "$DIST/lib/"
    else
        ln -s "../$(soname "$PREFIX/lib/lib$name.so")" "$DIST/lib/lib$name.so"
    fi
done
# One include directory for glib: glibconfig.h moved in next to glib.h.
mkdir -p "$DIST/include"
cp -r "$PREFIX/include/vips" "$PREFIX/include/glib-2.0" "$DIST/include/"
cp "$PREFIX/lib/glib-2.0/include/glibconfig.h" "$DIST/include/glib-2.0/"

cp "$WORK/vips-$VIPS_VERSION/LICENSE" "$DIST/LICENSE.vips"
cp "$WORK/glib-$GLIB_VERSION/LICENSES/LGPL-2.1-or-later.txt" "$DIST/LICENSE.glib"
cp "$WORK/expat-$EXPAT_VERSION/COPYING" "$DIST/LICENSE.expat"
cp "$WORK/libjpeg-turbo-$JPEG_VERSION/LICENSE.md" "$DIST/LICENSE.libjpeg-turbo.md"
cp "$WORK/libspng-$SPNG_VERSION/LICENSE" "$DIST/LICENSE.libspng"
cp "$WORK/libwebp-$WEBP_VERSION/COPYING" "$DIST/LICENSE.libwebp"
cp "$WORK/zlib-$ZLIB_VERSION/LICENSE" "$DIST/LICENSE.zlib"
for sub in libffi pcre2 proxy-libintl; do
    dir=$(ls -d "$WORK/glib-$GLIB_VERSION/subprojects/$sub"-*/ | head -1)
    # LICENSE/LICENCE before COPYING: pcre2's COPYING only points at its LICENCE.md.
    # (grep finding nothing is checked just below, not an error here)
    license=$(ls "$dir" | grep -iE '^LICEN[CS]E(\.md)?$' | head -1 || true)
    [[ -n $license ]] || license=$(ls "$dir" | grep -ixE 'COPYING' || true)
    [[ -n $license ]] || { echo "!! no license file in $dir" >&2; exit 1; }
    cp "$dir/$license" "$DIST/LICENSE.$sub"
done

# --- verify nothing links against libraries we don't ship ---
echo ">> checking runtime dependencies"
fail=0
if [[ $PLATFORM == windows-* ]]; then
    # Windows DLL names are case-insensitive: compared in lower case.
    allowed='^(kernel32|user32|advapi32|shell32|shlwapi|ole32|ws2_32|iphlpapi|dnsapi|api-ms-win-[a-z0-9-]+)\.dll$|^lib(glib|gobject|gmodule|gio)-2\.0-0\.dll$|^libvips-42\.dll$'
else
    allowed='^(libc|libm|libpthread|libdl|libresolv)\.so\.[0-9]+$|^ld-linux-x86-64\.so\.2$|^lib(glib|gobject|gmodule|gio)-2\.0\.so\.0$|^libvips\.so\.42$'
fi
for file in "${LIBS[@]}"; do
    if [[ $PLATFORM == windows-* ]]; then
        deps=$(objdump -p "$DIST/$file" | sed -n 's/.*DLL Name: //p' | tr -d '\r')
    else
        deps=$(readelf -d "$DIST/$file" | sed -n 's/.*NEEDED.*\[\(.*\)\]/\1/p')
        rpath=$(readelf -d "$DIST/$file" | sed -n 's/.*R\(UN\)\{0,1\}PATH.*\[\(.*\)\]/\2/p')
        [[ $rpath == '$ORIGIN' ]] || { echo "!! $file has rpath '$rpath', not \$ORIGIN" >&2; fail=1; }
    fi
    for dep in $deps; do
        if [[ ! ${dep,,} =~ $allowed ]]; then
            echo "!! $file depends on unexpected library: $dep" >&2
            fail=1
        fi
    done
    echo "   $file -> $(echo $deps | tr '\n' ' ')"
done
[[ $fail == 0 ]] || exit 1

if [[ $PLATFORM == linux-* ]]; then
    glibc=$(for f in "${LIBS[@]}"; do readelf -V "$DIST/$f"; done | grep -oE 'GLIBC_[0-9.]+' | sort -uV | tail -1)
    echo "   max glibc symbol version: $glibc"
fi

# --- manifest ---
{
    echo "vips.version=$VIPS_VERSION"
    echo "glib.version=$GLIB_VERSION"
    echo "platform=$PLATFORM"
    echo "libs=$(IFS=,; echo "${LIBS[*]}")"
    for file in "${LIBS[@]}"; do
        echo "sha256.$file=$(sha256sum "$DIST/$file" | cut -d' ' -f1)"
    done
    echo "glib.options=${GLIB_OPTIONS[*]}"
    echo "vips.options=${VIPS_OPTIONS[*]}"
} > "$DIST/natives.properties"

echo ">> done: $DIST"
cat "$DIST/natives.properties"
