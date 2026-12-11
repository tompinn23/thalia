//! Decides how a device plays an item (Thalia.Playback.Decider): direct play if it opens one of
//! the item's files as stored, else remux (copy the streams into HLS segments), else transcode
//! the streams it can't take. The answer is a [`Decision`].
//!
//! Pure: the files, the request, the user's preferences and what the server can encode all come
//! in as arguments.
//!
//! Tracks the request leaves out come from [`super::track_picker`]; the audio falls back to the
//! file's default. Subtitles the device lists in its codecs are served as they are; otherwise
//! the device's `subtitles` policy says whether text tracks may be converted and which tracks
//! may be burned in. Text subtitles are burned in only at the `burn_text` complexity or above,
//! which only ASS/SSA tracks have measured.

use std::collections::HashSet;

use serde_json::{Map, Value};

use crate::media::{
    Complexity, Device, DynamicRange, FieldOrder, MediaFile, MediaStream, PlaybackRequest,
    StreamType, Streaming, SubtitlePolicy,
};
use crate::preferences::Playback as Prefs;

use super::decision::{Decision, Delivery, Method, Subtitle, Track};
use super::track_picker;

/// What the server can do: `encoders` are the codecs it can encode to (FFmpeg names);
/// `burns_text` whether it can paint text subtitles into the video.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub encoders: HashSet<String>,
    pub burns_text: bool,
}

/// No such file, or a requested audio or subtitle stream isn't in a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotFound;

// Text subtitle codecs; everything else (PGS, VobSub, DVB) is pictures.
const TEXT_SUBTITLES: &[&str] = &[
    "subrip",
    "ass",
    "ssa",
    "webvtt",
    "mov_text",
    "text",
    "microdvd",
    "subviewer",
    "sami",
    "realtext",
    "mpl2",
];
// What text subtitles are converted to, in order of preference.
const TEXT_TARGETS: &[&str] = &["webvtt", "subrip", "ass"];
const VIDEO_TARGETS: &[&str] = &["h264", "hevc", "av1", "vp9"];
const AUDIO_TARGETS: &[&str] = &["aac", "opus", "mp3", "ac3", "eac3", "flac"];
// Codecs MPEG-TS segments can carry; anything else needs fMP4.
const TS_CODECS: &[&str] = &["h264", "aac", "mp3", "ac3", "eac3"];
// Codec limits a transcode's target keeps; the rest only matter for deciding.
const TARGET_LIMITS: &[&str] = &[
    "maxWidth",
    "maxHeight",
    "maxLevel",
    "maxBitDepth",
    "dynamicRange",
    "maxChannels",
    "maxBitrate",
];

/// Whether a subtitle codec is text (served as a file, converted) rather than pictures.
pub fn text_subtitle(codec: Option<&str>) -> bool {
    codec.is_some_and(|c| TEXT_SUBTITLES.contains(&c))
}

/// The cheapest way to play one of `files` (the first on a tie), or the requested one.
///
/// `NotFound` when there are no files, the requested file isn't one of them, or a requested
/// audio or subtitle stream isn't in a file.
pub fn decide(
    files: &[MediaFile],
    request: &PlaybackRequest,
    prefs: &Prefs,
    capabilities: &Capabilities,
) -> Result<Decision, NotFound> {
    let files: Vec<&MediaFile> = match request.file_id {
        None => files.iter().collect(),
        Some(id) => files.iter().filter(|f| f.id == id).collect(),
    };
    if files.is_empty() {
        return Err(NotFound);
    }
    let mut best: Option<Decision> = None;
    for file in files {
        let d = decide_file(file, request, prefs, capabilities)?;
        if best
            .as_ref()
            .is_none_or(|b| d.method.cost() < b.method.cost())
        {
            best = Some(d);
        }
    }
    Ok(best.expect("at least one file"))
}

struct Context<'a> {
    device: &'a Device,
    capabilities: &'a Capabilities,
    file: &'a MediaFile,
    request: &'a PlaybackRequest,
}

fn decide_file(
    file: &MediaFile,
    request: &PlaybackRequest,
    prefs: &Prefs,
    capabilities: &Capabilities,
) -> Result<Decision, NotFound> {
    let audio = audio(&file.streams, request.audio_stream, prefs)?;
    let subtitle = subtitle(&file.streams, request.subtitle_stream, audio, prefs)?;
    let video = MediaStream::main_video(&file.streams);
    let context = Context {
        device: &request.device,
        capabilities,
        file,
        request,
    };
    Ok(decide_tracks(&context, video, audio, subtitle))
}

fn codec(s: &MediaStream) -> &str {
    s.codec.as_deref().unwrap_or("")
}

fn decide_tracks(
    context: &Context,
    video: Option<&MediaStream>,
    audio: Option<&MediaStream>,
    subtitle: Option<&MediaStream>,
) -> Decision {
    let Context {
        device,
        file,
        request,
        ..
    } = context;
    let video_reasons = unsupported(device, video);
    let audio_reasons = unsupported(device, audio);
    let bitrate_reasons = over_bitrate(file.bit_rate, request.max_bitrate);
    // Too much bitrate is the video's problem, or the audio's in a file without video.
    let (video_ok, audio_ok) = if bitrate_reasons.is_empty() {
        (video_reasons.is_empty(), audio_reasons.is_empty())
    } else if video.is_some() {
        (false, audio_reasons.is_empty())
    } else {
        (true, false)
    };

    let (sub, sub_reasons) = deliver_subtitle(context, subtitle, video.is_some());
    let video_ok = video_ok && !matches!(&sub, Some(s) if s.delivery == Delivery::Burn);
    let reasons: Vec<String> =
        [video_reasons, audio_reasons, bitrate_reasons, sub_reasons].concat();
    let container = container(file);
    let codecs: Vec<&str> = [video, audio].into_iter().flatten().map(codec).collect();

    if video_ok && audio_ok && direct_play(device, container, &codecs) {
        Decision {
            method: Method::Direct,
            file_id: file.id,
            container: container.map(String::from),
            video: video.map(copied),
            audio: audio.map(copied),
            subtitle: sub,
            max_bitrate: request.max_bitrate,
            reasons,
        }
    } else if video_ok && audio_ok {
        let name = container
            .or(file.container.as_deref())
            .unwrap_or("an unknown container");
        let not_direct = format!(
            "{name} with {} is not a direct play option",
            codecs.join(" + ")
        );
        let mut reasons = reasons;
        reasons.push(not_direct);
        stream(context, (video, true), (audio, true), sub, reasons)
    } else {
        stream(context, (video, video_ok), (audio, audio_ok), sub, reasons)
    }
}

// Remux or transcode into HLS: copy what the segments can carry, transcode the rest.
fn stream(
    context: &Context,
    (video, video_ok): (Option<&MediaStream>, bool),
    (audio, audio_ok): (Option<&MediaStream>, bool),
    sub: Option<Subtitle>,
    mut reasons: Vec<String>,
) -> Decision {
    let unplayable = Decision {
        method: Method::Unplayable,
        file_id: context.file.id,
        container: None,
        video: None,
        audio: None,
        subtitle: sub,
        max_bitrate: context.request.max_bitrate,
        reasons: vec![],
    };
    let streaming = match &context.device.streaming {
        Some(s) if !s.segments.is_empty() => s,
        _ => {
            reasons.push("the device does not accept streaming".into());
            return Decision {
                reasons,
                ..unplayable
            };
        }
    };
    let (v, v_reasons) = stream_track(context, streaming, video, video_ok, VIDEO_TARGETS);
    let (a, a_reasons) = stream_track(context, streaming, audio, audio_ok, AUDIO_TARGETS);
    reasons.extend(v_reasons);
    reasons.extend(a_reasons);

    if (video.is_some() && v.is_none()) || (audio.is_some() && a.is_none()) {
        return Decision {
            video: v,
            audio: a,
            reasons,
            ..unplayable
        };
    }
    // Converting only the audio next to copied video is cheap, so it's still a remux.
    let reencode = match &v {
        Some(v) => !v.copy,
        None => a.as_ref().is_some_and(|a| !a.copy),
    };
    let segments = if streaming.segments.iter().any(|s| s == "fmp4") {
        "fmp4"
    } else {
        "ts"
    };
    Decision {
        method: if reencode {
            Method::Transcode
        } else {
            Method::Remux
        },
        container: Some(segments.into()),
        video: v,
        audio: a,
        reasons,
        ..unplayable
    }
}

// Copied if the device takes the stream as it is, in segments it accepts; else encoded to the
// first codec it takes that the server can encode.
fn stream_track(
    context: &Context,
    streaming: &Streaming,
    stream: Option<&MediaStream>,
    ok: bool,
    targets: &[&str],
) -> (Option<Track>, Vec<String>) {
    let Some(s) = stream else {
        return (None, vec![]);
    };
    if ok && streaming.codecs.iter().any(|c| c == codec(s)) && carries(streaming, codec(s)) {
        return (Some(copied(s)), vec![]);
    }
    let mut reasons = vec![];
    if ok {
        reasons.push(format!(
            "{} {} is not accepted when streaming",
            s.stream_type.as_str(),
            codec(s)
        ));
    }
    let target = streaming.codecs.iter().find(|c| {
        targets.contains(&c.as_str())
            && context.capabilities.encoders.contains(c.as_str())
            && carries(streaming, c)
    });
    match target {
        None => {
            reasons.push(format!(
                "no {} codec the device accepts that the server can encode",
                s.stream_type.as_str()
            ));
            (None, reasons)
        }
        Some(c) => {
            let limits = context
                .device
                .codecs
                .get(c)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let target: Map<String, Value> = limits
                .into_iter()
                .filter(|(k, _)| TARGET_LIMITS.contains(&k.as_str()))
                .collect();
            (
                Some(Track {
                    stream_index: s.stream_index,
                    codec: c.clone(),
                    copy: false,
                    target: Some(target),
                }),
                reasons,
            )
        }
    }
}

fn carries(streaming: &Streaming, codec: &str) -> bool {
    streaming.segments.iter().any(|s| s == "fmp4")
        || (streaming.segments.iter().any(|s| s == "ts") && TS_CODECS.contains(&codec))
}

fn deliver_subtitle(
    context: &Context,
    subtitle: Option<&MediaStream>,
    has_video: bool,
) -> (Option<Subtitle>, Vec<String>) {
    let Some(s) = subtitle else {
        return (None, vec![]);
    };
    let device = context.device;
    let default = SubtitlePolicy::default();
    let policy = device.subtitles.as_ref().unwrap_or(&default);
    let text = text_subtitle(s.codec.as_deref());
    let burn_text = text && has_video && policy.burn && burns(policy.burn_text.as_str(), s.complexity);
    let complexity = s.complexity.map(Complexity::as_str).unwrap_or("");

    if device.codecs.contains_key(codec(s)) {
        (
            Some(delivered(s, Delivery::External, s.codec.clone())),
            vec![],
        )
    } else if burn_text && context.capabilities.burns_text {
        (
            Some(delivered(s, Delivery::Burn, None)),
            vec![format!(
                "subtitle {} is {complexity}; burned into the video",
                codec(s)
            )],
        )
    } else {
        let mut reasons = vec![];
        if burn_text {
            reasons.push(format!(
                "subtitle {} is {complexity}, but the server cannot burn text in",
                codec(s)
            ));
        }
        let (sub, more) = convert_subtitle(device, policy, s, text, has_video);
        reasons.extend(more);
        (Some(sub), reasons)
    }
}

fn convert_subtitle(
    device: &Device,
    policy: &SubtitlePolicy,
    s: &MediaStream,
    text: bool,
    has_video: bool,
) -> (Subtitle, Vec<String>) {
    let target = if text && policy.convert {
        TEXT_TARGETS
            .iter()
            .find(|t| device.codecs.contains_key(**t))
    } else {
        None
    };
    if let Some(target) = target {
        (
            delivered(s, Delivery::Convert, Some(target.to_string())),
            vec![],
        )
    } else if !text && has_video && policy.burn {
        (
            delivered(s, Delivery::Burn, None),
            vec![format!("subtitle {} is burned into the video", codec(s))],
        )
    } else {
        (
            delivered(s, Delivery::None, None),
            vec![format!(
                "subtitle {} cannot be shown on this device; playing without it",
                codec(s)
            )],
        )
    }
}

fn delivered(s: &MediaStream, delivery: Delivery, codec: Option<String>) -> Subtitle {
    Subtitle {
        stream_index: s.stream_index,
        delivery,
        codec,
    }
}

// Whether a text track this complex is burned in; an unmeasured one never is.
fn burns(burn_text: &str, complexity: Option<Complexity>) -> bool {
    let Some(complexity) = complexity else {
        return false;
    };
    match burn_text {
        "typeset" => complexity == Complexity::Typeset,
        "styled" => complexity != Complexity::Plain,
        "all" => true,
        _ => false,
    }
}

// Why the device can't decode the stream as it is; [] when it can (or there's no stream).
fn unsupported(device: &Device, stream: Option<&MediaStream>) -> Vec<String> {
    let Some(s) = stream else { return vec![] };
    let what = format!("{} {}", s.stream_type.as_str(), codec(s));
    match device.codecs.get(codec(s)) {
        None => vec![format!("{what} is not supported")],
        Some(limits) => {
            let empty = Map::new();
            let limits = limits.as_object().unwrap_or(&empty);
            limit_reasons(&what, s, limits)
                .into_iter()
                .flatten()
                .collect()
        }
    }
}

fn limit_reasons(what: &str, s: &MediaStream, limits: &Map<String, Value>) -> Vec<Option<String>> {
    let int = |key: &str| limits.get(key).and_then(Value::as_i64);
    let mut reasons = vec![
        profile_reason(what, s.profile.as_deref(), limits.get("profiles")),
        over_value(s.bit_rate, int("maxBitrate")).then(|| {
            format!(
                "{what} bitrate {} is over {}",
                mbps(s.bit_rate.unwrap()),
                mbps(int("maxBitrate").unwrap())
            )
        }),
    ];
    match s.stream_type {
        StreamType::Video => {
            reasons.push(over(what, "level", s.level, int("maxLevel")));
            reasons.push(
                (limits.get("interlaced") == Some(&Value::Bool(false))
                    && !matches!(s.field_order, None | Some(FieldOrder::Progressive)))
                .then(|| {
                    format!(
                        "{what} is interlaced ({})",
                        s.field_order.map(FieldOrder::as_str).unwrap_or("")
                    )
                }),
            );
            reasons.push(over(what, "bit depth", s.bit_depth, int("maxBitDepth")));
            reasons.push(over(what, "width", s.width, int("maxWidth")));
            reasons.push(over(what, "height", s.height, int("maxHeight")));
            let max_rate = limits.get("maxFrameRate");
            reasons.push(match (max_rate.and_then(Value::as_f64), s.frame_rate) {
                (Some(max), Some(rate)) if rate > max * 1.001 => Some(format!(
                    "{what} frame rate {} is over {}",
                    elixir_float(rate),
                    max_rate.unwrap()
                )),
                _ => None,
            });
            reasons.push(match (limits.get("dynamicRange"), s.dynamic_range) {
                (Some(Value::Array(ranges)), Some(range)) => {
                    let names: Vec<String> = ranges
                        .iter()
                        .filter_map(|r| r.as_str().map(String::from))
                        .collect();
                    (!shows(&names, range))
                        .then(|| format!("{what} {} cannot be displayed", range.as_str()))
                }
                _ => None,
            });
        }
        StreamType::Audio => {
            reasons.push(over(what, "channels", s.channels, int("maxChannels")));
            reasons.push(over(
                what,
                "sample rate",
                s.sample_rate,
                int("maxSampleRate"),
            ));
        }
        _ => {}
    }
    reasons
}

fn profile_reason(what: &str, profile: Option<&str>, profiles: Option<&Value>) -> Option<String> {
    let profile = profile?;
    let profiles = profiles?.as_array()?;
    let wanted: Vec<String> = profiles
        .iter()
        .filter_map(Value::as_str)
        .map(|p| p.trim().to_lowercase())
        .collect();
    (!wanted.contains(&profile.to_lowercase()))
        .then(|| format!("{what} profile {profile} is not supported"))
}

fn over(what: &str, property: &str, value: Option<i64>, max: Option<i64>) -> Option<String> {
    over_value(value, max).then(|| {
        format!(
            "{what} {property} {} is over {}",
            value.unwrap(),
            max.unwrap()
        )
    })
}

fn over_value(value: Option<i64>, max: Option<i64>) -> bool {
    matches!((value, max), (Some(v), Some(m)) if v > m)
}

/// Whether a device that displays `displayable` (its `dynamicRange` limit, named as the API
/// does: HDR10, SDR ...) shows a stream of this range. Dolby Vision with a fallback base layer
/// also shows on a device that displays the base layer's range.
pub fn shows(displayable: &[String], range: DynamicRange) -> bool {
    let names: Vec<String> = displayable.iter().map(|n| n.to_lowercase()).collect();
    names.iter().any(|n| n == range.as_str())
        || base_layer(range).is_some_and(|b| names.iter().any(|n| n == b))
}

fn base_layer(range: DynamicRange) -> Option<&'static str> {
    match range {
        DynamicRange::DolbyVisionHdr10 => Some("hdr10"),
        DynamicRange::DolbyVisionHlg => Some("hlg"),
        DynamicRange::DolbyVisionSdr => Some("sdr"),
        _ => None,
    }
}

fn over_bitrate(bit_rate: Option<i64>, max: Option<i64>) -> Vec<String> {
    if over_value(bit_rate, max) {
        vec![format!(
            "bitrate {} is over the {} allowed",
            mbps(bit_rate.unwrap()),
            mbps(max.unwrap())
        )]
    } else {
        vec![]
    }
}

fn direct_play(device: &Device, container: Option<&str>, codecs: &[&str]) -> bool {
    let Some(container) = container else {
        return false;
    };
    device.direct_play.iter().any(|option| {
        option.container.as_str() == container && codecs.iter().all(|c| option.codecs.iter().any(|o| o == c))
    })
}

/// FFmpeg's demuxer name to the container a device knows; the matroska and mp4 families are told
/// apart by extension. None for one no device plays directly.
pub fn container(file: &MediaFile) -> Option<&'static str> {
    let extension = std::path::Path::new(&file.path)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default();
    match file.container.as_deref() {
        Some("matroska,webm") => Some(if extension == ".webm" { "webm" } else { "mkv" }),
        Some("mov,mp4,m4a,3gp,3g2,mj2") => Some(if extension == ".mov" { "mov" } else { "mp4" }),
        Some("mpegts") => Some("ts"),
        Some("avi") => Some("avi"),
        _ => None,
    }
}

// The requested audio stream, else the preferred language's, else the file's default.
fn audio<'a>(
    streams: &'a [MediaStream],
    index: Option<i64>,
    prefs: &Prefs,
) -> Result<Option<&'a MediaStream>, NotFound> {
    match index {
        None => Ok(track_picker::audio(streams, prefs).or_else(|| {
            let audio: Vec<&MediaStream> = streams
                .iter()
                .filter(|s| s.stream_type == StreamType::Audio)
                .collect();
            track_picker::default_or_first(&audio)
        })),
        Some(i) => by_index(streams, i, StreamType::Audio).map(Some),
    }
}

fn subtitle<'a>(
    streams: &'a [MediaStream],
    index: Option<i64>,
    audio: Option<&MediaStream>,
    prefs: &Prefs,
) -> Result<Option<&'a MediaStream>, NotFound> {
    match index {
        None => Ok(track_picker::subtitle(streams, audio, prefs)),
        Some(-1) => Ok(None),
        Some(i) => by_index(streams, i, StreamType::Subtitle).map(Some),
    }
}

fn by_index(
    streams: &[MediaStream],
    index: i64,
    kind: StreamType,
) -> Result<&MediaStream, NotFound> {
    streams
        .iter()
        .find(|s| s.stream_index == index && s.stream_type == kind)
        .ok_or(NotFound)
}

fn copied(s: &MediaStream) -> Track {
    Track {
        stream_index: s.stream_index,
        codec: codec(s).to_string(),
        copy: true,
        target: None,
    }
}

fn mbps(bits_per_second: i64) -> String {
    format!("{:.1} Mb/s", bits_per_second as f64 / 1_000_000.0)
}

/// A float as Elixir's `to_string` writes it: shortest form, always with a decimal point.
fn elixir_float(x: f64) -> String {
    let s = format!("{x}");
    if s.contains('.') || s.contains('e') {
        s
    } else {
        format!("{s}.0")
    }
}

#[cfg(test)]
pub(crate) mod tests;
