#!/usr/bin/env bash
# What an ffmpeg-cli build can do with this machine's GPU: the trials calliope runs at startup, then a
# 4K HDR10 -> 1080p SDR H.264 transcode down each GPU path, with the arguments calliope's
# CommandRenderer writes (keep the two in step).
#
#   native/ffmpeg/cli/gpu-check.sh [ffmpeg] [/dev/dri/renderD128]
#   native/ffmpeg/cli/gpu-check.sh [ffmpeg] [/dev/dri/renderD128] /path/to/film.mkv [start] [seconds] [rounds]   (soak, below)
#
# Intel needs, on the host:
#   VA-API      the iHD driver: intel-media-va-driver (Debian/Ubuntu), intel-media-driver (Arch)
#   Quick Sync  the oneVPL GPU runtime: libmfx-gen1.2 (Debian/Ubuntu), vpl-gpu-rt (Arch); GPUs
#               before Tiger Lake (11th gen) use the Media SDK runtime: libmfx1 / intel-media-sdk.
#               Encoding also needs Debian's non-free iHD build, intel-media-va-driver-non-free
#               (the +dfsg one decodes, but every QSV encoder fails), and the GuC/HuC firmware
#               (firmware-misc-nonfree; dmesg should say "HuC: authenticated")
#   libplacebo  a Vulkan driver and loader: mesa-vulkan-drivers + libvulkan1, vulkan-intel
# In a container, pass --device /dev/dri.
set -uo pipefail

FF=${1:-$(cd "$(dirname "$0")/.." && pwd)/build/cli/dist/linux-x86_64/ffmpeg}
DRI=${2:-/dev/dri/renderD128}
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
# libva's driver-loading chatter otherwise buries ffmpeg's own error
export LIBVA_MESSAGING_LEVEL=1

ms() { echo $(( ($(date +%s%N) - $1) / 1000000 )); }
run() { # name ffmpeg-args...: ok with wall and CPU time (CPU is what the GPU saves), or FAIL with the error
    local name=$1 status wall user sys; shift
    { TIMEFORMAT='%R %U %S'; time "$FF" -hide_banner -nostdin -loglevel error -y "$@" > "$T/out" 2>&1; } 2> "$T/time"
    status=$?
    read -r wall user sys < "$T/time"
    if [[ $status == 0 ]]; then
        printf '  ok    %-50s %6.2f s wall %6.2f s CPU\n' "$name" "$wall" "$(awk -v u="$user" -v s="$sys" 'BEGIN { print u + s }')"
    else
        printf '  FAIL  %-50s\n' "$name"
        grep -v -e '^\s*$' -e '^libva info' "$T/out" | head -4 | cut -c1-200 | sed 's/^/        /'
        grep -q "MFX session: -9" "$T/out" && echo "        (-9: no Quick Sync runtime found; see the packages at the top of this script)"
    fi
    return 0
}

echo ">> $("$FF" -hide_banner -version | head -1)"
if [[ -e $DRI ]]; then
    echo ">> $DRI: $(ls -l "$DRI" | awk '{print $1, $3, $4}'), you are $(id -un) in: $(id -Gn)"
else
    echo ">> no $DRI: no GPU in this machine or container (pass --device /dev/dri to Docker)"
fi

QSV=(-init_hw_device "vaapi=va:$DRI" -init_hw_device qsv=gpu@va)
VAAPI=(-init_hw_device "vaapi=gpu:$DRI")
VULKAN=(-init_hw_device vulkan=vk -filter_hw_device vk)
HDR10="color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv"
PLACEBO="libplacebo=tonemapping=bt.2390:colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv:format=nv12"
ONE_FRAME=(-f lavfi -i color=black:s=256x256:r=25 -frames:v 1)

# --- soak: a real file, for as long as a film takes to hang the GPU ------------------------------------
# native/ffmpeg/cli/gpu-check.sh ./ffmpeg /dev/dri/renderD128 "/path/to/film.mkv" [start-seconds] [seconds]
# Runs the stages calliope's QSV transcode is made of, alone and together, over a stretch of the file at
# real time (-readrate, as calliope paces it), and says which ones make the GPU hang, and how long in.
# Run it as root or as the user calliope runs as, then read `dmesg`: i915 names the engine that hung
# (vcs = video decode, vecs = video enhancement / tone mapping, rcs = render, bcs = copy).
FILE=${3:-}
if [[ -n $FILE ]]; then
    START=${4:-540}
    SECS=${5:-40}
    REPEAT=${6:-1}
    echo ">> $(uname -sr), $(id -un)"
    command -v dpkg-query >/dev/null && dpkg-query -W -f='   ${Package} ${Version}\n' 'intel-media-va-driver*' 'libmfx-gen1.2' \
        'libvpl2' 'libva2' 'firmware-misc-nonfree' 2>/dev/null | grep -v -e 'none' | head -8
    command -v vainfo >/dev/null && LIBVA_DRIVER_NAME=iHD vainfo --display drm --device "$DRI" 2>&1 | grep -i -E "driver version|vainfo:" | sed 's/^/   /'
    echo ">> soak: $SECS s of $(basename "$FILE") from $START s, paced at real time, $REPEAT time(s)"
    pace=(-readrate_initial_burst 30 -readrate 1.0 -readrate_catchup 4.0)
    qsv_in=(-hwaccel qsv -hwaccel_device gpu -hwaccel_output_format qsv -c:0 hevc_qsv)
    tone="vpp_qsv=tonemap=1:format=nv12:out_color_matrix=bt709:out_color_primaries=bt709:out_color_transfer=bt709"
    enc=(-c:v h264_qsv -preset veryfast -forced_idr 1 -global_quality 23 -profile:v high -level 51 -force_key_frames 'expr:gte(t,n_forced*6)')
    soak() { # name pacing(yes|no) decoder-args... -- output-args...
        local name=$1 paced=$2 out="$T/soak.out" prog="$T/soak.progress" t0 now result=ok status at; shift 2
        local dec=() outargs=()
        while [[ $# -gt 0 && $1 != -- ]]; do dec+=("$1"); shift; done
        shift
        outargs=("$@")
        local rate=(); [[ $paced == yes ]] && rate=("${pace[@]}")
        : > "$prog"
        "$FF" -hide_banner -nostdin -nostats -loglevel warning -progress "$prog" -y "${QSV[@]}" "${dec[@]}" -ss "$START" "${rate[@]}" \
            -i "$FILE" "${outargs[@]}" -an -sn -dn -t "$SECS" -f null - > "$out" 2>&1 &
        local pid=$!
        t0=$(date +%s)
        while kill -0 "$pid" 2>/dev/null; do
            now=$(( $(date +%s) - t0 ))
            if grep -q -E "GPU Hang|Error during QSV decoding|device failed" "$out"; then
                result=hang; kill "$pid" 2>/dev/null; break
            fi
            if (( now > SECS + 60 )); then result=stalled; kill "$pid" 2>/dev/null; break; fi
            sleep 1
        done
        wait "$pid" 2>/dev/null; status=$?
        now=$(( $(date +%s) - t0 ))
        at=$(grep -o 'out_time=[0-9:.]*' "$prog" | tail -1 | cut -d= -f2 | cut -c1-8)
        local h m sec atS=0
        IFS=: read -r h m sec <<< "${at:-0:0:0}"
        atS=$(( 10#${h:-0} * 3600 + 10#${m:-0} * 60 + 10#${sec%%.*} ))
        case $result in
            hang)    result="GPU HANG after $now s, at media +${at:-?}" ;;
            stalled) result="STALLED after $now s, at media +${at:-?}" ;;
            *)       if (( status != 0 )); then result="FAILED (exit $status) after $now s, at media +${at:-?}"
                     elif (( atS < SECS - 2 )); then result="ENDED EARLY after $now s, at media +${at:-?}"
                     else result="ok, $now s wall for ${atS} s of media"; fi ;;
        esac
        printf '  %-52s %s\n' "$name" "$result"
        if [[ $result != ok* ]]; then
            grep -v -e '^\s*$' -e '^libva info' -e 'There are 2 hardware devices' -e 'Last message repeated' "$out" | sort | uniq -c | sort -rn | head -3 | cut -c1-170 | sed 's/^/        /'
        fi
        return 0
    }
    # 1080p tone mapped on the GPU, as the encoders below are fed
    t1080="scale_qsv=w=1920:h=1080,$tone"
    # the same encoder without the forced keyframes and forced IDR calliope asks for (it needs them for its segments)
    enc_plain=(-c:v h264_qsv -preset veryfast -global_quality 23 -profile:v high -level 51)
    # one decoder surface pool big enough for the encoder to hold some, and no frames queued in the encoder
    enc_deep=(-c:v h264_qsv -preset veryfast -forced_idr 1 -global_quality 23 -profile:v high -level 51 -async_depth 1 -force_key_frames 'expr:gte(t,n_forced*6)')
    for n in $(seq "$REPEAT"); do
        (( REPEAT > 1 )) && echo "   -- round $n of $REPEAT"
        echo "   decoder and tone mapper alone"
        soak "decode only (QSV)"                              yes "${qsv_in[@]}" -- -map 0:v:0
        soak "decode + 1080p tone map, no encode"             yes "${qsv_in[@]}" -- -filter_complex "[0:0]$t1080[v]" -map "[v]"
        echo "   with the Quick Sync encoder"
        soak "+ h264_qsv, calliope's settings"                yes "${qsv_in[@]}" -- -filter_complex "[0:0]$t1080[v]" -map "[v]" "${enc[@]}"
        soak "+ h264_qsv, no forced keyframes or IDR"         yes "${qsv_in[@]}" -- -filter_complex "[0:0]$t1080[v]" -map "[v]" "${enc_plain[@]}"
        soak "+ h264_qsv, async_depth 1 and extra_hw_frames 32" yes "${qsv_in[@]}" -extra_hw_frames 32 -async_depth 1 -- \
            -filter_complex "[0:0]$t1080[v]" -map "[v]" "${enc_deep[@]}"
        echo "   other ways to encode what the GPU decodes"
        soak "QSV decode, tone map, hwdownload, libx264 (CPU)" yes "${qsv_in[@]}" -- -filter_complex "[0:0]$t1080,hwdownload,format=nv12[v]" -map "[v]" \
            -c:v libx264 -preset veryfast -crf 23 -force_key_frames 'expr:gte(t,n_forced*6)'
        soak "QSV decode, tone map, hwmap to VA-API, h264_vaapi" yes "${qsv_in[@]}" -- -filter_complex "[0:0]$t1080,hwmap=derive_device=vaapi,format=vaapi[v]" -map "[v]" \
            -c:v h264_vaapi -rc_mode CQP -qp 23 -force_key_frames 'expr:gte(t,n_forced*6)'
        soak "VA-API throughout, 1080p (decode, placebo, encode)" yes -init_hw_device vulkan=vk@va -filter_hw_device vk \
            -hwaccel vaapi -hwaccel_device va -hwaccel_output_format vaapi -- \
            -filter_complex "[0:0]scale_vaapi=w=1920:h=1080,hwdownload,format=p010le,$PLACEBO,hwupload=derive_device=vaapi[v]" \
            -map "[v]" -c:v h264_vaapi -rc_mode CQP -qp 23 -force_key_frames 'expr:gte(t,n_forced*6)'
    done
    echo ">> who else is using the GPU right now"
    if command -v fuser >/dev/null; then (fuser -v "$DRI" /dev/dri/card0 2>&1 || true) | head -8 | sed 's/^/   /'; else echo '   (fuser is not installed; try: lsof /dev/dri/renderD128)'; fi
    echo ">> kernel messages about the GPU (needs root; empty if there were none)"
    dmesg 2>/dev/null | grep -i -E "i915|xe |GPU HANG|guc|huc|reset|ecode" | tail -20 | cut -c1-200 | sed 's/^/   /'
    exit 0
fi

echo ">> encoders (one frame each)"
run h264_qsv  "${QSV[@]}" "${ONE_FRAME[@]}" -pix_fmt nv12 -c:v h264_qsv -f null -
run hevc_qsv  "${QSV[@]}" "${ONE_FRAME[@]}" -pix_fmt nv12 -c:v hevc_qsv -f null -
run av1_qsv   "${QSV[@]}" "${ONE_FRAME[@]}" -pix_fmt nv12 -c:v av1_qsv -f null -
run h264_vaapi "${VAAPI[@]}" -filter_hw_device gpu "${ONE_FRAME[@]}" -vf format=nv12,hwupload -c:v h264_vaapi -f null -
run hevc_vaapi "${VAAPI[@]}" -filter_hw_device gpu "${ONE_FRAME[@]}" -vf format=nv12,hwupload -c:v hevc_vaapi -f null -

echo ">> a 5 s 4K HDR10 HEVC sample (x265 ultrafast; slow on a NAS CPU, which is rather the point)"
start=$(date +%s%N)
"$FF" -hide_banner -nostdin -loglevel error -y -f lavfi -i "testsrc2=size=3840x2160:rate=24:duration=5" \
    -vf "format=yuv420p10le,setparams=$HDR10" -c:v libx265 -preset ultrafast \
    -x265-params log-level=error:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc "$T/hdr10.mkv" \
    || { echo "!! could not make the sample"; exit 1; }
echo "   made in $(ms "$start") ms"

echo ">> decoding it on the GPU (hwdownload fails unless the frames really are there)"
run "Quick Sync (hevc_qsv)" "${QSV[@]}" -hwaccel qsv -hwaccel_device gpu -hwaccel_output_format qsv -c:0 hevc_qsv \
    -i "$T/hdr10.mkv" -vf hwdownload,format=p010le -f null -
run "VA-API" "${VAAPI[@]}" -hwaccel vaapi -hwaccel_device gpu -hwaccel_output_format vaapi \
    -i "$T/hdr10.mkv" -vf hwdownload,format=p010le -f null -

echo ">> tone mappers (one HDR10 frame each)"
run "vpp_qsv tonemap" "${QSV[@]}" -filter_hw_device gpu -f lavfi -i "color=gray:s=256x256:r=25,format=p010le,setparams=$HDR10" \
    -frames:v 1 -vf "hwupload=extra_hw_frames=16,vpp_qsv=tonemap=1:format=nv12:out_color_matrix=bt709:out_color_primaries=bt709:out_color_transfer=bt709,hwdownload,format=nv12" -f null -
run "libplacebo (Vulkan)" "${VULKAN[@]}" -f lavfi -i "color=gray:s=256x256:r=25,format=yuv420p10le,setparams=$HDR10" \
    -frames:v 1 -vf "${PLACEBO/format=nv12/format=yuv420p}" -f null -

echo ">> 4K HDR10 -> 1080p SDR H.264, 5 s of video, as calliope renders each path"
QSV_IN=(-hwaccel qsv -hwaccel_device gpu -hwaccel_output_format qsv -c:0 hevc_qsv -i "$T/hdr10.mkv")
QSV_ENC=(-map "[v]" -c:v h264_qsv -preset veryfast -forced_idr 1 -global_quality 23 -profile:v high -f null -)
run "Quick Sync throughout: scale_qsv, vpp_qsv tone map" "${QSV[@]}" "${QSV_IN[@]}" \
    -filter_complex "[0:0]scale_qsv=w=1920:h=1080,vpp_qsv=tonemap=1:format=nv12:out_color_matrix=bt709:out_color_primaries=bt709:out_color_transfer=bt709[v]" \
    "${QSV_ENC[@]}"
run "Quick Sync, tone mapped by libplacebo" "${QSV[@]}" "${VULKAN[@]}" "${QSV_IN[@]}" \
    -filter_complex "[0:0]scale_qsv=w=1920:h=1080,hwdownload,format=p010le,$PLACEBO[v]" "${QSV_ENC[@]}"
run "Quick Sync, tone mapped by zscale on the CPU" "${QSV[@]}" "${QSV_IN[@]}" \
    -filter_complex "[0:0]scale_qsv=w=1920:h=1080,hwdownload,format=p010le,zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=nv12[v]" \
    "${QSV_ENC[@]}"
# Vulkan derived from the VAAPI device (the same GPU); hwupload derives VAAPI back from it.
VAAPI_IN=(-hwaccel vaapi -hwaccel_device gpu -hwaccel_output_format vaapi -i "$T/hdr10.mkv")
VAAPI_ENC=(-map "[v]" -c:v h264_vaapi -rc_mode CQP -qp 23 -f null -)
run "VA-API, tone mapped by libplacebo" "${VAAPI[@]}" -init_hw_device vulkan=vk@gpu -filter_hw_device vk "${VAAPI_IN[@]}" \
    -filter_complex "[0:0]scale_vaapi=w=1920:h=1080,hwdownload,format=p010le,$PLACEBO,hwupload=derive_device=vaapi[v]" \
    "${VAAPI_ENC[@]}"
run "VA-API, tone mapped by zscale on the CPU" "${VAAPI[@]}" -filter_hw_device gpu "${VAAPI_IN[@]}" \
    -filter_complex "[0:0]scale_vaapi=w=1920:h=1080,hwdownload,format=p010le,zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=nv12,hwupload[v]" \
    "${VAAPI_ENC[@]}"
run "no GPU: software decode, zscale, libx264" -i "$T/hdr10.mkv" \
    -filter_complex "[0:0]scale=1920:1080,zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p[v]" \
    -map "[v]" -c:v libx264 -preset veryfast -crf 23 -f null -
