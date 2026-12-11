//! [`sheets`] makes and finds one file's thumbnails; [`Trickplay`] makes them in the background, so
//! a request never waits for ffmpeg. Files wait in a queue, and up to `workers` of them are made
//! at once, each by its own ffmpeg at lower priority (see `ffmpeg`).
//!
//! What gets queued: the files without thumbnails of libraries with `auto_trickplay` on, when
//! the nightly window opens ([`Trickplay::queue_due`]; checked once a minute), and whatever an admin asks
//! for ([`Trickplay::enqueue_library`]), at once, auto trickplay or not. When the window closes the files
//! still waiting are dropped; those being made finish. A file ffmpeg failed on is left out of
//! the nightly queueing, restarts included, until it changes; [`Trickplay::enqueue_library`] retries it.
//!
//! Each file's outcome is published on [`TOPIC`] as the event `trickplay`, with the payload
//! `{"fileId": 1, "outcome": "made" | "unavailable" | "failed", "message": ...}`.
//!
//! The settings take `trickplay_enabled` (false: nothing is queued or made) and
//! `trickplay_workers` (default: half the cores, one to four), besides the layout's.

pub mod failure;
pub mod sheets;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::NaiveDateTime;
use serde::Serialize;
use serde_json::json;
use sqlx::FromRow;

use crate::config::SharedSettings;
use crate::db::models;
use crate::db::{Pool, TsUsec};
use crate::error::ApiError;
use crate::events::Events;
use crate::ffmpeg::Ffmpeg;
use crate::media::{Media, MediaFile};

pub use sheets::{Layout, LayoutError, MakeError, Params};

/// The events topic each file's outcome goes out on.
pub const TOPIC: &str = "trickplay";
const NEXT_SHOWN: usize = 10;
const FAILURES_SHOWN: i64 = 20;
const CHECK_EVERY: Duration = Duration::from_secs(60);

/// How a file's turn ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Made,
    Unavailable,
    Failed(String),
}

#[derive(Clone, Debug)]
struct Running {
    file_id: i64,
    started_at: TsUsec,
    done: u64,
    total: u64,
}

#[derive(Default)]
struct Inner {
    /// File ids waiting.
    queue: VecDeque<i64>,
    /// Those waiting or being made, so none is queued twice.
    pending: HashSet<i64>,
    running: Vec<Running>,
    completed: i64,
    /// The files queued since the queue last ran dry, and how many of them are finished (made,
    /// skipped or failed).
    batch_done: i64,
    batch_total: i64,
    /// When the nightly window the files were last queued in opened, None outside it, so each
    /// window queues them once.
    window_opened: Option<NaiveDateTime>,
}

/// Makes and finds trickplay thumbnails, and queues them for the background workers. Cheap to
/// clone.
#[derive(Clone)]
pub struct Trickplay {
    db: Pool,
    events: Events,
    ffmpeg: Ffmpeg,
    media: Media,
    settings: SharedSettings,
    data_dir: PathBuf,
    inner: Arc<Mutex<Inner>>,
}

#[derive(Debug, thiserror::Error)]
pub enum TrickplayError {
    #[error("not found")]
    NotFound,
    #[error("trickplay is turned off")]
    Disabled,
    #[error(transparent)]
    Db(#[from] sqlx::Error),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

impl From<TrickplayError> for ApiError {
    fn from(e: TrickplayError) -> Self {
        match e {
            TrickplayError::NotFound => ApiError::not_found(),
            TrickplayError::Disabled => ApiError::trickplay_disabled(),
            TrickplayError::Db(e) => e.into(),
            TrickplayError::Other(e) => e.into(),
        }
    }
}

impl Trickplay {
    pub fn new(
        db: Pool,
        events: Events,
        ffmpeg: Ffmpeg,
        media: Media,
        settings: SharedSettings,
        data_dir: PathBuf,
    ) -> Self {
        Trickplay {
            db,
            events,
            ffmpeg,
            media,
            settings,
            data_dir,
            inner: Arc::default(),
        }
    }

    /// Drops the files waiting; those being made carry on. Returns how many were dropped.
    pub fn clear(&self) -> usize {
        let dropped = self.drop_waiting();
        if dropped > 0 {
            tracing::info!("Dropped {dropped} file(s) from the trickplay queue");
        }
        dropped
    }

    fn drop_waiting(&self) -> usize {
        let mut inner = self.inner.lock().unwrap();
        let dropped: Vec<i64> = inner.queue.drain(..).collect();
        for id in &dropped {
            inner.pending.remove(id);
        }
        inner.batch_total -= dropped.len() as i64;
        dropped.len()
    }

    /// Queues the files not queued or being made already, and starts workers. How many were new.
    fn queue(&self, ids: &[i64]) -> usize {
        let new = {
            let mut inner = self.inner.lock().unwrap();
            // A new batch: progress counts from here.
            if inner.pending.is_empty() {
                inner.batch_done = 0;
                inner.batch_total = 0;
            }
            let mut new = vec![];
            for id in ids {
                if inner.pending.insert(*id) {
                    inner.queue.push_back(*id);
                    new.push(*id);
                }
            }
            inner.batch_total += new.len() as i64;
            new.len()
        };
        if new > 0 {
            tracing::info!("Queued {new} file(s) for trickplay");
        }
        self.start_workers();
        new
    }

    fn progress(&self, file_id: i64, done: u64, total: u64) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(run) = inner.running.iter_mut().find(|r| r.file_id == file_id) {
            run.done = done;
            run.total = total;
        }
    }

    /// What's running, waiting and failed: the API's `TrickplayStatus`.
    pub async fn status(&self) -> sqlx::Result<TrickplayStatus> {
        let (queued, next, mut running, completed, batch_done, batch_total) = {
            let inner = self.inner.lock().unwrap();
            (
                inner.queue.len(),
                inner
                    .queue
                    .iter()
                    .take(NEXT_SHOWN)
                    .copied()
                    .collect::<Vec<_>>(),
                inner.running.clone(),
                inner.completed,
                inner.batch_done,
                inner.batch_total,
            )
        };
        running.sort_by_key(|r| r.started_at);
        let failures = failure::current(&self.db, Some(FAILURES_SHOWN)).await?;
        let ids: Vec<i64> = next
            .iter()
            .copied()
            .chain(running.iter().map(|r| r.file_id))
            .chain(failures.iter().map(|f| f.file_id))
            .collect();
        let labels = labels(&self.db, &ids).await?;
        let label = |id: i64| labels.get(&id).cloned().unwrap_or_else(Label::unknown);
        Ok(TrickplayStatus {
            enabled: self.settings.get().trickplay_enabled,
            workers: self.workers(),
            queued,
            next: next
                .iter()
                // Files gone since are left out.
                .filter_map(|id| labels.get(id).map(|l| QueuedFile::new(*id, l)))
                .collect(),
            running: running
                .iter()
                .map(|r| RunningFile {
                    file: QueuedFile::new(r.file_id, &label(r.file_id)),
                    started_at: r.started_at,
                    done: r.done,
                    total: r.total,
                })
                .collect(),
            completed,
            batch_done,
            batch_total: batch_total.max(batch_done),
            failed: failures
                .into_iter()
                .map(|f| FailedFile {
                    file: QueuedFile::new(f.file_id, &label(f.file_id)),
                    path: f.path,
                    message: f.message,
                    at: f.failed_at,
                })
                .collect(),
        })
    }

    /// Half the cores, from one to four: they run niced, but each is a whole ffmpeg decoding a
    /// film.
    fn workers(&self) -> usize {
        match self.settings.get().trickplay_workers {
            Some(n) => n.max(1) as usize,
            None => std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
                .div_euclid(2)
                .clamp(1, 4),
        }
    }

    /// Starts workers on the files waiting, up to the number allowed.
    fn start_workers(&self) {
        let limit = self.workers();
        loop {
            let next = {
                let mut inner = self.inner.lock().unwrap();
                if inner.running.len() < limit {
                    inner.queue.pop_front().inspect(|id| {
                        inner.running.push(Running {
                            file_id: *id,
                            started_at: TsUsec::now(),
                            done: 0,
                            total: 0,
                        });
                    })
                } else {
                    None
                }
            };
            let Some(file_id) = next else { break };
            let trickplay = self.clone();
            tokio::spawn(async move {
                // The work runs in a task of its own, so a panic is a failed file, not a lost
                // worker.
                let worker = {
                    let trickplay = trickplay.clone();
                    tokio::spawn(async move { trickplay.make(file_id).await })
                };
                let outcome = match worker.await {
                    Ok(outcome) => outcome,
                    Err(e) => {
                        tracing::error!("Trickplay for file {file_id} crashed: {e}");
                        Outcome::Failed(e.to_string())
                    }
                };
                trickplay.finish(file_id, outcome);
            });
        }
    }

    fn finish(&self, file_id: i64, outcome: Outcome) {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.running.retain(|r| r.file_id != file_id);
            inner.pending.remove(&file_id);
            if outcome == Outcome::Made {
                inner.completed += 1;
            }
            inner.batch_done += 1;
        }
        let (name, message) = match &outcome {
            Outcome::Made => ("made", None),
            Outcome::Unavailable => ("unavailable", None),
            Outcome::Failed(m) => ("failed", Some(m.clone())),
        };
        self.events.publish(
            TOPIC,
            "trickplay",
            json!({ "fileId": file_id, "outcome": name, "message": message }),
        );
        self.start_workers();
    }

    /// Runs in the worker's task.
    async fn make(&self, file_id: i64) -> Outcome {
        let file = match self.media.load_file(file_id).await {
            Ok(Some(file)) => file,
            Ok(None) => return Outcome::Unavailable,
            Err(e) => return Outcome::Failed(e.to_string()),
        };
        let started = Instant::now();
        match self
            .generate(&file, |done, total| self.progress(file_id, done, total))
            .await
        {
            Ok(()) => {
                let _ = failure::delete(&self.db, &[file_id]).await;
                tracing::info!(
                    "Trickplay for {} made in {} ms",
                    file.path,
                    started.elapsed().as_millis()
                );
                Outcome::Made
            }
            Err(MakeError::Unavailable(message)) => {
                tracing::debug!("No trickplay for {}: {message}", file.path);
                Outcome::Unavailable
            }
            Err(MakeError::Failed(message)) => {
                tracing::warn!("Trickplay for {} failed: {message}", file.path);
                if let Err(e) = failure::record(&self.db, &file, &message).await {
                    tracing::error!(
                        "Recording the trickplay failure of {} failed: {e}",
                        file.path
                    );
                }
                Outcome::Failed(message)
            }
        }
    }

    // --- what gets queued --------------------------------------------------------------------

    /// The library's probed files without thumbnails.
    async fn unmade(&self, library_id: i64) -> sqlx::Result<Vec<MediaFile>> {
        let rows: Vec<models::MediaFile> = sqlx::query_as(
            "SELECT * FROM media_files WHERE library_id = ? AND probe_error IS NULL ORDER BY path",
        )
        .bind(library_id)
        .fetch_all(&self.db)
        .await?;
        Ok(rows
            .into_iter()
            .map(MediaFile::from)
            .filter(|f| !self.ready(f))
            .collect())
    }

    /// Queues trickplay (seek-bar thumbnails) for the library's files that have none, retrying
    /// those that failed. Returns how many files were queued (0 when all are made or queued).
    pub async fn queue_trickplay(&self, library_id: i64) -> Result<usize, TrickplayError> {
        let library = self
            .media
            .load_library(library_id)
            .await?
            .ok_or(TrickplayError::NotFound)?;
        if !self.settings.get().trickplay_enabled {
            return Err(TrickplayError::Disabled);
        }
        Ok(self.enqueue_library(library.id).await?)
    }

    /// Queues trickplay for a library's files that have none, whether or not it has auto
    /// trickplay on, retrying those ffmpeg failed on. [`Trickplay::queue_trickplay`] checks that
    /// trickplay is on first. Returns how many were queued: files made, queued or being made
    /// already don't count.
    pub async fn enqueue_library(&self, library_id: i64) -> anyhow::Result<usize> {
        anyhow::ensure!(
            self.settings.get().trickplay_enabled,
            "trickplay is turned off"
        );
        let ids: Vec<i64> = self
            .unmade(library_id)
            .await?
            .into_iter()
            .map(|f| f.id)
            .collect();
        failure::delete(&self.db, &ids).await?;
        Ok(self.queue(&ids))
    }

    /// Queues the files of every library with auto trickplay on that have no thumbnails and
    /// haven't failed as they are now: what the nightly window does as it opens. Returns how many
    /// were queued.
    pub async fn queue_due(&self) -> anyhow::Result<usize> {
        let failed: HashSet<i64> = failure::current(&self.db, None)
            .await?
            .into_iter()
            .map(|f| f.file_id)
            .collect();
        let libraries: Vec<(i64,)> =
            sqlx::query_as("SELECT id FROM libraries WHERE auto_trickplay ORDER BY id")
                .fetch_all(&self.db)
                .await?;
        let mut ids = vec![];
        for (library_id,) in libraries {
            ids.extend(
                self.unmade(library_id)
                    .await?
                    .into_iter()
                    .map(|f| f.id)
                    .filter(|id| !failed.contains(id)),
            );
        }
        Ok(self.queue(&ids))
    }

    /// What the nightly window did since the last check: queue files as it opens, drop the
    /// waiting ones as it closes.
    async fn check_window(&self) {
        let opened = crate::nightly_window::opened_at_now(&self.settings);
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.window_opened == opened {
                return;
            }
            inner.window_opened = opened;
        }
        if opened.is_none() {
            let dropped = self.drop_waiting();
            tracing::info!("Trickplay window closed: dropped {dropped} waiting file(s)");
        } else {
            tracing::info!("Trickplay window open: queueing files without thumbnails");
            let trickplay = self.clone();
            tokio::spawn(async move {
                if let Err(e) = trickplay.queue_due().await {
                    tracing::error!("Queueing trickplay failed: {e:#}");
                }
            });
        }
    }

    /// Starts the background work (from `AppState::start`): the nightly window's check, once a
    /// minute.
    pub fn spawn(&self) {
        if !self.settings.get().trickplay_enabled {
            tracing::info!("Trickplay is turned off");
        }
        let trickplay = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(CHECK_EVERY);
            loop {
                tick.tick().await;
                if trickplay.settings.get().trickplay_enabled {
                    trickplay.check_window().await;
                }
            }
        });
    }
}

// --- labels and status -----------------------------------------------------------------------

/// What a file is of: the movie, or the show and "S01E02 · Title" for an episode.
#[derive(Clone, Debug)]
struct Label {
    title: String,
    subtitle: Option<String>,
}

impl Label {
    fn unknown() -> Self {
        Label {
            title: "Unknown file".into(),
            subtitle: None,
        }
    }
}

#[derive(FromRow)]
struct LabelRow {
    id: i64,
    path: String,
    #[sqlx(rename = "type")]
    item_type: Option<String>,
    title: Option<String>,
    season_number: Option<i64>,
    episode_number: Option<i64>,
    show_title: Option<String>,
}

fn pad(n: Option<i64>) -> String {
    n.map_or("??".into(), |n| format!("{n:02}"))
}

impl LabelRow {
    fn label(self) -> Label {
        let basename = || {
            std::path::Path::new(&self.path)
                .file_name()
                .map_or_else(|| self.path.clone(), |n| n.to_string_lossy().into_owned())
        };
        match self.item_type.as_deref() {
            None => Label {
                title: basename(),
                subtitle: None,
            },
            Some("episode") => {
                let number = format!("S{}E{}", pad(self.season_number), pad(self.episode_number));
                Label {
                    subtitle: Some(match &self.title {
                        Some(t) => format!("{number} · {t}"),
                        None => number,
                    }),
                    title: self
                        .show_title
                        .clone()
                        .or(self.title.clone())
                        .unwrap_or_default(),
                }
            }
            Some(_) => Label {
                title: self.title.clone().unwrap_or_default(),
                subtitle: None,
            },
        }
    }
}

/// What each file is of: the movie, or the show and "S01E02 · Title" for an episode. A file the
/// organizer hasn't matched is labelled with its name. Files gone since are left out.
async fn labels(db: &Pool, file_ids: &[i64]) -> sqlx::Result<HashMap<i64, Label>> {
    let ids: HashSet<i64> = file_ids.iter().copied().collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    // Ids are integers: nothing to bind.
    let list = ids
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT f.id AS id, f.path AS path, i.type AS type, i.title AS title, \
         i.season_number AS season_number, i.episode_number AS episode_number, \
         show.title AS show_title \
         FROM media_files f \
         LEFT JOIN item_files l ON l.file_id = f.id \
         LEFT JOIN items i ON i.id = l.item_id \
         LEFT JOIN items season ON season.id = i.parent_id \
         LEFT JOIN items show ON show.id = season.parent_id \
         WHERE f.id IN ({list}) ORDER BY f.id, l.item_id"
    );
    let rows: Vec<LabelRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .fetch_all(db)
        .await?;
    let mut labels = HashMap::new();
    for row in rows {
        let id = row.id;
        labels.entry(id).or_insert_with(|| row.label());
    }
    Ok(labels)
}

/// `TrickplayStatus`, as the API renders it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrickplayStatus {
    pub enabled: bool,
    pub workers: usize,
    pub queued: usize,
    pub next: Vec<QueuedFile>,
    pub running: Vec<RunningFile>,
    pub completed: i64,
    pub batch_done: i64,
    pub batch_total: i64,
    pub failed: Vec<FailedFile>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedFile {
    pub file_id: i64,
    pub title: String,
    pub subtitle: Option<String>,
}

impl QueuedFile {
    fn new(file_id: i64, label: &Label) -> Self {
        QueuedFile {
            file_id,
            title: label.title.clone(),
            subtitle: label.subtitle.clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningFile {
    #[serde(flatten)]
    pub file: QueuedFile,
    pub started_at: TsUsec,
    pub done: u64,
    pub total: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedFile {
    #[serde(flatten)]
    pub file: QueuedFile,
    pub path: String,
    pub message: String,
    pub at: crate::db::Ts,
}

#[cfg(test)]
pub(crate) mod tests;
