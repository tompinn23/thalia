#!/usr/bin/env bash
# Builds a static, GPL ffmpeg executable for transcoding: x264, x265 (8/10/12-bit), SVT-AV1,
# libvpx, dav1d, opus, lame, chromaprint, zimg, libass, NVENC/NVDEC with CUDA filters, libplacebo (Vulkan), AMF,
# QSV (oneVPL), plus VA-API on Linux, D3D11VA/DXVA2/MediaFoundation on Windows and
# VideoToolbox/AudioToolbox on macOS (no NVENC/AMF/QSV/Vulkan there). calliope runs it as a separate process; it is
# never loaded into the BEAM (the in-process probe uses the LGPL libraries from ../build-ffmpeg.sh).
#
#   native/ffmpeg/cli/build-cli.sh linux-x86_64     # on AlmaLinux 8 (see install-deps.sh)
#   native/ffmpeg/cli/build-cli.sh windows-x86_64   # cross-compiled with mingw-w64 on Debian
#   native/ffmpeg/cli/build-cli.sh macos-aarch64    # native, on an Apple-silicon Mac (see install-deps.sh)
#
# Output: native/ffmpeg/build/cli/dist/<platform>/{ffmpeg[.exe], ffmpeg-cli.properties, licenses/}
#         dist/<platform>/sources.txt lists the tarballs used (in native/ffmpeg/build/downloads); the GPL
#         source offer must ship those, the patches and these scripts
# Third-party libraries are linked statically. Linux keeps glibc, libstdc++ and libgcc_s dynamic
# (EL8 baseline) so GPU drivers can still be loaded at runtime; macOS links only system libraries.
set -euo pipefail

PLATFORM=${1:?usage: build-cli.sh <linux-x86_64|windows-x86_64|macos-aarch64>}
HERE=$(cd "$(dirname "$0")" && pwd)
NATIVES=$(cd "$HERE/.." && pwd)
[[ $PLATFORM == macos-* ]] && source "$NATIVES/ci/macos-env.sh"
BUILD=$NATIVES/build
DOWNLOADS=$BUILD/downloads
WORK=${WORK_ROOT:-$BUILD/work}/cli-$PLATFORM
DEPS=$WORK/deps
SRC=$WORK/src
DIST=$BUILD/cli/dist/$PLATFORM
JOBS=${JOBS:-$(nproc)}
[[ -n $JOBS ]] || JOBS=$(nproc)

prop() { grep -E "^$1=" "$HERE/ffmpeg-cli.properties" | cut -d= -f2- | tr -d '\r'; }

fetch() { # name -> path of the verified tarball (also kept for the sources artifact)
    local url sha file name
    url=$(prop "$1.url"); sha=$(prop "$1.sha256")
    [[ -n $url && -n $sha ]] || { echo "!! no url/sha256 for $1" >&2; exit 1; }
    name=$(prop "$1.file" || true)   # for URLs whose basenames clash (GitHub tag archives)
    file=$DOWNLOADS/${name:-$(basename "$url")}
    if [[ ! -f $file ]] || ! echo "$sha  $file" | sha256sum -c --status; then
        echo ">> downloading $url" >&2
        curl -fsSL --retry 3 -o "$file.part" "$url"
        mv "$file.part" "$file"
    fi
    echo "$sha  $file" | sha256sum -c --quiet >&2 || { echo "!! sha256 mismatch for $file" >&2; exit 1; }
    basename "$file" >> "$DIST/sources.txt"   # what the source offer must contain
    echo "$file"
}

unpack() { # name -> fresh source dir (top-level directory stripped)
    local tarball dir
    tarball=$(fetch "$1")
    dir=$SRC/$1
    rm -rf "$dir" && mkdir -p "$dir"
    tar -xf "$tarball" -C "$dir" --strip-components=1
    echo "$dir"
}

LICENSES=$DIST/licenses
license() { # name dir: copy the first licence file found
    local f
    for f in COPYING LICENSE LICENSE.md LICENSE.txt COPYING.LGPLv2.1 COPYING.LIB LICENSE.TXT docs/LICENSE.TXT; do
        if [[ -f $2/$f ]]; then cp "$2/$f" "$LICENSES/$1-$(basename "$f")"; return; fi
    done
    echo "!! no licence file found for $1" >&2; return 1
}

mkdir -p "$DOWNLOADS"
rm -rf "$WORK" "$DIST"
mkdir -p "$WORK" "$DEPS/lib/pkgconfig" "$DEPS/include" "$SRC" "$DIST" "$LICENSES"

# --- toolchain ---------------------------------------------------------------------------------
case $PLATFORM in
    linux-x86_64)
        set +u; source /opt/rh/gcc-toolset-12/enable; set -u
        HOST_ARGS=()
        export CC=gcc CXX=g++ AR=ar RANLIB=ranlib STRIP=strip
        CMAKE_TOOLCHAIN=()
        MESON_CROSS=()
        ;;
    windows-x86_64)
        T=x86_64-w64-mingw32
        HOST_ARGS=(--host=$T)
        export CC=$T-gcc CXX=$T-g++ AR=$T-ar RANLIB=$T-ranlib STRIP=$T-strip WINDRES=$T-windres
        cat > "$WORK/mingw.cmake" <<EOF
set(CMAKE_SYSTEM_NAME Windows)
set(CMAKE_SYSTEM_PROCESSOR x86_64)
set(CMAKE_C_COMPILER $T-gcc)
set(CMAKE_CXX_COMPILER $T-g++)
set(CMAKE_RC_COMPILER $T-windres)
set(CMAKE_FIND_ROOT_PATH $DEPS /usr/$T)
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
EOF
        cat > "$WORK/mingw.meson" <<EOF
[binaries]
c = '$T-gcc'
cpp = '$T-g++'
ar = '$T-ar'
strip = '$T-strip'
windres = '$T-windres'
pkgconfig = 'pkg-config'

[properties]
pkg_config_libdir = ['$DEPS/lib/pkgconfig', '$DEPS/share/pkgconfig']

[host_machine]
system = 'windows'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
EOF
        CMAKE_TOOLCHAIN=(-DCMAKE_TOOLCHAIN_FILE="$WORK/mingw.cmake")
        MESON_CROSS=(--cross-file "$WORK/mingw.meson")
        ;;
    macos-aarch64)
        HOST_ARGS=()
        export CC=clang CXX=clang++ AR=ar RANLIB=ranlib STRIP=strip
        CMAKE_TOOLCHAIN=(-DCMAKE_OSX_ARCHITECTURES=arm64 -DCMAKE_OSX_DEPLOYMENT_TARGET="$MACOSX_DEPLOYMENT_TARGET")
        MESON_CROSS=()
        ;;
    *) echo "unknown platform $PLATFORM" >&2; exit 1 ;;
esac

export PKG_CONFIG_LIBDIR=$DEPS/lib/pkgconfig:$DEPS/share/pkgconfig
export PKG_CONFIG_PATH=
export CFLAGS="-O2 -I$DEPS/include" CXXFLAGS="-O2 -I$DEPS/include" CPPFLAGS="-I$DEPS/include" LDFLAGS="-L$DEPS/lib"
if [[ $PLATFORM != windows-* ]]; then
    CFLAGS+=" -fPIC"; CXXFLAGS+=" -fPIC"
else
    # mingw's fortify needs libssp; nothing here needs it
    CFLAGS+=" -D_FORTIFY_SOURCE=0"; CXXFLAGS+=" -D_FORTIFY_SOURCE=0"
fi

AUTOTOOLS=(--prefix="$DEPS" --libdir="$DEPS/lib" --disable-shared --enable-static "${HOST_ARGS[@]}")
CMAKE=(-DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$DEPS" -DCMAKE_INSTALL_LIBDIR=lib
       -DBUILD_SHARED_LIBS=OFF -DCMAKE_POSITION_INDEPENDENT_CODE=ON -DCMAKE_PREFIX_PATH="$DEPS" "${CMAKE_TOOLCHAIN[@]}")
MESON=(--prefix="$DEPS" --libdir=lib --buildtype=release --default-library=static -Db_staticpic=true
       -Dpkg_config_path="$DEPS/lib/pkgconfig" "${MESON_CROSS[@]}")

step() { echo ">> $*"; }
log() { echo "$WORK/$1.log"; }
# Build, then install: installing while compiling (make -j install) lets a library's sources pick
# up half-installed copies of its own headers through -I$DEPS/include.
mk() { make -j"$JOBS" && make install; }
quiet() { # name cmd...: run, keeping the output in a log; show its tail on failure
    local name=$1; shift
    "$@" > "$(log "$name")" 2>&1 || { echo "!! $name failed:" >&2; tail -40 "$(log "$name")" >&2; exit 1; }
}

# --- zlib --------------------------------------------------------------------------------------
step zlib
d=$(unpack zlib); license zlib "$d"
(
    cd "$d"
    if [[ $PLATFORM == windows-* ]]; then
        quiet zlib make -f win32/Makefile.gcc -j"$JOBS" PREFIX=x86_64-w64-mingw32- libz.a
        install -Dm644 libz.a "$DEPS/lib/libz.a"
        install -Dm644 zlib.h zconf.h -t "$DEPS/include"
        printf 'prefix=%s\nlibdir=${prefix}/lib\nincludedir=${prefix}/include\n\nName: zlib\nDescription: zlib\nVersion: 1.3.1\nLibs: -L${libdir} -lz\nCflags: -I${includedir}\n' \
            "$DEPS" > "$DEPS/lib/pkgconfig/zlib.pc"
    else
        quiet zlib-configure ./configure --static --prefix="$DEPS" --libdir="$DEPS/lib"
        quiet zlib mk
    fi
)

# --- hardware API headers ------------------------------------------------------------------------
if [[ $PLATFORM != macos-* ]]; then
step nv-codec-headers
d=$(unpack nvcodec); license nvcodec "$d" 2>/dev/null || head -30 "$d/include/ffnvcodec/nvEncodeAPI.h" > "$LICENSES/nvcodec-LICENSE"
quiet nvcodec make -C "$d" PREFIX="$DEPS" install

step AMF headers
d=$(unpack amf)
amf_core=$(find "$d" -path '*/core/Factory.h' | head -1)
[[ -n $amf_core ]] || { echo "!! AMF headers: core/Factory.h not found" >&2; exit 1; }
mkdir -p "$DEPS/include/AMF" && cp -r "$(dirname "$(dirname "$amf_core")")"/. "$DEPS/include/AMF/"
# MIT; the licence is in each header's comment block
head -40 "$amf_core" > "$LICENSES/amf-LICENSE"
fi

# --- video codecs ------------------------------------------------------------------------------
step x264
d=$(unpack x264); license x264 "$d"
(
    cd "$d"
    x264_cross=(); [[ $PLATFORM == windows-* ]] && x264_cross=(--host=x86_64-w64-mingw32 --cross-prefix=x86_64-w64-mingw32-)
    quiet x264-configure ./configure --prefix="$DEPS" --libdir="$DEPS/lib" --enable-static --enable-pic --disable-cli \
        --disable-lavf --disable-swscale --disable-ffms --disable-gpac --disable-lsmash "${x264_cross[@]}"
    quiet x264 mk
)

step "x265 (8/10/12-bit)"
d=$(unpack x265); license x265 "$d"
(
    cd "$d"
    x265_cmake=("${CMAKE[@]}" -DENABLE_SHARED=OFF -DENABLE_CLI=OFF -DENABLE_ASSEMBLY=ON)
    mkdir -p b12 b10 b8
    (cd b12 && quiet x265-12 cmake ../source "${x265_cmake[@]}" -DHIGH_BIT_DEPTH=ON -DMAIN12=ON -DEXPORT_C_API=OFF \
        && quiet x265-12-make make -j"$JOBS" && cp libx265.a ../b8/libx265_main12.a)
    (cd b10 && quiet x265-10 cmake ../source "${x265_cmake[@]}" -DHIGH_BIT_DEPTH=ON -DEXPORT_C_API=OFF \
        && quiet x265-10-make make -j"$JOBS" && cp libx265.a ../b8/libx265_main10.a)
    cd b8
    quiet x265-8 cmake ../source "${x265_cmake[@]}" -DEXTRA_LIB="x265_main10.a;x265_main12.a" -DEXTRA_LINK_FLAGS=-L. \
        -DLINKED_10BIT=ON -DLINKED_12BIT=ON
    quiet x265-8-make mk
    # replace the installed 8-bit archive with one holding all three bit depths
    if [[ $PLATFORM == macos-* ]]; then   # Apple's ar has no MRI scripts
        libtool -static -o libx265_all.a libx265.a libx265_main10.a libx265_main12.a
    else
        printf 'CREATE libx265_all.a\nADDLIB libx265.a\nADDLIB libx265_main10.a\nADDLIB libx265_main12.a\nSAVE\nEND\n' | $AR -M
    fi
    cp libx265_all.a "$DEPS/lib/libx265.a"
)

step SVT-AV1
d=$(unpack svtav1); license svtav1 "$d"
(
    mkdir -p "$d/b" && cd "$d/b"
    quiet svtav1 cmake .. "${CMAKE[@]}" -DBUILD_APPS=OFF -DBUILD_DEC=OFF -DBUILD_TESTING=OFF -DENABLE_NASM=$([[ $PLATFORM == macos-* ]] && echo OFF || echo ON)
    quiet svtav1-make mk
)

step dav1d
d=$(unpack dav1d); license dav1d "$d"
quiet dav1d meson setup "$d/b" "$d" "${MESON[@]}" -Denable_tools=false -Denable_tests=false
quiet dav1d-ninja ninja -C "$d/b" install

step libvpx
d=$(unpack libvpx); license libvpx "$d"
(
    cd "$d"
    vpx_target=x86_64-linux-gcc; vpx_env=()
    [[ $PLATFORM == windows-* ]] && { vpx_target=x86_64-win64-gcc; vpx_env=(CROSS=x86_64-w64-mingw32-); }
    vpx_as=(--as=nasm)
    if [[ $PLATFORM == macos-* ]]; then   # newest arm64-darwin target this libvpx knows
        vpx_target=$(./configure --help 2>&1 | grep -oE 'arm64-darwin[0-9]+-gcc' | sort -uV | tail -1)
        [[ -n $vpx_target ]] || { echo "!! libvpx has no arm64-darwin target" >&2; exit 1; }
        vpx_as=()
    fi
    quiet libvpx-configure env "${vpx_env[@]}" ./configure --prefix="$DEPS" --libdir="$DEPS/lib" --target=$vpx_target \
        --enable-static --disable-shared --enable-pic --enable-vp9-highbitdepth "${vpx_as[@]}" \
        --disable-examples --disable-tools --disable-docs --disable-unit-tests
    # build before installing: with -I$DEPS/include, a parallel `make install` lets sources pick up
    # half-installed copies of libvpx's own headers
    quiet libvpx env "${vpx_env[@]}" make -j"$JOBS"
    quiet libvpx-install env "${vpx_env[@]}" make install
)

step zimg
d=$(unpack zimg); license zimg "$d"
(cd "$d" && quiet zimg-autogen ./autogen.sh && quiet zimg-configure ./configure "${AUTOTOOLS[@]}" \
    && quiet zimg mk)

# --- audio codecs ------------------------------------------------------------------------------
step opus
d=$(unpack opus); license opus "$d"
(cd "$d" && quiet opus-configure ./configure "${AUTOTOOLS[@]}" --disable-doc --disable-extra-programs \
    && quiet opus mk)

step lame
d=$(unpack lame); license lame "$d"
if [[ $PLATFORM == macos-* ]]; then   # lame 3.100's config.sub predates arm64 Macs
    for f in config.sub config.guess; do
        cp "$(find "$(brew --prefix automake)/share" -name "$f" | head -1)" "$d/$f"
    done
fi
(cd "$d" && quiet lame-configure ./configure "${AUTOTOOLS[@]}" --disable-frontend --disable-decoder \
    && quiet lame mk)

step chromaprint
d=$(unpack chromaprint); license chromaprint "$d"
(
    mkdir -p "$d/b" && cd "$d/b"
    quiet chromaprint cmake .. "${CMAKE[@]}" -DBUILD_TOOLS=OFF -DBUILD_TESTS=OFF -DFFT_LIB=kissfft \
        -DKISSFFT_SOURCE_DIR="$d/src/3rdparty/kissfft" -DCMAKE_POLICY_VERSION_MINIMUM=3.5
    quiet chromaprint-make mk
)

# --- Intel QSV dispatcher ----------------------------------------------------------------------
if [[ $PLATFORM != macos-* ]]; then
step oneVPL
d=$(unpack libvpl); license libvpl "$d"
(
    mkdir -p "$d/b" && cd "$d/b"
    quiet libvpl cmake .. "${CMAKE[@]}" -DBUILD_TOOLS=OFF -DBUILD_EXAMPLES=OFF -DINSTALL_EXAMPLES=OFF -DBUILD_TESTS=OFF
    quiet libvpl-make mk
)
fi

# --- subtitle rendering --------------------------------------------------------------------------
step freetype
d=$(unpack freetype); license freetype "$d/docs" 2>/dev/null || license freetype "$d"
(cd "$d" && quiet freetype-configure ./configure "${AUTOTOOLS[@]}" --with-zlib=yes --without-png --without-bzip2 \
    --without-brotli --without-harfbuzz && quiet freetype mk)

step fribidi
d=$(unpack fribidi); license fribidi "$d"
quiet fribidi meson setup "$d/b" "$d" "${MESON[@]}" -Ddocs=false -Dtests=false -Dbin=false
quiet fribidi-ninja ninja -C "$d/b" install

step harfbuzz
d=$(unpack harfbuzz); license harfbuzz "$d"
quiet harfbuzz meson setup "$d/b" "$d" "${MESON[@]}" -Dfreetype=enabled -Dglib=disabled -Dgobject=disabled \
    -Dcairo=disabled -Dchafa=disabled -Dicu=disabled -Dgraphite2=disabled -Dtests=disabled -Ddocs=disabled \
    -Dutilities=disabled -Dintrospection=disabled
quiet harfbuzz-ninja ninja -C "$d/b" install

ASS_FONTS=(--disable-fontconfig)
if [[ $PLATFORM == linux-* ]]; then
    step expat
    d=$(unpack expat); license expat "$d"
    (cd "$d" && quiet expat-configure ./configure "${AUTOTOOLS[@]}" --without-docbook --without-examples --without-tests \
        && quiet expat mk)

    step fontconfig
    d=$(unpack fontconfig); license fontconfig "$d"
    # The host's /etc/fonts configuration is used at runtime.
    (cd "$d" && quiet fontconfig-configure ./configure "${AUTOTOOLS[@]}" --sysconfdir=/etc --localstatedir=/var \
        --disable-docs --disable-cache-build && quiet fontconfig mk)
    ASS_FONTS=(--enable-fontconfig)
fi

step libass
d=$(unpack libass); license libass "$d"
(cd "$d" && quiet libass-configure ./configure "${AUTOTOOLS[@]}" "${ASS_FONTS[@]}" --disable-require-system-font-provider \
    && quiet libass mk)

# --- VA-API (Linux) ------------------------------------------------------------------------------
if [[ $PLATFORM == linux-* ]]; then
    step libdrm
    d=$(unpack libdrm); head -25 "$d/xf86drm.c" > "$LICENSES/libdrm-LICENSE"
    quiet libdrm meson setup "$d/b" "$d" "${MESON[@]}" -Dintel=disabled -Dradeon=disabled -Damdgpu=disabled \
        -Dnouveau=disabled -Dvmwgfx=disabled -Domap=disabled -Dexynos=disabled -Dfreedreno=disabled -Dtegra=disabled \
        -Dvc4=disabled -Detnaviv=disabled -Dcairo-tests=disabled -Dman-pages=disabled -Dvalgrind=disabled -Dtests=false \
        -Dinstall-test-programs=false
    quiet libdrm-ninja ninja -C "$d/b" install

    step libva
    d=$(unpack libva); license libva "$d"
    # libva's meson.build always builds shared libraries; linked dynamically, ffmpeg would not even
    # start on a host without libva. Static libva still dlopens the host's driver.
    grep -q "shared_library(" "$d/va/meson.build" || { echo "!! libva: no shared_library() to make static" >&2; exit 1; }
    sed -i 's/shared_library(/library(/g' "$d/va/meson.build"
    # Drivers come from the host; search the usual distro locations.
    quiet libva meson setup "$d/b" "$d" "${MESON[@]}" -Dwith_x11=no -Dwith_glx=no -Dwith_wayland=no -Denable_docs=false \
        -Ddriverdir=/usr/lib/x86_64-linux-gnu/dri:/usr/lib64/dri:/usr/lib/dri:/usr/local/lib/dri
    quiet libva-ninja ninja -C "$d/b" install
fi

# --- GPU tone mapping: libplacebo on Vulkan (not on macOS: Vulkan needs MoltenVK) ---------------
if [[ $PLATFORM != macos-* ]]; then
step Vulkan-Headers
vkh=$(unpack vulkanheaders); license vulkanheaders "$vkh"
quiet vulkan-headers cmake -S "$vkh" -B "$vkh/b" "${CMAKE[@]}" -DVULKAN_HEADERS_ENABLE_MODULE=OFF
quiet vulkan-headers-install cmake --install "$vkh/b"
# FFmpeg finds the headers through pkg-config. There is no library: FFmpeg opens the Vulkan loader
# at runtime, so the executable still starts on a machine without Vulkan.
printf 'prefix=%s\nincludedir=${prefix}/include\n\nName: vulkan\nDescription: Vulkan headers only\nVersion: %s\nCflags: -I${includedir}\n' \
    "$DEPS" "$(prop vulkanheaders.version)" > "$DEPS/lib/pkgconfig/vulkan.pc"

step glslang
d=$(unpack glslang); license glslang "$d"
# The library only: libplacebo compiles its shaders at runtime. No SPIR-V optimiser (SPIRV-Tools).
quiet glslang cmake -S "$d" -B "$d/b" "${CMAKE[@]}" -DENABLE_OPT=OFF -DENABLE_GLSLANG_BINARIES=OFF \
    -DGLSLANG_TESTS=OFF -DENABLE_HLSL=OFF -DENABLE_SPVREMAPPER=OFF -DGLSLANG_ENABLE_INSTALL=ON
quiet glslang-make cmake --build "$d/b" -j"$JOBS"
quiet glslang-install cmake --install "$d/b"

step libplacebo
d=$(unpack libplacebo); license libplacebo "$d"
# Its git submodules, from the pinned sources: the headers and registry it generates code from,
# fast_float, and the Jinja2 (with MarkupSafe) its shader preprocessor runs on.
for sub in vulkanheaders:Vulkan-Headers fastfloat:fast_float jinja2:jinja markupsafe:markupsafe; do
    s=$(unpack "${sub%%:*}")
    rm -rf "$d/3rdparty/${sub##*:}" && cp -r "$s" "$d/3rdparty/${sub##*:}"
done
if [[ $PLATFORM == windows-* ]]; then
    # On MinGW it links UCRT's (faster) math functions from ucrtbase.dll, which would put a second C
    # runtime next to msvcrt in the process. Its CPU maths only builds curves and LUTs; the per-pixel
    # work is in shaders on the GPU.
    grep -q "if host_machine.system() == 'windows' and mingw32 != ''" "$d/src/meson.build" \
        || { echo "!! libplacebo: no UCRT math block to skip" >&2; exit 1; }
    sed -i "s/if host_machine.system() == 'windows' and mingw32 != ''/if false and host_machine.system() == 'windows'/" \
        "$d/src/meson.build"
fi
cp "$SRC/fastfloat/LICENSE-MIT" "$LICENSES/fastfloat-LICENSE-MIT"
license jinja2 "$SRC/jinja2"; license markupsafe "$SRC/markupsafe"
# vk-proc-addr off: libplacebo gets vkGetInstanceProcAddr from FFmpeg's device instead of linking
# the loader. dovi: Dolby Vision reshaping from FFmpeg's own RPU parsing (no libdovi).
# It finds glslang's archives with find_library(), which searches the compiler's own library
# directories, not LDFLAGS, plus vulkan-sdk/lib for most of them. Two lookups lack that dirs: and
# LIBRARY_PATH cannot stand in (a cross gcc ignores it), so give them the same one.
glsl=$d/src/glsl/meson.build
for lib in "'glslang-default-resource-limits', required: false" "'glslang', required: required, static: static"; do
    grep -qF "cxx.find_library($lib)" "$glsl" || { echo "!! libplacebo: no find_library($lib) to point at \$DEPS" >&2; exit 1; }
    sed -i "s|cxx.find_library($lib)|cxx.find_library($lib, dirs: [get_option('vulkan-sdk') / 'lib'])|" "$glsl"
done
quiet libplacebo meson setup "$d/b" "$d" "${MESON[@]}" -Dprefer_static=true -Dvulkan-sdk="$DEPS" \
    -Dvulkan=enabled -Dvk-proc-addr=disabled -Dglslang=enabled -Dshaderc=disabled -Dopengl=disabled \
    -Dd3d11=disabled -Dlcms=disabled -Ddovi=enabled -Dlibdovi=disabled -Dunwind=disabled -Dxxhash=disabled \
    -Ddemos=false -Dtests=false -Dbench=false -Dfuzz=false
quiet libplacebo-ninja ninja -C "$d/b" install
# meson writes the archives it found (glslang's, MinGW's shlwapi) into the .pc as absolute paths.
# FFmpeg's configure puts anything that is not -l ahead of the objects, where the linker drops the
# archives unused; as -l they stay in order after -lplacebo.
sed -i -E 's#(^|[[:space:]])/[^[:space:]]*/lib([A-Za-z0-9_+-]+)\.a#\1-l\2#g' "$DEPS/lib/pkgconfig/libplacebo.pc"
grep -qE -- '-lglslang( |$)' "$DEPS/lib/pkgconfig/libplacebo.pc" || { echo "!! libplacebo.pc does not link glslang" >&2; exit 1; }
echo "   libplacebo.pc: $(grep -E '^Libs' "$DEPS/lib/pkgconfig/libplacebo.pc" | tr '\n' ' ')"
fi

if [[ $PLATFORM == macos-* ]]; then
    # CMake writes -lstdc++ (and -lgcc_s) into some .pc files; clang on macOS has libc++
    sed -i -e 's/ -lstdc++/ -lc++/g' -e 's/ -lgcc_s\b//g' "$DEPS"/lib/pkgconfig/*.pc
fi
if [[ $PLATFORM == windows-* ]]; then
    # x265's CMake writes -lgcc_s into x265.pc; in a fully static Windows link that drags in the
    # libgcc DLL's import library next to libgcc_eh.a and _Unwind_Resume is defined twice.
    sed -i 's/ -lgcc_s\b//g' "$DEPS"/lib/pkgconfig/*.pc
fi

# --- FFmpeg --------------------------------------------------------------------------------------
FFMPEG_VERSION=$(prop ffmpeg.version)
step "FFmpeg $FFMPEG_VERSION"
d=$(unpack ffmpeg)
cp "$d/COPYING.GPLv2" "$LICENSES/ffmpeg-COPYING.GPLv2"
PATCHES=()
for p in "$NATIVES"/patches/*.patch; do
    [[ -e $p ]] || continue
    patch -d "$d" -p1 --forward --batch --quiet < "$p" || { echo "!! $(basename "$p") does not apply" >&2; exit 1; }
    PATCHES+=("$(basename "$p")")
done

FEATURES=(
    --enable-gpl --enable-zlib
    --enable-libx264 --enable-libx265 --enable-libsvtav1 --enable-libdav1d --enable-libvpx --enable-libzimg
    --enable-libopus --enable-libmp3lame --enable-chromaprint
    --enable-libfreetype --enable-libfribidi --enable-libharfbuzz --enable-libass
)
if [[ $PLATFORM != macos-* ]]; then
    FEATURES+=(
        --enable-ffnvcodec --enable-nvenc --enable-nvdec --enable-cuvid --enable-amf --enable-libvpl
        # CUDA filters (scale_cuda, overlay_cuda, bwdif_cuda, ...) so NVDEC frames stay on the GPU. clang
        # compiles their kernels to PTX, which the driver JITs; no CUDA SDK is needed.
        --enable-cuda-llvm
        # Tone mapping (and scaling, debanding) on any Vulkan GPU through libplacebo.
        --enable-vulkan --enable-libplacebo
    )
fi
case $PLATFORM in
    macos-aarch64)
        # Apple's hardware codecs (h264/hevc_videotoolbox) and AAC/ALAC through AudioToolbox; both link
        # system frameworks. libc++ is clang's C++ runtime, for x265 and SVT-AV1.
        FEATURES+=(--enable-videotoolbox --enable-audiotoolbox)
        PLATFORM_ARGS=(--extra-libs="-lc++ -lpthread -lm" --extra-ldflags="-L$DEPS/lib")
        ;;
    linux-x86_64)
        FEATURES+=(--enable-vaapi --enable-libdrm --enable-libfontconfig)
        PLATFORM_ARGS=(--extra-libs="-lstdc++ -lpthread -lm -ldl" --extra-ldflags="-L$DEPS/lib -static-libgcc")
        ;;
    windows-x86_64)
        FEATURES+=(--enable-d3d11va --enable-dxva2 --enable-mediafoundation)
        # --pkg-config: cross builds look for x86_64-w64-mingw32-pkg-config, which Debian lacks, and
        # silently fall back to `false`; plain pkg-config only sees $DEPS through PKG_CONFIG_LIBDIR.
        PLATFORM_ARGS=(--enable-cross-compile --target-os=mingw32 --arch=x86_64 --cross-prefix=x86_64-w64-mingw32-
                       --pkg-config=pkg-config --extra-libs="-lstdc++ -lpthread" --extra-ldflags="-L$DEPS/lib -static")
        ;;
esac
EXTRA_CFLAGS="-I$DEPS/include"
[[ $PLATFORM == windows-* ]] && EXTRA_CFLAGS+=" -DCHROMAPRINT_NODLL"
CONFIGURE=(
    --prefix="$WORK/ffmpeg-install" --pkg-config-flags=--static
    --disable-shared --enable-static --disable-autodetect --disable-debug --disable-doc
    --disable-ffplay --disable-ffprobe --disable-network
    # no capture/playback devices (webcams, screen grabbing); lavfi stays for test sources
    --disable-indevs --enable-indev=lavfi --disable-outdevs
    --extra-cflags="$EXTRA_CFLAGS"
    "${FEATURES[@]}" "${PLATFORM_ARGS[@]}"
)
(
    cd "$d"
    unset CFLAGS CXXFLAGS CPPFLAGS LDFLAGS
    ./configure "${CONFIGURE[@]}" > "$(log ffmpeg-configure)" 2>&1 || { tail -40 ffbuild/config.log >&2; exit 1; }
    quiet ffmpeg make -j"$JOBS"
    # configure drops a filter silently when a dependency check fails; the transcoder relies on these.
    gpu_filters=(scale_cuda overlay_cuda bwdif_cuda hwupload_cuda zscale libplacebo)
    [[ $PLATFORM == macos-* ]] && gpu_filters=(zscale)
    for f in "${gpu_filters[@]}"; do
        grep -q "^#define CONFIG_${f^^}_FILTER 1" config_components.h || { echo "!! filter $f was not built" >&2; exit 1; }
    done
    grep -q "^#define CONFIG_CHROMAPRINT_MUXER 1" config_components.h || { echo "!! chromaprint muxer was not built" >&2; exit 1; }
)
EXE=ffmpeg; [[ $PLATFORM == windows-* ]] && EXE=ffmpeg.exe
cp "$d/$EXE" "$DIST/$EXE"
$STRIP "$DIST/$EXE"
# arm64 refuses unsigned code, and strip invalidated the linker's signature: sign ad hoc.
[[ $PLATFORM == macos-* ]] && codesign --force --sign - "$DIST/$EXE"

# --- verify: no runtime dependency we don't expect ----------------------------------------------
step "checking runtime dependencies"
fail=0
if [[ $PLATFORM == windows-* ]]; then
    deps=$(x86_64-w64-mingw32-objdump -p "$DIST/$EXE" | sed -n 's/.*DLL Name: //p')
    # Windows itself only (names compared case-insensitively, as Windows does); GPU drivers
    # (nvcuda, nvEncodeAPI64, amfrt64, the oneVPL runtimes) are loaded on demand.
    allowed='^(kernel32|user32|advapi32|gdi32|shell32|ole32|oleaut32|ws2_32|bcrypt|msvcrt|secur32|crypt32|shlwapi|mfplat|mfreadwrite|evr|d3d11|dxgi|d3d9|dwrite|psapi|api-ms-win-[a-z0-9-]+)\.dll$'
    shopt -s nocasematch
elif [[ $PLATFORM == macos-* ]]; then
    deps=$(otool -L "$DIST/$EXE" | tail -n +2 | awk '{print $1}')
    # Apple's system libraries and frameworks only (the hardware codecs and libass's CoreText)
    allowed='^/usr/lib/(libSystem\.B|libc\+\+\.1|libz\.1|libiconv\.2|libobjc\.A|libbz2\.1\.0)\.dylib$|^/System/Library/Frameworks/[A-Za-z]+\.framework/'
else
    deps=$(readelf -d "$DIST/$EXE" | sed -n 's/.*NEEDED.*\[\(.*\)\]/\1/p')
    # glibc (libmvec is its vector maths library), plus the EL8-baseline C++ runtime
    allowed='^(libc|libm|libmvec|libpthread|libdl|librt)\.so\.[0-9]+$|^ld-linux-x86-64\.so\.2$|^libstdc\+\+\.so\.6$|^libgcc_s\.so\.1$'
fi
for dep in $deps; do
    [[ $dep =~ $allowed ]] || { echo "!! $EXE depends on unexpected library: $dep" >&2; fail=1; }
done
shopt -u nocasematch
echo "   $EXE -> $(echo $deps | tr '\n' ' ')"
[[ $fail == 0 ]] || exit 1
if [[ $PLATFORM == linux-* || $PLATFORM == macos-* ]]; then
    [[ $PLATFORM == linux-* ]] && echo "   max glibc: $(objdump -T "$DIST/$EXE" | grep -oE 'GLIBC_[0-9.]+' | sort -uV | tail -1)," \
         "max libstdc++: $(objdump -T "$DIST/$EXE" | grep -oE 'GLIBCXX_[0-9.]+' | sort -uV | tail -1)"
    step smoke
    "$DIST/$EXE" -hide_banner -loglevel error -f lavfi -i testsrc2=size=320x240:duration=1 \
        -f lavfi -i sine=duration=1 -c:v libx264 -c:a aac -f null - \
        && "$DIST/$EXE" -hide_banner -loglevel error -f lavfi -i testsrc2=size=320x240:duration=1 \
            -pix_fmt yuv420p10le -c:v libx265 -f null - \
        && "$DIST/$EXE" -hide_banner -loglevel error -f lavfi -i testsrc2=size=320x240:duration=1 -c:v libsvtav1 -f null - \
        || { echo "!! smoke encode failed" >&2; exit 1; }
    echo "   x264 + aac, x265 10-bit, SVT-AV1 encode OK"
fi

# --- manifest --------------------------------------------------------------------------------------
{
    echo "ffmpeg.version=$FFMPEG_VERSION"
    echo "build.revision=$(prop build.revision)"
    echo "platform=$PLATFORM"
    echo "executable=$EXE"
    echo "sha256=$(sha256sum "$DIST/$EXE" | cut -d' ' -f1)"
    echo "configure=$(printf '%s ' "${CONFIGURE[@]}" | sed "s|$WORK|<work>|g")"
    echo "patches=$(IFS=,; echo "${PATCHES[*]}")"
} > "$DIST/ffmpeg-cli.properties"
sort -u -o "$DIST/sources.txt" "$DIST/sources.txt"

echo ">> done: $DIST ($(du -h "$DIST/$EXE" | cut -f1))"
cat "$DIST/ffmpeg-cli.properties"
