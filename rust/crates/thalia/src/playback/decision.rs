//! How one file plays on one device (Thalia.Playback.Decision, Track, Subtitle), made by
//! [`super::decider`].

use serde_json::{Map, Value};

/// Methods in order of cost:
///
///   * `Direct` - the file as stored
///   * `Remux` - the video copied into HLS segments; the audio may still be converted
///   * `Transcode` - the video re-encoded (or, for a file without video, the audio)
///   * `Unplayable` - nothing the device can play; `reasons` says why
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Method {
    Direct,
    Remux,
    Transcode,
    Unplayable,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Direct => "direct",
            Method::Remux => "remux",
            Method::Transcode => "transcode",
            Method::Unplayable => "unplayable",
        }
    }

    /// `@cost`: direct 0, remux 1, transcode 2, unplayable 3.
    pub fn cost(self) -> u8 {
        self as u8
    }
}

/// A video or audio track of a [`Decision`], as the device receives it.
///
///   * `codec` - what the device gets: the stream's own codec when copied, the target when
///     encoded
///   * `target` - for an encoded track, the device's limits on what the server encodes: its
///     codec limits less those that only matter for deciding (profiles, frame rate, interlacing,
///     sample rate). None when copied.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub stream_index: i64,
    pub codec: String,
    pub copy: bool,
    pub target: Option<Map<String, Value>>,
}

impl Track {
    /// A limit of the target as an integer (`maxWidth` ...); None when there's none.
    pub fn limit(&self, key: &str) -> Option<i64> {
        self.target.as_ref()?.get(key)?.as_i64()
    }
}

/// How a subtitle reaches the device.
///
///   * `External` - served as its own file in its own format; the device renders it
///   * `Convert` - a text subtitle converted to `codec`, a format the device renders
///   * `Burn` - painted into the video, which is transcoded for it
///   * `None` - can't be shown on this device; the video plays without it
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    External,
    Convert,
    Burn,
    None,
}

impl Delivery {
    pub fn as_str(self) -> &'static str {
        match self {
            Delivery::External => "external",
            Delivery::Convert => "convert",
            Delivery::Burn => "burn",
            Delivery::None => "none",
        }
    }
}

/// The subtitle of a [`Decision`], and how it reaches the device. `codec` is the FFmpeg name of
/// what the device gets; None for `Burn` and `None`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subtitle {
    pub stream_index: i64,
    pub delivery: Delivery,
    pub codec: Option<String>,
}

/// How one file plays on one device.
///
///   * `container` - for direct play, the file's container (mkv, mp4 ...); when streamed, the
///     HLS segment format (fmp4, ts); None when unplayable
///   * `video`, `audio` - None when the file has none, or it can't be delivered
///   * `subtitle` - None when none was asked for or preferred
///   * `max_bitrate` - the most the whole stream may take, in bits/s; None for no limit
///   * `reasons` - why it isn't direct play, cheapest problem first; for direct play, only what
///     it plays without (a subtitle it can't show)
#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    pub method: Method,
    pub file_id: i64,
    pub container: Option<String>,
    pub video: Option<Track>,
    pub audio: Option<Track>,
    pub subtitle: Option<Subtitle>,
    pub max_bitrate: Option<i64>,
    pub reasons: Vec<String>,
}

impl Decision {
    /// The HLS segment format of a remux or transcode: fmp4 unless ts.
    pub fn segments(&self) -> crate::transcode::segmenting::Segments {
        if self.container.as_deref() == Some("ts") {
            crate::transcode::segmenting::Segments::Ts
        } else {
            crate::transcode::segmenting::Segments::Fmp4
        }
    }

    /// One line for the log: the method, container, each track and what happens to it, and the
    /// bitrate limit. Playback logs the reasons beside it.
    pub fn describe(&self) -> String {
        let method = match &self.container {
            Some(c) => format!("{} as {c}", self.method.as_str()),
            None => self.method.as_str().to_string(),
        };
        let bitrate = match self.max_bitrate {
            Some(b) => format!("{} Mb/s", round1(b as f64 / 1_000_000.0)),
            None => "none".into(),
        };
        [
            method,
            format!("video {}", describe_track(self.video.as_ref())),
            format!("audio {}", describe_track(self.audio.as_ref())),
            format!("subtitle {}", describe_subtitle(self.subtitle.as_ref())),
            format!("max bitrate {bitrate}"),
        ]
        .join(", ")
    }
}

fn describe_track(track: Option<&Track>) -> String {
    match track {
        None => "none".into(),
        Some(t) if t.copy => format!("{} copied ({})", t.stream_index, t.codec),
        Some(t) => format!(
            "{} encoded to {} within {}",
            t.stream_index,
            t.codec,
            Value::Object(t.target.clone().unwrap_or_default())
        ),
    }
}

fn describe_subtitle(subtitle: Option<&Subtitle>) -> String {
    match subtitle {
        None => "none".into(),
        Some(s) => format!(
            "{} {}{}",
            s.stream_index,
            s.delivery.as_str(),
            s.codec
                .as_ref()
                .map(|c| format!(" as {c}"))
                .unwrap_or_default()
        ),
    }
}

/// `Float.round(x, 1)` as Elixir prints it: always with a decimal.
fn round1(x: f64) -> String {
    format!("{:.1}", (x * 10.0).round() / 10.0)
}
