#!/usr/bin/env bash
# Regenerates the probe test fixtures. Needs an ffmpeg CLI with libx264 (any recent full build).
# The files are committed; this script only documents how they were made.
set -euo pipefail
cd "$(dirname "$0")"
FFMPEG=${FFMPEG:-ffmpeg}
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

cat > "$TMP/subs.srt" <<'EOF'
1
00:00:00,200 --> 00:00:01,000
Hello

2
00:00:01,100 --> 00:00:01,900
World
EOF

cat > "$TMP/chapters.txt" <<'EOF'
;FFMETADATA1
title=Fixture Movie

[CHAPTER]
TIMEBASE=1/1000
START=0
END=1000
title=Opening

[CHAPTER]
TIMEBASE=1/1000
START=1000
END=2000
title=Ending
EOF

# Video + stereo AAC + 5.1 AC-3 + forced subtitles + chapters + BT.709 colour info.
"$FFMPEG" -hide_banner -loglevel error -y \
    -f lavfi -i "testsrc2=size=320x180:rate=24000/1001:duration=2" \
    -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=2" \
    -i "$TMP/subs.srt" -i "$TMP/chapters.txt" \
    -map 0:v -map 1:a -map 1:a -map 2:s -map_metadata 3 -map_chapters 3 \
    -vf "setparams=range=tv:color_primaries=bt709:color_trc=bt709:colorspace=bt709" \
    -c:v libx264 -preset ultrafast -pix_fmt yuv420p -crf 45 \
    -c:a:0 aac -ac:a:0 2 -b:a:0 64k \
    -c:a:1 ac3 -ac:a:1 6 -b:a:1 192k \
    -c:s srt \
    -metadata:s:a:0 language=eng -metadata:s:a:0 title="Stereo" \
    -metadata:s:a:1 language=jpn -metadata:s:a:1 title="Surround" \
    -metadata:s:s:0 language=eng \
    -disposition:a:0 default -disposition:a:1 0 -disposition:s:0 forced \
    sample.mkv

# 24-bit FLAC with tags.
"$FFMPEG" -hide_banner -loglevel error -y \
    -f lavfi -i "sine=frequency=1000:sample_rate=44100:duration=1" \
    -c:a flac -sample_fmt s32 -bits_per_raw_sample 24 \
    -metadata artist="Fixture Artist" -metadata album="Fixture Album" -metadata title="Tone" \
    audio.flac

# Non-ASCII file name (checks UTF-8 path handling, especially on Windows).
"$FFMPEG" -hide_banner -loglevel error -y \
    -f lavfi -i "testsrc2=size=160x90:rate=25:duration=1" \
    -f lavfi -i "sine=sample_rate=44100:duration=1" \
    -c:v libx264 -preset ultrafast -crf 45 -pix_fmt yuv420p -c:a aac -ac 1 -b:a 32k \
    -metadata title="Amélie" \
    "Amélie (2001) 日本.mp4"

# HDR10: PQ + BT.2020 with mastering display and content light level metadata in the container.
# x265 only writes the metadata as SEI in the bitstream; re-encoding from that file lets FFmpeg
# carry the decoded metadata over to the encoder's coded side data, which Matroska stores.
"$FFMPEG" -hide_banner -loglevel error -y \
    -f lavfi -i "testsrc2=size=320x180:rate=24:duration=1" \
    -vf "setparams=range=tv:color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc,format=yuv420p10le" \
    -c:v libx265 -preset ultrafast \
    -x265-params "log-level=error:hdr10=1:repeat-headers=1:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc:master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1):max-cll=1000,400" \
    "$TMP/hdr10-sei.mkv"
"$FFMPEG" -hide_banner -loglevel error -y -i "$TMP/hdr10-sei.mkv" \
    -c:v libx265 -preset ultrafast -crf 40 -x265-params log-level=error \
    hdr10.mkv

# HLG: just the transfer characteristic, no static metadata.
"$FFMPEG" -hide_banner -loglevel error -y \
    -f lavfi -i "testsrc2=size=320x180:rate=24:duration=1" \
    -vf "setparams=range=tv:color_primaries=bt2020:color_trc=arib-std-b67:colorspace=bt2020nc,format=yuv420p10le" \
    -c:v libx265 -preset ultrafast -crf 40 -x265-params log-level=error \
    hlg.mkv

# FLAC with embedded cover art: FFmpeg reports the picture as a video stream with attached_pic.
"$FFMPEG" -hide_banner -loglevel error -y -f lavfi -i "color=c=teal:s=64x64:d=1" -frames:v 1 "$TMP/cover.png"
"$FFMPEG" -hide_banner -loglevel error -y \
    -f lavfi -i "sine=frequency=500:sample_rate=44100:duration=1" -i "$TMP/cover.png" \
    -map 0:a -map 1:v -c:a flac -c:v copy -disposition:v attached_pic \
    -metadata:s:v title="Album cover" -metadata:s:v comment="Cover (front)" \
    cover.flac

# WebVTT as mkvmerge writes it (S_TEXT/WEBVTT: cue text in the Block, settings and identifier in
# BlockAdditional 1). Needs mkvmerge (mkvtoolnix); FFmpeg's own muxer writes the WebM layout instead.
if command -v mkvmerge >/dev/null; then
    cat > "$TMP/subs.vtt" <<'EOF'
WEBVTT

intro
00:00:00.200 --> 00:00:01.000 align:start position:10%
Hello

00:00:01.100 --> 00:00:01.900
World
EOF
    "$FFMPEG" -hide_banner -loglevel error -y -f lavfi -i "testsrc2=size=160x90:rate=25:duration=2" \
        -c:v libx264 -preset ultrafast -crf 45 -pix_fmt yuv420p "$TMP/video.mkv"
    mkvmerge --quiet -o webvtt.mkv "$TMP/video.mkv" --language 0:eng --track-name "0:English (United States)" "$TMP/subs.vtt"
else
    echo "mkvmerge not found - webvtt.mkv not regenerated" >&2
fi

# Keyframes at exactly 0, 2, 4, 5.5 and 8 s (uneven on purpose), 10 s long, for the keyframe index.
for ext in mkv mp4; do
    "$FFMPEG" -hide_banner -loglevel error -y -f lavfi -i "testsrc2=size=160x90:rate=25:duration=10" \
        -f lavfi -i "sine=frequency=440:duration=10" \
        -c:v libx264 -preset ultrafast -crf 45 -pix_fmt yuv420p -g 1000 -sc_threshold 0 -force_key_frames 0,2,4,5.5,8 \
        -c:a aac -b:a 32k "keyframes.$ext"
done
# The same with B-frames, as most real encodes have: ffmpeg seeks such streams differently.
"$FFMPEG" -hide_banner -loglevel error -y -f lavfi -i "testsrc2=size=160x90:rate=25:duration=10" \
    -f lavfi -i "sine=frequency=440:duration=10" \
    -c:v libx264 -preset medium -bf 3 -crf 45 -pix_fmt yuv420p -g 1000 -sc_threshold 0 -force_key_frames 0,2,4,5.5,8 \
    -c:a aac -b:a 32k keyframes-bframes.mkv

printf 'this is not a media file\n' > not-media.mkv
ls -la
