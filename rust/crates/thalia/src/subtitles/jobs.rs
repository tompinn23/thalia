//! Port of lib/thalia/subtitles/jobs.ex.
//!
//! Runs subtitle work one job per cache directory at a time. A caller asking for a directory
//! already being worked on waits for that job's result instead of starting another, which would
//! run ffmpeg twice to write the same files.
//!
//! Jobs run in tasks of their own, so a slow extraction holds up only the callers waiting for it.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Mutex;
use std::time::Duration;

use tokio::sync::oneshot;

use super::Error;
use crate::state::AppState;

type Waiting = Vec<oneshot::Sender<Result<(), Error>>>;

/// Handle kept in `AppState::services`.
pub struct Jobs {
    /// key => the callers waiting for the job running for it.
    running: Mutex<HashMap<String, Waiting>>,
}

impl Jobs {
    pub fn new() -> Self {
        Jobs {
            running: Mutex::new(HashMap::new()),
        }
    }

    /// Runs `job` for `key`, or waits for the job already running for it, and returns its
    /// result. A job that panics is `Error::Failed` for everyone waiting. Gives up waiting after
    /// `timeout` (the job carries on).
    pub async fn run<F>(
        state: &AppState,
        key: String,
        job: F,
        timeout: Duration,
    ) -> Result<(), Error>
    where
        F: Future<Output = Result<(), Error>> + Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        let starts = {
            let mut running = state.services.subtitles.running.lock().unwrap();
            match running.get_mut(&key) {
                Some(waiting) => {
                    waiting.push(tx);
                    false
                }
                None => {
                    running.insert(key.clone(), vec![tx]);
                    true
                }
            }
        };
        if starts {
            let state = state.clone();
            tokio::spawn(async move {
                let result = match tokio::spawn(job).await {
                    Ok(result) => result,
                    Err(e) => Err(Error::Failed(e.to_string())),
                };
                let waiting = state
                    .services
                    .subtitles
                    .running
                    .lock()
                    .unwrap()
                    .remove(&key)
                    .unwrap_or_default();
                for tx in waiting {
                    let _ = tx.send(result.clone());
                }
            });
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(Error::Failed("the subtitle job went away".into())),
            Err(_) => Err(Error::Failed(
                "timed out waiting for the subtitle job".into(),
            )),
        }
    }
}

impl Default for Jobs {
    fn default() -> Self {
        Self::new()
    }
}
