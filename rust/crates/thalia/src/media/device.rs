//! What a device can play (Thalia.Media.Device, Device.DirectPlayOption, Device.Streaming,
//! Device.Subtitles) and a request to play an item on it (Thalia.Media.PlaybackRequest): the
//! API's `Device` and `PlaybackRequest`, cast and validated from params (snake_case keys) as the
//! Ecto embedded schemas did, with the same per-field messages.
//!
//! The device is strict: a codec or container it doesn't list is unsupported, never assumed to
//! work (a forgotten codec costs a transcode, not a black screen).
//!
//!   * `codecs` - the codecs it decodes, keyed by FFmpeg name, each with optional limits keyed
//!     by the spec's `Codec` names: `{"h264": {"profiles": ["main", "high"], "maxLevel": 52}}`.
//!     `{}` means "supported, no limits".
//!   * `direct_play` - containers it opens as plain files, with the codecs it plays inside each
//!   * `streaming` - what it takes when the server remuxes or transcodes; None for direct play only
//!   * `subtitles` - what the server may do with subtitles the device can't render itself
//!
//! Every codec `direct_play` and `streaming` name must be in `codecs`.

use serde_json::{Map, Value, json};

use crate::error::{ApiError, ApiResult};

/// A container the device opens as a plain file, with the codecs it plays inside it.
#[derive(Clone, Debug, PartialEq)]
pub struct DirectPlayOption {
    /// mkv, mp4, webm, mov, ts, avi.
    pub container: String,
    pub codecs: Vec<String>,
}

/// What the device takes when the server remuxes or transcodes. `codecs` are in order of
/// preference: a transcode encodes to the first one the server can. HEVC needs fmp4 segments.
#[derive(Clone, Debug, PartialEq)]
pub struct Streaming {
    /// hls.
    pub protocol: String,
    /// fmp4, ts.
    pub segments: Vec<String>,
    pub codecs: Vec<String>,
}

/// What the server may do with subtitles the device can't render itself: `convert` text
/// subtitles to a format in `codecs`, `burn` image subtitles into the video (forces a transcode),
/// and with `burn`, also burn text subtitles at `burn_text` complexity or above.
#[derive(Clone, Debug, PartialEq)]
pub struct SubtitlePolicy {
    pub convert: bool,
    pub burn: bool,
    /// none, typeset, styled, all.
    pub burn_text: String,
}

impl Default for SubtitlePolicy {
    fn default() -> Self {
        SubtitlePolicy {
            convert: false,
            burn: false,
            burn_text: "none".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: Option<String>,
    /// Codec name to its limits (a JSON object, keyed by the spec's names).
    pub codecs: Map<String, Value>,
    pub direct_play: Vec<DirectPlayOption>,
    pub streaming: Option<Streaming>,
    pub subtitles: Option<SubtitlePolicy>,
}

/// Asking how to play an item: everything but `device` is optional; the server picks the file
/// and tracks when they're left out.
///
///   * `file_id` - which version, default the one needing the least work
///   * `audio_stream` - a stream index; default from the user's preferences
///   * `subtitle_stream` - a stream index, or -1 for none; default from preferences
///   * `start_ms` - where to start (a transcode starts there)
///   * `max_bitrate` - bits/s the connection allows right now
///   * `media_tokens` - whether the answer's URLs carry a media token (`?t=`): true, unless the
///     client authenticates every request itself
#[derive(Clone, Debug, PartialEq)]
pub struct PlaybackRequest {
    pub file_id: Option<i64>,
    pub audio_stream: Option<i64>,
    pub subtitle_stream: Option<i64>,
    pub start_ms: Option<i64>,
    pub max_bitrate: Option<i64>,
    pub media_tokens: bool,
    pub device: Device,
}

const POSITIVE_INTEGERS: &[&str] = &[
    "maxLevel",
    "maxBitDepth",
    "maxWidth",
    "maxHeight",
    "maxChannels",
    "maxSampleRate",
    "maxBitrate",
];
const CODEC_LIMITS: &[&str] = &[
    "maxLevel",
    "maxBitDepth",
    "maxWidth",
    "maxHeight",
    "maxChannels",
    "maxSampleRate",
    "maxBitrate",
    "profiles",
    "dynamicRange",
    "maxFrameRate",
    "interlaced",
];
const DYNAMIC_RANGES: &[&str] = &[
    "SDR",
    "HDR10",
    "HLG",
    "DOLBY_VISION",
    "DOLBY_VISION_HDR10",
    "DOLBY_VISION_HLG",
    "DOLBY_VISION_SDR",
];

/// Errors by field, as Ecto's `traverse_errors` nests them.
#[derive(Default)]
struct Errors(Map<String, Value>);

impl Errors {
    fn add(&mut self, field: &str, message: impl Into<String>) {
        let entry = self
            .0
            .entry(field.to_string())
            .or_insert_with(|| Value::Array(vec![]));
        if let Value::Array(list) = entry {
            list.push(Value::String(message.into()));
        }
    }
    fn nest(&mut self, field: &str, value: Value) {
        self.0.insert(field.to_string(), value);
    }
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Ecto's `:integer` cast: an integer, or text of one.
fn cast_int(v: &Value) -> Result<Option<i64>, ()> {
    match v {
        Value::Null => Ok(None),
        Value::Number(n) => n.as_i64().map(Some).ok_or(()),
        Value::String(s) => s.trim().parse::<i64>().map(Some).map_err(|_| ()),
        _ => Err(()),
    }
}

fn cast_bool(v: &Value) -> Result<Option<bool>, ()> {
    match v {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(*b)),
        Value::String(s) if s == "true" || s == "1" => Ok(Some(true)),
        Value::String(s) if s == "false" || s == "0" => Ok(Some(false)),
        _ => Err(()),
    }
}

/// `{:array, :string}`.
fn cast_strings(v: &Value) -> Result<Option<Vec<String>>, ()> {
    match v {
        Value::Null => Ok(None),
        Value::Array(list) => list
            .iter()
            .map(|x| x.as_str().map(String::from).ok_or(()))
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        _ => Err(()),
    }
}

fn cast_enum(v: &Value, values: &[&str]) -> Result<Option<String>, ()> {
    match v {
        Value::Null => Ok(None),
        Value::String(s) if values.contains(&s.as_str()) => Ok(Some(s.clone())),
        _ => Err(()),
    }
}

fn int_field(params: &Map<String, Value>, field: &str, errors: &mut Errors) -> Option<i64> {
    match params.get(field).map(cast_int) {
        None => None,
        Some(Ok(v)) => v,
        Some(Err(())) => {
            errors.add(field, "is invalid");
            None
        }
    }
}

/// Why a codec limit is invalid; None when it's fine. Leaving a limit out means no limit, so an
/// empty list (which would allow nothing) is refused.
fn limit_error(key: &str, value: &Value) -> Option<String> {
    if POSITIVE_INTEGERS.contains(&key) {
        return (!value.as_i64().is_some_and(|n| n > 0))
            .then(|| "must be a positive integer".into());
    }
    match key {
        "maxFrameRate" => (!matches!(value.as_f64(), Some(n) if n > 0.0))
            .then(|| "must be a positive number".into()),
        "interlaced" => (!value.is_boolean()).then(|| "must be true or false".into()),
        "profiles" => {
            let ok =
                matches!(value, Value::Array(l) if !l.is_empty() && l.iter().all(Value::is_string));
            (!ok).then(|| {
                "must be a non-empty list of profile names; leave it out for no limit".into()
            })
        }
        "dynamicRange" => {
            let ok = matches!(value, Value::Array(l) if !l.is_empty()
                && l.iter().all(|x| x.as_str().is_some_and(|s| DYNAMIC_RANGES.contains(&s))));
            (!ok).then(|| {
                format!(
                    "must be a non-empty list of {}; leave it out for no limit",
                    DYNAMIC_RANGES.join(", ")
                )
            })
        }
        _ => Some(format!(
            "is not a codec limit ({})",
            CODEC_LIMITS.join(", ")
        )),
    }
}

impl Device {
    /// Casts and validates a device from params; the errors by field when it isn't valid.
    fn cast(params: &Value) -> Result<Device, Value> {
        let mut errors = Errors::default();
        let empty = Map::new();
        let params = match params {
            Value::Object(m) => m,
            _ => return Err(json!({})),
        };
        let name = match params.get("name") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if s.trim().is_empty() => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => {
                errors.add("name", "is invalid");
                None
            }
        };
        let codecs = match params.get("codecs") {
            None | Some(Value::Null) => {
                errors.add("codecs", "can't be blank");
                Map::new()
            }
            Some(Value::Object(m)) => {
                for (codec, limits) in m {
                    match limits {
                        Value::Object(limits) => {
                            for (key, value) in limits {
                                if let Some(message) = limit_error(key, value) {
                                    errors.add("codecs", format!("{codec} {key} {message}"));
                                }
                            }
                        }
                        _ => errors.add(
                            "codecs",
                            format!(
                                "{codec}'s limits must be a map of {}",
                                CODEC_LIMITS.join(", ")
                            ),
                        ),
                    }
                }
                m.clone()
            }
            Some(_) => {
                errors.add("codecs", "is invalid");
                Map::new()
            }
        };

        let mut direct_play = vec![];
        match params.get("direct_play") {
            None | Some(Value::Null) => {}
            Some(Value::Array(options)) => {
                let mut nested = vec![];
                let mut any = false;
                for option in options {
                    let o = option.as_object().unwrap_or(&empty);
                    let mut e = Errors::default();
                    let container = match o
                        .get("container")
                        .map(|v| cast_enum(v, &["mkv", "mp4", "webm", "mov", "ts", "avi"]))
                    {
                        None | Some(Ok(None)) => {
                            e.add("container", "can't be blank");
                            None
                        }
                        Some(Ok(v)) => v,
                        Some(Err(())) => {
                            e.add("container", "is invalid");
                            None
                        }
                    };
                    let codecs = match o.get("codecs").map(cast_strings) {
                        None | Some(Ok(None)) => {
                            e.add("codecs", "can't be blank");
                            None
                        }
                        Some(Ok(v)) => v,
                        Some(Err(())) => {
                            e.add("codecs", "is invalid");
                            None
                        }
                    };
                    any |= !e.is_empty();
                    nested.push(Value::Object(e.0));
                    if let (Some(container), Some(codecs)) = (container, codecs) {
                        direct_play.push(DirectPlayOption { container, codecs });
                    }
                }
                if any {
                    errors.nest("direct_play", Value::Array(nested));
                }
            }
            Some(_) => errors.add("direct_play", "is invalid"),
        }

        let streaming = match params.get("streaming") {
            None | Some(Value::Null) => None,
            Some(Value::Object(o)) => {
                let mut e = Errors::default();
                let protocol = match o.get("protocol").map(|v| cast_enum(v, &["hls"])) {
                    None | Some(Ok(None)) => {
                        e.add("protocol", "can't be blank");
                        None
                    }
                    Some(Ok(v)) => v,
                    Some(Err(())) => {
                        e.add("protocol", "is invalid");
                        None
                    }
                };
                let segments = match o.get("segments").map(cast_strings) {
                    None | Some(Ok(None)) => {
                        e.add("segments", "can't be blank");
                        None
                    }
                    Some(Ok(Some(list))) if list.iter().all(|s| s == "fmp4" || s == "ts") => {
                        Some(list)
                    }
                    Some(_) => {
                        e.add("segments", "is invalid");
                        None
                    }
                };
                let codecs = match o.get("codecs").map(cast_strings) {
                    None | Some(Ok(None)) => {
                        e.add("codecs", "can't be blank");
                        None
                    }
                    Some(Ok(v)) => v,
                    Some(Err(())) => {
                        e.add("codecs", "is invalid");
                        None
                    }
                };
                if !e.is_empty() {
                    errors.nest("streaming", Value::Object(e.0));
                }
                match (protocol, segments, codecs) {
                    (Some(protocol), Some(segments), Some(codecs)) => Some(Streaming {
                        protocol,
                        segments,
                        codecs,
                    }),
                    _ => None,
                }
            }
            Some(_) => {
                errors.add("streaming", "is invalid");
                None
            }
        };

        let subtitles = match params.get("subtitles") {
            None | Some(Value::Null) => None,
            Some(Value::Object(o)) => {
                let mut e = Errors::default();
                let mut policy = SubtitlePolicy::default();
                for field in ["convert", "burn"] {
                    match o.get(field).map(cast_bool) {
                        None | Some(Ok(None)) => {}
                        Some(Ok(Some(b))) => {
                            if field == "convert" {
                                policy.convert = b
                            } else {
                                policy.burn = b
                            }
                        }
                        Some(Err(())) => e.add(field, "is invalid"),
                    }
                }
                match o
                    .get("burn_text")
                    .map(|v| cast_enum(v, &["none", "typeset", "styled", "all"]))
                {
                    None | Some(Ok(None)) => {}
                    Some(Ok(Some(v))) => policy.burn_text = v,
                    Some(Err(())) => e.add("burn_text", "is invalid"),
                }
                if !e.is_empty() {
                    errors.nest("subtitles", Value::Object(e.0));
                }
                Some(policy)
            }
            Some(_) => {
                errors.add("subtitles", "is invalid");
                None
            }
        };

        // Every codec in direct_play and streaming must be a key of codecs. Only checked once the
        // rest is valid.
        if errors.is_empty() {
            let mut used: Vec<&String> = direct_play.iter().flat_map(|o| &o.codecs).collect();
            if let Some(s) = &streaming {
                used.extend(&s.codecs);
            }
            let mut missing: Vec<&str> = vec![];
            for c in used {
                if !codecs.contains_key(c) && !missing.contains(&c.as_str()) {
                    missing.push(c);
                }
            }
            if !missing.is_empty() {
                errors.add("codecs", format!("must list {}", missing.join(", ")));
            }
        }

        if errors.is_empty() {
            Ok(Device {
                name,
                codecs,
                direct_play,
                streaming,
                subtitles,
            })
        } else {
            Err(Value::Object(errors.0))
        }
    }
}

impl PlaybackRequest {
    /// Casts and validates params (snake_case keys) into a request; 400 "Invalid request" with
    /// the errors by field (nested for the device) when they aren't valid.
    pub fn new(params: &Value) -> ApiResult<PlaybackRequest> {
        let empty = Map::new();
        let p = params.as_object().unwrap_or(&empty);
        let mut errors = Errors::default();
        let file_id = int_field(p, "file_id", &mut errors);
        let audio_stream = int_field(p, "audio_stream", &mut errors);
        let subtitle_stream = int_field(p, "subtitle_stream", &mut errors);
        let start_ms = int_field(p, "start_ms", &mut errors);
        let max_bitrate = int_field(p, "max_bitrate", &mut errors);
        let media_tokens = match p.get("media_tokens").map(cast_bool) {
            None | Some(Ok(None)) => true,
            Some(Ok(Some(b))) => b,
            Some(Err(())) => {
                errors.add("media_tokens", "is invalid");
                true
            }
        };
        let device = match p.get("device") {
            None | Some(Value::Null) => {
                errors.add("device", "can't be blank");
                None
            }
            Some(d @ Value::Object(_)) => match Device::cast(d) {
                Ok(d) => Some(d),
                Err(e) => {
                    errors.nest("device", e);
                    None
                }
            },
            Some(_) => {
                errors.add("device", "is invalid");
                None
            }
        };
        if matches!(start_ms, Some(n) if n < 0) {
            errors.add("start_ms", "must be greater than or equal to 0");
        }
        if matches!(max_bitrate, Some(n) if n <= 0) {
            errors.add("max_bitrate", "must be greater than 0");
        }
        if matches!(subtitle_stream, Some(n) if n < -1) {
            errors.add("subtitle_stream", "must be greater than or equal to -1");
        }
        match device {
            Some(device) if errors.is_empty() => Ok(PlaybackRequest {
                file_id,
                audio_stream,
                subtitle_stream,
                start_ms,
                max_bitrate,
                media_tokens,
                device,
            }),
            _ => Err(ApiError::bad_request("Invalid request").with_details(errors.0)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codecs(codecs: Value) -> ApiResult<PlaybackRequest> {
        PlaybackRequest::new(&json!({"device": {"codecs": codecs}}))
    }

    #[test]
    fn accepts_well_typed_codec_limits() {
        assert!(
            codecs(json!({
                "h264": {
                    "profiles": ["high"],
                    "maxLevel": 52,
                    "maxFrameRate": 59.94,
                    "interlaced": false,
                    "dynamicRange": ["SDR", "HDR10"]
                },
                "aac": {}
            }))
            .is_ok()
        );
    }

    #[test]
    fn refuses_codec_limits_of_the_wrong_type_empty_lists_and_unknown_names() {
        for limits in [
            json!({"maxWidth": "abc"}),
            json!({"maxWidth": 0}),
            json!({"maxFrameRate": "60"}),
            json!({"interlaced": "no"}),
            json!({"profiles": []}),
            json!({"dynamicRange": ["HDR11"]}),
            json!({"maxSize": 1}),
        ] {
            let err = codecs(json!({ "h264": limits })).unwrap_err();
            let messages = err.details["device"]["codecs"].as_array().unwrap();
            assert_eq!(messages.len(), 1, "{limits}");
            assert!(
                messages[0].as_str().unwrap().starts_with("h264 "),
                "{limits}"
            );
        }
        assert!(codecs(json!({"h264": 1})).is_err());
    }

    #[test]
    fn codecs_used_must_be_listed() {
        let err = PlaybackRequest::new(&json!({"device": {
            "codecs": {"h264": {}},
            "direct_play": [{"container": "mp4", "codecs": ["h264", "aac"]}]
        }}))
        .unwrap_err();
        assert_eq!(err.details["device"]["codecs"], json!(["must list aac"]));
        let ok = PlaybackRequest::new(&json!({"device": {
            "codecs": {"h264": {}, "aac": {}},
            "direct_play": [{"container": "mp4", "codecs": ["h264", "aac"]}],
            "streaming": {"protocol": "hls", "segments": ["fmp4"], "codecs": ["h264"]},
            "subtitles": {"convert": true, "burn": true, "burn_text": "typeset"}
        }, "start_ms": 1000}))
        .unwrap();
        assert!(ok.media_tokens);
        assert_eq!(ok.device.subtitles.unwrap().burn_text, "typeset");
        assert_eq!(ok.start_ms, Some(1000));
    }
}
