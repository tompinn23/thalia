//! Port of lib/thalia/scanner/run.ex: one library scan. Walks the library's folders, probes what
//! is new or changed, brings `media_files` and `subtitle_files` in line with the disk, organizes
//! the files into items, refreshes their metadata and reads the files' keyframes.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use futures::StreamExt;
use sqlx::types::Json;

use crate::db::models::Scan;
use crate::db::Ts;
use crate::libraries::broadcast_scan;
use crate::probe::{self, FailKind, ProbeError, ProbeResult};
use crate::scanner::sidecars::{self, Found};
use crate::scanner::organize;
use crate::state::AppState;
use crate::{keyframes, media, metadata};

/// 2: chapters
const PROBE_VERSION: i64 = 2;

const VIDEO_EXTS: &[&str] = &[".mkv", ".mp4", ".m4v", ".avi", ".mov", ".ts", ".webm"];

/// Probed files saved per insert.
const PROBE_BATCH: usize = 25;

/// Progress is broadcast at most this often. A count of files can't set the pace: a fast disk
/// walks thousands a second, and every broadcast re-renders the admin pages, queueing the user's
/// clicks behind it.
const BROADCAST_EVERY: Duration = Duration::from_millis(250);

/// A video or subtitle file on disk.
#[derive(Clone, Debug)]
struct DiskFile {
    path: String,
    size: i64,
    mtime: Ts,
}

enum Kind {
    Added,
    Changed,
}

/// Throttles progress broadcasts.
struct Throttle {
    last: Instant,
}

impl Throttle {
    fn new() -> Self {
        Throttle {
            last: Instant::now(),
        }
    }

    /// Broadcasts when [`BROADCAST_EVERY`] has passed since the last time.
    fn maybe(&mut self, state: &AppState, scan: &Scan) {
        if self.last.elapsed() >= BROADCAST_EVERY {
            broadcast_scan(state, scan);
            self.last = Instant::now();
        }
    }
}

/// Runs the scan; the returned scan holds the final counters. An error fails the scan.
pub async fn run(state: &AppState, mut scan: Scan) -> anyhow::Result<Scan> {
    let library = media::load_library(state.db(), scan.library_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("library {} not found", scan.library_id))?;
    let roots: Vec<String> = library.roots.iter().map(|r| r.path.clone()).collect();

    let (on_disk, subtitles, walked) = {
        let state = state.clone();
        let scan = scan.clone();
        tokio::task::spawn_blocking(move || walk(&state, &roots, scan)).await??
    };
    scan = walked;
    let known = known_files(state, library.id).await?;

    let (new, changed, unchanged, removed) = diff(on_disk, &known);
    delete(state, &removed).await?;

    scan.files_unchanged = unchanged as i64;
    scan.files_removed = removed.len() as i64;
    broadcast_scan(state, &scan);

    // One timestamp for every file this scan probes.
    let now = Ts::now();

    // Each batch is saved as it's probed, so a scan that stops keeps its work. The scanner
    // broadcasts the final counts when the scan finishes.
    let mut throttle = Throttle::new();
    let jobs: Vec<(Kind, DiskFile)> = new
        .into_iter()
        .map(|f| (Kind::Added, f))
        .chain(changed.into_iter().map(|f| (Kind::Changed, f)))
        .collect();
    let mut batches = futures::stream::iter(jobs)
        .map(|(kind, file)| async move {
            let result = probe::probe(state, Path::new(&file.path)).await;
            (kind, file, result)
        })
        .buffer_unordered(state.services.probe.size())
        .chunks(PROBE_BATCH);
    while let Some(batch) = batches.next().await {
        upsert(state, library.id, &batch, now).await?;
        for (kind, _file, result) in &batch {
            match (result, kind) {
                (Ok(_), Kind::Added) => scan.files_added += 1,
                (Ok(_), Kind::Changed) => scan.files_updated += 1,
                (Err(_), _) => scan.files_failed += 1,
            }
        }
        throttle.maybe(state, &scan);
    }
    drop(batches);

    sync_subtitles(state, library.id, &subtitles).await?;
    organize::organize(state, scan.library_id).await?;
    metadata::refresh::refresh(state, scan.library_id).await?;

    // Last, as it reads whole files: the library is browsable meanwhile.
    let mut throttle = Throttle::new();
    keyframes::read_library(state, scan.library_id, |done, total| {
        scan.keyframes_total = total as i64;
        scan.keyframes_done = done as i64;
        throttle.maybe(state, &scan);
    })
    .await?;

    Ok(scan)
}

/// The videos and subtitle files under the roots. Counts files_found (videos) as the walk goes.
/// The final count isn't broadcast here: `run` broadcasts it straight after, with the diff's
/// counts. A directory that can't be listed fails the scan.
fn walk(
    state: &AppState,
    roots: &[String],
    mut scan: Scan,
) -> anyhow::Result<(Vec<DiskFile>, Vec<Found>, Scan)> {
    let mut throttle = Throttle::new();
    let mut videos = Vec::new();
    let mut subtitles = Vec::new();
    for root in roots {
        walk_dir(
            Path::new(root),
            &mut |found, file| match found {
                Entry::Video => {
                    scan.files_found += 1;
                    throttle.maybe(state, &scan);
                    videos.push(file);
                }
                Entry::Subtitle => subtitles.push(Found {
                    path: file.path,
                    size: file.size,
                    mtime: file.mtime,
                }),
            },
        )?;
    }
    Ok((videos, subtitles, scan))
}

enum Entry {
    Video,
    Subtitle,
}

/// Depth first; a directory is listed only when the walk reaches it. Symlinks and devices are
/// skipped.
fn walk_dir(dir: &Path, found: &mut dyn FnMut(Entry, DiskFile)) -> anyhow::Result<()> {
    let mut names: Vec<std::ffi::OsString> = std::fs::read_dir(dir)
        .map_err(|e| file_error("list directory", dir, &e))?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<Result<_, _>>()
        .map_err(|e| file_error("list directory", dir, &e))?;
    names.sort();

    for name in names {
        let path = dir.join(&name);
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|e| file_error("read file stats", &path, &e))?;
        if meta.is_dir() {
            walk_dir(&path, found)?;
        } else if meta.is_file() {
            let name = name.to_string_lossy();
            let file = DiskFile {
                path: path.to_string_lossy().into_owned(),
                size: meta.len() as i64,
                mtime: mtime_of(&meta),
            };
            if video(&name) {
                found(Entry::Video, file);
            } else if sidecars::subtitle(&name) {
                found(Entry::Subtitle, file);
            }
        }
    }
    Ok(())
}

fn mtime_of(meta: &std::fs::Metadata) -> Ts {
    let secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Ts::from(DateTime::<Utc>::from_timestamp(secs, 0).unwrap_or_default())
}

/// The message of Elixir's `File.Error`, as the scan's `error` shows it.
fn file_error(action: &str, path: &Path, e: &std::io::Error) -> anyhow::Error {
    let reason = match e.kind() {
        std::io::ErrorKind::NotFound => "no such file or directory".to_string(),
        std::io::ErrorKind::PermissionDenied => "permission denied".to_string(),
        _ => e.to_string().to_lowercase(),
    };
    anyhow::anyhow!("could not {action} {:?}: {reason}", path.display().to_string())
}

fn video(name: &str) -> bool {
    let name = name.to_lowercase();
    match name.rfind('.') {
        Some(i) if i > 0 => VIDEO_EXTS.contains(&&name[i..]),
        _ => false,
    }
}

struct Known {
    size: i64,
    mtime: Ts,
    probe_version: Option<i64>,
}

async fn known_files(state: &AppState, library_id: i64) -> sqlx::Result<HashMap<String, Known>> {
    let rows: Vec<(String, i64, Ts, Option<i64>)> = sqlx::query_as(
        "SELECT path, size_bytes, mtime, probe_version FROM media_files WHERE library_id = ?",
    )
    .bind(library_id)
    .fetch_all(state.db())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(path, size, mtime, probe_version)| {
            (
                path,
                Known {
                    size,
                    mtime,
                    probe_version,
                },
            )
        })
        .collect())
}

/// New files, changed ones, how many are unchanged, and the known paths that are gone.
fn diff(
    on_disk: Vec<DiskFile>,
    known: &HashMap<String, Known>,
) -> (Vec<DiskFile>, Vec<DiskFile>, usize, Vec<String>) {
    let disk_paths: HashSet<&str> = on_disk.iter().map(|f| f.path.as_str()).collect();
    let mut removed: Vec<String> = known
        .keys()
        .filter(|p| !disk_paths.contains(p.as_str()))
        .cloned()
        .collect();
    removed.sort();

    let (mut new, mut changed, mut unchanged) = (vec![], vec![], 0);
    for file in on_disk {
        match known.get(&file.path) {
            None => new.push(file),
            Some(k) if same(&file, k) => unchanged += 1,
            Some(_) => changed.push(file),
        }
    }
    (new, changed, unchanged, removed)
}

/// A file read by an older prober counts as changed, so it's probed again.
fn same(on_disk: &DiskFile, known: &Known) -> bool {
    on_disk.size == known.size
        && on_disk.mtime == known.mtime
        && known.probe_version == Some(PROBE_VERSION)
}

/// Chunked: SQLite limits the number of parameters in one statement.
async fn delete(state: &AppState, paths: &[String]) -> sqlx::Result<()> {
    for chunk in paths.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(", ");
        let sql = format!("DELETE FROM media_files WHERE path IN ({marks})");
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for path in chunk {
            query = query.bind(path);
        }
        query.execute(state.db()).await?;
    }
    Ok(())
}

async fn upsert(
    state: &AppState,
    library_id: i64,
    batch: &[(Kind, DiskFile, Result<ProbeResult, ProbeError>)],
    now: Ts,
) -> anyhow::Result<()> {
    let mut tx = state.db().begin().await?;
    for (_kind, file, result) in batch {
        let (container, duration_ms, bit_rate, streams, chapters, probe_error) = match result {
            Ok(r) => (
                Some(r.container.clone()),
                r.duration_ms,
                r.bit_rate,
                r.streams
                    .iter()
                    .map(serde_json::to_value)
                    .collect::<Result<Vec<_>, _>>()?,
                r.chapters
                    .iter()
                    .map(serde_json::to_value)
                    .collect::<Result<Vec<_>, _>>()?,
                None,
            ),
            Err(e) => (None, None, None, vec![], vec![], Some(probe_error(e))),
        };
        sqlx::query(
            "INSERT INTO media_files (library_id, path, size_bytes, mtime, container, duration_ms, \
             bit_rate, probe_error, probe_version, probed_at, streams, chapters, added_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT (path) DO UPDATE SET library_id = excluded.library_id, \
             size_bytes = excluded.size_bytes, mtime = excluded.mtime, container = excluded.container, \
             duration_ms = excluded.duration_ms, bit_rate = excluded.bit_rate, \
             probe_error = excluded.probe_error, probe_version = excluded.probe_version, \
             probed_at = excluded.probed_at, streams = excluded.streams, chapters = excluded.chapters, \
             updated_at = excluded.updated_at",
        )
        .bind(library_id)
        .bind(&file.path)
        .bind(file.size)
        .bind(file.mtime)
        .bind(container)
        .bind(duration_ms)
        .bind(bit_rate)
        .bind(probe_error)
        .bind(PROBE_VERSION)
        .bind(now)
        .bind(Json(streams))
        .bind(Json(chapters))
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

fn probe_error(error: &ProbeError) -> String {
    match error {
        ProbeError::Failed {
            kind: FailKind::OpenFailed | FailKind::NoStreamInfo,
            message,
        } => message.clone(),
        ProbeError::Failed { message, .. } => message.clone(),
        ProbeError::Crashed => "FFmpeg crashed reading this file".to_string(),
        ProbeError::Timeout => "FFmpeg took over 30 s to read this file".to_string(),
    }
}

/// Pairs the subtitle files with the library's videos and brings subtitle_files in line. After
/// the media files are saved, so new ones have ids to pair subtitles with.
async fn sync_subtitles(
    state: &AppState,
    library_id: i64,
    found: &[Found],
) -> anyhow::Result<()> {
    let videos: Vec<(String, i64)> =
        sqlx::query_as("SELECT path, id FROM media_files WHERE library_id = ?")
            .bind(library_id)
            .fetch_all(state.db())
            .await?;
    let videos: HashMap<String, i64> = videos.into_iter().collect();

    let rows = sidecars::match_videos(&videos, found);

    let mut tx = state.db().begin().await?;
    for row in &rows {
        sqlx::query(
            "INSERT INTO subtitle_files (file_id, path, size_bytes, mtime, codec, language, title, \
             \"default\", forced) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT (file_id, path) DO UPDATE SET size_bytes = excluded.size_bytes, \
             mtime = excluded.mtime, codec = excluded.codec, language = excluded.language, \
             title = excluded.title, \"default\" = excluded.\"default\", forced = excluded.forced",
        )
        .bind(row.file_id)
        .bind(&row.path)
        .bind(row.size_bytes)
        .bind(row.mtime)
        .bind(&row.codec)
        .bind(&row.language)
        .bind(&row.title)
        .bind(row.default)
        .bind(row.forced)
        .execute(&mut *tx)
        .await?;
    }

    let kept: HashSet<(i64, &str)> = rows.iter().map(|r| (r.file_id, r.path.as_str())).collect();
    let stored: Vec<(i64, i64, String)> = sqlx::query_as(
        "SELECT s.id, s.file_id, s.path FROM subtitle_files s \
         JOIN media_files f ON f.id = s.file_id WHERE f.library_id = ?",
    )
    .bind(library_id)
    .fetch_all(&mut *tx)
    .await?;
    for (id, file_id, path) in stored {
        if !kept.contains(&(file_id, path.as_str())) {
            sqlx::query("DELETE FROM subtitle_files WHERE id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}
