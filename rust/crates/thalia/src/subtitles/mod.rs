//! Port of lib/thalia/subtitles.ex, subtitles/*.ex.
//! OWNER: wave-2 background-jobs agent.
//!
//! Text subtitles as SubRip, ASS or WebVTT files, always UTF-8, and the fonts a file carries for
//! its ASS subtitles, cached under `<data_dir>/subtitles`.
//!
//! Getting a stream out of a media file means ffmpeg reading the whole file, so the first
//! request for any of a file's subtitles extracts all of its text subtitle streams in one pass,
//! each in the format that keeps what it has ([`lossless_format`]). Other formats are converted
//! from that small file. Subtitle files next to the media are decoded to UTF-8 ([`text`]) and
//! converted the same way. Fonts are dumped from the file's attachments, in its header, so that's
//! quick.
//!
//! Cache entries are named after the source's size and modified time, so a changed file is
//! extracted afresh. [`Jobs`] runs one job per entry at a time.

pub mod complexity;
pub mod jobs;
pub mod text;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::db::models::SubtitleFile;
use crate::ffmpeg::Ffmpeg;
use crate::media::{Complexity, MediaFile, MediaStream, StreamType};
use crate::state::AppState;

pub use jobs::Jobs;

/// Reading a large remux off a NAS can take this long.
const EXTRACT_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const CONVERT_TIMEOUT: Duration = Duration::from_secs(60);
/// Callers wait for whatever job is running, which may have started earlier.
const WAIT_TIMEOUT: Duration = Duration::from_secs(16 * 60);

/// What a subtitle can't be had for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// A picture format (PGS, VobSub, DVB), which can only be burned into the video.
    ImageSubtitle,
    NotFound,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    Srt,
    Ass,
    Vtt,
}

impl Format {
    /// As a URL's extension and a cache file's.
    pub fn as_str(self) -> &'static str {
        match self {
            Format::Srt => "srt",
            Format::Ass => "ass",
            Format::Vtt => "vtt",
        }
    }

    /// FFmpeg's subtitle codec, its output format, and the Content-Type.
    fn ffmpeg(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Format::Srt => ("subrip", "srt", "application/x-subrip"),
            Format::Ass => ("ass", "ass", "text/x-ssa"),
            Format::Vtt => ("webvtt", "webvtt", "text/vtt"),
        }
    }
}

/// Font attachments, by the codec FFmpeg gives them (from their MIME type): the Content-Type.
fn font_type(codec: &str) -> Option<&'static str> {
    match codec {
        "ttf" => Some("font/ttf"),
        "otf" => Some("font/otf"),
        _ => None,
    }
}

/// `Srt`, `Ass` or `Vtt` from a URL's extension; None for anything else.
pub fn format_of_extension(extension: &str) -> Option<Format> {
    [Format::Srt, Format::Ass, Format::Vtt]
        .into_iter()
        .find(|f| f.as_str() == extension)
}

/// The format a codec is served as, when it's one of them (`subrip`, `ass`, `ssa`, `webvtt`);
/// None for the rest. ASS is SSA v4+: whatever renders SSA renders it.
pub fn format_of_codec(codec: &str) -> Option<Format> {
    match codec {
        "subrip" => Some(Format::Srt),
        "ass" | "ssa" => Some(Format::Ass),
        "webvtt" => Some(Format::Vtt),
        _ => None,
    }
}

/// The Content-Type a format is served with, as UTF-8.
pub fn content_type(format: Format) -> String {
    format!("{}; charset=utf-8", format.ffmpeg().2)
}

/// Whether a subtitle codec is text (served as a file, converted) rather than pictures
/// (`Thalia.Playback.Decider.text_subtitle?/1`).
pub fn text_subtitle(codec: Option<&str>) -> bool {
    matches!(
        codec,
        Some(
            "subrip"
                | "ass"
                | "ssa"
                | "webvtt"
                | "mov_text"
                | "text"
                | "microdvd"
                | "subviewer"
                | "sami"
                | "realtext"
                | "mpl2"
        )
    )
}

/// What a text stream is extracted to before any conversion: a format that keeps everything it
/// has. ASS and SSA keep their styling as ASS, WebVTT stays WebVTT, the rest (SubRip, mov_text,
/// MicroDVD ...) become SubRip.
fn lossless_format(codec: Option<&str>) -> Format {
    match codec {
        Some("ass" | "ssa") => Format::Ass,
        Some("webvtt") => Format::Vtt,
        _ => Format::Srt,
    }
}

/// Subtitle stream `stream` of `file` as a `format` file in the cache. `sidecar` is the subtitle
/// file the stream is, for an external one (`media::subtitle_source`). `Error::ImageSubtitle`
/// for a picture format (PGS, VobSub, DVB), which can only be burned into the video.
pub async fn subtitle(
    state: &AppState,
    file: &MediaFile,
    stream: &MediaStream,
    sidecar: Option<&SubtitleFile>,
    format: Format,
) -> Result<PathBuf, Error> {
    if !text_subtitle(stream.codec.as_deref()) {
        return Err(Error::ImageSubtitle);
    }
    match sidecar {
        None => embedded(state, file, stream, format).await,
        Some(sidecar) => self::sidecar(state, sidecar, format).await,
    }
}

/// How demanding text subtitle stream `stream` is to draw (`complexity::classify`): measured
/// from its ASS form for ASS and SSA, extracting it first if need be, so the first call for a
/// file can read the whole file. Other text formats are `Plain`.
pub async fn complexity(
    state: &AppState,
    file: &MediaFile,
    stream: &MediaStream,
    sidecar: Option<&SubtitleFile>,
) -> Result<Complexity, Error> {
    let codec = stream.codec.as_deref();
    if matches!(codec, Some("ass" | "ssa")) {
        let ass = subtitle(state, file, stream, sidecar, Format::Ass).await?;
        let script = tokio::fs::read(&ass)
            .await
            .map_err(|e| Error::Failed(format!("{}: {e}", ass.display())))?;
        Ok(complexity::classify(&String::from_utf8_lossy(&script)))
    } else if text_subtitle(codec) {
        Ok(Complexity::Plain)
    } else {
        Err(Error::ImageSubtitle)
    }
}

/// What libass needs to paint a text subtitle into the video: the track as ASS and the folder
/// holding the file's font attachments (None when it has none), all in the cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BurnFiles {
    pub ass: PathBuf,
    pub fonts: Option<PathBuf>,
}

pub async fn burn_files(
    state: &AppState,
    file: &MediaFile,
    stream: &MediaStream,
    sidecar: Option<&SubtitleFile>,
) -> Result<BurnFiles, Error> {
    let ass = subtitle(state, file, stream, sidecar, Format::Ass).await?;
    let mut first = None;
    for index in fonts(file).keys() {
        let path = font(state, file, *index).await?;
        first.get_or_insert(path);
    }
    Ok(BurnFiles {
        ass,
        fonts: first.and_then(|p| p.parent().map(Path::to_path_buf)),
    })
}

/// The file's font attachments: stream index => Content-Type.
pub fn fonts(file: &MediaFile) -> BTreeMap<i64, &'static str> {
    file.streams
        .iter()
        .filter(|s| s.stream_type == StreamType::Attachment)
        .filter_map(|s| {
            s.codec
                .as_deref()
                .and_then(font_type)
                .map(|t| (s.stream_index, t))
        })
        .collect()
}

/// Font attachment `index` of the file, in the cache. `Error::NotFound` for one it doesn't have.
pub async fn font(state: &AppState, file: &MediaFile, index: i64) -> Result<PathBuf, Error> {
    let fonts = fonts(file);
    let dir = file_dir(state, file).join("fonts");
    let wanted = dir.join(index.to_string());
    if !fonts.contains_key(&index) {
        return Err(Error::NotFound);
    }
    if wanted.exists() {
        return Ok(wanted);
    }
    let job = {
        let (state, file, dir, wanted, indexes) = (
            state.clone(),
            file.clone(),
            dir.clone(),
            wanted.clone(),
            fonts.keys().copied().collect::<Vec<_>>(),
        );
        async move { ensure(&wanted, dump_fonts(&state, &file, &indexes, &dir)).await }
    };
    in_job(state, &dir, job, &wanted).await
}

// --- streams inside media files ---------------------------------------------------------------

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

async fn embedded(
    state: &AppState,
    file: &MediaFile,
    stream: &MediaStream,
    format: Format,
) -> Result<PathBuf, Error> {
    let dir = file_dir(state, file);
    let lossless = lossless_format(stream.codec.as_deref());
    let extracted = dir.join(format!("{}.{}", stream.stream_index, lossless.as_str()));
    let wanted = dir.join(format!("{}.{}", stream.stream_index, format.as_str()));
    if wanted.exists() {
        return Ok(wanted);
    }
    let job = {
        let (state, file, dir, extracted, wanted) = (
            state.clone(),
            file.clone(),
            dir.clone(),
            extracted.clone(),
            wanted.clone(),
        );
        async move {
            ensure(&extracted, extract_all(&state, &file, &dir)).await?;
            ensure(&wanted, convert(&state, &extracted, format, &wanted)).await
        }
    };
    in_job(state, &dir, job, &wanted).await
}

/// Every text subtitle stream of the file, each as <index>.<format>, in one read of the file.
async fn extract_all(state: &AppState, file: &MediaFile, dir: &Path) -> Result<(), Error> {
    let outputs: Vec<(i64, Format)> = file
        .streams
        .iter()
        .filter(|s| {
            s.stream_type == StreamType::Subtitle
                && !s.external
                && text_subtitle(s.codec.as_deref())
        })
        .map(|s| (s.stream_index, lossless_format(s.codec.as_deref())))
        .collect();
    in_work_dir(dir, "extract", |work| async move {
        let mut args = vec!["-i".to_string(), file.path.clone()];
        for (index, format) in &outputs {
            let (codec, muxer, _) = format.ffmpeg();
            args.extend([
                "-map".into(),
                format!("0:{index}"),
                "-c:s".into(),
                codec.into(),
                "-f".into(),
                muxer.into(),
                work.join(format!("{index}.{}", format.as_str()))
                    .to_string_lossy()
                    .into_owned(),
            ]);
        }
        ffmpeg(
            state,
            args,
            EXTRACT_TIMEOUT,
            &format!("extracting the subtitles of {}", file.path),
        )
        .await
    })
    .await
}

async fn dump_fonts(
    state: &AppState,
    file: &MediaFile,
    indexes: &[i64],
    dir: &Path,
) -> Result<(), Error> {
    in_work_dir(dir, "dump", |work| async move {
        let mut args = vec![];
        for index in indexes {
            args.push(format!("-dump_attachment:{index}"));
            args.push(work.join(index.to_string()).to_string_lossy().into_owned());
        }
        // Nothing to write: the attachments are dumped while the input is opened.
        args.extend(
            ["-i", &file.path, "-t", "0", "-f", "null", "-"].map(String::from),
        );
        ffmpeg(
            state,
            args,
            CONVERT_TIMEOUT,
            &format!("extracting the fonts of {}", file.path),
        )
        .await
    })
    .await
}

// --- subtitle files next to the media -----------------------------------------------------------

async fn sidecar(
    state: &AppState,
    sidecar: &SubtitleFile,
    format: Format,
) -> Result<PathBuf, Error> {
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
    let as_is = format_of_codec(&sidecar.codec) == Some(format) && sidecar.codec != "ssa";
    let wanted = if as_is {
        utf8.clone()
    } else {
        dir.join(format!("sidecar.{}", format.as_str()))
    };
    if wanted.exists() {
        return Ok(wanted);
    }
    let job = {
        let (state, source, dir_, utf8, wanted) = (
            state.clone(),
            sidecar.path.clone(),
            dir.clone(),
            utf8.clone(),
            wanted.clone(),
        );
        async move {
            let _ = dir_;
            ensure(&utf8, async {
                let bytes = tokio::fs::read(&source)
                    .await
                    .map_err(|e| Error::Failed(format!("{source}: {e}")))?;
                let text = text::decode(&bytes).map_err(Error::Failed)?;
                write_atomically(&utf8, &text).await
            })
            .await?;
            ensure(&wanted, convert(&state, &utf8, format, &wanted)).await
        }
    };
    in_job(state, &dir, job, &wanted).await
}

// --- ffmpeg and the cache -----------------------------------------------------------------------

async fn convert(state: &AppState, from: &Path, format: Format, to: &Path) -> Result<(), Error> {
    let (codec, muxer, _) = format.ffmpeg();
    let dir = to.parent().expect("the cache entry has a folder");
    let tmp = dir.join(format!(
        ".convert-{}.{}",
        uuid::Uuid::new_v4(),
        format.as_str()
    ));
    let args = [
        "-i",
        &from.to_string_lossy(),
        "-map",
        "0:0",
        "-c:s",
        codec,
        "-f",
        muxer,
        &tmp.to_string_lossy(),
    ]
    .map(String::from)
    .to_vec();
    let result = match ffmpeg(
        state,
        args,
        CONVERT_TIMEOUT,
        &format!("converting {} to {}", from.display(), format.as_str()),
    )
    .await
    {
        Ok(()) => tokio::fs::rename(&tmp, to)
            .await
            .map_err(|e| Error::Failed(format!("{}: {e}", to.display()))),
        Err(e) => Err(e),
    };
    let _ = tokio::fs::remove_file(&tmp).await;
    result
}

async fn ffmpeg(
    state: &AppState,
    args: Vec<String>,
    timeout: Duration,
    what: &str,
) -> Result<(), Error> {
    let mut all: Vec<String> = ["-nostdin", "-hide_banner", "-v", "error", "-y"]
        .map(String::from)
        .to_vec();
    all.extend(args);
    Ffmpeg::from_state(state)
        .run(all, timeout, (), |_, ()| {})
        .await
        .map_err(|message| Error::Failed(format!("{what} failed: {message}")))
}

/// Runs `fun` in a fresh directory inside `dir`, then moves what it wrote into `dir`: what's in
/// `dir` is always complete.
async fn in_work_dir<F, Fut>(dir: &Path, name: &str, fun: F) -> Result<(), Error>
where
    F: FnOnce(PathBuf) -> Fut,
    Fut: std::future::Future<Output = Result<(), Error>>,
{
    let work = dir.join(format!(".{name}-{}", uuid::Uuid::new_v4()));
    let io = |e: std::io::Error| Error::Failed(format!("{}: {e}", work.display()));
    tokio::fs::create_dir_all(&work).await.map_err(io)?;
    let result = async {
        fun(work.clone()).await?;
        let mut names = tokio::fs::read_dir(&work).await.map_err(io)?;
        while let Some(entry) = names.next_entry().await.map_err(io)? {
            tokio::fs::rename(entry.path(), dir.join(entry.file_name()))
                .await
                .map_err(io)?;
        }
        Ok(())
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&work).await;
    result
}

/// The job for `dir`; afterwards `wanted` should be there.
async fn in_job(
    state: &AppState,
    dir: &Path,
    job: impl std::future::Future<Output = Result<(), Error>> + Send + 'static,
    wanted: &Path,
) -> Result<PathBuf, Error> {
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| Error::Failed(format!("{}: {e}", dir.display())))?;
    Jobs::run(
        state,
        dir.to_string_lossy().into_owned(),
        job,
        WAIT_TIMEOUT,
    )
    .await?;
    if wanted.exists() {
        Ok(wanted.to_path_buf())
    } else {
        Err(Error::Failed(format!(
            "ffmpeg didn't write {}",
            wanted.display()
        )))
    }
}

async fn ensure(
    path: &Path,
    make: impl std::future::Future<Output = Result<(), Error>>,
) -> Result<(), Error> {
    if path.exists() { Ok(()) } else { make.await }
}

async fn write_atomically(path: &Path, content: &[u8]) -> Result<(), Error> {
    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    let io = |e: std::io::Error| Error::Failed(format!("{}: {e}", path.display()));
    tokio::fs::write(&tmp, content).await.map_err(io)?;
    tokio::fs::rename(&tmp, path).await.map_err(io)
}

fn cache_dir(state: &AppState, name: &str) -> PathBuf {
    state.config.data_dir().join("subtitles").join(name)
}

/// Starts the background work (from `AppState::start`): jobs run as they're asked for.
pub async fn start(_state: &AppState) -> anyhow::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests;
