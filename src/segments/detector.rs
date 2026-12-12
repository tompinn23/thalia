//! Finds a library's intros, credits and recaps, in the files not looked through yet (or changed
//! since, or looked through by an older version):
//!
//! 1. chapter titles ([`chapters`]), in every such file;
//! 2. where ffmpeg has chromaprint, the audio of each season with such an episode: every
//!    episode's fingerprints ([`prints`]) are compared with its next two episodes', and the
//!    stretch they share is its intro, or its credits, when enough of the comparisons agree
//!    where it is and it's a plausible length and place.
//!
//! A new finding replaces an old one only if it's as sure (see `media_segments`' `confidence`);
//! a looked-through file that changed loses all but its manual segments first.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use futures::StreamExt;
use sqlx::FromRow;

use super::Segments;
use super::chapters::{self, Found, Kind};
use super::prints::{self, Print, Region};
use crate::db::models;
use crate::db::{Numeric, Pool, Ts};
use crate::fingerprint;
use crate::media::MediaFile;

/// What the files were looked through with: a file looked through with less is done again.
const CHAPTERS_VERSION: i64 = 1;
const FINGERPRINTS_VERSION: i64 = 2;

const NEIGHBOURS: usize = 2;
const AGREE_MS: i64 = 5_000;
const MIN_MS: i64 = 15_000;
const MAX_INTRO_MS: i64 = 180_000;
const MAX_CREDITS_MS: i64 = 600_000;
const MAX_INTRO_START_MS: i64 = 8 * 60_000;
/// Credits ending this close to the end are taken to run to it.
const CREDITS_TO_END_MS: i64 = 45_000;
/// Measured: where the shared stretch starts and ends against where the intro does.
const START_BIAS_MS: i64 = 1_550;
const END_BIAS_MS: i64 = 60;

/// Which part of a run is going on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Chapters,
    Fingerprints,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Chapters => "chapters",
            Phase::Fingerprints => "fingerprints",
        }
    }
}

/// What a run did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Analysed {
    pub files: usize,
    pub seasons: usize,
    pub segments: usize,
}

/// Told the phase, how much of it is done, of how much, and in the fingerprint phase the season
/// being compared (`"Show · Season 2"`).
pub type Progress = Arc<dyn Fn(Phase, usize, usize, Option<String>) + Send + Sync>;

impl Segments {
    /// Looks through the library.
    pub async fn analyse(&self, library_id: i64, progress: Progress) -> anyhow::Result<Analysed> {
        let db = &self.db;
        let fingerprints = self.fingerprints_available().await;
        let version = if fingerprints {
            FINGERPRINTS_VERSION
        } else {
            CHAPTERS_VERSION
        };
        let episodes = episode_files(db, library_id).await?;
        let movies = movie_files(db, library_id).await?;
        let files: Vec<&MediaFile> = episodes
            .iter()
            .map(|e| &e.file)
            .chain(movies.iter())
            .collect();
        let pending = pending(db, &files, version).await?;

        if pending.is_empty() {
            return Ok(Analysed::default());
        }
        tracing::info!(
            "Segments for library {library_id}: {} file(s) to look through",
            pending.len()
        );
        forget_changed(db, &pending).await?;

        let todo: Vec<(&MediaFile, bool)> = episodes
            .iter()
            .map(|e| (&e.file, true))
            .chain(movies.iter().map(|m| (m, false)))
            .filter(|(file, _)| pending.contains(&file.id))
            .collect();
        progress(Phase::Chapters, 0, todo.len(), None);

        let mut from_chapters = 0;
        for (n, (file, episode)) in todo.iter().enumerate() {
            let found = chapters::classify(&file.chapters, *episode, file.duration_ms);
            for segment in &found {
                if save(db, file.id, segment).await? {
                    from_chapters += 1;
                }
            }
            progress(Phase::Chapters, n + 1, todo.len(), None);
        }

        let (seasons, from_fingerprints) = if fingerprints {
            self.compare_fingerprints(&episodes, &pending, &progress)
                .await?
        } else {
            (0, 0)
        };

        let now = Ts::now();
        let analysed: Vec<&MediaFile> = files
            .iter()
            .copied()
            .filter(|f| pending.contains(&f.id))
            .collect();
        for file in analysed {
            sqlx::query(
                "INSERT INTO segment_analysis (file_id, size_bytes, mtime, version, analyzed_at) \
             VALUES (?, ?, ?, ?, ?) ON CONFLICT (file_id) DO UPDATE SET \
             size_bytes = excluded.size_bytes, mtime = excluded.mtime, \
             version = excluded.version, analyzed_at = excluded.analyzed_at",
            )
            .bind(file.id)
            .bind(file.size_bytes)
            .bind(file.mtime)
            .bind(version)
            .bind(now)
            .execute(db)
            .await?;
        }

        let found = from_chapters + from_fingerprints;
        tracing::info!(
            "Segments for library {library_id}: {} file(s), {seasons} season(s) compared, \
         {found} segment(s) found",
            pending.len()
        );
        Ok(Analysed {
            files: pending.len(),
            seasons,
            segments: found,
        })
    }
}

/// The ids of the files not looked through as they are now, with this version.
async fn pending(db: &Pool, files: &[&MediaFile], version: i64) -> sqlx::Result<HashSet<i64>> {
    let mut analysed: HashMap<i64, models::SegmentAnalysis> = HashMap::new();
    for chunk in files.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(", ");
        let sql = format!("SELECT * FROM segment_analysis WHERE file_id IN ({marks})");
        let mut query = sqlx::query_as::<_, models::SegmentAnalysis>(sqlx::AssertSqlSafe(sql));
        for file in chunk {
            query = query.bind(file.id);
        }
        for a in query.fetch_all(db).await? {
            analysed.insert(a.file_id, a);
        }
    }
    Ok(files
        .iter()
        .filter(|file| match analysed.get(&file.id) {
            None => true,
            Some(a) => {
                !(a.size_bytes == file.size_bytes && a.mtime == file.mtime && a.version >= version)
            }
        })
        .map(|f| f.id)
        .collect())
}

/// What was found in a file before it changed is no longer where it was.
async fn forget_changed(db: &Pool, pending: &HashSet<i64>) -> sqlx::Result<()> {
    let ids: Vec<i64> = pending.iter().copied().collect();
    for chunk in ids.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(", ");
        let sql =
            format!("DELETE FROM media_segments WHERE file_id IN ({marks}) AND source != 'manual'");
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for id in chunk {
            query = query.bind(id);
        }
        query.execute(db).await?;
    }
    Ok(())
}

impl Segments {
    async fn compare_fingerprints(
        &self,
        episodes: &[Episode],
        pending: &HashSet<i64>,
        progress: &Progress,
    ) -> anyhow::Result<(usize, usize)> {
        // Episodes come ordered by season: one chunk per season.
        let mut seasons: Vec<Vec<&Episode>> = vec![];
        for episode in episodes {
            match seasons.last_mut() {
                Some(season) if season[0].season_id == episode.season_id => season.push(episode),
                _ => seasons.push(vec![episode]),
            }
        }
        let due: Vec<Vec<&Episode>> = seasons
            .into_iter()
            .filter(|season| {
                season.len() >= 2 && season.iter().any(|e| pending.contains(&e.file.id))
            })
            .collect();

        let (mut compared, mut found) = (0, 0);
        for (n, season) in due.iter().enumerate() {
            let label = season[0].season_label.clone();
            progress(Phase::Fingerprints, n, due.len(), Some(label.clone()));
            let saved = self.compare_season(season).await?;
            tracing::info!("Segments: {label}: {saved} segment(s)");
            progress(Phase::Fingerprints, n + 1, due.len(), None);
            compared += 1;
            found += saved;
        }
        Ok((compared, found))
    }

    async fn compare_season(&self, season: &[&Episode]) -> anyhow::Result<usize> {
        let mut ordered: Vec<&Episode> = season.to_vec();
        ordered.sort_by_key(|e| (e.episode_number.unwrap_or(i64::MAX), e.file.id));
        let concurrency = self.settings.get().segments_threads.max(1) as usize;
        let item_ms = fingerprint::item_ms();
        let min_items = (15_000.0 / item_ms) as i64;
        let max_shift = (180_000.0 / item_ms) as i64;

        let mut total = 0;
        for region in [Region::Intro, Region::Credits] {
            let owned: Vec<(Segments, MediaFile)> = ordered
                .iter()
                .map(|e| (self.clone(), e.file.clone()))
                .collect();
            let prints: Vec<Option<Print>> = futures::stream::iter(owned)
                .map(|(segments, file)| async move { segments.fingerprint_of(&file, region).await })
                .buffered(concurrency)
                .collect()
                .await;
            let prints = Arc::new(prints);
            let count = prints.len();

            let mut candidates: HashMap<usize, Vec<(i64, i64)>> = HashMap::new();
            for i in 0..count {
                for j in (i + 1)..=(count - 1).min(i + NEIGHBOURS) {
                    let (Some(a), Some(b)) = (&prints[i], &prints[j]) else {
                        continue;
                    };
                    let (ai, bi) = (a.items.clone(), b.items.clone());
                    // CPU-bound: off the async runtime.
                    let found = tokio::task::spawn_blocking(move || {
                        fingerprint::longest_shared(&ai, &bi, max_shift, min_items)
                    })
                    .await?;
                    if let Some(m) = found {
                        candidates
                            .entry(i)
                            .or_default()
                            .push(candidate(a, m.a_start, m.a_end));
                        candidates
                            .entry(j)
                            .or_default()
                            .push(candidate(b, m.b_start, m.b_end));
                    }
                }
            }

            for (i, episode) in ordered.iter().enumerate() {
                let found = consensus(
                    region,
                    candidates.get(&i).map_or(&[], Vec::as_slice),
                    episode.file.duration_ms,
                );
                if let Some(segment) = found
                    && save(&self.db, episode.file.id, &segment).await?
                {
                    total += 1;
                }
            }
        }
        Ok(total)
    }

    /// None when there's none; a failure is logged, and the episode left out of the comparisons.
    async fn fingerprint_of(&self, file: &MediaFile, region: Region) -> Option<Print> {
        match prints::of(&self.ffmpeg, &self.data_dir, file, region).await {
            Ok(Some(print)) => {
                let items = fingerprint::without_silence(&print.items);
                Some(Print {
                    items: Arc::new(items),
                    offset_ms: print.offset_ms,
                })
            }
            Ok(None) => None,
            Err(message) => {
                tracing::warn!("Segments: {message}");
                None
            }
        }
    }
}

fn candidate(print: &Print, first: i64, last: i64) -> (i64, i64) {
    let item_ms = fingerprint::item_ms();
    (
        print.offset_ms + (first as f64 * item_ms).round() as i64 + START_BIAS_MS,
        print.offset_ms + ((last + 1) as f64 * item_ms).round() as i64 + END_BIAS_MS,
    )
}

/// Where most of an episode's comparisons put its intro or credits, if it's plausible there.
pub fn consensus(
    region: Region,
    candidates: &[(i64, i64)],
    duration_ms: Option<i64>,
) -> Option<Found> {
    if candidates.is_empty() {
        return None;
    }
    let median_start = median(candidates.iter().map(|c| c.0).collect());
    let median_end = median(candidates.iter().map(|c| c.1).collect());
    let agreeing: Vec<&(i64, i64)> = candidates
        .iter()
        .filter(|(start, stop)| {
            (start - median_start).abs() <= AGREE_MS && (stop - median_end).abs() <= AGREE_MS
        })
        .collect();
    if agreeing.is_empty() {
        return None;
    }
    let start = median(agreeing.iter().map(|c| c.0).collect());
    let duration = duration_ms.unwrap_or(0);
    let mut stop = median(agreeing.iter().map(|c| c.1).collect());
    if duration > 0 {
        stop = stop.min(duration);
    }
    let confidence = match agreeing.len() {
        1 => 0.65,
        2 => 0.8,
        _ => 0.95,
    };
    plausible(region, start, stop, duration, confidence)
}

fn plausible(
    region: Region,
    start: i64,
    stop: i64,
    duration: i64,
    confidence: f64,
) -> Option<Found> {
    match region {
        Region::Intro => ((MIN_MS..=MAX_INTRO_MS).contains(&(stop - start))
            && start <= MAX_INTRO_START_MS)
            .then(|| found(Kind::Intro, start, stop, confidence)),
        Region::Credits => {
            if (MIN_MS..=MAX_CREDITS_MS).contains(&(stop - start))
                && !(duration > 0 && start < duration / 2)
            {
                let stop = if duration > 0 && duration - stop < CREDITS_TO_END_MS {
                    duration
                } else {
                    stop
                };
                Some(found(Kind::Credits, start, stop, confidence))
            } else {
                None
            }
        }
    }
}

fn found(kind: Kind, start_ms: i64, end_ms: i64, confidence: f64) -> Found {
    Found {
        kind,
        start_ms,
        end_ms,
        source: "fingerprint",
        confidence,
    }
}

fn median(mut values: Vec<i64>) -> i64 {
    values.sort();
    values[values.len() / 2]
}

/// Replaces the file's segment of that type, unless it's manual or surer. Whether it did.
pub async fn save(db: &Pool, file_id: i64, found: &Found) -> sqlx::Result<bool> {
    let result = sqlx::query(
        "INSERT INTO media_segments (file_id, type, start_ms, end_ms, source, confidence, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?) ON CONFLICT (file_id, type) DO UPDATE SET \
         start_ms = excluded.start_ms, end_ms = excluded.end_ms, source = excluded.source, \
         confidence = excluded.confidence, created_at = excluded.created_at \
         WHERE media_segments.source != 'manual' AND media_segments.confidence <= excluded.confidence",
    )
    .bind(file_id)
    .bind(found.kind.as_str())
    .bind(found.start_ms)
    .bind(found.end_ms)
    .bind(found.source)
    .bind(Numeric(found.confidence))
    .bind(Ts::now())
    .execute(db)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// An episode's file and where in the library it is.
struct Episode {
    season_id: i64,
    season_label: String,
    episode_number: Option<i64>,
    file: MediaFile,
}

#[derive(FromRow)]
struct EpisodeRow {
    season_id: i64,
    show_title: String,
    season_title: Option<String>,
    season_number: Option<i64>,
    episode_number: Option<i64>,
    #[sqlx(flatten)]
    file: models::MediaFile,
}

async fn episode_files(db: &Pool, library_id: i64) -> sqlx::Result<Vec<Episode>> {
    let rows: Vec<EpisodeRow> = sqlx::query_as(
        "SELECT season.id AS season_id, show.title AS show_title, season.title AS season_title, \
         season.season_number AS season_number, e.episode_number AS episode_number, f.* \
         FROM items e \
         JOIN items season ON season.id = e.parent_id \
         JOIN items show ON show.id = season.parent_id \
         JOIN item_files l ON l.item_id = e.id \
         JOIN media_files f ON f.id = l.file_id \
         WHERE e.type = 'episode' AND e.library_id = ? AND f.probe_error IS NULL \
         ORDER BY season.id, e.episode_number, f.id",
    )
    .bind(library_id)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let season = r.season_title.unwrap_or_else(|| {
                format!(
                    "Season {}",
                    r.season_number.map(|n| n.to_string()).unwrap_or_default()
                )
            });
            Episode {
                season_id: r.season_id,
                season_label: format!("{} · {season}", r.show_title),
                episode_number: r.episode_number,
                file: r.file.into(),
            }
        })
        .collect())
}

async fn movie_files(db: &Pool, library_id: i64) -> sqlx::Result<Vec<MediaFile>> {
    let rows: Vec<models::MediaFile> = sqlx::query_as(
        "SELECT f.* FROM items m \
         JOIN item_files l ON l.item_id = m.id \
         JOIN media_files f ON f.id = l.file_id \
         WHERE m.type = 'movie' AND m.library_id = ? AND f.probe_error IS NULL \
         ORDER BY f.id",
    )
    .bind(library_id)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(MediaFile::from).collect())
}

#[cfg(test)]
mod tests;
