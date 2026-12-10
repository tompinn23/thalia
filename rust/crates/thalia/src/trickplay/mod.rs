//! Port of lib/thalia/trickplay.ex, trickplay/*.ex.
//! OWNER: wave-2 background-jobs agent.
//!
//! [`sheets`] makes and finds one file's thumbnails; [`Queue`] makes them in the background, so
//! a request never waits for ffmpeg. Files wait in a queue, and up to `workers` of them are made
//! at once, each by its own ffmpeg at lower priority (see `ffmpeg`).
//!
//! What gets queued: the files without thumbnails of libraries with `auto_trickplay` on, when
//! the nightly window opens ([`queue_due`]; checked once a minute), and whatever an admin asks
//! for ([`enqueue_library`]), at once, auto trickplay or not. When the window closes the files
//! still waiting are dropped; those being made finish. A file ffmpeg failed on is left out of
//! the nightly queueing, restarts included, until it changes; [`enqueue_library`] retries it.
//!
//! Each file's outcome is published on [`TOPIC`] as the event `trickplay`, with the payload
//! `{"fileId": 1, "outcome": "made" | "unavailable" | "failed", "message": ...}`.
//!
//! The settings take `trickplay_enabled` (false: nothing is queued or made) and
//! `trickplay_workers` (default: half the cores, one to four), besides the layout's.

pub mod failure;
pub mod sheets;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::NaiveDateTime;
use serde::Serialize;
use serde_json::json;
use sqlx::FromRow;

use crate::db::TsUsec;
use crate::db::models;
use crate::media::MediaFile;
use crate::state::AppState;

pub use sheets::{Layout, LayoutError, MakeError, generate, layout, made_layout, ready, sheet};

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

/// Handle kept in `AppState::services`.
pub struct Queue {
    inner: Mutex<Inner>,
}

impl Queue {
    pub fn new() -> Self {
        Queue {
            inner: Mutex::new(Inner::default()),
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
    fn queue(&self, state: &AppState, ids: &[i64]) -> usize {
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
        start_workers(state);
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
    pub async fn status(&self, state: &AppState) -> sqlx::Result<TrickplayStatus> {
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
        let failures = failure::current(state.db(), Some(FAILURES_SHOWN)).await?;
        let ids: Vec<i64> = next
            .iter()
            .copied()
            .chain(running.iter().map(|r| r.file_id))
            .chain(failures.iter().map(|f| f.file_id))
            .collect();
        let labels = labels(state, &ids).await?;
        let label = |id: i64| labels.get(&id).cloned().unwrap_or_else(Label::unknown);
        Ok(TrickplayStatus {
            enabled: state.settings().trickplay_enabled,
            workers: workers(state),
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
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

/// Half the cores, from one to four: they run niced, but each is a whole ffmpeg decoding a film.
fn workers(state: &AppState) -> usize {
    match state.settings().trickplay_workers {
        Some(n) => n.max(1) as usize,
        None => std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .div_euclid(2)
            .clamp(1, 4),
    }
}

/// Starts workers on the files waiting, up to the number allowed.
fn start_workers(state: &AppState) {
    let limit = workers(state);
    let queue = &state.services.trickplay;
    loop {
        let next = {
            let mut inner = queue.inner.lock().unwrap();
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
        let state = state.clone();
        tokio::spawn(async move {
            // The work runs in a task of its own, so a panic is a failed file, not a lost worker.
            let worker = {
                let state = state.clone();
                tokio::spawn(async move { make(&state, file_id).await })
            };
            let outcome = match worker.await {
                Ok(outcome) => outcome,
                Err(e) => {
                    tracing::error!("Trickplay for file {file_id} crashed: {e}");
                    Outcome::Failed(e.to_string())
                }
            };
            finish(&state, file_id, outcome);
        });
    }
}

fn finish(state: &AppState, file_id: i64, outcome: Outcome) {
    {
        let mut inner = state.services.trickplay.inner.lock().unwrap();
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
    state.events.publish(
        TOPIC,
        "trickplay",
        json!({ "fileId": file_id, "outcome": name, "message": message }),
    );
    start_workers(state);
}

/// Runs in the worker's task.
async fn make(state: &AppState, file_id: i64) -> Outcome {
    let file = match crate::media::load_file(state.db(), file_id).await {
        Ok(Some(file)) => file,
        Ok(None) => return Outcome::Unavailable,
        Err(e) => return Outcome::Failed(e.to_string()),
    };
    let started = Instant::now();
    let queue = &state.services.trickplay;
    match generate(state, &file, |done, total| {
        queue.progress(file_id, done, total)
    })
    .await
    {
        Ok(()) => {
            let _ = failure::delete(state.db(), &[file_id]).await;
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
            if let Err(e) = failure::record(state.db(), &file, &message).await {
                tracing::error!("Recording the trickplay failure of {} failed: {e}", file.path);
            }
            Outcome::Failed(message)
        }
    }
}

// --- what gets queued ------------------------------------------------------------------------

/// The library's probed files without thumbnails.
async fn unmade(state: &AppState, library_id: i64) -> sqlx::Result<Vec<MediaFile>> {
    let rows: Vec<models::MediaFile> = sqlx::query_as(
        "SELECT * FROM media_files WHERE library_id = ? AND probe_error IS NULL ORDER BY path",
    )
    .bind(library_id)
    .fetch_all(state.db())
    .await?;
    Ok(rows
        .into_iter()
        .map(MediaFile::from)
        .filter(|f| !ready(state, f))
        .collect())
}

/// Queues trickplay for a library's files that have none, whether or not it has auto trickplay
/// on, retrying those ffmpeg failed on (Thalia.Trickplay.Queue.queue_library/1).
/// `libraries::queue_trickplay` checks that trickplay is on first. Returns how many were queued:
/// files made, queued or being made already don't count.
pub async fn enqueue_library(state: &AppState, library_id: i64) -> anyhow::Result<usize> {
    anyhow::ensure!(
        state.settings().trickplay_enabled,
        "trickplay is turned off"
    );
    let ids: Vec<i64> = unmade(state, library_id)
        .await?
        .into_iter()
        .map(|f| f.id)
        .collect();
    failure::delete(state.db(), &ids).await?;
    Ok(state.services.trickplay.queue(state, &ids))
}

/// Queues the files of every library with auto trickplay on that have no thumbnails and haven't
/// failed as they are now: what the nightly window does as it opens. Returns how many were
/// queued.
pub async fn queue_due(state: &AppState) -> anyhow::Result<usize> {
    let failed: HashSet<i64> = failure::current(state.db(), None)
        .await?
        .into_iter()
        .map(|f| f.file_id)
        .collect();
    let libraries: Vec<(i64,)> =
        sqlx::query_as("SELECT id FROM libraries WHERE auto_trickplay ORDER BY id")
            .fetch_all(state.db())
            .await?;
    let mut ids = vec![];
    for (library_id,) in libraries {
        ids.extend(
            unmade(state, library_id)
                .await?
                .into_iter()
                .map(|f| f.id)
                .filter(|id| !failed.contains(id)),
        );
    }
    Ok(state.services.trickplay.queue(state, &ids))
}

/// What the nightly window did since the last check: queue files as it opens, drop the waiting
/// ones as it closes.
async fn check_window(state: &AppState) {
    let opened = crate::nightly_window::opened_at_now(state);
    let queue = &state.services.trickplay;
    {
        let mut inner = queue.inner.lock().unwrap();
        if inner.window_opened == opened {
            return;
        }
        inner.window_opened = opened;
    }
    if opened.is_none() {
        let dropped = queue.drop_waiting();
        tracing::info!("Trickplay window closed: dropped {dropped} waiting file(s)");
    } else {
        tracing::info!("Trickplay window open: queueing files without thumbnails");
        let state = state.clone();
        tokio::spawn(async move {
            if let Err(e) = queue_due(&state).await {
                tracing::error!("Queueing trickplay failed: {e:#}");
            }
        });
    }
}

/// Starts the background work (from `AppState::start`): the nightly window's check, once a
/// minute.
pub async fn start(state: &AppState) -> anyhow::Result<()> {
    if !state.settings().trickplay_enabled {
        tracing::info!("Trickplay is turned off");
    }
    let state = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(CHECK_EVERY);
        loop {
            tick.tick().await;
            if state.settings().trickplay_enabled {
                check_window(&state).await;
            }
        }
    });
    Ok(())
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
                let number = format!(
                    "S{}E{}",
                    pad(self.season_number),
                    pad(self.episode_number)
                );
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
async fn labels(state: &AppState, file_ids: &[i64]) -> sqlx::Result<HashMap<i64, Label>> {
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
        .fetch_all(state.db())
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
