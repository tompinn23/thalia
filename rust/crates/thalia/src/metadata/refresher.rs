//! Port of lib/thalia/metadata/refresher.ex: runs admins' "refresh metadata"
//! ([`refresh::refresh_all`]) in the background, one per library at a time, and tells subscribers
//! how each went, on the `"metadata_refreshes"` topic as `"metadata_refresh"` events:
//!
//! ```text
//! {"library_id": 1, "status": "running"}
//! {"library_id": 1, "status": "done", "result": {shows, seasons, episodes, movies, fresh, failures}}
//! {"library_id": 1, "status": "failed", "message": "..."}
//! ```
//!
//! A refresh runs in its own task, supervised like a scan: one that crashes or errors is
//! reported as failed. One may run alongside a scan's own refresh of the same library; both
//! write the same answers. [`Refresher::status`] is what the Tasks page shows: what's running,
//! how far along, and the latest failures.

use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde_json::json;

use crate::db::TsUsec;
use crate::metadata::refresh;
use crate::state::AppState;

pub const TOPIC: &str = "metadata_refreshes";
pub const EVENT: &str = "metadata_refresh";
const FAILURES_KEPT: usize = 20;

/// A refresh in progress.
#[derive(Clone, Debug, Serialize)]
pub struct RunningRefresh {
    pub library_id: i64,
    pub started_at: TsUsec,
    pub done: usize,
    pub total: usize,
}

/// A refresh that failed.
#[derive(Clone, Debug, Serialize)]
pub struct FailedRefresh {
    pub library_id: i64,
    pub message: String,
    pub at: TsUsec,
}

#[derive(Clone, Debug)]
pub struct Status {
    /// Oldest first.
    pub running: Vec<RunningRefresh>,
    /// Newest first.
    pub failed: Vec<FailedRefresh>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct AlreadyRefreshing;

struct Entry {
    run: u64,
    info: RunningRefresh,
    abort: tokio::task::AbortHandle,
}

#[derive(Default)]
struct Inner {
    next_run: u64,
    running: Vec<Entry>,
    failed: Vec<FailedRefresh>,
}

/// Handle kept in `AppState::services`.
#[derive(Clone, Default)]
pub struct Refresher {
    inner: Arc<Mutex<Inner>>,
}

impl Refresher {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts refreshing the library. `Err(AlreadyRefreshing)` when it is.
    pub fn start(&self, state: &AppState, library_id: i64) -> Result<(), AlreadyRefreshing> {
        let mut inner = self.inner.lock().unwrap();
        if inner
            .running
            .iter()
            .any(|e| e.info.library_id == library_id)
        {
            return Err(AlreadyRefreshing);
        }
        inner.next_run += 1;
        let run = inner.next_run;

        let work = {
            let state = state.clone();
            let handle = self.clone();
            tokio::spawn(async move {
                refresh::refresh_all(&state, library_id, |done, total| {
                    handle.progress(run, done, total)
                })
                .await
            })
        };
        let abort = work.abort_handle();

        // Reports how the refresh ended, unless it was cancelled meanwhile.
        {
            let state = state.clone();
            let handle = self.clone();
            tokio::spawn(async move {
                let outcome = match work.await {
                    Ok(Ok(result)) => Ok(result),
                    Ok(Err(e)) => Err(format!("{e:#}")),
                    Err(e) if e.is_cancelled() => return,
                    Err(e) => Err(format!("the refresh crashed: {e}")),
                };
                handle.finished(&state, run, library_id, outcome);
            });
        }

        inner.running.push(Entry {
            run,
            info: RunningRefresh {
                library_id,
                started_at: TsUsec::now(),
                done: 0,
                total: 0,
            },
            abort,
        });
        drop(inner);

        state.events.publish(
            TOPIC,
            EVENT,
            json!({"library_id": library_id, "status": "running"}),
        );
        Ok(())
    }

    /// Stops refreshing the library, if it is, without telling subscribers.
    pub fn cancel(&self, library_id: i64) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(at) = inner
            .running
            .iter()
            .position(|e| e.info.library_id == library_id)
        {
            let entry = inner.running.remove(at);
            entry.abort.abort();
        }
    }

    /// The libraries being refreshed.
    pub fn running(&self) -> Vec<i64> {
        let inner = self.inner.lock().unwrap();
        inner.running.iter().map(|e| e.info.library_id).collect()
    }

    /// The refreshes running, oldest first, and the latest failures, newest first.
    pub fn status(&self) -> Status {
        let inner = self.inner.lock().unwrap();
        let mut running: Vec<RunningRefresh> =
            inner.running.iter().map(|e| e.info.clone()).collect();
        running.sort_by_key(|r| r.started_at);
        Status {
            running,
            failed: inner.failed.clone(),
        }
    }

    fn progress(&self, run: u64, done: usize, total: usize) {
        // A progress report can arrive after its refresh was cancelled: nothing to update.
        let mut inner = self.inner.lock().unwrap();
        if let Some(entry) = inner.running.iter_mut().find(|e| e.run == run) {
            entry.info.done = done;
            entry.info.total = total;
        }
    }

    fn finished(
        &self,
        state: &AppState,
        run: u64,
        library_id: i64,
        outcome: Result<refresh::RefreshResult, String>,
    ) {
        let mut inner = self.inner.lock().unwrap();
        let Some(at) = inner.running.iter().position(|e| e.run == run) else {
            return;
        };
        inner.running.remove(at);
        let payload = match outcome {
            Ok(result) => {
                json!({"library_id": library_id, "status": "done", "result": result})
            }
            Err(message) => {
                inner.failed.insert(
                    0,
                    FailedRefresh {
                        library_id,
                        message: message.clone(),
                        at: TsUsec::now(),
                    },
                );
                inner.failed.truncate(FAILURES_KEPT);
                json!({"library_id": library_id, "status": "failed", "message": message})
            }
        };
        drop(inner);
        state.events.publish(TOPIC, EVENT, payload);
    }
}
