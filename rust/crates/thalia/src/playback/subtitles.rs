//! The parts of Thalia.Subtitles (and Subtitles.Complexity, Subtitles.Text) a playback needs:
//! the format a codec is served as, a file's fonts, a text track's complexity, and the ASS file
//! and fonts folder libass burns in from.
//!
//! The background-jobs agent owns `crate::subtitles` (extraction and conversion endpoints, the
//! job queue); this is a private copy, writing the same cache (`<data_dir>/subtitles/...`, named
//! after the source's size and modified time) the same way, until the integrator dedupes it.
//! Unlike Thalia.Subtitles it doesn't run one job per cache entry at a time: concurrent requests
//! may run ffmpeg twice, each in its own work directory, the last rename winning.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use sha2::{Digest, Sha256};

use crate::db::models::SubtitleFile;
use crate::media::{Complexity, MediaFile, MediaStream, StreamType};
use crate::state::AppState;
use crate::transcode::BurnText;

use super::decider::text_subtitle;

// Reading a large remux off a NAS can take this long.
const EXTRACT_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const CONVERT_TIMEOUT: Duration = Duration::from_secs(60);

/// `srt`, `ass` or `vtt`: the format a codec is served as, when it's one of them (`subrip`,
/// `ass`, `ssa`, `webvtt`); None for the rest. ASS is SSA v4+: whatever renders SSA renders it.
pub fn format_of_codec(codec: Option<&str>) -> Option<&'static str> {
    match codec? {
        "subrip" => Some("srt"),
        "ass" | "ssa" => Some("ass"),
        "webvtt" => Some("vtt"),
        _ => None,
    }
}

// format => (FFmpeg's codec, its output format)
fn ffmpeg_format(format: &str) -> (&'static str, &'static str) {
    match format {
        "srt" => ("subrip", "srt"),
        "ass" => ("ass", "ass"),
        _ => ("webvtt", "webvtt"),
    }
}

// What a text stream is extracted to before any conversion: a format that keeps everything it
// has. ASS and SSA keep their styling as ASS, WebVTT stays WebVTT, the rest become SubRip.
fn lossless_format(codec: Option<&str>) -> &'static str {
    match codec {
        Some("ass" | "ssa") => "ass",
        Some("webvtt") => "vtt",
        _ => "srt",
    }
}

/// The file's font attachments: stream index => Content-Type.
pub fn fonts(file: &MediaFile) -> BTreeMap<i64, &'static str> {
    file.streams
        .iter()
        .filter(|s| s.stream_type == StreamType::Attachment)
        .filter_map(|s| {
            let kind = match s.codec.as_deref()? {
                "ttf" => "font/ttf",
                "otf" => "font/otf",
                _ => return None,
            };
            Some((s.stream_index, kind))
        })
        .collect()
}

/// How demanding text subtitle stream `stream` is to draw: measured from its ASS form for ASS
/// and SSA, extracting it first if need be. Other text formats are plain; pictures an error.
pub async fn complexity(
    state: &AppState,
    file: &MediaFile,
    stream: &MediaStream,
    sidecar: Option<&SubtitleFile>,
) -> Result<Complexity, String> {
    match stream.codec.as_deref() {
        Some("ass" | "ssa") => {
            let ass = subtitle(state, file, stream, sidecar, "ass").await?;
            let script = std::fs::read(&ass).map_err(|e| format!("{}: {e}", ass.display()))?;
            Ok(classify(&String::from_utf8_lossy(&script)))
        }
        codec if text_subtitle(codec) => Ok(Complexity::Plain),
        _ => Err("image_subtitle".into()),
    }
}

/// What libass needs to paint text subtitle stream `stream` into the video: the track as ASS and
/// the folder holding the file's font attachments (None when it has none), all in the cache.
pub async fn burn_files(
    state: &AppState,
    file: &MediaFile,
    stream: &MediaStream,
    sidecar: Option<&SubtitleFile>,
) -> Result<BurnText, String> {
    let ass = subtitle(state, file, stream, sidecar, "ass").await?;
    let fonts = fonts(file);
    let fonts_dir = if fonts.is_empty() {
        None
    } else {
        let dir = file_dir(state, file).join("fonts");
        let missing: Vec<i64> = fonts
            .keys()
            .copied()
            .filter(|i| !dir.join(i.to_string()).exists())
            .collect();
        if !missing.is_empty() {
            dump_fonts(
                state,
                file,
                &fonts.keys().copied().collect::<Vec<_>>(),
                &dir,
            )
            .await?;
        }
        Some(dir.to_string_lossy().into_owned())
    };
    Ok(BurnText {
        ass: ass.to_string_lossy().into_owned(),
        fonts: fonts_dir,
    })
}

async fn subtitle(
    state: &AppState,
    file: &MediaFile,
    stream: &MediaStream,
    sidecar: Option<&SubtitleFile>,
    format: &str,
) -> Result<PathBuf, String> {
    if !text_subtitle(stream.codec.as_deref()) {
        return Err("image_subtitle".into());
    }
    match sidecar {
        None => embedded(state, file, stream, format).await,
        Some(sidecar) => sidecar_file(state, sidecar, format).await,
    }
}

fn file_dir(state: &AppState, file: &MediaFile) -> PathBuf {
    cache_dir(
        state,
        &format!(
            "f{}-{}-{}",
            file.id,
            file.size_bytes,
            file.mtime.timestamp()
        ),
    )
}

fn cache_dir(state: &AppState, name: &str) -> PathBuf {
    state.config.data_dir().join("subtitles").join(name)
}

async fn embedded(
    state: &AppState,
    file: &MediaFile,
    stream: &MediaStream,
    format: &str,
) -> Result<PathBuf, String> {
    let dir = file_dir(state, file);
    let lossless = lossless_format(stream.codec.as_deref());
    let extracted = dir.join(format!("{}.{lossless}", stream.stream_index));
    let wanted = dir.join(format!("{}.{format}", stream.stream_index));
    if wanted.exists() {
        return Ok(wanted);
    }
    mkdir(&dir)?;
    if !extracted.exists() {
        extract_all(state, file, &dir).await?;
    }
    if !wanted.exists() {
        convert(state, &extracted, format, &wanted).await?;
    }
    found(wanted)
}

// Every text subtitle stream of the file, each as <index>.<format>, in one read of the file.
async fn extract_all(state: &AppState, file: &MediaFile, dir: &Path) -> Result<(), String> {
    let work = dir.join(format!(".extract-{}", uuid::Uuid::new_v4()));
    mkdir(&work)?;
    let mut args: Vec<String> = vec!["-i".into(), file.path.clone()];
    for s in file.streams.iter().filter(|s| {
        s.stream_type == StreamType::Subtitle && !s.external && text_subtitle(s.codec.as_deref())
    }) {
        let format = lossless_format(s.codec.as_deref());
        let (codec, muxer) = ffmpeg_format(format);
        args.extend([
            "-map".into(),
            format!("0:{}", s.stream_index),
            "-c:s".into(),
            codec.into(),
            "-f".into(),
            muxer.into(),
            work.join(format!("{}.{format}", s.stream_index))
                .to_string_lossy()
                .into_owned(),
        ]);
    }
    let result = ffmpeg(
        state,
        args,
        EXTRACT_TIMEOUT,
        &format!("extracting the subtitles of {}", file.path),
    )
    .await
    .and_then(|()| move_into(&work, dir));
    let _ = std::fs::remove_dir_all(&work);
    result
}

async fn dump_fonts(
    state: &AppState,
    file: &MediaFile,
    indexes: &[i64],
    dir: &Path,
) -> Result<(), String> {
    mkdir(dir)?;
    let work = dir.join(format!(".dump-{}", uuid::Uuid::new_v4()));
    mkdir(&work)?;
    let mut args: Vec<String> = vec![];
    for i in indexes {
        args.push(format!("-dump_attachment:{i}"));
        args.push(work.join(i.to_string()).to_string_lossy().into_owned());
    }
    // Nothing to write: the attachments are dumped while the input is opened.
    args.extend(
        ["-i", &file.path, "-t", "0", "-f", "null", "-"]
            .iter()
            .map(|s| s.to_string()),
    );
    let result = ffmpeg(
        state,
        args,
        CONVERT_TIMEOUT,
        &format!("extracting the fonts of {}", file.path),
    )
    .await
    .and_then(|()| move_into(&work, dir));
    let _ = std::fs::remove_dir_all(&work);
    result
}

async fn sidecar_file(
    state: &AppState,
    sidecar: &SubtitleFile,
    format: &str,
) -> Result<PathBuf, String> {
    let hash = hex::encode(Sha256::digest(sidecar.path.as_bytes()));
    let dir = cache_dir(
        state,
        &format!(
            "s{}-{}-{}",
            &hash[..16],
            sidecar.size_bytes,
            sidecar.mtime.timestamp()
        ),
    );
    let extension = Path::new(&sidecar.path)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default();
    let utf8 = dir.join(format!("source{extension}"));
    // Served as it is, decoded to UTF-8: but not an .ssa, which ffmpeg rewrites as real ASS.
    let as_is = format_of_codec(Some(&sidecar.codec)) == Some(format) && sidecar.codec != "ssa";
    let wanted = if as_is {
        utf8.clone()
    } else {
        dir.join(format!("sidecar.{format}"))
    };
    if wanted.exists() {
        return Ok(wanted);
    }
    mkdir(&dir)?;
    if !utf8.exists() {
        let bytes =
            std::fs::read(&sidecar.path).map_err(|e| format!("reading {}: {e}", sidecar.path))?;
        let tmp = PathBuf::from(format!("{}.tmp", utf8.display()));
        std::fs::write(&tmp, decode_text(&bytes)?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &utf8).map_err(|e| e.to_string())?;
    }
    if !wanted.exists() {
        convert(state, &utf8, format, &wanted).await?;
    }
    found(wanted)
}

async fn convert(state: &AppState, from: &Path, format: &str, to: &Path) -> Result<(), String> {
    let (codec, muxer) = ffmpeg_format(format);
    let tmp = to
        .parent()
        .unwrap_or(Path::new("."))
        .join(format!(".convert-{}.{format}", uuid::Uuid::new_v4()));
    let args: Vec<String> = vec![
        "-i".into(),
        from.to_string_lossy().into_owned(),
        "-map".into(),
        "0:0".into(),
        "-c:s".into(),
        codec.into(),
        "-f".into(),
        muxer.into(),
        tmp.to_string_lossy().into_owned(),
    ];
    let result = ffmpeg(
        state,
        args,
        CONVERT_TIMEOUT,
        &format!("converting {} to {format}", from.display()),
    )
    .await
    .and_then(|()| std::fs::rename(&tmp, to).map_err(|e| e.to_string()));
    let _ = std::fs::remove_file(&tmp);
    result
}

async fn ffmpeg(
    state: &AppState,
    args: Vec<String>,
    timeout: Duration,
    what: &str,
) -> Result<(), String> {
    let mut all: Vec<String> = ["-nostdin", "-hide_banner", "-v", "error", "-y"]
        .map(String::from)
        .to_vec();
    all.extend(args);
    crate::ffmpeg::run(state, all, timeout, (), |_, acc| acc)
        .await
        .map_err(|message| format!("{what} failed: {message}"))
}

fn move_into(work: &Path, dir: &Path) -> Result<(), String> {
    for entry in std::fs::read_dir(work)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        std::fs::rename(entry.path(), dir.join(entry.file_name())).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn mkdir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))
}

fn found(path: PathBuf) -> Result<PathBuf, String> {
    if path.exists() {
        Ok(path)
    } else {
        Err(format!("ffmpeg didn't write {}", path.display()))
    }
}

// ---- Thalia.Subtitles.Text ----

/// A subtitle file's bytes as UTF-8 text, without a byte order mark: by its byte order mark if
/// it has one, else UTF-8 if it's valid UTF-8, else Windows-1252.
fn decode_text(bytes: &[u8]) -> Result<String, String> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return Ok(String::from_utf8_lossy(rest).into_owned());
    }
    let utf16 = |rest: &[u8], little: bool| -> Result<String, String> {
        if !rest.len().is_multiple_of(2) {
            return Err("not UTF-16 after its byte order mark".into());
        }
        let units: Vec<u16> = rest
            .chunks(2)
            .map(|c| {
                if little {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        String::from_utf16(&units).map_err(|_| "not UTF-16 after its byte order mark".into())
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, true);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, false);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok(text.to_string());
    }
    const CP1252: [u32; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160,
        0x2039, 0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013,
        0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
    ];
    Ok(bytes
        .iter()
        .map(|&b| {
            let code = if (0x80..0xA0).contains(&b) {
                CP1252[(b - 0x80) as usize]
            } else {
                b as u32
            };
            char::from_u32(code).unwrap_or('\u{FFFD}')
        })
        .collect())
}

// ---- Thalia.Subtitles.Complexity ----

const TYPESET_EVENTS_PER_MINUTE: i64 = 150;
const TYPESET_AT_ONCE: i64 = 12;

static TYPESET_TAGS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"\\p[1-9]",
        r"\\t\(",
        r"\\move\(",
        r"\\i?clip\(",
        r"\\(?:k[fo]?|K)\d",
    ]
    .iter()
    .map(|r| Regex::new(r).unwrap())
    .collect()
});
static STYLED_TAGS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"\\(?:pos|org)\(|\\an?\d",
        r"\\fade?\(",
        r"\\[1-4]?c&|\\[1-4]a&|\\alpha&",
        r"\\fr[xyz]?-?\d",
    ]
    .iter()
    .map(|r| Regex::new(r).unwrap())
    .collect()
});
static OVERRIDES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([^}]*)\}").unwrap());
static TIME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A(\d+):(\d{1,2}):(\d{1,2})[.:](\d{1,3})\z").unwrap());

/// How much an ASS script asks of whatever draws it, from its events' override tags, how many
/// there are a minute and how many are on screen at once; one without events is plain.
///
///   * typeset - drawings, transforms, movement, clips or karaoke, or very dense or crowded:
///     signs and songs, which a player converting to WebVTT can't show
///   * styled - some positioning, fades, colours or rotation, at normal density
///   * plain - dialogue only
pub fn classify(script: &str) -> Complexity {
    let events = events(script);
    if events.is_empty() {
        return Complexity::Plain;
    }
    let blocks: Vec<String> = events
        .iter()
        .flat_map(|(_, _, text)| OVERRIDES.captures_iter(text).map(|c| c[1].to_string()))
        .collect();
    let first = events.iter().map(|e| e.0).min().unwrap();
    let last = events.iter().map(|e| e.1).max().unwrap();
    let per_minute =
        (events.len() as f64 / ((last - first) as f64 / 60_000.0).max(1.0)).round() as i64;
    let any = |tags: &[Regex]| blocks.iter().any(|b| tags.iter().any(|t| t.is_match(b)));
    if any(&TYPESET_TAGS)
        || per_minute >= TYPESET_EVENTS_PER_MINUTE
        || at_once(&events) >= TYPESET_AT_ONCE
    {
        Complexity::Typeset
    } else if any(&STYLED_TAGS) {
        Complexity::Styled
    } else {
        Complexity::Plain
    }
}

// The [Events] section's Dialogue lines as (start_ms, end_ms, text), laid out by its Format line;
// lines without valid times are skipped.
fn events(script: &str) -> Vec<(i64, i64, String)> {
    let mut format: Option<Vec<String>> = None;
    let mut in_events = false;
    let mut out = vec![];
    for line in script.split(['\n', '\r']).map(str::trim) {
        if line.starts_with('[') {
            format = None;
            in_events = line.to_lowercase() == "[events]";
            continue;
        }
        if !in_events {
            continue;
        }
        let lower = line.to_lowercase();
        if lower.starts_with("format:") {
            format = Some(
                line[7..]
                    .split(',')
                    .map(|f| f.trim().to_lowercase())
                    .collect(),
            );
        } else if let Some(fields) = &format
            && lower.starts_with("dialogue:")
        {
            let values: Vec<&str> = line[9..].splitn(fields.len(), ',').collect();
            if values.len() != fields.len() {
                continue;
            }
            let get = |name: &str| {
                fields
                    .iter()
                    .position(|f| f == name)
                    .map(|i| values[i].trim())
            };
            let (Some(start), Some(stop)) =
                (get("start").and_then(time), get("end").and_then(time))
            else {
                continue;
            };
            if stop < start {
                continue;
            }
            out.push((start, stop, get("text").unwrap_or("").to_string()));
        }
    }
    out
}

// H:MM:SS.cc in ms.
fn time(value: &str) -> Option<i64> {
    let c = TIME.captures(value)?;
    let fraction = format!("{:0<3}", &c[4]);
    let n = |i: usize| c[i].parse::<i64>().ok();
    Some(((n(1)? * 60 + n(2)?) * 60 + n(3)?) * 1000 + fraction.parse::<i64>().ok()?)
}

// The most events on screen at the same moment; one ending as another starts isn't with it.
fn at_once(events: &[(i64, i64, String)]) -> i64 {
    let mut steps: Vec<(i64, i64)> = events
        .iter()
        .flat_map(|(start, stop, _)| [(*start, 1), (*stop, -1)])
        .collect();
    steps.sort();
    let (mut now, mut most) = (0, 0);
    for (_, step) in steps {
        now += step;
        most = most.max(now);
    }
    most
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

    #[test]
    fn classifies_scripts() {
        assert_eq!(classify(""), Complexity::Plain);
        let plain =
            format!("{HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello, you\n");
        assert_eq!(classify(&plain), Complexity::Plain);
        let styled =
            format!("{HEADER}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{{\\an8}}Top\n");
        assert_eq!(classify(&styled), Complexity::Styled);
        let typeset = format!(
            "{HEADER}Dialogue: 0,0:00:00.00,0:00:16.00,Default,,0,0,0,,{{\\move(10,10,200,150)}}A sign\n"
        );
        assert_eq!(classify(&typeset), Complexity::Typeset);
    }

    #[test]
    fn decodes_text() {
        assert_eq!(decode_text(b"\xEF\xBB\xBFhi").unwrap(), "hi");
        assert_eq!(decode_text(b"caf\xE9 \x80").unwrap(), "café €");
        assert_eq!(decode_text(b"\xFF\xFEh\x00i\x00").unwrap(), "hi");
    }
}
