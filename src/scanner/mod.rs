//! Runs library scans, one at a time (a queue, oldest first). [`Scanner::queue_scan`] makes the
//! `scans` row (`queued`) and hands it to the worker; the worker takes it to `running` (with
//! `started_at`), runs [`run`] and ends it `completed`, `failed` (with the error) or
//! `cancelled`, saving the final counters and `finished_at` and telling subscribers with
//! [`Scanner::broadcast_scan`] at each step.
//!
//! Scans stopped by a restart are failed when the scanner starts ("Server stopped during
//! scanning"). To learn that a scan finished, subscribe to the events ([`Scanner::subscribe`])
//! and wait for the `"scans"` topic's `"scan"` event with `status == "completed"` (the payload
//! is the API's `Scan`; see `tests::wait_for_completed`).

pub mod item_sync;
pub mod names;
pub mod naming_template;
pub mod organize;
pub mod run;
pub mod scans;
pub mod sidecars;
pub mod sort_titles;
pub mod timer;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use crate::db::models::Scan;
use crate::db::{Pool, TsUsec};
use crate::events::Events;
use crate::keyframes::Keyframes;
use crate::libraries::Libraries;
use crate::media::Media;
use crate::metadata::Metadata;
use crate::probe::Probe;

pub use scans::{SCANS_TOPIC, ScanError, scan_json};

/// The scan being run.
struct Running {
    scan_id: i64,
    library_id: i64,
    cancel: CancellationToken,
    /// The scan with its counters so far; its row gets them when it ends.
    progress: Option<Scan>,
    /// Becomes true once the scan has ended and its row is saved.
    finished: watch::Receiver<bool>,
}

#[derive(Default)]
struct Shared {
    /// `(scan id, library id)`, oldest first.
    queued: VecDeque<(i64, i64)>,
    running: Option<Running>,
}

struct Inner {
    shared: Mutex<Shared>,
    tx: mpsc::UnboundedSender<i64>,
    rx: Mutex<Option<mpsc::UnboundedReceiver<i64>>>,
}

/// Scans libraries: the `scans` rows, the queue that runs them one at a time, and the timer
/// that starts the timed ones. Cheap to clone.
#[derive(Clone)]
pub struct Scanner {
    db: Pool,
    events: Events,
    probe: Probe,
    media: Media,
    libraries: Libraries,
    keyframes: Keyframes,
    metadata: Metadata,
    inner: Arc<Inner>,
}

impl Scanner {
    pub fn new(
        db: Pool,
        events: Events,
        probe: Probe,
        media: Media,
        libraries: Libraries,
        keyframes: Keyframes,
        metadata: Metadata,
    ) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Scanner {
            db,
            events,
            probe,
            media,
            libraries,
            keyframes,
            metadata,
            inner: Arc::new(Inner {
                shared: Mutex::default(),
                tx,
                rx: Mutex::new(Some(rx)),
            }),
        }
    }

    /// Starts the worker that runs queued scans, if it isn't running yet.
    fn ensure_worker(&self) {
        let Some(rx) = self.inner.rx.lock().unwrap().take() else {
            return;
        };
        tokio::spawn(self.clone().worker(rx));
    }

    /// The libraries with a scan queued or running, as `(scan id, library id)`, running first.
    pub fn live(&self) -> Vec<(i64, i64)> {
        let shared = self.inner.shared.lock().unwrap();
        shared
            .running
            .iter()
            .map(|r| (r.scan_id, r.library_id))
            .chain(shared.queued.iter().copied())
            .collect()
    }

    /// Starts the background work (from `AppState::start`): fails the scans a stop left behind,
    /// and starts the timed scans (see [`timer`]).
    pub async fn start(&self) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE scans SET status = 'failed', error = 'Server stopped during scanning', \
             finished_at = ? WHERE status IN ('queued', 'running')",
        )
        .bind(TsUsec::now())
        .execute(&self.db)
        .await?;
        self.ensure_worker();
        self.spawn_timer();
        Ok(())
    }

    /// Hands a queued scan (its `scans` row, made by [`Scanner::queue_scan`]) to the worker.
    fn enqueue(&self, scan: &Scan) {
        self.ensure_worker();
        self.inner
            .shared
            .lock()
            .unwrap()
            .queued
            .push_back((scan.id, scan.library_id));
        let _ = self.inner.tx.send(scan.id);
    }

    /// Stops the library's scan, queued or running, saving it as cancelled ("Cancelled").
    /// Returns when it has ended.
    pub async fn cancel_scan(&self, library_id: i64) -> sqlx::Result<()> {
        let running = {
            let shared = self.inner.shared.lock().unwrap();
            shared
                .running
                .as_ref()
                .filter(|r| r.library_id == library_id)
                .map(|r| (r.cancel.clone(), r.finished.clone()))
        };
        if let Some((cancel, mut finished)) = running {
            cancel.cancel();
            let _ = finished.wait_for(|done| *done).await;
            return Ok(());
        }

        // Drops the library's queued scan, if it has one, saving it as cancelled.
        let queued = {
            let mut shared = self.inner.shared.lock().unwrap();
            let at = shared.queued.iter().position(|(_, l)| *l == library_id);
            at.and_then(|i| shared.queued.remove(i))
        };
        if let Some((scan_id, _)) = queued {
            let scan: Option<Scan> = sqlx::query_as(
                "UPDATE scans SET status = 'cancelled', error = 'Cancelled', finished_at = ? \
                 WHERE id = ? RETURNING *",
            )
            .bind(TsUsec::now())
            .bind(scan_id)
            .fetch_optional(&self.db)
            .await?;
            if let Some(scan) = scan {
                self.broadcast_scan(&scan);
            }
        }
        Ok(())
    }

    async fn worker(self, mut rx: mpsc::UnboundedReceiver<i64>) {
        while let Some(scan_id) = rx.recv().await {
            // Cancelled while queued: it is gone from the queue already.
            let (cancel, finished_tx) = {
                let (tx, finished) = watch::channel(false);
                let mut shared = self.inner.shared.lock().unwrap();
                let Some(at) = shared.queued.iter().position(|(id, _)| *id == scan_id) else {
                    continue;
                };
                let (_, library_id) = shared.queued.remove(at).unwrap();
                let cancel = CancellationToken::new();
                shared.running = Some(Running {
                    scan_id,
                    library_id,
                    cancel: cancel.clone(),
                    progress: None,
                    finished,
                });
                (cancel, tx)
            };

            self.run_scan(scan_id, cancel).await;

            self.inner.shared.lock().unwrap().running = None;
            let _ = finished_tx.send(true);
        }
    }
}

/// How a scan ended.
enum Outcome {
    Done(Scan),
    Ended(&'static str, String),
}

const COUNTERS_SQL: &str = "UPDATE scans SET status = 'completed', finished_at = ?, \
     files_found = ?, files_added = ?, files_updated = ?, files_unchanged = ?, files_removed = ?, \
     files_failed = ?, keyframes_total = ?, keyframes_done = ? WHERE id = ? RETURNING *";

impl Scanner {
    /// Takes the scan to running, runs it in its own task (a crash fails the scan and not the
    /// scanner) and saves how it ended.
    async fn run_scan(&self, scan_id: i64, cancel: CancellationToken) {
        let scan: Result<Option<Scan>, _> = sqlx::query_as(
            "UPDATE scans SET status = 'running', started_at = ? WHERE id = ? AND status = 'queued' RETURNING *",
        )
        .bind(TsUsec::now())
        .bind(scan_id)
        .fetch_optional(&self.db)
        .await;
        let scan = match scan {
            Ok(Some(scan)) => scan,
            Ok(None) => return,
            Err(e) => {
                tracing::error!(error = %e, scan_id, "couldn't start the scan");
                return;
            }
        };
        self.broadcast_scan(&scan);

        let task = {
            let scanner = self.clone();
            let scan = scan.clone();
            tokio::spawn(async move { scanner.run(scan).await })
        };
        let abort = task.abort_handle();
        let outcome = tokio::select! {
            joined = task => match joined {
                Ok(Ok(done)) => Outcome::Done(done),
                Ok(Err(e)) => Outcome::Ended("failed", format!("an exception was raised:\n    ** ({e:#})")),
                Err(e) => Outcome::Ended("failed", format!("an exception was raised:\n    ** ({e})")),
            },
            _ = cancel.cancelled() => {
                abort.abort();
                Outcome::Ended("cancelled", "Cancelled".to_string())
            }
        };

        if let Err(e) = self.finish(&scan, outcome).await {
            tracing::error!(error = %e, scan_id, "couldn't save how the scan ended");
        }
    }

    async fn finish(&self, scan: &Scan, outcome: Outcome) -> sqlx::Result<()> {
        let finished_at = TsUsec::now();
        let saved: Option<Scan> = match outcome {
            Outcome::Done(done) => {
                sqlx::query_as(COUNTERS_SQL)
                    .bind(finished_at)
                    .bind(done.files_found)
                    .bind(done.files_added)
                    .bind(done.files_updated)
                    .bind(done.files_unchanged)
                    .bind(done.files_removed)
                    .bind(done.files_failed)
                    .bind(done.keyframes_total)
                    .bind(done.keyframes_done)
                    .bind(scan.id)
                    .fetch_optional(&self.db)
                    .await?
            }
            Outcome::Ended(status, message) => sqlx::query_as(
                "UPDATE scans SET status = ?, error = ?, finished_at = ? WHERE id = ? RETURNING *",
            )
            .bind(status)
            .bind(message)
            .bind(finished_at)
            .bind(scan.id)
            .fetch_optional(&self.db)
            .await?,
        };
        // None: the library (and so the scan) was deleted meanwhile.
        if let Some(saved) = saved {
            self.broadcast_scan(&saved);
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests;
