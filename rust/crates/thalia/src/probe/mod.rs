//! Port of lib/thalia/probe.ex, probe/worker.ex, probe/matroska.ex (the pool of `thalia probe-worker` subprocesses).
//! OWNER: wave-1 probe/native agent.
//!
//! What a media file contains, for `media_files`: its container, duration, bit rate,
//! [`MediaStream`]s and [`Chapter`]s.
//!
//! `thalia-probe` returns FFmpeg's own values, run in a separate process by [`ProbePool`]; this
//! decides what they mean. FFmpeg uses 0 or -99 for "not known" in many fields, and those
//! become None here.
//!
//! Subtitles' `complexity` is left None: it needs the track's events, not its stream
//! parameters, so it's measured when a playback needs it (`subtitles`).
//!
//! ## The pool (Thalia.Probe.Worker)
//!
//! FFmpeg runs in `thalia probe-worker` subprocesses, so a crash inside it kills a worker instead
//! of the server. Each worker reads requests from its stdin and answers on its stdout, one JSON
//! object per line (see [`worker_main`]). Up to the pool's size (default: one per core) run at
//! once and the rest wait for a free worker. Workers are started lazily, on first use, and
//! stopped after 5 s idle.
//!
//! When a request fails, its worker is removed (killed) and replaced on demand, and the caller
//! gets:
//!
//!   * [`ProbeError::Crashed`] (`probe_crashed`): the worker died during the call (its stdout
//!     closed without an answer).
//!   * [`ProbeError::Timeout`] (`probe_timeout`): no answer within the timeout (30 s; 10 min for
//!     a keyframe read, which goes through the whole file). The worker is killed rather than
//!     left running.
//!
//! In unit tests (`cfg(test)`) [`ProbePool::new`] probes in-process, on tokio's blocking pool,
//! since the test binary can't be run as `thalia probe-worker`.

pub mod matroska;

use std::ffi::OsString;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Semaphore;

use crate::config::Config;
use crate::error::ApiError;
use crate::state::AppState;

// --- results: what gets stored --------------------------------------------------------------------

/// A stream's kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamType {
    Video,
    Audio,
    Subtitle,
    Data,
    Attachment,
    #[default]
    Unknown,
}

/// How a video's brightness range is encoded (see [`dynamic_range`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DynamicRange {
    Sdr,
    Hdr10,
    Hlg,
    DolbyVision,
    DolbyVisionHdr10,
    DolbyVisionHlg,
    DolbyVisionSdr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldOrder {
    Progressive,
    Tt,
    Bb,
    Tb,
    Bt,
}

/// Text subtitles: how demanding they are to draw (ASS/SSA only are measured).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Complexity {
    Plain,
    Styled,
    Typeset,
}

/// One stream of a file (Thalia.Media.MediaStream): enough for badges (4K, HDR, 5.1, subtitle
/// languages) and for deciding how to play it. Fields that don't apply to the stream's type are
/// None. Stored inside its `media_files` row (the `streams` JSON column, Ecto's `embeds_many`)
/// with exactly these keys, every one present (None as `null`), as Ecto wrote them:
///
/// `stream_index`, `type` (video, audio, subtitle, data, attachment, unknown), `codec`,
/// `profile`, `language`, `title`, `default`, `forced`, `attached_pic`, `external`, `bit_rate`,
/// `width`, `height`, `frame_rate` (a float), `dynamic_range` (sdr, hdr10, hlg, dolby_vision,
/// dolby_vision_hdr10, dolby_vision_hlg, dolby_vision_sdr), `bit_depth`, `level`, `field_order`
/// (progressive, tt, bb, tb, bt), `channels`, `channel_layout`, `sample_rate`, `complexity`
/// (plain, styled, typeset).
///
/// codec: FFmpeg's name (h264, hevc, eac3, subrip, webvtt ...). language: ISO 639-2 as tagged.
/// attached_pic: cover art stored as a one-picture "video" stream, not playable video.
/// external: a subtitle file next to the media rather than a stream inside it.
/// level: FFmpeg's raw codec level (H.264 x10, HEVC x30).
///
/// Missing keys read back as Ecto's defaults (`#[serde(default)]`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaStream {
    pub stream_index: i64,
    #[serde(rename = "type")]
    pub kind: StreamType,
    pub codec: Option<String>,
    pub profile: Option<String>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub default: bool,
    pub forced: bool,
    pub attached_pic: bool,
    pub external: bool,
    pub bit_rate: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub frame_rate: Option<f64>,
    pub dynamic_range: Option<DynamicRange>,
    pub bit_depth: Option<i64>,
    pub level: Option<i64>,
    pub field_order: Option<FieldOrder>,
    pub channels: Option<i64>,
    pub channel_layout: Option<String>,
    pub sample_rate: Option<i64>,
    pub complexity: Option<Complexity>,
}

impl MediaStream {
    /// The main video: the default video stream that isn't cover art, else the first such;
    /// None for none.
    pub fn main_video(streams: &[MediaStream]) -> Option<&MediaStream> {
        let mut videos = streams
            .iter()
            .filter(|s| s.kind == StreamType::Video && !s.attached_pic);
        let first = videos.clone().next();
        videos.find(|s| s.default).or(first)
    }
}

/// A chapter of a file, as its container marks it (Thalia.Media.Chapter). Stored in the
/// `chapters` JSON column with the keys `start_ms`, `end_ms`, `title`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chapter {
    pub start_ms: i64,
    pub end_ms: i64,
    pub title: Option<String>,
}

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
    /// What raised ArgumentError in Elixir: a path too long or with a NUL, or a stream index the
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

impl From<thalia_probe::ErrorKind> for FailKind {
    fn from(kind: thalia_probe::ErrorKind) -> Self {
        use thalia_probe::ErrorKind as K;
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

// --- interpretation (Thalia.Probe) ----------------------------------------------------------------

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

/// `div(value * num * 1000, den)`, truncating as Elixir's `div` does, without overflow.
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
pub fn interpret(raw: &thalia_probe::Probe) -> ProbeResult {
    ProbeResult {
        container: raw.format.name.clone().unwrap_or_default(),
        // The format's start_time and duration are in AV_TIME_BASE units: microseconds.
        duration_ms: raw.format.duration.map(|d| d / 1000),
        bit_rate: positive(raw.format.bit_rate),
        streams: raw.streams.iter().map(stream).collect(),
        chapters: raw.chapters.iter().map(chapter).collect(),
    }
}

fn chapter(raw: &thalia_probe::Chapter) -> Chapter {
    let thalia_probe::Rational(num, den) = raw.time_base;
    Chapter {
        start_ms: scaled_ms(raw.start, num, den),
        end_ms: scaled_ms(raw.end, num, den),
        title: raw.metadata.get("title").cloned(),
    }
}

fn stream(raw: &thalia_probe::Stream) -> MediaStream {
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
        kind,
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

fn frame_rate(rate: thalia_probe::Rational) -> Option<f64> {
    let thalia_probe::Rational(num, den) = rate;
    (num > 0 && den > 0).then(|| num as f64 / den as f64)
}

fn keyframes_result(path: &Path, raw: thalia_probe::Keyframes) -> KeyframeTimes {
    log_ffmpeg(path, &raw.log);
    let thalia_probe::Rational(num, den) = raw.time_base;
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

/// Erlang's `:file.format_error/1` text for the common cases.
fn posix(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "no such file or directory".into(),
        std::io::ErrorKind::PermissionDenied => "permission denied".into(),
        _ => match e.raw_os_error() {
            Some(21) => "illegal operation on a directory".into(),
            Some(20) => "not a directory".into(),
            _ => e.to_string(),
        },
    }
}

async fn has_cues(path: &Path) -> Result<bool, ProbeError> {
    let p = path.to_path_buf();
    match tokio::task::spawn_blocking(move || matroska::cues(&p)).await {
        Ok(Ok(found)) => Ok(found),
        Ok(Err(e)) => Err(ProbeError::failed(FailKind::OpenFailed, posix(&e))),
        Err(_) => Err(ProbeError::Crashed),
    }
}

// --- the pool (Thalia.Probe.Worker) ----------------------------------------------------------------

const TIMEOUT: Duration = Duration::from_secs(30);
/// A keyframe read goes through the whole file: minutes for a large one on a slow disk.
const KEYFRAMES_TIMEOUT: Duration = Duration::from_secs(600);
/// Idle workers are stopped after this long (NimblePool's worker_idle_timeout).
const IDLE_TIMEOUT: Duration = Duration::from_secs(5);

/// A request to a worker: one JSON line.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Probe {
        #[serde(flatten)]
        path: WirePath,
    },
    Keyframes {
        #[serde(flatten)]
        path: WirePath,
        stream_index: i32,
    },
    IndexKeyframes {
        #[serde(flatten)]
        path: WirePath,
        stream_index: i32,
    },
    FirstPacket {
        #[serde(flatten)]
        path: WirePath,
        stream_index: i32,
    },
}

impl Request {
    fn name(&self) -> &'static str {
        match self {
            Request::Probe { .. } => "probe",
            Request::Keyframes { .. } => "keyframes",
            Request::IndexKeyframes { .. } => "index_keyframes",
            Request::FirstPacket { .. } => "first_packet",
        }
    }

    fn path(&self) -> PathBuf {
        match self {
            Request::Probe { path }
            | Request::Keyframes { path, .. }
            | Request::IndexKeyframes { path, .. }
            | Request::FirstPacket { path, .. } => path.to_path(),
        }
    }
}

/// A path in JSON: `path` when it is UTF-8; else, on Unix, its bytes as hex in `path_hex`.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct WirePath {
    path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path_hex: Option<String>,
}

impl WirePath {
    fn new(path: &Path) -> Self {
        match path.to_str() {
            Some(s) => WirePath {
                path: s.to_string(),
                path_hex: None,
            },
            None => {
                #[cfg(unix)]
                let path_hex = {
                    use std::os::unix::ffi::OsStrExt;
                    Some(hex::encode(path.as_os_str().as_bytes()))
                };
                #[cfg(not(unix))]
                let path_hex = None;
                WirePath {
                    path: path.to_string_lossy().into_owned(),
                    path_hex,
                }
            }
        }
    }

    fn to_path(&self) -> PathBuf {
        #[cfg(unix)]
        if let Some(bytes) = self.path_hex.as_deref().and_then(|h| hex::decode(h).ok()) {
            use std::os::unix::ffi::OsStringExt;
            return PathBuf::from(std::ffi::OsString::from_vec(bytes));
        }
        PathBuf::from(&self.path)
    }
}

/// A worker's answer: `{"ok": result}` or `{"error": {"kind", "message", "log"}}`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Response<T> {
    Ok(T),
    Error(thalia_probe::Error),
}

/// Runs a request with thalia-probe, in this process: what a worker does with each line.
fn dispatch(request: Request) -> Value {
    fn answer<T: Serialize>(result: thalia_probe::Result<T>) -> Value {
        let response = match result {
            Ok(v) => Response::Ok(v),
            Err(e) => Response::Error(e),
        };
        serde_json::to_value(response).unwrap_or_else(|e| {
            serde_json::json!({"error": {"kind": "badarg", "message": e.to_string(), "log": ""}})
        })
    }
    let path = request.path();
    match request {
        Request::Probe { .. } => answer(thalia_probe::probe(&path)),
        Request::Keyframes { stream_index, .. } => {
            answer(thalia_probe::keyframes(&path, stream_index))
        }
        Request::IndexKeyframes { stream_index, .. } => {
            answer(thalia_probe::index_keyframes(&path, stream_index))
        }
        Request::FirstPacket { stream_index, .. } => {
            answer(thalia_probe::first_packet(&path, stream_index))
        }
    }
}

/// `thalia probe-worker`: serves probe requests on stdin/stdout until stdin closes. One request
/// per line, one answer per line, in order. Nothing else may write to stdout; FFmpeg's own log
/// outside a request goes to stderr.
pub fn worker_main() -> anyhow::Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Request>(&line) {
            Ok(request) => dispatch(request),
            Err(e) => serde_json::json!({
                "error": {"kind": "badarg", "message": format!("bad request: {e}"), "log": ""}
            }),
        };
        serde_json::to_writer(&mut stdout, &answer)?;
        stdout.write_all(b"\n")?;
        stdout.flush()?;
    }
    Ok(())
}

/// How requests are run.
#[derive(Clone, Debug)]
enum Runner {
    /// In `program args...` subprocesses (`thalia probe-worker`).
    Subprocess {
        program: PathBuf,
        args: Vec<OsString>,
    },
    /// In this process, on tokio's blocking pool: for tests.
    InProcess,
}

/// A running worker subprocess. Killed when dropped.
struct Worker {
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    idle_since: Instant,
}

/// The pool of probe-worker subprocesses.
pub struct ProbePool {
    inner: Arc<PoolInner>,
}

struct PoolInner {
    runner: Runner,
    size: usize,
    permits: Semaphore,
    idle: Mutex<Vec<Worker>>,
    timeout: Duration,
    keyframes_timeout: Duration,
}

/// Why a call to a worker failed (not FFmpeg's errors: those are answers).
enum CallError {
    Crashed,
    Timeout,
}

impl ProbePool {
    /// One worker per core, each `<this program> probe-worker`. (In unit tests: in-process.)
    pub fn new(_config: &Config) -> Self {
        let size = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        if cfg!(test) {
            return Self::in_process(size);
        }
        let program = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("thalia"));
        Self::with_program(program, ["probe-worker"], size)
    }

    /// Workers run as `program args...` (for tests: the built `thalia` binary).
    pub fn with_program<I, S>(program: impl Into<PathBuf>, args: I, size: usize) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        Self::build(
            Runner::Subprocess {
                program: program.into(),
                args: args.into_iter().map(Into::into).collect(),
            },
            size,
        )
    }

    /// Probes in this process instead, on tokio's blocking pool: a crash in FFmpeg takes the
    /// process down, and a timed-out call keeps its thread. For tests.
    pub fn in_process(size: usize) -> Self {
        Self::build(Runner::InProcess, size)
    }

    fn build(runner: Runner, size: usize) -> Self {
        let size = size.max(1);
        ProbePool {
            inner: Arc::new(PoolInner {
                runner,
                size,
                permits: Semaphore::new(size),
                idle: Mutex::new(Vec::new()),
                timeout: TIMEOUT,
                keyframes_timeout: KEYFRAMES_TIMEOUT,
            }),
        }
    }

    /// Other timeouts than 30 s and 10 min (for tests). Call before sharing the pool.
    pub fn with_timeouts(mut self, timeout: Duration, keyframes_timeout: Duration) -> Self {
        let inner = Arc::get_mut(&mut self.inner).expect("with_timeouts before sharing the pool");
        inner.timeout = timeout;
        inner.keyframes_timeout = keyframes_timeout;
        self
    }

    /// How many probes may run at once.
    pub fn size(&self) -> usize {
        self.inner.size
    }

    /// Stops workers idle for longer than the idle timeout.
    fn prune(&self) {
        let mut idle = self.inner.idle.lock().unwrap();
        idle.retain(|w| w.idle_since.elapsed() < IDLE_TIMEOUT);
    }

    async fn call<T: DeserializeOwned>(
        &self,
        request: Request,
        timeout: Duration,
    ) -> Result<thalia_probe::Result<T>, ProbeError> {
        let name = request.name();
        let path = request.path();
        let _permit = self
            .inner
            .permits
            .acquire()
            .await
            .map_err(|_| ProbeError::Crashed)?;
        let answer = match &self.inner.runner {
            Runner::InProcess => {
                let work = tokio::task::spawn_blocking(move || dispatch(request));
                match tokio::time::timeout(timeout, work).await {
                    Ok(Ok(value)) => Ok(value),
                    Ok(Err(_panicked)) => Err(CallError::Crashed),
                    Err(_) => Err(CallError::Timeout),
                }
            }
            Runner::Subprocess { program, args } => {
                self.call_worker(program, args, &request, timeout).await
            }
        };
        let value = match answer {
            Ok(value) => value,
            Err(CallError::Crashed) => {
                tracing::warn!(
                    "Probe worker died in {name} of {:?}, starting a new one",
                    path.display().to_string()
                );
                return Err(ProbeError::Crashed);
            }
            Err(CallError::Timeout) => {
                tracing::warn!(
                    "{name} of {:?} took over {} ms, stopping its worker",
                    path.display().to_string(),
                    timeout.as_millis()
                );
                return Err(ProbeError::Timeout);
            }
        };
        match serde_json::from_value::<Response<T>>(value) {
            Ok(Response::Ok(v)) => Ok(Ok(v)),
            Ok(Response::Error(e)) => Ok(Err(e)),
            Err(e) => {
                tracing::error!("Probe worker answered {name} of {path:?} with nonsense: {e}");
                Err(ProbeError::Crashed)
            }
        }
    }

    /// One request on a worker checked out of the pool (or started). The worker goes back
    /// into the pool only after a whole answer; otherwise it's dropped, which kills it.
    async fn call_worker(
        &self,
        program: &Path,
        args: &[OsString],
        request: &Request,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        self.prune();
        let worker = self.inner.idle.lock().unwrap().pop();
        let mut worker = match worker {
            Some(w) => w,
            None => spawn_worker(program, args).map_err(|e| {
                tracing::error!(
                    "Could not start a probe worker ({}): {e}",
                    program.display()
                );
                CallError::Crashed
            })?,
        };
        let mut line = serde_json::to_string(request).map_err(|_| CallError::Crashed)?;
        line.push('\n');

        let exchange = async {
            worker.stdin.write_all(line.as_bytes()).await?;
            worker.stdin.flush().await?;
            let mut answer = String::new();
            let n = worker.stdout.read_line(&mut answer).await?;
            Ok::<_, std::io::Error>((n, answer))
        };
        let value = match tokio::time::timeout(timeout, exchange).await {
            Err(_) => return Err(CallError::Timeout),
            Ok(Err(_)) | Ok(Ok((0, _))) => return Err(CallError::Crashed),
            Ok(Ok((_, answer))) => {
                serde_json::from_str::<Value>(&answer).map_err(|_| CallError::Crashed)?
            }
        };
        worker.idle_since = Instant::now();
        self.inner.idle.lock().unwrap().push(worker);
        Ok(value)
    }

    /// See [`probe()`].
    pub async fn probe(&self, path: &Path) -> Result<ProbeResult, ProbeError> {
        let request = Request::Probe {
            path: WirePath::new(path),
        };
        match self
            .call::<thalia_probe::Probe>(request, self.inner.timeout)
            .await?
        {
            Ok(raw) => {
                log_ffmpeg(path, &raw.log);
                Ok(interpret(&raw))
            }
            Err(e) => {
                log_ffmpeg(path, &e.log);
                Err(ProbeError::failed(e.kind.into(), e.message))
            }
        }
    }

    /// FFmpeg's raw view of `path`, uninterpreted (Thalia.Probe.Worker.probe/2).
    pub async fn probe_raw(&self, path: &Path) -> Result<thalia_probe::Probe, ProbeError> {
        let request = Request::Probe {
            path: WirePath::new(path),
        };
        self.call::<thalia_probe::Probe>(request, self.inner.timeout)
            .await?
            .map_err(|e| ProbeError::failed(e.kind.into(), e.message))
    }

    /// See [`keyframes()`].
    pub async fn keyframes(
        &self,
        path: &Path,
        stream_index: i32,
    ) -> Result<KeyframeTimes, ProbeError> {
        let request = Request::Keyframes {
            path: WirePath::new(path),
            stream_index,
        };
        self.keyframes_call(path, request, self.inner.keyframes_timeout)
            .await
    }

    /// See [`index_keyframes()`].
    pub async fn index_keyframes(
        &self,
        path: &Path,
        stream_index: i32,
    ) -> Result<KeyframeTimes, ProbeError> {
        if !has_cues(path).await? {
            return Err(ProbeError::failed(
                FailKind::NoIndex,
                "not Matroska with Cues",
            ));
        }
        let request = Request::IndexKeyframes {
            path: WirePath::new(path),
            stream_index,
        };
        self.keyframes_call(path, request, self.inner.timeout).await
    }

    async fn keyframes_call(
        &self,
        path: &Path,
        request: Request,
        timeout: Duration,
    ) -> Result<KeyframeTimes, ProbeError> {
        match self
            .call::<thalia_probe::Keyframes>(request, timeout)
            .await?
        {
            Ok(raw) => Ok(keyframes_result(path, raw)),
            Err(e) => {
                log_ffmpeg(path, &e.log);
                Err(ProbeError::failed(e.kind.into(), e.message))
            }
        }
    }

    /// See [`pgs_canvas()`].
    pub async fn pgs_canvas(
        &self,
        path: &Path,
        stream_index: i32,
    ) -> Result<(u32, u32), ProbeError> {
        if !has_cues(path).await? {
            return Err(ProbeError::failed(
                FailKind::NoIndex,
                "not Matroska with Cues",
            ));
        }
        let request = Request::FirstPacket {
            path: WirePath::new(path),
            stream_index,
        };
        match self
            .call::<thalia_probe::FirstPacket>(request, self.inner.timeout)
            .await?
        {
            Ok(packet) => {
                log_ffmpeg(path, &packet.log);
                composition_size(&packet.data).ok_or_else(|| {
                    ProbeError::failed(
                        FailKind::NoCanvas,
                        "the first packet has no presentation composition segment",
                    )
                })
            }
            Err(e) => {
                log_ffmpeg(path, &e.log);
                Err(ProbeError::failed(e.kind.into(), e.message))
            }
        }
    }
}

fn spawn_worker(program: &Path, args: &[OsString]) -> std::io::Result<Worker> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    Ok(Worker {
        _child: child,
        stdin,
        stdout: BufReader::new(stdout),
        idle_since: Instant::now(),
    })
}

/// Starts stopping idle workers (they're started on demand).
pub async fn start(state: &AppState) -> anyhow::Result<()> {
    let inner = Arc::downgrade(&state.services.probe.inner);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(IDLE_TIMEOUT);
        loop {
            tick.tick().await;
            let Some(inner) = inner.upgrade() else { break };
            ProbePool { inner }.prune();
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEDIA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../test/fixtures/media");

    fn media(name: &str) -> PathBuf {
        Path::new(MEDIA).join(name)
    }

    fn pool() -> ProbePool {
        ProbePool::in_process(2)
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

        assert_eq!(s[0].kind, StreamType::Video);
        assert_eq!(s[0].codec.as_deref(), Some("h264"));
        assert_eq!((s[0].width, s[0].height), (Some(320), Some(180)));
        assert_eq!(s[0].bit_depth, Some(8));

        assert_eq!(s[1].kind, StreamType::Audio);
        assert_eq!(s[1].language.as_deref(), Some("eng"));
        assert_eq!(s[1].title.as_deref(), Some("Stereo"));
        assert_eq!(s[1].channels, Some(2));
        assert!(s[1].default);

        assert_eq!(s[2].kind, StreamType::Audio);
        assert_eq!(s[2].language.as_deref(), Some("jpn"));
        assert_eq!(s[2].codec.as_deref(), Some("ac3"));
        assert_eq!(s[2].channel_layout.as_deref(), Some("5.1(side)"));

        assert_eq!(s[3].kind, StreamType::Subtitle);
        assert_eq!(s[3].codec.as_deref(), Some("subrip"));
        assert_eq!(s[3].language.as_deref(), Some("eng"));
        assert!(s[3].forced);

        assert_eq!(
            result.chapters,
            vec![
                Chapter {
                    start_ms: 0,
                    end_ms: 1000,
                    title: Some("Opening".into())
                },
                Chapter {
                    start_ms: 1000,
                    end_ms: 2000,
                    title: Some("Ending".into())
                }
            ]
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
        assert_eq!(partial.kind, StreamType::Unknown);
        assert!(!partial.default);
    }

    #[tokio::test]
    async fn hdr10_and_hlg_come_from_the_transfer_characteristic() {
        let hdr10 = probe("hdr10.mkv").await.streams;
        assert_eq!(hdr10.len(), 1);
        assert_eq!(hdr10[0].dynamic_range, Some(DynamicRange::Hdr10));
        assert_eq!(hdr10[0].bit_depth, Some(10));
        let hlg = probe("hlg.mkv").await.streams;
        assert_eq!(hlg.len(), 1);
        assert_eq!(hlg[0].dynamic_range, Some(DynamicRange::Hlg));
        assert_eq!(hlg[0].bit_depth, Some(10));
    }

    #[tokio::test]
    async fn cover_art_is_an_attached_picture() {
        let s = probe("cover.flac").await.streams;
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].kind, StreamType::Audio);
        assert_eq!(s[1].kind, StreamType::Video);
        assert!(s[1].attached_pic);
        assert_eq!(MediaStream::main_video(&s), None);
    }

    #[tokio::test]
    async fn webvtt_in_matroska() {
        let s = probe("webvtt.mkv").await.streams;
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].kind, StreamType::Subtitle);
        assert_eq!(s[1].codec.as_deref(), Some("webvtt"));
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
        assert_eq!(
            dynamic_range(Some("smpte2084"), Some(1)),
            DynamicRange::DolbyVisionHdr10
        );
        assert_eq!(
            dynamic_range(Some("smpte2084"), Some(0)),
            DynamicRange::DolbyVision
        );
        assert_eq!(
            dynamic_range(Some("bt709"), Some(2)),
            DynamicRange::DolbyVisionSdr
        );
        assert_eq!(
            dynamic_range(Some("arib-std-b67"), Some(4)),
            DynamicRange::DolbyVisionHlg
        );
        assert_eq!(
            dynamic_range(Some("arib-std-b67"), Some(9)),
            DynamicRange::DolbyVisionHlg
        );
        assert_eq!(
            dynamic_range(Some("bt709"), Some(9)),
            DynamicRange::DolbyVision
        );
        assert_eq!(dynamic_range(None, None), DynamicRange::Sdr);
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
        let raw = thalia_probe::Keyframes {
            time_base: thalia_probe::Rational(1, 90_000),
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

        let mut args: Vec<String> =
            "-hide_banner -loglevel error -y -f lavfi -i testsrc2=size=320x180:rate=24:duration=8"
                .split(' ')
                .map(String::from)
                .collect();
        args.extend(["-i".into(), sup.display().to_string()]);
        args.extend(
            "-map 0 -map 1 -c:v libx264 -preset ultrafast -c:s copy"
                .split(' ')
                .map(String::from),
        );
        args.push(movie.display().to_string());
        crate::ffmpeg::Ffmpeg::new("ffmpeg", 0)
            .run(args, Duration::from_secs(60), (), |_, acc| acc)
            .await
            .unwrap();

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
    async fn a_worker_that_dies_is_a_crash() {
        let p = ProbePool::with_program("false", Vec::<String>::new(), 1);
        assert_eq!(p.probe(&media("hlg.mkv")).await, Err(ProbeError::Crashed));
        // And the next request gets a new worker (which dies again).
        assert_eq!(p.probe(&media("hlg.mkv")).await, Err(ProbeError::Crashed));
        let p = ProbePool::with_program("/nonexistent/thalia", ["probe-worker"], 1);
        assert_eq!(p.probe(&media("hlg.mkv")).await, Err(ProbeError::Crashed));
    }

    #[tokio::test]
    async fn a_worker_that_doesnt_answer_is_stopped() {
        let p = ProbePool::with_program("sleep", ["30"], 1)
            .with_timeouts(Duration::from_millis(200), Duration::from_millis(200));
        assert_eq!(p.probe(&media("hlg.mkv")).await, Err(ProbeError::Timeout));
        assert!(p.inner.idle.lock().unwrap().is_empty());
    }

    #[test]
    fn the_worker_protocol() {
        let request = Request::Keyframes {
            path: WirePath::new(&media("sample.mkv")),
            stream_index: 0,
        };
        let line = serde_json::to_string(&request).unwrap();
        assert!(line.starts_with(r#"{"op":"keyframes","path":""#), "{line}");
        let back: Request = serde_json::from_str(&line).unwrap();
        let answer = dispatch(back);
        assert!(answer["ok"]["pts"].is_array(), "{answer}");
        let answer = dispatch(Request::Probe {
            path: WirePath::new(&media("missing.mkv")),
        });
        assert_eq!(answer["error"]["kind"], "open_failed");
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_paths_survive_the_protocol() {
        use std::os::unix::ffi::OsStrExt;
        let path = Path::new(std::ffi::OsStr::from_bytes(b"/tmp/caf\xe9.mkv"));
        let wire = WirePath::new(path);
        let line = serde_json::to_string(&wire).unwrap();
        let back: WirePath = serde_json::from_str(&line).unwrap();
        assert_eq!(back.to_path(), path);
    }
}
