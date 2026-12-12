//! Intros, credits and recaps, where players show a skip button. Found in the background by
//! [`Queue`], nightly, with [`detector::analyse`]. The `segment_analysis` table (a file looked through as it was, by
//! which version) is kept by the detector.
//!
//! The queue runs the detector one library at a time, as nightly maintenance:
//!
//! * in the nightly window (`nightly_window`): when it opens every library is queued; when it
//!   closes the run is stopped and the rest dropped. The detector saves as it goes, so the next
//!   window carries on with the files not looked through yet. Checked once a minute, so each may
//!   be up to a minute late.
//! * `segments_enabled` false: nothing is queued.
//! * `segments_threads`: how many fingerprints ffmpeg makes at once.
//!
//! A run that fails is listed among [`SegmentStatus`]'s failures, which are forgotten when the
//! server restarts.

pub mod chapters;
pub mod detector;
pub mod prints;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::NaiveDateTime;
use serde::Serialize;
use sqlx::FromRow;
use tokio::sync::OnceCell;
use tokio::task::AbortHandle;

use crate::config::SharedSettings;
use crate::db::{Numeric, Pool, TsUsec};
use crate::ffmpeg::Ffmpeg;
use detector::Phase;

const FAILURES_KEPT: usize = 20;
const CHECK_EVERY: Duration = Duration::from_secs(60);

/// An intro, credits or recap of a file, where a player shows a skip button. At most one of each
/// type per file. `source` says how it was found, `confidence` (0 to 1) how sure that is: a
/// later finding replaces it only if it's as sure, and a `manual` one is never replaced.
#[derive(Clone, Debug, FromRow)]
pub struct Segment {
    pub id: i64,
    pub file_id: i64,
    /// intro, credits or recap.
    #[sqlx(rename = "type")]
    pub segment_type: String,
    pub start_ms: i64,
    pub end_ms: i64,
    /// chapter, fingerprint or manual.
    pub source: String,
    pub confidence: Numeric,
    pub created_at: crate::db::Ts,
}

#[derive(Clone, Debug)]
struct Run {
    /// Told apart from the run before it, so a run that was stopped can't touch the next.
    id: u64,
    library_id: i64,
    started_at: TsUsec,
    phase: Phase,
    done: usize,
    total: usize,
    current: Option<String>,
    abort: Option<AbortHandle>,
}

#[derive(Default)]
struct Inner {
    queue: VecDeque<i64>,
    running: Option<Run>,
    completed: i64,
    /// Newest first.
    failed: Vec<Failure>,
    /// When the window the libraries were last queued in opened, so each window queues them once.
    window_opened: Option<NaiveDateTime>,
    next_run_id: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub library_id: i64,
    pub message: String,
    pub at: TsUsec,
}

/// Finds intros, credits and recaps in the background, and reads them back. Cheap to clone.
#[derive(Clone)]
pub struct Segments {
    db: Pool,
    ffmpeg: Ffmpeg,
    settings: SharedSettings,
    data_dir: PathBuf,
    /// Whether ffmpeg has the chromaprint muxer: asked once, then remembered.
    chromaprint: Arc<OnceCell<bool>>,
    inner: Arc<Mutex<Inner>>,
}

impl Segments {
    pub fn new(db: Pool, ffmpeg: Ffmpeg, settings: SharedSettings, data_dir: PathBuf) -> Self {
        Segments {
            db,
            ffmpeg,
            settings,
            data_dir,
            chromaprint: Arc::default(),
            inner: Arc::default(),
        }
    }

    /// The file's segments, by start. Empty until it's been looked through.
    pub async fn list_for_file(&self, file_id: i64) -> sqlx::Result<Vec<Segment>> {
        sqlx::query_as("SELECT * FROM media_segments WHERE file_id = ? ORDER BY start_ms, id")
            .bind(file_id)
            .fetch_all(&self.db)
            .await
    }

    /// Whether ffmpeg has the chromaprint muxer. Without it, segments are found from chapter
    /// titles only. Asked once, then remembered until the server restarts.
    pub async fn fingerprints_available(&self) -> bool {
        *self
            .chromaprint
            .get_or_init(|| async {
                match prints::chromaprint(&self.ffmpeg).await {
                    Ok(found) => found,
                    Err(e) => {
                        tracing::warn!("could not list ffmpeg's muxers: {e}");
                        false
                    }
                }
            })
            .await
    }

    /// What's running, waiting and failed: the API's `SegmentStatus`.
    pub async fn status(&self) -> SegmentStatus {
        let enabled = self.settings.get().segments_enabled;
        let fingerprints = enabled && self.fingerprints_available().await;
        let inner = self.inner.lock().unwrap();
        SegmentStatus {
            enabled,
            fingerprints,
            queued: inner.queue.iter().copied().collect(),
            running: inner.running.as_ref().map(|r| SegmentRunning {
                library_id: r.library_id,
                started_at: r.started_at,
                phase: r.phase.as_str(),
                done: r.done,
                total: r.total,
                current: r.current.clone(),
            }),
            completed: inner.completed,
            failed: inner.failed.clone(),
        }
    }

    /// Drops the library from the queue, and stops its run if it's running.
    pub fn cancel(&self, library_id: i64) {
        let running_it = {
            let mut inner = self.inner.lock().unwrap();
            inner.queue.retain(|id| *id != library_id);
            inner
                .running
                .as_ref()
                .is_some_and(|r| r.library_id == library_id)
        };
        if running_it {
            self.stop_running();
            self.run_next();
        }
    }

    fn stop_running(&self) {
        let run = self.inner.lock().unwrap().running.take();
        if let Some(abort) = run.and_then(|r| r.abort) {
            abort.abort();
        }
    }

    /// Starts the next library's run, unless one is going.
    fn run_next(&self) {
        let (run_id, library_id) = {
            let mut inner = self.inner.lock().unwrap();
            if inner.running.is_some() {
                return;
            }
            let Some(library_id) = inner.queue.pop_front() else {
                return;
            };
            inner.next_run_id += 1;
            let run_id = inner.next_run_id;
            inner.running = Some(Run {
                id: run_id,
                library_id,
                started_at: TsUsec::now(),
                phase: Phase::Chapters,
                done: 0,
                total: 0,
                current: None,
                abort: None,
            });
            (run_id, library_id)
        };

        let worker = {
            let segments = self.clone();
            tokio::spawn(async move {
                let progress: detector::Progress = {
                    let segments = segments.clone();
                    Arc::new(move |phase, done, total, current| {
                        let mut inner = segments.inner.lock().unwrap();
                        if let Some(run) = inner.running.as_mut().filter(|r| r.id == run_id) {
                            run.phase = phase;
                            run.done = done;
                            run.total = total;
                            run.current = current;
                        }
                    })
                };
                segments.analyse(library_id, progress).await
            })
        };
        if let Some(run) = self
            .inner
            .lock()
            .unwrap()
            .running
            .as_mut()
            .filter(|r| r.id == run_id)
        {
            run.abort = Some(worker.abort_handle());
        }

        let segments = self.clone();
        tokio::spawn(async move {
            let result = match worker.await {
                Ok(Ok(_)) => Ok(()),
                Ok(Err(e)) => Err(format!("{e:#}")),
                // Stopped: whoever stopped it has dealt with the state.
                Err(e) if e.is_cancelled() => return,
                Err(e) => Err(e.to_string()),
            };
            {
                let mut inner = segments.inner.lock().unwrap();
                if inner.running.as_ref().is_none_or(|r| r.id != run_id) {
                    return;
                }
                inner.running = None;
                match result {
                    Ok(()) => inner.completed += 1,
                    Err(message) => {
                        tracing::error!(
                            "Segment detection for library {library_id} failed: {message}"
                        );
                        inner.failed.insert(
                            0,
                            Failure {
                                library_id,
                                message,
                                at: TsUsec::now(),
                            },
                        );
                        inner.failed.truncate(FAILURES_KEPT);
                    }
                }
            }
            segments.run_next();
        });
    }

    async fn check_window(&self) {
        let opened = crate::nightly_window::opened_at_now(&self.settings);
        match opened {
            None => {
                let busy = {
                    let mut inner = self.inner.lock().unwrap();
                    let busy = inner.running.is_some() || !inner.queue.is_empty();
                    inner.queue.clear();
                    busy
                };
                if busy {
                    tracing::info!("Segment detection window closed: stopping until the next one");
                }
                self.stop_running();
            }
            Some(opened) => {
                if self.inner.lock().unwrap().window_opened == Some(opened) {
                    return;
                }
                let ids: Vec<(i64,)> = match sqlx::query_as("SELECT id FROM libraries ORDER BY id")
                    .fetch_all(&self.db)
                    .await
                {
                    Ok(ids) => ids,
                    Err(e) => {
                        tracing::error!("Listing the libraries for segment detection failed: {e}");
                        return;
                    }
                };
                tracing::info!(
                    "Segment detection window open: queueing {} libraries",
                    ids.len()
                );
                {
                    let mut inner = self.inner.lock().unwrap();
                    inner.queue = ids.into_iter().map(|(id,)| id).collect();
                    inner.window_opened = Some(opened);
                }
                self.run_next();
            }
        }
    }

    /// Starts the background work (from `AppState::start`): the nightly window's check, once a
    /// minute.
    pub fn spawn(&self) {
        let segments = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(CHECK_EVERY);
            loop {
                tick.tick().await;
                if segments.settings.get().segments_enabled {
                    segments.check_window().await;
                }
            }
        });
    }
}

/// `SegmentStatus`, as the API renders it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentStatus {
    pub enabled: bool,
    pub fingerprints: bool,
    pub queued: Vec<i64>,
    pub running: Option<SegmentRunning>,
    pub completed: i64,
    pub failed: Vec<Failure>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentRunning {
    pub library_id: i64,
    pub started_at: TsUsec,
    pub phase: &'static str,
    pub done: usize,
    pub total: usize,
    pub current: Option<String>,
}

#[cfg(test)]
mod tests;
