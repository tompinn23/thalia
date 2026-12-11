//! What a device can play and a request to play an item on it: the API's `Device` and
//! `PlaybackRequest`.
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

use std::fmt;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::validation::FieldErrors;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Container {
    Mkv,
    Mp4,
    Webm,
    Mov,
    Ts,
    Avi,
}

impl Container {
    pub fn as_str(self) -> &'static str {
        match self {
            Container::Mkv => "mkv",
            Container::Mp4 => "mp4",
            Container::Webm => "webm",
            Container::Mov => "mov",
            Container::Ts => "ts",
            Container::Avi => "avi",
        }
    }
}

/// A container the device opens as a plain file, with the codecs it plays inside it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct DirectPlayOption {
    pub container: Container,
    pub codecs: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Hls,
}

/// What the device takes when the server remuxes or transcodes. `codecs` are in order of
/// preference: a transcode encodes to the first one the server can. HEVC needs fmp4 segments.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Streaming {
    pub protocol: Protocol,
    /// fmp4, ts.
    pub segments: Vec<String>,
    pub codecs: Vec<String>,
}

/// How much of the text subtitles' styling the device would lose, above which the server burns
/// them in (with `burn`). Ordered from least to most burning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BurnText {
    #[default]
    None,
    Typeset,
    Styled,
    All,
}

impl BurnText {
    pub fn as_str(self) -> &'static str {
        match self {
            BurnText::None => "none",
            BurnText::Typeset => "typeset",
            BurnText::Styled => "styled",
            BurnText::All => "all",
        }
    }
}

impl fmt::Display for BurnText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What the server may do with subtitles the device can't render itself: `convert` text
/// subtitles to a format in `codecs`, `burn` image subtitles into the video (forces a transcode),
/// and with `burn`, also burn text subtitles at `burn_text` complexity or above.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SubtitlePolicy {
    pub convert: bool,
    pub burn: bool,
    pub burn_text: BurnText,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    #[serde(default)]
    pub name: Option<String>,
    /// Codec name to its limits (a JSON object, keyed by the spec's names).
    pub codecs: Map<String, Value>,
    #[serde(default)]
    pub direct_play: Vec<DirectPlayOption>,
    #[serde(default)]
    pub streaming: Option<Streaming>,
    #[serde(default)]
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
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackRequest {
    #[serde(default)]
    pub file_id: Option<i64>,
    #[serde(default)]
    pub audio_stream: Option<i64>,
    #[serde(default)]
    pub subtitle_stream: Option<i64>,
    #[serde(default)]
    pub start_ms: Option<i64>,
    #[serde(default)]
    pub max_bitrate: Option<i64>,
    #[serde(default = "yes")]
    pub media_tokens: bool,
    pub device: Device,
}

fn yes() -> bool {
    true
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
    fn validate(&self, errors: &mut FieldErrors) {
        for (codec, limits) in &self.codecs {
            let Value::Object(limits) = limits else {
                errors.add(
                    "device.codecs",
                    format!(
                        "{codec}'s limits must be a map of {}",
                        CODEC_LIMITS.join(", ")
                    ),
                );
                continue;
            };
            for (key, value) in limits {
                if let Some(message) = limit_error(key, value) {
                    errors.add("device.codecs", format!("{codec} {key} {message}"));
                }
            }
        }
        if let Some(streaming) = &self.streaming {
            errors.check(
                streaming.segments.iter().all(|s| s == "fmp4" || s == "ts"),
                "device.streaming.segments",
                "must be a list of fmp4, ts",
            );
        }

        // Every codec in direct_play and streaming must be a key of codecs.
        if errors.is_empty() {
            let used = self
                .direct_play
                .iter()
                .flat_map(|o| &o.codecs)
                .chain(self.streaming.iter().flat_map(|s| &s.codecs));
            let mut missing: Vec<&str> = vec![];
            for c in used {
                if !self.codecs.contains_key(c) && !missing.contains(&c.as_str()) {
                    missing.push(c);
                }
            }
            if !missing.is_empty() {
                errors.add("device.codecs", format!("must list {}", missing.join(", ")));
            }
        }
    }
}

impl PlaybackRequest {
    /// Checks the values the shape can't: ranges, and that the device is consistent with itself.
    pub fn validate(&self) -> Result<(), FieldErrors> {
        let mut errors = FieldErrors::new();
        errors.check(
            self.start_ms.is_none_or(|n| n >= 0),
            "start_ms",
            "must be at least 0",
        );
        errors.check(
            self.max_bitrate.is_none_or(|n| n > 0),
            "max_bitrate",
            "must be greater than 0",
        );
        errors.check(
            self.subtitle_stream.is_none_or(|n| n >= -1),
            "subtitle_stream",
            "must be at least -1",
        );
        self.device.validate(&mut errors);
        errors.into_result()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn request(body: Value) -> Result<PlaybackRequest, FieldErrors> {
        let request: PlaybackRequest = serde_json::from_value(body).expect("well-formed");
        request.validate()?;
        Ok(request)
    }

    fn codecs(codecs: Value) -> Result<PlaybackRequest, FieldErrors> {
        request(json!({"device": {"codecs": codecs}}))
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
            let messages = err.get("device.codecs");
            assert_eq!(messages.len(), 1, "{limits}");
            assert!(messages[0].starts_with("h264 "), "{limits}");
        }
        assert!(codecs(json!({"h264": 1})).is_err());
    }

    #[test]
    fn codecs_used_must_be_listed() {
        let err = request(json!({"device": {
            "codecs": {"h264": {}},
            "directPlay": [{"container": "mp4", "codecs": ["h264", "aac"]}]
        }}))
        .unwrap_err();
        assert_eq!(err.get("device.codecs"), ["must list aac"]);
        let ok = request(json!({"device": {
            "codecs": {"h264": {}, "aac": {}},
            "directPlay": [{"container": "mp4", "codecs": ["h264", "aac"]}],
            "streaming": {"protocol": "hls", "segments": ["fmp4"], "codecs": ["h264"]},
            "subtitles": {"convert": true, "burn": true, "burnText": "typeset"}
        }, "startMs": 1000}))
        .unwrap();
        assert!(ok.media_tokens);
        assert_eq!(ok.device.subtitles.unwrap().burn_text, BurnText::Typeset);
        assert_eq!(ok.start_ms, Some(1000));
    }

    #[test]
    fn ranges_and_closed_sets_are_checked() {
        let body = |extra: Value| {
            let mut body = json!({"device": {"codecs": {}}});
            body.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            body
        };
        let err = request(body(
            json!({"startMs": -1, "maxBitrate": 0, "subtitleStream": -2}),
        ))
        .unwrap_err();
        assert!(err.has("start_ms") && err.has("max_bitrate") && err.has("subtitle_stream"));
        let bad_container = json!({"device": {"codecs": {"h264": {}},
            "directPlay": [{"container": "flv", "codecs": ["h264"]}]}});
        assert!(serde_json::from_value::<PlaybackRequest>(bad_container).is_err());
        let err = request(json!({"device": {"codecs": {},
            "streaming": {"protocol": "hls", "segments": ["dash"], "codecs": []}}}))
        .unwrap_err();
        assert!(err.has("device.streaming.segments"));
    }
}
