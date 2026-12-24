//! What the ffmpeg build can do on this machine, found once at startup, and the admin's hardware report
//! (`hardware_report`):
//!
//!   * `encoders` - for each codec, the encoder that works, best first: a GPU encoder if one
//!     does, else software. `ffmpeg -encoders` only lists what's compiled in (the build has
//!     NVENC, Quick Sync and AMF everywhere), so each candidate gets a one-frame trial encode,
//!     which fails fast when its hardware or driver is missing.
//!   * `decoders` - for each GPU that encodes, the formats it decodes, which depends on its
//!     generation and can't be read from ffmpeg. A tiny sample of each format is encoded in
//!     software, then decoded on the GPU with `hwdownload`, which fails unless the frames really
//!     are on the GPU, so ffmpeg's silent fallback to software decoding shows as a failure.
//!   * `filters` - the filters compiled in (`scale_cuda`, ...).
//!   * `tone_mappers` - the GPU tone mappers that work ([`tone_map_filter`]): libplacebo on any
//!     Vulkan GPU, Quick Sync's (`vpp_qsv`) on Quick Sync frames. Each is trial-run on one frame
//!     of HDR10, since the build having the filter says nothing about the machine having a
//!     Vulkan driver (headless servers and containers often lack one) or an Intel GPU. Without
//!     one, tone mapping is zscale on the CPU.
//!
//! The `transcode.hardware` setting (default true; false for software only) is read when the
//! probe runs, at startup (changing it needs a restart). GPU encoder kinds are tried in the order
//! NVENC, Quick Sync, AMF, VA-API; the VA-API render node is `/dev/dri/renderD128`.
//!
//! The probe runs in the background from [`start`]; a caller asking meanwhile waits for it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use regex::Regex;
use serde::Serialize;
use tokio::sync::OnceCell;

use super::hw_device::{HwDevice, Kind};
use crate::config::SharedSettings;
use crate::ffmpeg::Ffmpeg;
use crate::now_playing::NowPlaying;

/// An encoder that works here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encoder {
    pub name: String,
    pub codec: String,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ToneMapper {
    Libplacebo,
    Qsv,
}

/// What this machine can do.
#[derive(Clone, Debug, Default)]
pub struct Caps {
    pub encoders: HashMap<String, Encoder>,
    pub filters: HashSet<String>,
    pub decoders: HashMap<HwDevice, HashSet<(String, i64)>>,
    pub tone_mappers: HashSet<ToneMapper>,
    pub windows: bool,
    pub vaapi_device: String,
    /// Whether this ffmpeg takes `-readrate_catchup` (FFmpeg 7.1 and later). Its pinned
    /// build always does, but a system ffmpeg (6.1 in development and tests)
    /// refuses the option, so runs leave it out there.
    pub readrate_catchup: bool,
}

impl Caps {
    /// Whether the GPU decodes this format; anything not probed counts as no.
    pub fn can_decode(&self, device: HwDevice, codec: &str, bit_depth: i64) -> bool {
        self.decoders
            .get(&device)
            .is_some_and(|f| f.contains(&(codec.to_string(), bit_depth)))
    }

    /// Whether this GPU tone mapper works here.
    pub fn tone_map(&self, mapper: ToneMapper) -> bool {
        self.tone_mappers.contains(&mapper)
    }

    /// Whether the build has this filter.
    pub fn filter(&self, name: &str) -> bool {
        self.filters.contains(name)
    }

    /// For the decider: the codecs it encodes to, and whether it paints text subtitles in
    /// (ffmpeg's libass `subtitles` filter).
    pub fn for_decider(&self) -> crate::playback::decider::Capabilities {
        crate::playback::decider::Capabilities {
            encoders: self.encoders.keys().cloned().collect(),
            burns_text: self.filter("subtitles"),
        }
    }
}

/// The tone mapper's filter, HDR (PQ, HLG) to SDR BT.709. libplacebo (BT.2390, the ITU's
/// reference curve, applying Dolby Vision RPUs when present) takes frames in system memory and
/// returns them there in `format`, converting on the GPU as it goes; `vpp_qsv` works on Quick
/// Sync frames and always gives 8-bit NV12.
pub fn tone_map_filter(mapper: ToneMapper, format: &str) -> String {
    match mapper {
        ToneMapper::Libplacebo => format!(
            "libplacebo=tonemapping=bt.2390:colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv:format={format}"
        ),
        ToneMapper::Qsv => "vpp_qsv=tonemap=1:format=nv12:out_color_matrix=bt709:out_color_primaries=bt709:out_color_transfer=bt709".into(),
    }
}

/// The Vulkan device libplacebo runs on is made under this name: `-filter_hw_device vk`.
pub const VULKAN_DEVICE: &str = "vk";

/// What this machine's ffmpeg can do: the probe's result, once it's run.
#[derive(Clone)]
pub struct Capabilities {
    ffmpeg: Ffmpeg,
    settings: SharedSettings,
    probed: Arc<OnceCell<Arc<Caps>>>,
}

impl Capabilities {
    pub fn new(ffmpeg: Ffmpeg, settings: SharedSettings) -> Self {
        Capabilities {
            ffmpeg,
            settings,
            probed: Arc::new(OnceCell::new()),
        }
    }

    /// Starts the probe in the background (from `AppState::start`).
    pub fn spawn(&self) {
        let this = self.clone();
        tokio::spawn(async move {
            this.get().await;
        });
    }

    /// What this machine can do; waits for the startup probe when it's still running (and runs
    /// it when nothing started it).
    pub async fn get(&self) -> Arc<Caps> {
        self.probed
            .get_or_init(|| async {
                #[cfg(test)]
                {
                    // One probe for every test's state: it takes seconds, and the answer is the
                    // same.
                    static SHARED: OnceCell<Arc<Caps>> = OnceCell::const_new();
                    let hardware = self.settings.get().transcode_hardware;
                    SHARED
                        .get_or_init(|| async { Arc::new(probe(&self.ffmpeg, hardware).await) })
                        .await
                        .clone()
                }
                #[cfg(not(test))]
                {
                    Arc::new(probe(&self.ffmpeg, self.settings.get().transcode_hardware).await)
                }
            })
            .await
            .clone()
    }

    /// What this machine can do, or None while the startup probe is still running; never waits.
    pub fn probed(&self) -> Option<Arc<Caps>> {
        self.probed.get().cloned()
    }

    /// What ffmpeg can do here, and what's playing now; None while the startup probe runs.
    pub fn hardware_report(&self, now_playing: &NowPlaying) -> Option<HardwareReport> {
        let caps = self.probed()?;
        let hardware_enabled = self.settings.get().transcode_hardware;
        build_report(&self.ffmpeg, &caps, hardware_enabled, now_playing)
    }
}

// ---- the probe ----

// One gray frame tagged as HDR10, which is all the tone mappers look at.
fn hdr10_source(format: &str) -> String {
    format!(
        "color=gray:s=256x256:r=25,format={format},setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv"
    )
}

// Per codec, best first: hardware, then software. libvpx-vp9 is too slow to transcode live.
const VIDEO: &[(&str, &str, Kind)] = &[
    ("h264_nvenc", "h264", Kind::Nvenc),
    ("h264_qsv", "h264", Kind::Qsv),
    ("h264_amf", "h264", Kind::Amf),
    ("h264_vaapi", "h264", Kind::Vaapi),
    ("libx264", "h264", Kind::Software),
    ("hevc_nvenc", "hevc", Kind::Nvenc),
    ("hevc_qsv", "hevc", Kind::Qsv),
    ("hevc_amf", "hevc", Kind::Amf),
    ("hevc_vaapi", "hevc", Kind::Vaapi),
    ("libx265", "hevc", Kind::Software),
    ("av1_nvenc", "av1", Kind::Nvenc),
    ("av1_qsv", "av1", Kind::Qsv),
    ("av1_amf", "av1", Kind::Amf),
    ("av1_vaapi", "av1", Kind::Vaapi),
    ("libsvtav1", "av1", Kind::Software),
    ("vp9_qsv", "vp9", Kind::Qsv),
    ("vp9_vaapi", "vp9", Kind::Vaapi),
];

const AUDIO: &[(&str, &str, Kind)] = &[
    ("aac", "aac", Kind::Software),
    ("libopus", "opus", Kind::Software),
    ("libmp3lame", "mp3", Kind::Software),
    ("ac3", "ac3", Kind::Software),
    ("eac3", "eac3", Kind::Software),
    ("flac", "flac", Kind::Software),
];

// Formats GPU decoders are tried on: (format, software encoder, pixel format, its options).
/// A format, its software encoder, pixel format and options.
type Sample = (
    (&'static str, i64),
    &'static str,
    &'static str,
    &'static [&'static str],
);

const SAMPLES: &[Sample] = &[
    (("h264", 8), "libx264", "yuv420p", &[]),
    (
        ("hevc", 8),
        "libx265",
        "yuv420p",
        &["-x265-params", "log-level=error"],
    ),
    (
        ("hevc", 10),
        "libx265",
        "yuv420p10le",
        &["-x265-params", "log-level=error"],
    ),
    (("av1", 8), "libsvtav1", "yuv420p", &[]),
    (("av1", 10), "libsvtav1", "yuv420p10le", &[]),
    (
        ("vp9", 8),
        "libvpx-vp9",
        "yuv420p",
        &["-deadline", "realtime"],
    ),
    (
        ("vp9", 10),
        "libvpx-vp9",
        "yuv420p10le",
        &["-deadline", "realtime"],
    ),
    (("mpeg2video", 8), "mpeg2video", "yuv420p", &[]),
];

const TRIAL_TIMEOUT: Duration = Duration::from_secs(15);
const HARDWARE_ORDER: &[Kind] = &[Kind::Nvenc, Kind::Qsv, Kind::Amf, Kind::Vaapi];
const VAAPI_DEVICE: &str = "/dev/dri/renderD128";

static FILTER_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*[TSC.]{2,3}\s+(\S+)\s+\S*->\S*\s").unwrap());
static ENCODER_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s[VAS][A-Z.]{5}\s+(\S+)").unwrap());

async fn probe(ffmpeg: &Ffmpeg, hardware: bool) -> Caps {
    let order: &[Kind] = if hardware { HARDWARE_ORDER } else { &[] };
    let started = Instant::now();
    let mut base = Caps {
        windows: cfg!(windows),
        vaapi_device: VAAPI_DEVICE.into(),
        ..Default::default()
    };
    base.filters = match listing(ffmpeg, "-filters", &FILTER_LINE).await {
        Ok(names) => names,
        Err(e) => {
            tracing::error!("{e}");
            return base;
        }
    };
    let compiled = match listing(ffmpeg, "-encoders", &ENCODER_LINE).await {
        Ok(names) => names,
        Err(e) => {
            tracing::error!("{e}");
            return base;
        }
    };
    base.readrate_catchup = trial(
        ffmpeg,
        &[
            "-readrate",
            "1",
            "-readrate_catchup",
            "4",
            "-f",
            "lavfi",
            "-i",
            "color=black:s=16x16:r=25",
            "-frames:v",
            "1",
            "-f",
            "null",
            "-",
        ],
    )
    .await
    .is_ok();
    let order_names: Vec<&str> = order.iter().map(|k| k.as_str()).collect();
    tracing::info!("Probing encoders: GPU encoders tried in this order: {order_names:?}");

    let rank = |kind: Kind| -> usize {
        if kind == Kind::Software {
            order.len()
        } else {
            order.iter().position(|k| *k == kind).unwrap_or(order.len())
        }
    };
    let mut candidates: Vec<(&str, &str, Kind, bool)> = VIDEO
        .iter()
        .map(|&(n, c, k)| (n, c, k, false))
        .chain(AUDIO.iter().map(|&(n, c, k)| (n, c, k, true)))
        .filter(|(name, _, kind, _)| {
            compiled.contains(*name) && (*kind == Kind::Software || order.contains(kind))
        })
        .collect();
    candidates.sort_by_key(|(_, _, kind, _)| rank(*kind));
    type Candidate<'a> = (&'a str, &'a str, Kind, bool);
    let mut by_codec: Vec<(&str, Vec<Candidate>)> = vec![];
    for c in candidates {
        match by_codec.iter_mut().find(|(codec, _)| *codec == c.1) {
            Some((_, list)) => list.push(c),
            None => by_codec.push((c.1, vec![c])),
        }
    }
    // Codecs at once; within a codec in order, stopping at the first that works. That keeps at
    // most one trial per codec on the GPU at once (consumer NVENC caps sessions).
    let found = futures::future::join_all(by_codec.into_iter().map(|(codec, list)| {
        let base = &base;
        async move {
            for (name, codec, kind, audio) in list {
                if encodes(ffmpeg, name, kind, audio, base).await {
                    return Some(Encoder {
                        name: name.into(),
                        codec: codec.into(),
                        kind,
                    });
                }
            }
            let _ = codec;
            None
        }
    }))
    .await;
    let encoders: HashMap<String, Encoder> = found
        .into_iter()
        .flatten()
        .map(|e| (e.codec.clone(), e))
        .collect();

    // Only GPUs that encode are worth decoding on: frames go straight from one to the other.
    let mut devices: Vec<HwDevice> = vec![];
    for e in encoders.values() {
        if let Some(d) = HwDevice::for_encoder(e.kind)
            && !devices.contains(&d)
        {
            devices.push(d);
        }
    }
    devices.sort();

    let decoders = probe_decoders(ffmpeg, &devices, &base).await;
    let tone_mappers = probe_tone_mappers(ffmpeg, &devices, &base).await;
    let mut list: Vec<String> = encoders
        .values()
        .map(|e| format!("{}={}", e.codec, e.name))
        .collect();
    list.sort();
    tracing::info!(
        "Encoders: {} ({} ms)",
        list.join(", "),
        started.elapsed().as_millis()
    );
    Caps {
        encoders,
        decoders,
        tone_mappers,
        ..base
    }
}

// The names a listing (-encoders, -filters) gives, by its line pattern.
async fn listing(ffmpeg: &Ffmpeg, arg: &str, line: &Regex) -> Result<HashSet<String>, String> {
    ffmpeg
        .run(
            ["-hide_banner", "-nostdin", arg],
            TRIAL_TIMEOUT,
            HashSet::new(),
            |text, mut names| {
                if let Some(c) = line.captures(text) {
                    names.insert(c[1].to_string());
                }
                names
            },
        )
        .await
        .map_err(|message| format!("ffmpeg {arg} failed: {message}"))
}

// One frame of black video, or a tenth of a second of silence, into the null muxer.
async fn encodes(ffmpeg: &Ffmpeg, name: &str, kind: Kind, audio: bool, caps: &Caps) -> bool {
    let mut args: Vec<String> = vec![];
    if audio {
        args.extend(
            [
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=stereo",
                "-t",
                "0.1",
                "-c:a",
                name,
            ]
            .map(String::from),
        );
    } else {
        // 256x256: above every hardware encoder's minimum size, and cheap.
        if kind == Kind::Vaapi {
            args.extend(HwDevice::Vaapi.init_args(false, &caps.vaapi_device));
            args.extend(["-filter_hw_device", "gpu"].map(String::from));
        }
        args.extend(
            [
                "-f",
                "lavfi",
                "-i",
                "color=black:s=256x256:r=25",
                "-frames:v",
                "1",
            ]
            .map(String::from),
        );
        if kind == Kind::Vaapi {
            args.extend(["-vf", "format=nv12,hwupload"].map(String::from));
        } else {
            args.extend(["-pix_fmt", "yuv420p"].map(String::from));
        }
        args.extend(["-c:v".to_string(), name.to_string()]);
    }
    args.extend(["-f", "null", "-"].map(String::from));
    match trial(ffmpeg, &args).await {
        Ok(()) => {
            if kind != Kind::Software {
                tracing::info!("{name}: works");
            }
            true
        }
        Err(message) => {
            // A GPU encoder failing is the usual reason transcoding is slow: say so, and why.
            tracing::info!("{name}: unavailable. ffmpeg said: {message}");
            false
        }
    }
}

// Each GPU tone mapper the build has, on one frame of HDR10; Quick Sync's only where it encodes.
async fn probe_tone_mappers(
    ffmpeg: &Ffmpeg,
    devices: &[HwDevice],
    caps: &Caps,
) -> HashSet<ToneMapper> {
    let mut mappers = HashSet::new();
    for (mapper, filter) in [
        (ToneMapper::Libplacebo, "libplacebo"),
        (ToneMapper::Qsv, "vpp_qsv"),
    ] {
        if caps.filter(filter)
            && (mapper != ToneMapper::Qsv || devices.contains(&HwDevice::Qsv))
            && tone_maps(ffmpeg, mapper, caps).await
        {
            mappers.insert(mapper);
        }
    }
    if mappers.is_empty() {
        tracing::info!("GPU tone mapping: none (zscale on the CPU)");
    } else {
        let mut list: Vec<ToneMapper> = mappers.iter().copied().collect();
        list.sort();
        tracing::info!("GPU tone mapping: {list:?}");
    }
    mappers
}

async fn tone_maps(ffmpeg: &Ffmpeg, mapper: ToneMapper, caps: &Caps) -> bool {
    let (mut args, input_format, filter): (Vec<String>, &str, String) = match mapper {
        ToneMapper::Libplacebo => (
            vec![
                "-init_hw_device".into(),
                format!("vulkan={VULKAN_DEVICE}"),
                "-filter_hw_device".into(),
                VULKAN_DEVICE.into(),
            ],
            "yuv420p10le",
            tone_map_filter(ToneMapper::Libplacebo, "yuv420p"),
        ),
        ToneMapper::Qsv => {
            let mut a = HwDevice::Qsv.init_args(caps.windows, &caps.vaapi_device);
            a.extend(["-filter_hw_device".into(), "gpu".into()]);
            (
                a,
                "p010le",
                format!(
                    "hwupload=extra_hw_frames=16,{},hwdownload,format=nv12",
                    tone_map_filter(ToneMapper::Qsv, "nv12")
                ),
            )
        }
    };
    args.extend([
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        hdr10_source(input_format),
        "-frames:v".into(),
        "1".into(),
        "-vf".into(),
        filter,
        "-f".into(),
        "null".into(),
        "-".into(),
    ]);
    match trial(ffmpeg, &args).await {
        Ok(()) => true,
        Err(message) => {
            tracing::info!("{mapper:?} tone mapping unavailable. ffmpeg said: {message}");
            false
        }
    }
}

async fn probe_decoders(
    ffmpeg: &Ffmpeg,
    devices: &[HwDevice],
    caps: &Caps,
) -> HashMap<HwDevice, HashSet<(String, i64)>> {
    if devices.is_empty() {
        return HashMap::new();
    }
    let dir = std::env::temp_dir().join(format!("thalia-decode-probe-{}", uuid::Uuid::new_v4()));
    if std::fs::create_dir_all(&dir).is_err() {
        return HashMap::new();
    }
    // One small file per format whose software encoder is there.
    let mut samples: Vec<((String, i64), String)> = vec![];
    for ((codec, depth), encoder, pixel_format, extra) in SAMPLES {
        let file = dir.join(format!("{codec}-{depth}.mkv"));
        let mut args: Vec<String> = [
            "-f",
            "lavfi",
            "-i",
            "color=black:s=256x256:r=25",
            "-frames:v",
            "2",
            "-pix_fmt",
            pixel_format,
            "-c:v",
            encoder,
        ]
        .map(String::from)
        .to_vec();
        args.extend(extra.iter().map(|s| s.to_string()));
        args.push(file.to_string_lossy().into_owned());
        if trial(ffmpeg, &args).await.is_ok() {
            samples.push((
                (codec.to_string(), *depth),
                file.to_string_lossy().into_owned(),
            ));
        }
    }
    let results = futures::future::join_all(devices.iter().map(|&device| {
        let samples = &samples;
        async move { (device, decodable(ffmpeg, device, samples, caps).await) }
    }))
    .await;
    let _ = std::fs::remove_dir_all(&dir);
    results.into_iter().collect()
}

async fn decodable(
    ffmpeg: &Ffmpeg,
    device: HwDevice,
    samples: &[((String, i64), String)],
    caps: &Caps,
) -> HashSet<(String, i64)> {
    let mut formats = HashSet::new();
    for ((codec, depth), file) in samples {
        let mut args = device.init_args(caps.windows, &caps.vaapi_device);
        args.extend(device.decode_args(codec, 0));
        args.extend([
            "-i".into(),
            file.clone(),
            "-vf".into(),
            format!("hwdownload,format={}", HwDevice::download_format(*depth)),
            "-f".into(),
            "null".into(),
            "-".into(),
        ]);
        if trial(ffmpeg, &args).await.is_ok() {
            formats.insert((codec.clone(), *depth));
        }
    }
    let mut names: Vec<String> = formats.iter().map(|(c, d)| format!("{c}/{d}")).collect();
    names.sort();
    tracing::info!("{} decodes: {}", device.as_str(), names.join(", "));
    formats
}

async fn trial<S: AsRef<str>>(ffmpeg: &Ffmpeg, args: &[S]) -> Result<(), String> {
    let mut all: Vec<&str> = vec!["-hide_banner", "-nostdin", "-loglevel", "error"];
    all.extend(args.iter().map(|a| a.as_ref()));
    ffmpeg
        .run(all, TRIAL_TIMEOUT, (), |_, acc| acc)
        .await
        .map_err(|e| {
            e.to_string()
                .split('\n')
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" | ")
        })
}

// ---- the admin's hardware report ----

/// The API's `HardwareReport`: what ffmpeg can do here. `render_device_present` is None on
/// Windows, which has no render node. Thalia doesn't limit how many transcodes or remuxes run at
/// once, so `max_transcodes` and `max_remuxes` are None.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareReport {
    pub ffmpeg: String,
    pub ffmpeg_version: String,
    pub hardware_enabled: bool,
    pub windows: bool,
    pub render_device: Option<String>,
    pub render_device_present: Option<bool>,
    pub encoders: Vec<ReportEncoder>,
    pub decoders: Vec<ReportDecoder>,
    pub tone_mappers: Vec<String>,
    pub cpu_tone_mapping: bool,
    pub filters: Vec<String>,
    pub load: Load,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportEncoder {
    pub codec: String,
    pub encoder: String,
    pub kind: String,
    pub hardware: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportDecoder {
    pub device: String,
    pub formats: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Load {
    pub transcodes: usize,
    pub remuxes: usize,
    pub direct_plays: usize,
    pub max_transcodes: Option<usize>,
    pub max_remuxes: Option<usize>,
}

static HARDWARE_FILTERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(_cuda|_qsv|_vaapi|_opencl|_vulkan|_npp)$|^(hwupload|hwdownload|hwmap|zscale|tonemap|libplacebo|vpp_qsv)$",
    )
    .unwrap()
});

fn build_report(
    ffmpeg: &Ffmpeg,
    caps: &Caps,
    hardware_enabled: bool,
    now_playing: &NowPlaying,
) -> Option<HardwareReport> {
    let render_device_present =
        (!caps.windows).then(|| std::path::Path::new(&caps.vaapi_device).exists());
    let cpu_tone_mapping = caps.filter("zscale") && caps.filter("tonemap");
    let mut encoders: Vec<&Encoder> = caps.encoders.values().collect();
    encoders.sort_by(|a, b| {
        (a.kind == Kind::Software, &a.codec).cmp(&(b.kind == Kind::Software, &b.codec))
    });
    let encoders: Vec<ReportEncoder> = encoders
        .into_iter()
        .map(|e| ReportEncoder {
            codec: e.codec.clone(),
            encoder: e.name.clone(),
            kind: e.kind.as_str().into(),
            hardware: e.kind != Kind::Software,
        })
        .collect();
    let mut devices: Vec<(&HwDevice, &HashSet<(String, i64)>)> = caps.decoders.iter().collect();
    devices.sort_by_key(|(d, _)| d.as_str());
    let decoders = devices
        .into_iter()
        .map(|(device, formats)| {
            let sorted: BTreeSet<&(String, i64)> = formats.iter().collect();
            ReportDecoder {
                device: device.as_str().into(),
                formats: sorted
                    .into_iter()
                    .map(|(c, d)| format!("{c}/{d}"))
                    .collect(),
            }
        })
        .collect();
    let mut mappers: Vec<ToneMapper> = caps.tone_mappers.iter().copied().collect();
    mappers.sort();
    let mut filters: Vec<String> = caps
        .filters
        .iter()
        .filter(|f| HARDWARE_FILTERS.is_match(f))
        .cloned()
        .collect();
    filters.sort();
    let methods: Vec<String> = now_playing
        .active()
        .into_iter()
        .map(|e| e.decision.method)
        .collect();
    let count = |m: &str| methods.iter().filter(|x| *x == m).count();
    let notes = hardware_notes(
        hardware_enabled,
        &encoders,
        caps,
        render_device_present,
        cpu_tone_mapping,
    );
    Some(HardwareReport {
        ffmpeg: ffmpeg
            .executable()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| ffmpeg.path.display().to_string()),
        ffmpeg_version: ffmpeg.version().unwrap_or_else(|_| "unknown".into()),
        hardware_enabled,
        windows: caps.windows,
        render_device: Some(caps.vaapi_device.clone()),
        render_device_present,
        encoders,
        decoders,
        tone_mappers: mappers
            .into_iter()
            .map(|m| match m {
                ToneMapper::Libplacebo => "libplacebo".to_string(),
                ToneMapper::Qsv => "vpp_qsv".to_string(),
            })
            .collect(),
        cpu_tone_mapping,
        filters,
        load: Load {
            transcodes: count("transcode"),
            remuxes: count("remux"),
            direct_plays: count("direct"),
            max_transcodes: None,
            max_remuxes: None,
        },
        notes,
    })
}

// What an admin should look at, when transcoding isn't as fast or as complete as it could be.
fn hardware_notes(
    hardware_enabled: bool,
    encoders: &[ReportEncoder],
    caps: &Caps,
    render_device_present: Option<bool>,
    cpu_tone_mapping: bool,
) -> Vec<String> {
    let gpu_video = encoders
        .iter()
        .any(|e| e.hardware && ["h264", "hevc", "av1"].contains(&e.codec.as_str()));
    let mut notes = vec![];
    if !hardware_enabled {
        notes.push(
            "Hardware acceleration is off (transcode.hardware): transcodes use the CPU.".into(),
        );
    }
    if hardware_enabled && !gpu_video {
        notes.push(
            "No GPU video encoder works here, so transcodes use the CPU. The server log says why \
             each failed (look for \"unavailable\" when it started)."
                .into(),
        );
    }
    if render_device_present == Some(false) {
        notes.push(format!(
            "There's no {}: VA-API and Quick Sync on Linux need it (in a container, pass /dev/dri through).",
            caps.vaapi_device
        ));
    }
    if !cpu_tone_mapping {
        notes.push(
            "This ffmpeg has no zscale or tonemap filter, so HDR can't be turned into SDR: HDR \
             files only play where HDR does."
                .into(),
        );
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn probes_the_system_ffmpeg_and_reports() {
        let t = crate::testing::app().await;
        // Software only, so the choice doesn't depend on the machine's GPU.
        t.state
            .settings
            .update(|settings| settings.transcode_hardware = false);
        let capabilities = &t.state.capabilities;
        assert!(capabilities.hardware_report(&t.state.now_playing).is_none());
        let caps = capabilities.get().await;
        // The system ffmpeg in development has libx264 and the aac encoder.
        assert_eq!(caps.encoders["h264"].name, "libx264");
        assert_eq!(caps.encoders["aac"].kind, Kind::Software);
        assert!(caps.filter("scale"));
        let report = capabilities.hardware_report(&t.state.now_playing).unwrap();
        assert!(report.encoders.iter().any(|e| e.encoder == "libx264"));
        assert_eq!(report.load.transcodes, 0);
        assert!(
            report
                .notes
                .iter()
                .any(|n| n.starts_with("Hardware acceleration is off"))
        );
    }
}
