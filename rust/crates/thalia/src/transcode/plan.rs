//! What one ffmpeg run of an HLS session does, and its arguments (Thalia.Transcode.Plan). The
//! decider says *what* the device gets; this says *how*: which filters, what bit depth, bitrate
//! and level. Pure: the same inputs always give the same command.
//!
//! Encoders are the ones [`super::capabilities`] found working, a GPU's when one does. Video is
//! decoded on that GPU when it decodes the source's format, and its frames stay there through
//! the filters the build has for it (scaling, deinterlacing); anything else downloads them once.
//! Tone mapping is on the GPU where a tone mapper works: Quick Sync's own on Quick Sync frames,
//! else libplacebo on Vulkan (from system memory: there's no GPU-to-Vulkan interop here), else
//! zscale on the CPU. Picture subtitles are overlaid from the input: on the GPU the frames are on
//! (Quick Sync's or VAAPI's overlay, which also scales the subtitle up to the frame), when the
//! subtitle's canvas size is known so ffmpeg can be told it before the first picture; else in
//! system memory, which downloads the frames. Text subtitles are painted by libass, in system
//! memory, from their ASS file, extracted beforehand.
//!
//! Video steps, in order: deinterlace (HLS players expect whole frames), scale (tone mapping and
//! overlaying 4K cost 4x 1080p), tone map, then burn the subtitle in (tone mapping it would dim
//! it). A picture subtitle is scaled to the frame first: its canvas is often smaller (1080p on 4K
//! discs).

use std::sync::Arc;

use super::capabilities::{Caps, Encoder, ToneMapper, VULKAN_DEVICE, tone_map_filter};
use super::codec_levels;
use super::hw_device::{HwDevice, Kind};
use super::segmenting::{self, Segments};
use crate::media::{FieldOrder, MediaFile, MediaStream};
use crate::playback::decider;
use crate::playback::decision::{Decision, Delivery, Method, Track};

/// A text subtitle to paint in: its ASS file, and the folder of the fonts it uses (or None).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BurnText {
    pub ass: String,
    pub fonts: Option<String>,
}

/// A picture subtitle to overlay: its stream, the size of the canvas its pictures are placed on
/// (None when not known), and the frame's size, which it's scaled to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overlay {
    pub stream: i64,
    pub canvas: Option<(i64, i64)>,
    pub width: i64,
    pub height: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Deinterlace,
    ToneMap,
    Overlay(Overlay),
    BurnText(BurnText),
    Scale(i64, i64),
}

/// An encoded video track. `source_codec` and `source_depth` are what the decoder reads and
/// outputs; `decode_on` is the GPU it decodes on, keeping the frames there, None for software.
/// `bitrate` is a cap in bits/s, None for a fixed quality; `level` is in tenths (41 is 4.1), for
/// H.264 and HEVC: what the encoder is held to and the master playlist declares.
#[derive(Clone, Debug, PartialEq)]
pub struct EncodeVideo {
    pub stream: i64,
    pub codec: String,
    pub encoder: Encoder,
    pub source_codec: String,
    pub source_depth: i64,
    pub decode_on: Option<HwDevice>,
    pub steps: Vec<Step>,
    pub bit_depth: i64,
    pub bitrate: Option<i64>,
    pub level: Option<i64>,
}

/// An encoded audio track. `bitrate` is 0 for a lossless codec, which takes none.
#[derive(Clone, Debug, PartialEq)]
pub struct EncodeAudio {
    pub stream: i64,
    pub codec: String,
    pub encoder: Encoder,
    pub channels: i64,
    pub bitrate: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum VideoPlan {
    Copy(i64),
    Encode(EncodeVideo),
}

#[derive(Clone, Debug, PartialEq)]
pub enum AudioPlan {
    Copy(i64),
    Encode(EncodeAudio),
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub input: String,
    pub seek_ms: i64,
    pub start_segment: usize,
    pub video: Option<VideoPlan>,
    pub copy_tag: Option<String>,
    pub audio: Option<AudioPlan>,
    pub segments: Segments,
    pub dir: String,
    pub burst_seconds: i64,
    pub capabilities: Arc<Caps>,
}

// Most an encoder can carry; fewer than the source downmixes.
fn max_channels(codec: &str) -> i64 {
    match codec {
        "mp3" => 2,
        "ac3" => 6,
        _ => 8,
    }
}
// Below this a cap makes video unwatchable; better over the cap than that.
const MIN_VIDEO_BITRATE: i64 = 300_000;
// Copied audio of unknown bitrate is budgeted as this.
const UNKNOWN_AUDIO_BITRATE: i64 = 256_000;
// Heights a stream is stepped down through to fit a level, largest first.
const HEIGHTS: &[i64] = &[2160, 1440, 1080, 720, 576, 480, 360, 240];
// A run's head start: a remux, at disk speed and costing little, gets a longer one. After the
// burst it reads at real time, and up to 4x to catch up after falling behind, so it stays a
// steady distance ahead instead of racing to the end and being stopped.
const TRANSCODE_BURST_SECONDS: i64 = 30;
const REMUX_BURST_SECONDS: i64 = 120;

const TONE_MAP: &str = "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,\
                        tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv";

/// The head start a run of this method gets, in seconds: how far ahead of the player it reads
/// at full speed.
pub fn burst_seconds(method: Method) -> i64 {
    if method == Method::Remux {
        REMUX_BURST_SECONDS
    } else {
        TRANSCODE_BURST_SECONDS
    }
}

impl Plan {
    /// A run of `decision` (a remux or transcode of `file`) starting at segment `start` of
    /// `boundaries`, writing into `dir`, with what `capabilities` says works here. `burn_text` is
    /// the text subtitle the decision burns in, None for a picture one or none.
    pub fn new(
        file: &MediaFile,
        decision: &Decision,
        burn_text: Option<&BurnText>,
        boundaries: &[i64],
        start: usize,
        dir: &str,
        capabilities: Arc<Caps>,
    ) -> Plan {
        assert!(matches!(decision.method, Method::Remux | Method::Transcode));
        let audio = audio(file, decision.audio.as_ref(), &capabilities);
        let video = video(file, decision, burn_text, audio.as_ref(), &capabilities);
        let copy = matches!(video, Some(VideoPlan::Copy(_)));
        let segments = decision.segments();
        Plan {
            input: file.path.clone(),
            seek_ms: segmenting::seek_ms(
                boundaries[start],
                boundaries.get(start + 1).copied(),
                copy,
            ),
            start_segment: start,
            copy_tag: copy_tag(file, video.as_ref(), segments),
            video,
            audio,
            segments,
            dir: dir.to_string(),
            burst_seconds: burst_seconds(decision.method),
            capabilities,
        }
    }

    /// Whether the run decodes on a GPU, so a failure might be fixed by
    /// [`Plan::with_software_decode`].
    pub fn decodes_on_gpu(&self) -> bool {
        matches!(&self.video, Some(VideoPlan::Encode(v)) if v.decode_on.is_some())
    }

    /// The same run decoding in software: the fallback when the GPU refuses the stream.
    pub fn with_software_decode(mut self) -> Plan {
        if let Some(VideoPlan::Encode(v)) = &mut self.video {
            v.decode_on = None;
        }
        self
    }

    /// One line for the log: each track's source, encoder and filter steps, and the segment
    /// format.
    pub fn describe(&self) -> String {
        format!(
            "video {}, audio {}, {} segments",
            describe_video(self.video.as_ref(), self.copy_tag.as_deref()),
            describe_audio(self.audio.as_ref()),
            self.segments.as_str()
        )
    }
}

fn describe_video(video: Option<&VideoPlan>, tag: Option<&str>) -> String {
    match video {
        None => "none".into(),
        Some(VideoPlan::Copy(index)) => match tag {
            None => format!("{index} copied"),
            Some(tag) => format!("{index} copied, tagged {tag}"),
        },
        Some(VideoPlan::Encode(v)) => {
            let steps: Vec<String> = v.steps.iter().map(describe_step).collect();
            let steps = steps.join(" > ");
            format!(
                "{} {} {}-bit decoded on {} > {}{} ({} {}-bit, {}{})",
                v.stream,
                v.source_codec,
                v.source_depth,
                v.decode_on.map(|d| d.as_str()).unwrap_or("CPU"),
                if steps.is_empty() {
                    String::new()
                } else {
                    format!("{steps} > ")
                },
                v.encoder.name,
                v.codec,
                v.bit_depth,
                match v.bitrate {
                    Some(b) => format!("{} kb/s", b / 1000),
                    None => "constant quality".into(),
                },
                v.level.map(|l| format!(", level {l}")).unwrap_or_default()
            )
        }
    }
}

fn describe_step(step: &Step) -> String {
    match step {
        Step::Deinterlace => "deinterlace".into(),
        Step::ToneMap => "tone map".into(),
        Step::Overlay(o) => format!("burn picture subtitle {}", o.stream),
        Step::BurnText(b) => format!(
            "burn text subtitle {}",
            std::path::Path::new(&b.ass)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        ),
        Step::Scale(w, h) => format!("scale {w}x{h}"),
    }
}

fn describe_audio(audio: Option<&AudioPlan>) -> String {
    match audio {
        None => "none".into(),
        Some(AudioPlan::Copy(index)) => format!("{index} copied"),
        Some(AudioPlan::Encode(a)) => format!(
            "{} > {} ({} ch{})",
            a.stream,
            a.encoder.name,
            a.channels,
            if a.bitrate > 0 {
                format!(", {} kb/s", a.bitrate / 1000)
            } else {
                String::new()
            }
        ),
    }
}

// ---- video ----

// Copied HEVC in fMP4 is tagged hvc1, as encoded HEVC is: the MP4 muxer writes hev1 for it,
// which Apple's players refuse in HLS.
fn copy_tag(file: &MediaFile, video: Option<&VideoPlan>, segments: Segments) -> Option<String> {
    match (video, segments) {
        (Some(VideoPlan::Copy(index)), Segments::Fmp4) => file
            .streams
            .iter()
            .find(|s| s.stream_index == *index)
            .filter(|s| s.codec.as_deref() == Some("hevc"))
            .map(|_| "hvc1".to_string()),
        _ => None,
    }
}

fn video(
    file: &MediaFile,
    decision: &Decision,
    burn_text: Option<&BurnText>,
    audio: Option<&AudioPlan>,
    capabilities: &Caps,
) -> Option<VideoPlan> {
    let track = decision.video.as_ref()?;
    if track.copy {
        return Some(VideoPlan::Copy(track.stream_index));
    }
    let source = stream(file, track.stream_index);
    let source_depth = source_depth(source);
    let max_depth = if track.codec == "h264" {
        8
    } else {
        track.limit("maxBitDepth").unwrap_or(10).min(10)
    };
    let tone_map = tone_map(source, track, max_depth);
    let depth = if tone_map {
        8
    } else {
        (if source_depth > 8 { 10 } else { 8 }).min(max_depth)
    };
    let mut scale = fit(
        source.width,
        source.height,
        track.limit("maxWidth"),
        track.limit("maxHeight"),
    );
    let bitrate = video_bitrate(source, track, decision.max_bitrate, audio, file);
    let max_level = max_level(&track.codec, track);
    let mut level = level(&track.codec, source, scale, bitrate);

    // Too big for the level the device decodes: scale down until it fits.
    if let (Some(l), Some(max)) = (level, max_level)
        && l > max
    {
        scale = fit_level(&track.codec, source, scale, bitrate, max);
        level = self::level(&track.codec, source, scale, bitrate);
    }

    let (width, height) = match scale {
        Some((w, h)) => (Some(w), Some(h)),
        None => (source.width, source.height),
    };
    let mut steps = vec![];
    if !matches!(source.field_order, None | Some(FieldOrder::Progressive)) {
        steps.push(Step::Deinterlace);
    }
    if let Some((w, h)) = scale {
        steps.push(Step::Scale(w, h));
    }
    if tone_map {
        steps.push(Step::ToneMap);
    }
    if let Some(step) = burn_step(
        file,
        decision,
        burn_text,
        width.unwrap_or(0),
        height.unwrap_or(0),
    ) {
        steps.push(step);
    }
    let encoder = capabilities
        .encoders
        .get(&track.codec)
        .unwrap_or_else(|| panic!("no encoder for {}", track.codec))
        .clone();
    let source_codec = source.codec.clone().unwrap_or_default();
    Some(VideoPlan::Encode(EncodeVideo {
        stream: track.stream_index,
        codec: track.codec.clone(),
        decode_on: decode_on(capabilities, &encoder, source, source_depth),
        encoder,
        source_codec,
        source_depth,
        steps,
        bit_depth: depth,
        bitrate,
        level,
    }))
}

// The GPU the encoder runs on, when it decodes this stream; else None, to decode in software.
// The decoder probe only tries 4:2:0, which is mostly all GPUs decode.
fn decode_on(
    capabilities: &Caps,
    encoder: &Encoder,
    source: &MediaStream,
    source_depth: i64,
) -> Option<HwDevice> {
    let device = HwDevice::for_encoder(encoder.kind)?;
    let profile = source.profile.as_deref().unwrap_or("").to_lowercase();
    (capabilities.can_decode(device, source.codec.as_deref().unwrap_or(""), source_depth)
        && !["4:2:2", "4:4:4", "rext"]
            .iter()
            .any(|p| profile.contains(p)))
    .then_some(device)
}

// Picture subtitles are overlaid at the frame's size, width x height.
fn burn_step(
    file: &MediaFile,
    decision: &Decision,
    burn_text: Option<&BurnText>,
    width: i64,
    height: i64,
) -> Option<Step> {
    let sub = decision.subtitle.as_ref()?;
    if sub.delivery != Delivery::Burn {
        return None;
    }
    if let Some(b) = burn_text {
        return Some(Step::BurnText(b.clone()));
    }
    let subtitle = stream(file, sub.stream_index);
    let canvas = match (subtitle.width, subtitle.height) {
        (Some(w), Some(h)) => Some((w, h)),
        _ => None,
    };
    Some(Step::Overlay(Overlay {
        stream: sub.stream_index,
        canvas,
        width,
        height,
    }))
}

// The stream's bit depth; unknown is read from its profile (Main 10, High 10, Main 12), and only
// then taken as 8.
fn source_depth(stream: &MediaStream) -> i64 {
    if let Some(depth) = stream.bit_depth {
        return depth;
    }
    let profile = stream.profile.as_deref().unwrap_or("");
    let word = |n: &str| {
        regex::Regex::new(&format!(r"\b{n}\b"))
            .unwrap()
            .is_match(profile)
    };
    if word("12") {
        12
    } else if word("10") {
        10
    } else {
        8
    }
}

// HDR the device can't show, or can't get at this bit depth.
fn tone_map(source: &MediaStream, track: &Track, max_depth: i64) -> bool {
    let Some(range) = source.dynamic_range else {
        return false;
    };
    if range == crate::media::DynamicRange::Sdr {
        return false;
    }
    if max_depth < 10 {
        return true;
    }
    match track.target.as_ref().and_then(|t| t.get("dynamicRange")) {
        Some(serde_json::Value::Array(names)) => {
            let names: Vec<String> = names
                .iter()
                .filter_map(|n| n.as_str().map(String::from))
                .collect();
            !decider::shows(&names, range)
        }
        _ => false,
    }
}

// The largest even size within the limits at the source's aspect ratio; None when it fits.
fn fit(
    width: Option<i64>,
    height: Option<i64>,
    max_width: Option<i64>,
    max_height: Option<i64>,
) -> Option<(i64, i64)> {
    let (width, height) = (width?, height?);
    let mut s = 1.0f64;
    if let Some(mw) = max_width {
        s = s.min(mw as f64 / width as f64);
    }
    if let Some(mh) = max_height {
        s = s.min(mh as f64 / height as f64);
    }
    // Rounding down keeps it within the limits; even because 4:2:0 halves both.
    if s >= 1.0 {
        None
    } else {
        Some((
            2.max(((width as f64 * s).trunc() as i64) / 2 * 2),
            2.max(((height as f64 * s).trunc() as i64) / 2 * 2),
        ))
    }
}

// The device's limit in tenths: its raw HEVC level is three times that.
fn max_level(codec: &str, track: &Track) -> Option<i64> {
    let level = track.limit("maxLevel")?;
    Some(if codec == "hevc" { level / 3 } else { level })
}

// The largest of the usual sizes below the current one that the level allows; the smallest if
// none does.
fn fit_level(
    codec: &str,
    source: &MediaStream,
    current: Option<(i64, i64)>,
    bitrate: Option<i64>,
    max_level: i64,
) -> Option<(i64, i64)> {
    let Some(height) = current.map(|(_, h)| h).or(source.height) else {
        return current;
    };
    let mut result = current;
    for scale in HEIGHTS
        .iter()
        .filter(|h| **h < height)
        .filter_map(|h| fit(source.width, source.height, None, Some(*h)))
    {
        result = Some(scale);
        if level(codec, source, Some(scale), bitrate).is_some_and(|l| l <= max_level) {
            break;
        }
    }
    result
}

// What the output needs, for H.264 and HEVC; None for other codecs, or a source of unknown size.
fn level(
    codec: &str,
    source: &MediaStream,
    scale: Option<(i64, i64)>,
    bitrate: Option<i64>,
) -> Option<i64> {
    let (width, height) = match scale {
        Some((w, h)) => (w, h),
        None => (source.width?, source.height?),
    };
    let fps = source.frame_rate.filter(|f| *f > 0.0).unwrap_or(30.0);
    match codec {
        "h264" => Some(codec_levels::h264(width, height, fps, bitrate)),
        "hevc" => Some(codec_levels::hevc(width, height, fps, bitrate)),
        _ => None,
    }
}

// The tighter of the device's cap for the codec and what the request's total leaves after the
// audio; never more than the source had. None (a fixed quality) when nothing caps it.
fn video_bitrate(
    source: &MediaStream,
    track: &Track,
    max_bitrate: Option<i64>,
    audio: Option<&AudioPlan>,
    file: &MediaFile,
) -> Option<i64> {
    let left = max_bitrate.map(|m| m - audio_bitrate(audio, file));
    let caps: Vec<i64> = [track.limit("maxBitrate"), left]
        .into_iter()
        .flatten()
        .collect();
    if caps.is_empty() {
        return None;
    }
    let lowest = source.bit_rate.into_iter().chain(caps).min().unwrap();
    Some(lowest.max(MIN_VIDEO_BITRATE))
}

fn audio_bitrate(audio: Option<&AudioPlan>, file: &MediaFile) -> i64 {
    match audio {
        None => 0,
        Some(AudioPlan::Copy(index)) => stream(file, *index)
            .bit_rate
            .unwrap_or(UNKNOWN_AUDIO_BITRATE),
        // Lossless: about what FLAC stereo takes.
        Some(AudioPlan::Encode(a)) if a.bitrate == 0 => 1_000_000,
        Some(AudioPlan::Encode(a)) => a.bitrate,
    }
}

// ---- audio ----

fn audio(file: &MediaFile, track: Option<&Track>, capabilities: &Caps) -> Option<AudioPlan> {
    let track = track?;
    if track.copy {
        return Some(AudioPlan::Copy(track.stream_index));
    }
    let source = stream(file, track.stream_index);
    let channels = [
        Some(source.channels.unwrap_or(2)),
        track.limit("maxChannels"),
        Some(max_channels(&track.codec)),
    ]
    .into_iter()
    .flatten()
    .min()
    .unwrap();
    Some(AudioPlan::Encode(EncodeAudio {
        stream: track.stream_index,
        codec: track.codec.clone(),
        encoder: capabilities
            .encoders
            .get(&track.codec)
            .unwrap_or_else(|| panic!("no encoder for {}", track.codec))
            .clone(),
        channels,
        bitrate: codec_bitrate(&track.codec, channels),
    }))
}

// Roughly transparent for each codec at this many channels; 0 for lossless, which takes none.
fn codec_bitrate(codec: &str, channels: i64) -> i64 {
    match codec {
        "flac" => 0,
        "opus" => (48_000 * channels).clamp(96_000, 512_000),
        _ => (64_000 * channels).clamp(128_000, 640_000),
    }
}

fn stream(file: &MediaFile, index: i64) -> &MediaStream {
    file.streams
        .iter()
        .find(|s| s.stream_index == index)
        .unwrap_or_else(|| panic!("file {} has no stream {index}", file.id))
}

// ---- the command ----

impl Plan {
    /// The ffmpeg arguments (without the program). Following ffmpeg's own structure: global
    /// options, the input's options, `-i`, the filter graph, the output's options. `-progress`
    /// goes to stdout, for the session.
    pub fn args(&self) -> Vec<String> {
        let (devices, decode, video) = self.video_args();
        let mut args: Vec<String> = [
            "-hide_banner",
            "-nostdin",
            "-nostats",
            "-loglevel",
            "warning",
            "-progress",
            "pipe:1",
            "-y",
        ]
        .map(String::from)
        .to_vec();
        args.extend(devices);
        if self.seek_ms > 0 {
            args.extend(["-ss".into(), secs(self.seek_ms)]);
        }
        args.extend([
            "-readrate_initial_burst".into(),
            self.burst_seconds.to_string(),
            "-readrate".into(),
            "1".into(),
        ]);
        if self.capabilities.readrate_catchup {
            args.extend(["-readrate_catchup".into(), "4".into()]);
        }
        args.extend(decode);
        args.extend(["-i".into(), self.input.clone()]);
        args.extend(video);
        args.extend(audio_args(self.audio.as_ref()));
        args.extend(["-sn", "-dn", "-map_metadata", "-1", "-map_chapters", "-1"].map(String::from));
        if self.seek_ms > 0 {
            args.extend(["-output_ts_offset".into(), secs(self.seek_ms)]);
        }
        args.extend(["-avoid_negative_ts".into(), "disabled".into()]);
        args.extend(self.hls_args());
        args
    }

    // (global device options, the input's decode options, the output's video options)
    fn video_args(&self) -> (Vec<String>, Vec<String>, Vec<String>) {
        let video = match &self.video {
            None => return (vec![], vec![], vec![]),
            Some(VideoPlan::Copy(index)) => {
                let mut out: Vec<String> = vec![
                    "-map".into(),
                    format!("0:{index}"),
                    "-c:v".into(),
                    "copy".into(),
                ];
                if let Some(tag) = &self.copy_tag {
                    out.extend(["-tag:v".into(), tag.clone()]);
                }
                return (vec![], vec![], out);
            }
            Some(VideoPlan::Encode(v)) => v,
        };
        let caps = &self.capabilities;
        let graph = graph(video, self.seek_ms, caps);
        let upload_to = HwDevice::upload_target(video.encoder.kind);

        let gpu = match (video.decode_on, upload_to) {
            (Some(d), _) | (None, Some(d)) => d.init_args(caps.windows, &caps.vaapi_device),
            _ => vec![],
        };
        // libplacebo's Vulkan device is the filter device then; uploads derive theirs from it.
        let mut devices = gpu;
        if graph.vulkan {
            devices.extend([
                "-init_hw_device".into(),
                vulkan_init(video, caps),
                "-filter_hw_device".into(),
                VULKAN_DEVICE.into(),
            ]);
        } else if graph.uploads {
            devices.extend(["-filter_hw_device".into(), "gpu".into()]);
        }

        let mut decode = match video.decode_on {
            Some(d) => d.decode_args(&video.source_codec, video.stream),
            None => vec![],
        };
        // The canvas a picture subtitle's pictures are placed on: without it ffmpeg guesses the
        // video's size, and rebuilds the filter graph when the first picture says otherwise.
        if let Some((index, (w, h))) = video.steps.iter().find_map(|s| match s {
            Step::Overlay(Overlay {
                stream,
                canvas: Some(c),
                ..
            }) => Some((*stream, *c)),
            _ => None,
        }) {
            decode.extend([format!("-canvas_size:{index}"), format!("{w}x{h}")]);
        }

        let mut output: Vec<String> = vec![
            "-filter_complex".into(),
            format!("{}{}[v]", graph.done, join(&graph.chain)),
            "-map".into(),
            "[v]".into(),
            "-c:v".into(),
            video.encoder.name.clone(),
        ];
        output.extend(encoder_args(video, self.segments));
        if video.steps.contains(&Step::ToneMap) {
            output.extend(
                [
                    "-color_primaries",
                    "bt709",
                    "-color_trc",
                    "bt709",
                    "-colorspace",
                    "bt709",
                ]
                .map(String::from),
            );
        }
        output.extend(["-force_key_frames".into(), segmenting::force_key_frames()]);
        (devices, decode, output)
    }

    fn hls_args(&self) -> Vec<String> {
        // Forward slashes even on Windows: the HLS muxer finds the playlist's directory (where it
        // writes init.mp4) by its last '/', and with backslashes writes it to the working
        // directory.
        let dir = self.dir.replace('\\', "/");
        let fmp4 = self.segments == Segments::Fmp4;
        let mut args: Vec<String> = vec![
            "-f".into(),
            "hls".into(),
            "-hls_time".into(),
            segmenting::hls_time(matches!(self.video, Some(VideoPlan::Copy(_)))),
            "-hls_list_size".into(),
            "0".into(),
            "-hls_segment_type".into(),
            if fmp4 { "fmp4" } else { "mpegts" }.into(),
            "-start_number".into(),
            self.start_segment.to_string(),
            // Segments appear under their own name only once complete.
            "-hls_flags".into(),
            "temp_file".into(),
        ];
        if fmp4 {
            args.extend([
                "-hls_fmp4_init_filename".into(),
                segmenting::INIT_SEGMENT.into(),
                // Fragments carry their file-time start in tfdt. Without this a seeked run starts
                // its tfdt at 0 and puts the offset in an edit list in its own init.mp4, which a
                // player holding the first run's init never sees: the segment lands at the wrong
                // time.
                "-hls_segment_options".into(),
                "movflags=+frag_discont".into(),
            ]);
        }
        args.extend([
            "-hls_segment_filename".into(),
            format!("{dir}/%d{}", segmenting::extension(self.segments)),
            // ffmpeg's own playlist; the session serves one built from the boundaries instead.
            format!("{dir}/{}", segmenting::FFMPEG_PLAYLIST),
        ]);
        args
    }
}

// The Vulkan device, derived from the VAAPI one a VAAPI pipeline has, or from the VAAPI device
// under Quick Sync on Linux, so frames can move between them.
fn vulkan_init(video: &EncodeVideo, caps: &Caps) -> String {
    let vk = VULKAN_DEVICE;
    if video.decode_on == Some(HwDevice::Vaapi) || video.encoder.kind == Kind::Vaapi {
        format!("vulkan={vk}@gpu")
    } else if video.encoder.kind == Kind::Qsv && !caps.windows {
        format!("vulkan={vk}@va")
    } else {
        format!("vulkan={vk}")
    }
}

// ---- the filter graph ----

// `[0:n]...[v]`, split at a burned-in picture subtitle:
// `[0:n]...[main];[0:s]...[sub];[main][sub]overlay,...[v]`.
// Built knowing where the frames are (`device`, None for system memory): on a GPU each step uses
// that GPU's filter when the build has it, and otherwise the frames are downloaded once and stay
// in system memory. It ends in what the encoder takes.
struct Graph {
    done: String,
    // where the run starts in the file: its frames' timestamps start at 0
    seek_ms: i64,
    chain: Vec<String>,
    device: Option<HwDevice>,
    depth: i64,
    // the system-memory pixel format, when a filter has just set it
    format: Option<String>,
    // frames are uploaded to the encoder's device at the end
    uploads: bool,
    // what the encoder takes from system memory, for libplacebo to give it straight away
    target_format: String,
    // libplacebo runs, so the filter device is Vulkan
    vulkan: bool,
}

fn graph(video: &EncodeVideo, seek_ms: i64, caps: &Caps) -> Graph {
    let mut graph = Graph {
        done: format!("[0:{}]", video.stream),
        seek_ms,
        chain: vec![],
        device: video.decode_on,
        depth: video.source_depth,
        format: None,
        uploads: false,
        target_format: system_format(video).into(),
        vulkan: false,
    };
    for s in &video.steps {
        step(&mut graph, s, caps);
    }
    encoder_format(&mut graph, video, caps);
    graph
}

fn step(graph: &mut Graph, step: &Step, caps: &Caps) {
    match step {
        Step::Deinterlace => {
            let gpu = match graph.device {
                Some(HwDevice::Cuda) => available(caps, "bwdif_cuda", "bwdif_cuda=mode=send_frame"),
                Some(HwDevice::Qsv) => available(caps, "deinterlace_qsv", "deinterlace_qsv"),
                Some(HwDevice::Vaapi) => available(caps, "deinterlace_vaapi", "deinterlace_vaapi"),
                None => None,
            };
            gpu_or_cpu(graph, gpu, "bwdif=mode=send_frame");
        }
        Step::Scale(w, h) => {
            let gpu = match graph.device {
                Some(HwDevice::Cuda) => {
                    available(caps, "scale_cuda", &format!("scale_cuda=w={w}:h={h}"))
                }
                Some(HwDevice::Qsv) => {
                    available(caps, "scale_qsv", &format!("scale_qsv=w={w}:h={h}"))
                }
                Some(HwDevice::Vaapi) => {
                    available(caps, "scale_vaapi", &format!("scale_vaapi=w={w}:h={h}"))
                }
                None => None,
            };
            gpu_or_cpu(graph, gpu, &format!("scale={w}:{h}"));
        }
        // Quick Sync's on its own frames, else libplacebo, else zscale on the CPU. Always 8-bit
        // SDR.
        Step::ToneMap => {
            if graph.device == Some(HwDevice::Qsv) && caps.tone_map(ToneMapper::Qsv) {
                graph.chain.push(tone_map_filter(ToneMapper::Qsv, "nv12"));
                graph.depth = 8;
            } else {
                tone_map_off_gpu(graph, caps);
            }
        }
        // Picture subtitles go on after whatever came before: on the frames' GPU when its overlay
        // can take them (the subtitle's pictures uploaded, the frames staying put), else in
        // system memory. ffmpeg sends the subtitle's picture with every video frame, and the
        // overlay holds them until their frame comes, so the upload pool must outnumber the
        // frames in flight: Quick Sync's is fixed, at Jellyfin's size; VAAPI's, given no size,
        // grows.
        Step::Overlay(overlay) => {
            let size = format!("w={}:h={}", overlay.width, overlay.height);
            let gpu = match (overlay.canvas, graph.device) {
                (Some(_), Some(HwDevice::Qsv)) => caps.filter("overlay_qsv").then(|| {
                    (
                        "hwupload=extra_hw_frames=64,format=qsv".to_string(),
                        format!("overlay_qsv={size}:eof_action=pass"),
                    )
                }),
                (Some(_), Some(HwDevice::Vaapi)) => caps.filter("overlay_vaapi").then(|| {
                    (
                        "hwupload".to_string(),
                        format!("overlay_vaapi={size}:eof_action=pass"),
                    )
                }),
                _ => None,
            };
            match gpu {
                Some((upload, filter)) => {
                    graph.done = format!(
                        "{}{}[main];[0:{}]format=bgra,{upload}[sub];[main][sub]",
                        graph.done,
                        join(&graph.chain),
                        overlay.stream
                    );
                    graph.chain = vec![filter];
                    graph.uploads = true;
                }
                None => {
                    download(graph);
                    graph.done = format!(
                        "{}{}[main];[0:{}]scale={}:{}[sub];[main][sub]",
                        graph.done,
                        join(&graph.chain),
                        overlay.stream,
                        overlay.width,
                        overlay.height
                    );
                    graph.chain = vec!["overlay=eof_action=pass".into()];
                    graph.format = None;
                }
            }
        }
        // libass, in system memory. A seeked run's frames start at 0, so they're shifted to file
        // time around it, where the subtitle's events are.
        Step::BurnText(b) => {
            let shift = (graph.seek_ms > 0).then(|| format!("{}/TB", secs(graph.seek_ms)));
            let fonts = b
                .fonts
                .as_ref()
                .map(|f| format!(":fontsdir={}", filter_value(f)))
                .unwrap_or_default();
            download(graph);
            if let Some(shift) = &shift {
                cpu(graph, &format!("setpts=PTS+{shift}"));
            }
            cpu(
                graph,
                &format!("subtitles=f={}{fonts}", filter_value(&b.ass)),
            );
            if let Some(shift) = &shift {
                cpu(graph, &format!("setpts=PTS-{shift}"));
            }
        }
    }
}

fn tone_map_off_gpu(graph: &mut Graph, caps: &Caps) {
    if caps.tone_map(ToneMapper::Libplacebo) {
        // Straight to the encoder's format: libplacebo converts on the GPU as it goes.
        download(graph);
        let filter = tone_map_filter(ToneMapper::Libplacebo, &graph.target_format);
        graph.chain.push(filter);
        graph.format = Some(graph.target_format.clone());
        graph.depth = 8;
        graph.vulkan = true;
    } else {
        cpu(graph, TONE_MAP);
        graph.depth = 8;
    }
}

// A path as a filter option's value inside a filter graph: escaped for the option, then for the
// graph. Forward slashes, which ffmpeg takes on Windows too.
fn filter_value(path: &str) -> String {
    let path = path.replace('\\', "/");
    escape(&escape(&path, "\\':"), "\\'[],;")
}

fn escape(value: &str, special: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if special.contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

// The encoder's pixel format at the end: converted on the GPU when possible, uploaded for the
// encoders that take frames from their own device (Quick Sync, VAAPI).
fn encoder_format(graph: &mut Graph, video: &EncodeVideo, caps: &Caps) {
    if let Some(device) = graph.device
        && graph.depth != video.bit_depth
    {
        let (nv, qsv) = if video.bit_depth == 10 {
            ("p010le", "p010")
        } else {
            ("nv12", "nv12")
        };
        let gpu = match device {
            HwDevice::Cuda => available(caps, "scale_cuda", &format!("scale_cuda=format={nv}")),
            HwDevice::Qsv => available(caps, "vpp_qsv", &format!("vpp_qsv=format={qsv}")),
            HwDevice::Vaapi => available(caps, "scale_vaapi", &format!("scale_vaapi=format={qsv}")),
        };
        match gpu {
            Some(filter) => {
                graph.chain.push(filter);
                graph.depth = video.bit_depth;
            }
            None => download(graph),
        }
    }
    if graph.device.is_some() {
        return;
    }
    let format = system_format(video);
    if graph.format.as_deref() != Some(format) {
        graph.chain.push(format!("format={format}"));
    }
    match HwDevice::upload_target(video.encoder.kind) {
        // With libplacebo the filter device is Vulkan: FFmpeg resolves the derived device to the
        // one the Vulkan device was derived from.
        Some(HwDevice::Vaapi) => {
            graph.chain.push(
                if graph.vulkan {
                    "hwupload=derive_device=vaapi"
                } else {
                    "hwupload"
                }
                .into(),
            );
            graph.uploads = true;
        }
        Some(HwDevice::Qsv) => {
            graph.chain.push(
                if graph.vulkan {
                    "hwupload=derive_device=qsv:extra_hw_frames=64"
                } else {
                    "hwupload=extra_hw_frames=64"
                }
                .into(),
            );
            graph.chain.push("format=qsv".into());
            graph.uploads = true;
        }
        _ => {}
    }
}

// What the encoder takes from system memory: NV12/P010 for GPU encoders, planar YUV for
// software.
fn system_format(video: &EncodeVideo) -> &'static str {
    match (video.encoder.kind, video.bit_depth) {
        (Kind::Software, 10) => "yuv420p10le",
        (Kind::Software, _) => "yuv420p",
        (_, 10) => "p010le",
        _ => "nv12",
    }
}

fn gpu_or_cpu(graph: &mut Graph, gpu: Option<String>, cpu_filter: &str) {
    match gpu {
        Some(filter) if graph.device.is_some() => graph.chain.push(filter),
        _ => cpu(graph, cpu_filter),
    }
}

fn cpu(graph: &mut Graph, filter: &str) {
    download(graph);
    graph.chain.push(filter.into());
    graph.format = None;
}

fn download(graph: &mut Graph) {
    if graph.device.is_none() {
        return;
    }
    let format = HwDevice::download_format(graph.depth);
    graph.chain.push("hwdownload".into());
    graph.chain.push(format!("format={format}"));
    graph.format = Some(format.into());
    graph.device = None;
}

// The filter when the build has it, else None.
fn available(caps: &Caps, name: &str, filter: &str) -> Option<String> {
    caps.filter(name).then(|| filter.to_string())
}

fn join(chain: &[String]) -> String {
    if chain.is_empty() {
        "null".into()
    } else {
        chain.join(",")
    }
}

// ---- encoder settings ----

// A speed-leaning preset, then either a fixed quality or that quality capped at the bitrate.
// Forced keyframes must be IDR frames: the HLS muxer can only cut at those. Profile and level are
// set, not left to the encoder: the master playlist declares them.
fn encoder_args(video: &EncodeVideo, segments: Segments) -> Vec<String> {
    let max = video.bitrate.map(|b| b.to_string());
    let buf = video.bitrate.map(|b| (b * 2).to_string());
    let capped = || -> Vec<String> {
        vec![
            "-b:v".into(),
            max.clone().unwrap(),
            "-maxrate".into(),
            max.clone().unwrap(),
            "-bufsize".into(),
            buf.clone().unwrap(),
        ]
    };
    let words = |s: &str| -> Vec<String> { s.split(' ').map(String::from).collect() };
    let mut rate: Vec<String> = match video.encoder.kind {
        Kind::Software => {
            let mut r = software(video, max.as_deref());
            if max.is_some() && video.encoder.name != "libvpx-vp9" {
                r.extend([
                    "-maxrate".into(),
                    max.clone().unwrap(),
                    "-bufsize".into(),
                    buf.clone().unwrap(),
                ]);
            }
            r
        }
        Kind::Nvenc => {
            let mut r = words("-preset p4 -forced-idr 1 -rc vbr -cq 23");
            r.extend(if max.is_some() {
                capped()
            } else {
                words("-b:v 0")
            });
            r
        }
        Kind::Qsv => {
            let mut r = words("-preset veryfast -forced_idr 1");
            r.extend(if max.is_some() {
                capped()
            } else {
                words("-global_quality 23")
            });
            r
        }
        Kind::Amf => {
            let mut r = words("-quality speed -forced_idr 1");
            if max.is_some() {
                r.extend(["-rc".into(), "vbr_peak".into()]);
                r.extend(capped());
            } else {
                r.extend(words("-rc qvbr -qvbr_quality_level 23"));
            }
            r
        }
        Kind::Vaapi => {
            if max.is_some() {
                let mut r = vec!["-rc_mode".to_string(), "VBR".into()];
                r.extend(capped());
                r
            } else {
                words("-rc_mode CQP -qp 23")
            }
        }
    };
    rate.extend(profile(video, segments));
    rate.extend(level_args(video));
    rate
}

fn software(video: &EncodeVideo, max: Option<&str>) -> Vec<String> {
    let words = |s: &str| -> Vec<String> { s.split(' ').map(String::from).collect() };
    match video.encoder.name.as_str() {
        "libx264" => words("-preset veryfast -forced-idr 1 -crf 23"),
        // x265 takes the level among its own params.
        "libx265" => {
            let mut r = words("-preset veryfast -forced-idr 1 -crf 26 -x265-params");
            r.push(format!(
                "log-level=error{}",
                video
                    .level
                    .map(|l| format!(":level-idc={}", codec_levels::name(l)))
                    .unwrap_or_default()
            ));
            r
        }
        "libsvtav1" => words("-preset 10 -crf 32"),
        // Constrained quality: -b:v is the cap, 0 for none.
        "libvpx-vp9" => {
            let mut r = words("-deadline realtime -cpu-used 8 -row-mt 1 -crf 33 -b:v");
            r.push(max.unwrap_or("0").into());
            r
        }
        _ => vec![],
    }
}

fn profile(video: &EncodeVideo, segments: Segments) -> Vec<String> {
    match video.codec.as_str() {
        "h264" => vec!["-profile:v".into(), "high".into()],
        "hevc" => {
            let mut r = vec![
                "-profile:v".into(),
                if video.bit_depth == 10 {
                    "main10"
                } else {
                    "main"
                }
                .into(),
            ];
            if segments == Segments::Fmp4 {
                r.extend(["-tag:v".into(), "hvc1".into()]);
            }
            r
        }
        _ => vec![],
    }
}

// Encoders mostly take the level by name (4.1); Quick Sync takes it in tenths for both H.264 and
// HEVC (41); x265 among its own params (software/2); AMF picks one itself.
fn level_args(video: &EncodeVideo) -> Vec<String> {
    let Some(level) = video.level else {
        return vec![];
    };
    match video.encoder.kind {
        Kind::Qsv => vec!["-level".into(), level.to_string()],
        Kind::Nvenc | Kind::Vaapi => vec!["-level".into(), codec_levels::name(level)],
        Kind::Software if video.encoder.name == "libx264" => {
            vec!["-level".into(), codec_levels::name(level)]
        }
        _ => vec![],
    }
}

fn audio_args(audio: Option<&AudioPlan>) -> Vec<String> {
    match audio {
        None => vec![],
        Some(AudioPlan::Copy(index)) => {
            vec![
                "-map".into(),
                format!("0:{index}"),
                "-c:a".into(),
                "copy".into(),
            ]
        }
        Some(AudioPlan::Encode(a)) => {
            let mut r = vec![
                "-map".into(),
                format!("0:{}", a.stream),
                "-c:a".into(),
                a.encoder.name.clone(),
                "-ac".into(),
                a.channels.to_string(),
            ];
            if a.bitrate > 0 {
                r.extend(["-b:a".into(), a.bitrate.to_string()]);
            }
            r
        }
    }
}

fn secs(ms: i64) -> String {
    format!("{:.3}", ms as f64 / 1000.0)
}

#[cfg(test)]
mod tests;
