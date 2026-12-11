//! Port of lib/thalia/segments/fingerprint.ex.
//!
//! Chromaprint fingerprints of where an episode's intro or credits would be: the first part of
//! it (up to 10 minutes, less for short episodes) or the last 10 minutes, but never its first
//! half. Made by ffmpeg's chromaprint muxer from the first audio stream, and kept under
//! `<data_dir>/fingerprints`, named after the file's size and mtime. (`crate::fingerprint`
//! compares them.)

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use tokio::sync::OnceCell;

use crate::ffmpeg::Ffmpeg;
use crate::media::{MediaFile, StreamType};
use crate::state::AppState;

const WINDOW_MS: i64 = 600_000;
const MIN_INTRO_WINDOW_MS: i64 = 300_000;
const MIN_DURATION_MS: i64 = 120_000;
const TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// Where in an episode a fingerprint is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    Intro,
    Credits,
}

impl Region {
    pub fn as_str(self) -> &'static str {
        match self {
            Region::Intro => "intro",
            Region::Credits => "credits",
        }
    }
}

/// A fingerprint: raw little-endian items as `crate::fingerprint` takes them; item 0 is at
/// `offset_ms` in the file.
#[derive(Clone, Debug)]
pub struct Print {
    pub items: Arc<Vec<u8>>,
    pub offset_ms: i64,
}

/// Whether ffmpeg has the chromaprint muxer. Without it, segments are found from chapter titles
/// only. Asked once, then remembered until the server restarts.
pub async fn available(state: &AppState) -> bool {
    static AVAILABLE: OnceCell<bool> = OnceCell::const_new();
    *AVAILABLE
        .get_or_init(|| async {
            match chromaprint(state).await {
                Ok(found) => found,
                Err(message) => {
                    tracing::warn!("could not list ffmpeg's muxers: {message}");
                    false
                }
            }
        })
        .await
}

async fn chromaprint(state: &AppState) -> Result<bool, String> {
    static MUXER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\schromaprint\s").unwrap());
    Ffmpeg::from_state(state)
        .run(
            ["-hide_banner", "-muxers"],
            Duration::from_secs(30),
            false,
            |line, found| found || MUXER.is_match(line),
        )
        .await
}

/// The region's fingerprint, made once and then kept. `Ok(None)` for a file too short to have
/// one, or without audio.
pub async fn of(
    state: &AppState,
    file: &MediaFile,
    region: Region,
) -> Result<Option<Print>, String> {
    let duration = file.duration_ms.unwrap_or(0);
    let has_audio = file
        .streams
        .iter()
        .any(|s| s.stream_type == StreamType::Audio);
    if duration < MIN_DURATION_MS || !has_audio {
        return Ok(None);
    }
    let (start, length) = window(duration, region);
    let path = path(state, file, region);
    if !tokio::fs::metadata(&path).await.is_ok_and(|m| m.is_file()) {
        extract(state, &file.path, start, length, &path).await?;
    }
    let items = tokio::fs::read(&path)
        .await
        .map_err(|e| format!("could not read {}: {e}", path.display()))?;
    Ok(Some(Print {
        items: Arc::new(items),
        offset_ms: start,
    }))
}

/// The part of the file the fingerprint covers: `(start_ms, length_ms)`.
fn window(duration: i64, region: Region) -> (i64, i64) {
    match region {
        Region::Intro => {
            let half = duration / 2;
            (
                0,
                WINDOW_MS.min((duration / 4).max(half.min(MIN_INTRO_WINDOW_MS))),
            )
        }
        Region::Credits => {
            let start = (duration / 2).max(duration - WINDOW_MS);
            (start, duration - start)
        }
    }
}

/// Written aside, then renamed: a fingerprint cut short is never kept.
async fn extract(
    state: &AppState,
    source: &str,
    start_ms: i64,
    length_ms: i64,
    path: &std::path::Path,
) -> Result<(), String> {
    let dir = path.parent().expect("the fingerprint has a folder");
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    let partial = PathBuf::from(format!(
        "{}.{}.partial",
        path.display(),
        uuid::Uuid::new_v4().simple()
    ));
    let mut args: Vec<String> = ["-nostdin", "-hide_banner", "-v", "error", "-ss"]
        .map(String::from)
        .to_vec();
    args.push(seconds(start_ms));
    args.extend(["-t".into(), seconds(length_ms), "-i".into(), source.into()]);
    args.extend(
        [
            "-map",
            "0:a:0",
            "-ac",
            "1",
            "-ar",
            "11025",
            "-progress",
            "pipe:1",
            "-nostats",
        ]
        .map(String::from),
    );
    args.extend(["-f", "chromaprint", "-fp_format", "raw"].map(String::from));
    args.push(partial.to_string_lossy().into_owned());

    match Ffmpeg::from_state(state)
        .run(args, TIMEOUT, (), |_, ()| {})
        .await
    {
        Ok(()) => tokio::fs::rename(&partial, path)
            .await
            .map_err(|e| format!("could not fingerprint {source}: {e}")),
        Err(message) => {
            let _ = tokio::fs::remove_file(&partial).await;
            Err(format!("could not fingerprint {source}: {message}"))
        }
    }
}

fn seconds(ms: i64) -> String {
    format!("{:.3}", ms as f64 / 1000.0)
}

fn path(state: &AppState, file: &MediaFile, region: Region) -> PathBuf {
    state.config.data_dir().join("fingerprints").join(format!(
        "{}-{}-{}-{}.fp",
        file.id,
        file.size_bytes,
        file.mtime.timestamp(),
        region.as_str()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows() {
        // 150 s: a quarter is 37.5 s, half 75 s
        assert_eq!(window(150_000, Region::Intro), (0, 75_000));
        assert_eq!(window(150_000, Region::Credits), (75_000, 75_000));
        // an hour: the first 10 minutes, the last 10
        assert_eq!(window(3_600_000, Region::Intro), (0, 600_000));
        assert_eq!(window(3_600_000, Region::Credits), (3_000_000, 600_000));
        assert_eq!(seconds(1500), "1.500");
    }
}
