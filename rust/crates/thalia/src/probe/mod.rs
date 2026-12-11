//! What a media file contains, for `media_files`: its container, duration, bit rate,
//! [`MediaStream`]s and [`Chapter`]s.
//!
//! [`native`] reads FFmpeg's own values (the only `unsafe` code, over the [`sys`] bindings);
//! this decides what they mean. FFmpeg uses 0 or -99 for "not known" in many fields, and those
//! become None here.
//!
//! Subtitles' `complexity` is left None: it needs the track's events, not its stream
//! parameters, so it's measured when a playback needs it (`subtitles`).
//!
//! FFmpeg runs in this process, on tokio's blocking threads, through [`ProbePool`]. A Rust panic
//! during a call is caught and reported as [`ProbeError::Crashed`]; a crash inside FFmpeg's C
//! code (a segfault on a corrupt file) takes the server down, as the Elixir NIF did.

pub mod matroska;
mod native;
mod sys;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use crate::error::ApiError;
use crate::state::AppState;

// --- results: what gets stored --------------------------------------------------------------------

pub use crate::media::{Chapter, Complexity, DynamicRange, FieldOrder, MediaStream, StreamType};

/// What [`probe`] found: the `media_files` columns `container`, `duration_ms`, `bit_rate`,
/// `streams` and `chapters`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProbeResult {
    pub container: String,
    pub duration_ms: Option<i64>,
    pub bit_rate: Option<i64>,
    pub streams: Vec<MediaStream>,
    pub chapters: Vec<Chapter>,
}

/// Where a stream's keyframes are, in ms of file time, ascending; and the file's duration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyframeTimes {
    pub keyframes_ms: Vec<i64>,
    pub duration_ms: Option<i64>,
}

/// Why FFmpeg couldn't read the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailKind {
    OpenFailed,
    NoStreamInfo,
    ReadFailed,
    NoIndex,
    NoPacket,
    NoCanvas,
    /// A path too long or with a NUL, or a stream index the
    /// file doesn't have.
    Badarg,
    Enomem,
}

impl FailKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FailKind::OpenFailed => "open_failed",
            FailKind::NoStreamInfo => "no_stream_info",
            FailKind::ReadFailed => "read_failed",
            FailKind::NoIndex => "no_index",
            FailKind::NoPacket => "no_packet",
            FailKind::NoCanvas => "no_canvas",
            FailKind::Badarg => "badarg",
            FailKind::Enomem => "enomem",
        }
    }
}

impl From<native::ErrorKind> for FailKind {
    fn from(kind: native::ErrorKind) -> Self {
        use native::ErrorKind as K;
        match kind {
            K::OpenFailed => FailKind::OpenFailed,
            K::NoStreamInfo => FailKind::NoStreamInfo,
            K::ReadFailed => FailKind::ReadFailed,
            K::NoIndex => FailKind::NoIndex,
            K::NoPacket => FailKind::NoPacket,
            K::Badarg => FailKind::Badarg,
            K::Enomem => FailKind::Enomem,
        }
    }
}

/// `{:error, {kind, message}}`, `{:error, :probe_crashed}` or `{:error, :probe_timeout}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProbeError {
    /// FFmpeg's error, with its message.
    Failed { kind: FailKind, message: String },
    /// `probe_crashed`: the worker died during the call.
    Crashed,
    /// `probe_timeout`: no answer within the timeout.
    Timeout,
}

impl ProbeError {
    fn failed(kind: FailKind, message: impl Into<String>) -> Self {
        ProbeError::Failed {
            kind,
            message: message.into(),
        }
    }

    /// open_failed, ..., probe_crashed or probe_timeout.
    pub fn reason(&self) -> &'static str {
        match self {
            ProbeError::Failed { kind, .. } => kind.as_str(),
            ProbeError::Crashed => "probe_crashed",
            ProbeError::Timeout => "probe_timeout",
        }
    }
}

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProbeError::Failed { kind, message } => write!(f, "{}: {message}", kind.as_str()),
            other => f.write_str(other.reason()),
        }
    }
}

impl std::error::Error for ProbeError {}

impl From<ProbeError> for ApiError {
    fn from(e: ProbeError) -> Self {
        match e {
            ProbeError::Failed { kind, message } => ApiError::read_failed(kind.as_str(), &message),
            other => ApiError::probe_failed(other.reason()),
        }
    }
}

// --- interpretation ----------------------------------------------------------------

/// AV_PROFILE_UNKNOWN / AV_LEVEL_UNKNOWN in libavcodec/defs.h.
const UNKNOWN: i32 = -99;

/// Probes the file at `path` with the server's pool.
pub async fn probe(state: &AppState, path: &Path) -> Result<ProbeResult, ProbeError> {
    state.services.probe.probe(path).await
}

/// Where stream `stream_index`'s keyframes are, in ms of file time (what `ffmpeg -ss` means:
/// from the file's start time), ascending; and the file's duration. A copied stream can only be
/// cut at its keyframes. Reads the whole file.
pub async fn keyframes(
    state: &AppState,
    path: &Path,
    stream_index: i32,
) -> Result<KeyframeTimes, ProbeError> {
    state.services.probe.keyframes(path, stream_index).await
}

/// As [`keyframes`], but from the container's index (Matroska's Cues), reading only the headers
/// and the index: `no_index` for a file without one. The index is the muxer's list, not the
/// packets' flags ffmpeg cuts at, so it may leave some out.
pub async fn index_keyframes(
    state: &AppState,
    path: &Path,
    stream_index: i32,
) -> Result<KeyframeTimes, ProbeError> {
    state
        .services
        .probe
        .index_keyframes(path, stream_index)
        .await
}

/// The size of the picture a PGS (Blu-ray) subtitle stream's pictures are placed on, from the
/// first presentation composition segment in its first packet: often 1920x1080 under a 4K
/// video. Found through Matroska's Cues, so it reads little: `no_index` for a file without
/// them, and `no_canvas` when the packet has no such segment.
pub async fn pgs_canvas(
    state: &AppState,
    path: &Path,
    stream_index: i32,
) -> Result<(u32, u32), ProbeError> {
    state.services.probe.pgs_canvas(path, stream_index).await
}

/// How a video's brightness range is encoded, from its transfer characteristic and Dolby Vision
/// record's `dv_bl_signal_compatibility_id`. The `DolbyVision*` values say what the base layer
/// falls back to on a player without Dolby Vision; plain `DolbyVision` (profile 5) has none, so
/// it must be transcoded there. HDR10+ isn't detected: its metadata is per frame, in the
/// bitstream.
pub fn dynamic_range(color_trc: Option<&str>, dovi_compatibility: Option<u32>) -> DynamicRange {
    let transfer = transfer_range(color_trc);
    let Some(id) = dovi_compatibility else {
        return transfer;
    };
    // dv_bl_signal_compatibility_id, from the Dolby Vision streams spec.
    match (id, transfer) {
        (0, _) => DynamicRange::DolbyVision,
        (1 | 6, _) => DynamicRange::DolbyVisionHdr10,
        (2, _) => DynamicRange::DolbyVisionSdr,
        (4, _) => DynamicRange::DolbyVisionHlg,
        (_, DynamicRange::Hdr10) => DynamicRange::DolbyVisionHdr10,
        (_, DynamicRange::Hlg) => DynamicRange::DolbyVisionHlg,
        (_, _) => DynamicRange::DolbyVision,
    }
}

fn transfer_range(color_trc: Option<&str>) -> DynamicRange {
    match color_trc {
        Some("smpte2084") => DynamicRange::Hdr10,
        Some("arib-std-b67") => DynamicRange::Hlg,
        _ => DynamicRange::Sdr,
    }
}

fn positive(value: i64) -> Option<i64> {
    (value > 0).then_some(value)
}

/// `div(value * num * 1000, den)`, truncating, without overflow.
fn scaled_ms(value: i64, num: i32, den: i32) -> i64 {
    if den == 0 {
        return 0;
    }
    (value as i128 * num as i128 * 1000 / den as i128) as i64
}

fn log_ffmpeg(path: &Path, log: &str) {
    tracing::debug!(path = %path.display(), "FFmpeg on {}:\n{log}", path.display());
}

/// FFmpeg's raw view interpreted.
pub fn interpret(raw: &native::Probe) -> ProbeResult {
    ProbeResult {
        container: raw.format.name.clone().unwrap_or_default(),
        // The format's start_time and duration are in AV_TIME_BASE units: microseconds.
        duration_ms: raw.format.duration.map(|d| d / 1000),
        bit_rate: positive(raw.format.bit_rate),
        streams: raw.streams.iter().map(stream).collect(),
        chapters: raw.chapters.iter().map(chapter).collect(),
    }
}

fn chapter(raw: &native::Chapter) -> Chapter {
    let native::Rational(num, den) = raw.time_base;
    Chapter {
        start_ms: scaled_ms(raw.start, num, den),
        end_ms: scaled_ms(raw.end, num, den),
        title: raw.metadata.get("title").cloned(),
    }
}

fn stream(raw: &native::Stream) -> MediaStream {
    let kind = match raw.kind.as_str() {
        "video" => StreamType::Video,
        "audio" => StreamType::Audio,
        "subtitle" => StreamType::Subtitle,
        "data" => StreamType::Data,
        "attachment" => StreamType::Attachment,
        _ => StreamType::Unknown,
    };
    // ISO 639-2 "und" is a tag saying the language isn't known.
    let language = raw
        .metadata
        .get("language")
        .filter(|l| l.as_str() != "und")
        .cloned();
    let mut s = MediaStream {
        stream_index: raw.index as i64,
        stream_type: kind,
        codec: raw.codec.clone(),
        profile: raw.profile.clone(),
        language,
        title: raw.metadata.get("title").cloned(),
        default: raw.has_disposition("default"),
        forced: raw.has_disposition("forced"),
        attached_pic: raw.has_disposition("attached_pic"),
        bit_rate: positive(raw.bit_rate),
        ..MediaStream::default()
    };
    match kind {
        StreamType::Video => {
            if let Some(v) = raw.video() {
                s.width = positive(v.width as i64);
                s.height = positive(v.height as i64);
                s.frame_rate = frame_rate(v.avg_frame_rate).or(frame_rate(v.r_frame_rate));
                s.dynamic_range = Some(dynamic_range(
                    v.color_trc.as_deref(),
                    raw.side_data
                        .dovi
                        .as_ref()
                        .map(|d| d.dv_bl_signal_compatibility_id),
                ));
                s.bit_depth =
                    positive(v.bits_per_raw_sample as i64).or(v.pix_fmt_depth.map(|d| d as i64));
                s.level = (v.level != UNKNOWN).then_some(v.level as i64);
                s.field_order = v.field_order.as_deref().and_then(|f| match f {
                    "progressive" => Some(FieldOrder::Progressive),
                    "tt" => Some(FieldOrder::Tt),
                    "bb" => Some(FieldOrder::Bb),
                    "tb" => Some(FieldOrder::Tb),
                    "bt" => Some(FieldOrder::Bt),
                    _ => None,
                });
            }
        }
        StreamType::Audio => {
            if let Some(a) = raw.audio() {
                s.channels = positive(a.channels as i64);
                s.channel_layout = a.channel_layout.clone();
                s.sample_rate = positive(a.sample_rate as i64);
            }
        }
        _ => {}
    }
    s
}

fn frame_rate(rate: native::Rational) -> Option<f64> {
    let native::Rational(num, den) = rate;
    (num > 0 && den > 0).then(|| num as f64 / den as f64)
}

fn keyframes_result(path: &Path, raw: native::Keyframes) -> KeyframeTimes {
    log_ffmpeg(path, &raw.log);
    let native::Rational(num, den) = raw.time_base;
    let start_ms = raw.start_time.unwrap_or(0) / 1000;
    // Keyframes come in file order, which a reordered or broken stream can make go back; only
    // those after the last are kept, and none before the start.
    let mut keyframes_ms: Vec<i64> = Vec::with_capacity(raw.pts.len());
    for ms in raw.pts.iter().map(|&p| scaled_ms(p, num, den) - start_ms) {
        if ms < 0 || keyframes_ms.last().is_some_and(|&last| ms <= last) {
            continue;
        }
        keyframes_ms.push(ms);
    }
    KeyframeTimes {
        keyframes_ms,
        duration_ms: raw.duration.map(|d| d / 1000),
    }
}

/// A PGS packet is segments of type (1 byte), length (2) and data; a presentation composition
/// segment (0x16) starts with the canvas' width and height.
pub fn composition_size(mut data: &[u8]) -> Option<(u32, u32)> {
    loop {
        if data.len() < 3 {
            return None;
        }
        let length = u16::from_be_bytes([data[1], data[2]]) as usize;
        if data[0] == 0x16 && data.len() >= 7 {
            let width = u16::from_be_bytes([data[3], data[4]]) as u32;
            let height = u16::from_be_bytes([data[5], data[6]]) as u32;
            if length >= 4 && width > 0 && height > 0 {
                return Some((width, height));
            }
        }
        if data.len() < 3 + length {
            return None;
        }
        data = &data[3 + length..];
    }
}

/// Why a file operation failed, in the short lower-case words errors show ("no such file or
/// directory").
pub fn io_reason(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "no such file or directory".into(),
        std::io::ErrorKind::PermissionDenied => "permission denied".into(),
        _ => match e.raw_os_error() {
            Some(21) => "illegal operation on a directory".into(),
            Some(20) => "not a directory".into(),
            _ => e.to_string().to_lowercase(),
        },
    }
}

async fn has_cues(path: &Path) -> Result<bool, ProbeError> {
    let p = path.to_path_buf();
    match tokio::task::spawn_blocking(move || matroska::cues(&p)).await {
        Ok(Ok(found)) => Ok(found),
        Ok(Err(e)) => Err(ProbeError::failed(FailKind::OpenFailed, io_reason(&e))),
        Err(_) => Err(ProbeError::Crashed),
    }
}

// --- the pool ----------------------------------------------------------------------

const TIMEOUT: Duration = Duration::from_secs(30);
/// A keyframe read goes through the whole file: minutes for a large one on a slow disk.
const KEYFRAMES_TIMEOUT: Duration = Duration::from_secs(600);
/// How long past its deadline a call may take to notice it before it's given up on. FFmpeg
/// checks the deadline between reads, so this only matters for a call stuck inside one.
const GRACE: Duration = Duration::from_secs(5);

/// Runs FFmpeg calls on tokio's blocking threads, at most `size` at once (default: one per
/// core). A call that panics is [`ProbeError::Crashed`]; one that runs past its deadline is
/// stopped by FFmpeg's interrupt callback and is [`ProbeError::Timeout`].
#[derive(Clone)]
pub struct ProbePool {
    permits: Arc<Semaphore>,
    size: usize,
    timeout: Duration,
    keyframes_timeout: Duration,
}

impl ProbePool {
    pub fn new() -> Self {
        let size = std::thread::available_parallelism().map_or(1, |n| n.get());
        Self::with_size(size)
    }

    pub fn with_size(size: usize) -> Self {
        let size = size.max(1);
        ProbePool {
            permits: Arc::new(Semaphore::new(size)),
            size,
            timeout: TIMEOUT,
            keyframes_timeout: KEYFRAMES_TIMEOUT,
        }
    }

    /// Other timeouts than 30 s and 10 min (for tests).
    pub fn with_timeouts(mut self, timeout: Duration, keyframes_timeout: Duration) -> Self {
        self.timeout = timeout;
        self.keyframes_timeout = keyframes_timeout;
        self
    }

    /// How many probes may run at once.
    pub fn size(&self) -> usize {
        self.size
    }

    /// Runs `f` on a blocking thread once a permit is free, with FFmpeg interrupted after
    /// `timeout`. The permit is held until the thread is done, so a call that overruns still
    /// counts against the pool.
    async fn run<T: Send + 'static>(
        &self,
        name: &'static str,
        path: &Path,
        timeout: Duration,
        f: impl FnOnce() -> native::Result<T> + Send + 'static,
    ) -> Result<native::Result<T>, ProbeError> {
        let permit = self
            .permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| ProbeError::Crashed)?;
        let deadline = Instant::now() + timeout;
        let work = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                native::with_deadline(deadline, f)
            }))
        });
        let shown = path.display().to_string();
        match tokio::time::timeout(timeout + GRACE, work).await {
            Ok(Ok(Ok(result))) => match result {
                Err(_) if Instant::now() >= deadline => {
                    tracing::warn!("{name} of {shown:?} took over {} ms", timeout.as_millis());
                    Err(ProbeError::Timeout)
                }
                result => Ok(result),
            },
            // The closure panicked (caught), or the task did (spawn_blocking catches it too).
            Ok(Ok(Err(_))) | Ok(Err(_)) => {
                tracing::error!("{name} of {shown:?} panicked");
                Err(ProbeError::Crashed)
            }
            Err(_) => {
                tracing::warn!(
                    "{name} of {shown:?} is stuck past its {} ms deadline",
                    timeout.as_millis()
                );
                Err(ProbeError::Timeout)
            }
        }
    }

    /// See [`probe()`].
    pub async fn probe(&self, path: &Path) -> Result<ProbeResult, ProbeError> {
        let owned = path.to_path_buf();
        match self
            .run("probe", path, self.timeout, move || native::probe(&owned))
            .await?
        {
            Ok(raw) => {
                log_ffmpeg(path, &raw.log);
                Ok(interpret(&raw))
            }
            Err(e) => Err(failed(path, e)),
        }
    }

    /// See [`keyframes()`].
    pub async fn keyframes(
        &self,
        path: &Path,
        stream_index: i32,
    ) -> Result<KeyframeTimes, ProbeError> {
        let owned = path.to_path_buf();
        let raw = self
            .run("keyframes", path, self.keyframes_timeout, move || {
                native::keyframes(&owned, stream_index)
            })
            .await?;
        raw.map(|k| keyframes_result(path, k))
            .map_err(|e| failed(path, e))
    }

    /// See [`index_keyframes()`].
    pub async fn index_keyframes(
        &self,
        path: &Path,
        stream_index: i32,
    ) -> Result<KeyframeTimes, ProbeError> {
        require_cues(path).await?;
        let owned = path.to_path_buf();
        let raw = self
            .run("index_keyframes", path, self.timeout, move || {
                native::index_keyframes(&owned, stream_index)
            })
            .await?;
        raw.map(|k| keyframes_result(path, k))
            .map_err(|e| failed(path, e))
    }

    /// See [`pgs_canvas()`].
    pub async fn pgs_canvas(
        &self,
        path: &Path,
        stream_index: i32,
    ) -> Result<(u32, u32), ProbeError> {
        require_cues(path).await?;
        let owned = path.to_path_buf();
        let packet = self
            .run("first_packet", path, self.timeout, move || {
                native::first_packet(&owned, stream_index)
            })
            .await?
            .map_err(|e| failed(path, e))?;
        log_ffmpeg(path, &packet.log);
        composition_size(&packet.data).ok_or_else(|| {
            ProbeError::failed(
                FailKind::NoCanvas,
                "the first packet has no presentation composition segment",
            )
        })
    }
}

impl Default for ProbePool {
    fn default() -> Self {
        Self::new()
    }
}

/// FFmpeg's error as a [`ProbeError`], logging what FFmpeg said.
fn failed(path: &Path, e: native::Error) -> ProbeError {
    log_ffmpeg(path, &e.log);
    ProbeError::failed(e.kind.into(), e.message)
}

async fn require_cues(path: &Path) -> Result<(), ProbeError> {
    if has_cues(path).await? {
        Ok(())
    } else {
        Err(ProbeError::failed(FailKind::NoIndex, "not Matroska with Cues"))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::Value;

    use super::*;

    const MEDIA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../test/fixtures/media");

    fn media(name: &str) -> PathBuf {
        Path::new(MEDIA).join(name)
    }

    fn pool() -> ProbePool {
        ProbePool::with_size(2)
    }

    async fn probe(name: &str) -> ProbeResult {
        pool().probe(&media(name)).await.unwrap()
    }

    #[tokio::test]
    async fn a_matroska_file_with_video_audio_in_two_languages_and_forced_subtitles() {
        let result = probe("sample.mkv").await;
        assert_eq!(result.container, "matroska,webm");
        assert_eq!(result.duration_ms, Some(2021));
        let s = &result.streams;
        assert_eq!(s.len(), 4);
        let summary = |i: usize| {
            (
                s[i].stream_type,
                s[i].codec.as_deref(),
                s[i].language.as_deref(),
            )
        };
        assert_eq!(summary(0), (StreamType::Video, Some("h264"), None));
        assert_eq!(
            (s[0].width, s[0].height, s[0].bit_depth),
            (Some(320), Some(180), Some(8))
        );
        assert_eq!(summary(1).0, StreamType::Audio);
        assert_eq!(
            (
                s[1].language.as_deref(),
                s[1].title.as_deref(),
                s[1].channels,
                s[1].default
            ),
            (Some("eng"), Some("Stereo"), Some(2), true)
        );
        assert_eq!(summary(2), (StreamType::Audio, Some("ac3"), Some("jpn")));
        assert_eq!(s[2].channel_layout.as_deref(), Some("5.1(side)"));
        assert_eq!(
            summary(3),
            (StreamType::Subtitle, Some("subrip"), Some("eng"))
        );
        assert!(s[3].forced);

        let chapter = |start_ms, end_ms, title: &str| Chapter {
            start_ms,
            end_ms,
            title: Some(title.into()),
        };
        assert_eq!(
            result.chapters,
            vec![chapter(0, 1000, "Opening"), chapter(1000, 2000, "Ending")]
        );
    }

    #[tokio::test]
    async fn stored_json_has_ectos_keys() {
        let result = probe("sample.mkv").await;
        let json = serde_json::to_value(&result.streams[0]).unwrap();
        let keys: std::collections::BTreeSet<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(|k| k.as_str())
            .collect();
        let expected: std::collections::BTreeSet<&str> = [
            "stream_index",
            "type",
            "codec",
            "profile",
            "language",
            "title",
            "default",
            "forced",
            "attached_pic",
            "external",
            "bit_rate",
            "width",
            "height",
            "frame_rate",
            "dynamic_range",
            "bit_depth",
            "level",
            "field_order",
            "channels",
            "channel_layout",
            "sample_rate",
            "complexity",
        ]
        .into();
        assert_eq!(keys, expected);
        assert_eq!(json["type"], "video");
        assert_eq!(json["dynamic_range"], "sdr");
        assert_eq!(json["field_order"], "progressive");
        assert_eq!(json["channels"], Value::Null);
        assert!((json["frame_rate"].as_f64().unwrap() - 23.976).abs() < 0.001);
        // And back, with Ecto's defaults for missing keys.
        assert_eq!(
            serde_json::from_value::<MediaStream>(json).unwrap(),
            result.streams[0]
        );
        let partial: MediaStream = serde_json::from_str(r#"{"codec": "h264"}"#).unwrap();
        assert_eq!(partial.stream_type, StreamType::Unknown);
        assert!(!partial.default);
    }

    #[tokio::test]
    async fn hdr_cover_art_and_webvtt_fixtures() {
        for (file, range) in [
            ("hdr10.mkv", DynamicRange::Hdr10),
            ("hlg.mkv", DynamicRange::Hlg),
        ] {
            let s = probe(file).await.streams;
            assert_eq!(
                (s.len(), s[0].dynamic_range, s[0].bit_depth),
                (1, Some(range), Some(10)),
                "{file}"
            );
        }
        let s = probe("cover.flac").await.streams;
        assert_eq!(
            (s.len(), s[0].stream_type, s[1].stream_type),
            (2, StreamType::Audio, StreamType::Video)
        );
        assert!(s[1].attached_pic);
        assert_eq!(MediaStream::main_video(&s), None);
        let s = probe("webvtt.mkv").await.streams;
        assert_eq!(
            (s.len(), s[1].stream_type, s[1].codec.as_deref()),
            (2, StreamType::Subtitle, Some("webvtt"))
        );
    }

    #[tokio::test]
    async fn a_file_that_isnt_media_and_one_that_doesnt_exist() {
        let e = pool().probe(&media("not-media.mkv")).await.unwrap_err();
        assert!(matches!(
            e,
            ProbeError::Failed {
                kind: FailKind::OpenFailed,
                ..
            }
        ));
        let e = pool().probe(&media("missing.mkv")).await.unwrap_err();
        assert_eq!(
            e,
            ProbeError::Failed {
                kind: FailKind::OpenFailed,
                message: "No such file or directory".into()
            }
        );
    }

    #[test]
    fn dolby_vision_falls_back_as_its_base_layer_says() {
        use DynamicRange::*;
        for (transfer, profile, expected) in [
            (Some("smpte2084"), Some(1), DolbyVisionHdr10),
            (Some("smpte2084"), Some(0), DolbyVision),
            (Some("bt709"), Some(2), DolbyVisionSdr),
            (Some("arib-std-b67"), Some(4), DolbyVisionHlg),
            (Some("arib-std-b67"), Some(9), DolbyVisionHlg),
            (Some("bt709"), Some(9), DolbyVision),
            (None, None, Sdr),
        ] {
            assert_eq!(
                dynamic_range(transfer, profile),
                expected,
                "{transfer:?} {profile:?}"
            );
        }
    }

    #[tokio::test]
    async fn keyframes_from_packets_and_from_the_cues() {
        let p = pool();
        let k = p.keyframes(&media("sample.mkv"), 0).await.unwrap();
        assert_eq!(k.duration_ms, Some(2021));
        assert_eq!(k.keyframes_ms.first(), Some(&0));
        assert!(k.keyframes_ms.windows(2).all(|w| w[0] < w[1]));

        let e = p
            .index_keyframes(&media("cover.flac"), 0)
            .await
            .unwrap_err();
        assert_eq!(
            e,
            ProbeError::Failed {
                kind: FailKind::NoIndex,
                message: "not Matroska with Cues".into()
            }
        );
        let e = p
            .index_keyframes(&media("missing.mkv"), 0)
            .await
            .unwrap_err();
        assert_eq!(
            e,
            ProbeError::Failed {
                kind: FailKind::OpenFailed,
                message: "no such file or directory".into()
            }
        );
        let e = p.keyframes(&media("sample.mkv"), 7).await.unwrap_err();
        assert!(matches!(
            e,
            ProbeError::Failed {
                kind: FailKind::Badarg,
                ..
            }
        ));
    }

    #[test]
    fn keyframes_go_forward_from_the_start() {
        let raw = native::Keyframes {
            time_base: native::Rational(1, 90_000),
            start_time: Some(1_000_000),
            duration: Some(10_000_500),
            pts: vec![90_000, 0, 180_000, 180_000, 135_000, 270_000],
            log: String::new(),
        };
        assert_eq!(
            keyframes_result(Path::new("x"), raw),
            KeyframeTimes {
                keyframes_ms: vec![0, 1000, 2000],
                duration_ms: Some(10_000)
            }
        );
    }

    #[test]
    fn pgs_composition_size() {
        let composition = [
            0x16, 0, 11, 0x07, 0x80, 0x04, 0x38, 0x10, 0, 1, 0x80, 0, 0, 0,
        ];
        assert_eq!(composition_size(&composition), Some((1920, 1080)));
        let mut later = vec![0x15, 0, 2, 9, 9];
        later.extend_from_slice(&composition);
        assert_eq!(composition_size(&later), Some((1920, 1080)));
        assert_eq!(composition_size(&[0x80, 0, 0]), None);
        assert_eq!(composition_size(&[0x16, 0, 4, 0, 0, 0, 0]), None);
    }

    /// Two display sets on a 1920x1080 canvas, each a presentation composition segment and an
    /// end segment, as a .sup file has them; muxed under a smaller video.
    #[tokio::test]
    async fn a_pgs_subtitles_canvas_comes_from_its_first_picture_through_the_cues() {
        let dir = tempfile::tempdir().unwrap();
        let sup = dir.path().join("subs.sup");
        let movie = dir.path().join("movie.mkv");

        let segment = |pts: u32, kind: u8, data: &[u8]| {
            let mut s = b"PG".to_vec();
            s.extend(pts.to_be_bytes());
            s.extend(pts.to_be_bytes());
            s.push(kind);
            s.extend((data.len() as u16).to_be_bytes());
            s.extend(data);
            s
        };
        let composition = [0x07, 0x80, 0x04, 0x38, 0x10, 0, 1, 0x80, 0, 0, 0];
        let mut bytes = vec![];
        for s in [2u32, 5] {
            bytes.extend(segment(s * 90_000, 0x16, &composition));
            bytes.extend(segment(s * 90_000, 0x80, &[]));
        }
        std::fs::write(&sup, bytes).unwrap();

        crate::testing::media::ffmpeg(&format!(
            "-f lavfi -i testsrc2=size=320x180:rate=24:duration=8 -i {} -map 0 -map 1 -c:v libx264 -preset ultrafast -c:s copy {}",
            sup.display(),
            movie.display()
        ));

        let p = pool();
        assert_eq!(p.pgs_canvas(&movie, 1).await, Ok((1920, 1080)));
        assert!(matches!(
            p.pgs_canvas(&movie, 0).await,
            Err(ProbeError::Failed {
                kind: FailKind::NoCanvas,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn a_panic_is_a_crash_and_the_pool_carries_on() {
        let p = pool();
        let path = media("hlg.mkv");
        let r = p
            .run("probe", &path, TIMEOUT, || -> native::Result<()> { panic!("boom") })
            .await;
        assert_eq!(r, Err(ProbeError::Crashed));
        assert!(p.probe(&path).await.is_ok());
    }

    #[tokio::test]
    async fn an_error_after_the_deadline_is_a_timeout() {
        let p = pool().with_timeouts(Duration::from_millis(50), Duration::from_millis(50));
        let path = media("hlg.mkv");
        let r = p
            .run("probe", &path, Duration::from_millis(50), || {
                std::thread::sleep(Duration::from_millis(100));
                native::probe(Path::new("/nonexistent"))
            })
            .await;
        assert_eq!(r.map(|_| ()), Err(ProbeError::Timeout));
    }
}
