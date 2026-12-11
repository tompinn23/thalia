//! HLS sessions for remuxes and transcodes: each a [`session`] task, found by
//! id in [`Transcoder`].
//!
//! A session is its owner's (and admins'): to anyone else it doesn't exist. Its segments go in
//! `<data_dir>/transcodes/<id>`, deleted when it closes.

pub mod capabilities;
pub mod codec_levels;
pub mod hw_device;
pub mod plan;
pub mod playlist;
pub mod segmenting;
pub mod session;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use dashmap::DashMap;

use crate::error::{ApiError, ApiResult};
use crate::ffmpeg::Ffmpeg;
use crate::keyframes::Keyframes;
use crate::media::MediaFile;
use crate::playback::decision::{Decision, Method};
use crate::scope::Scope;

pub use capabilities::Capabilities;
pub use plan::BurnText;
pub use session::{SessionHandle, WaitError};

/// The HLS sessions running, by id. Shared by the transcoder and the session tasks, which take
/// themselves out when they end.
#[derive(Clone, Default)]
pub struct Sessions {
    sessions: Arc<DashMap<String, SessionHandle>>,
}

impl Sessions {
    pub fn new() -> Self {
        Self::default()
    }

    fn remove(&self, id: &str) -> Option<SessionHandle> {
        self.sessions.remove(id).map(|(_, h)| h)
    }

    /// How many sessions are running.
    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }
}

/// Starts and finds the HLS sessions of remuxes and transcodes.
#[derive(Clone)]
pub struct Transcoder {
    ffmpeg: Ffmpeg,
    keyframes: Keyframes,
    capabilities: Capabilities,
    /// Where sessions write their segments: `<data_dir>/transcodes`.
    dir: Arc<PathBuf>,
    sessions: Sessions,
}

impl Transcoder {
    pub fn new(
        ffmpeg: Ffmpeg,
        keyframes: Keyframes,
        capabilities: Capabilities,
        dir: PathBuf,
    ) -> Self {
        Transcoder {
            ffmpeg,
            keyframes,
            capabilities,
            dir: Arc::new(dir),
            sessions: Sessions::new(),
        }
    }

    /// Where sessions write their segments.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// How many sessions are running.
    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    /// What the server can do, for the decider: the codecs it encodes to, and whether it paints
    /// text subtitles in (ffmpeg's libass `subtitles` filter).
    pub async fn capabilities(&self) -> crate::playback::decider::Capabilities {
        self.capabilities.get().await.for_decider()
    }

    /// Starts a session streaming `decision` (a remux or transcode of `file`) from `start_ms`,
    /// its first segments already being written. `burn_text` is the ASS file and fonts folder of
    /// a text subtitle the decision burns in, else None. A remux cuts copied video at its
    /// keyframes, which the library scan stored; a file the scan hasn't read yet is read now.
    /// When they came from the container's index, the session checks them against what ffmpeg
    /// cuts.
    ///
    /// 422 (`unavailable`) for a file whose length isn't known or whose video has no keyframes;
    /// the probe's errors when the keyframes can't be read.
    pub async fn start_session(
        &self,
        scope: &Scope,
        file: &MediaFile,
        decision: &Decision,
        burn_text: Option<BurnText>,
        start_ms: i64,
    ) -> ApiResult<String> {
        assert!(matches!(decision.method, Method::Remux | Method::Transcode));
        let (boundaries, index_keyframes) = self.boundaries(file, decision).await?;
        let id = uuid::Uuid::new_v4().to_string();
        let handle = session::start(
            session::Deps {
                ffmpeg: self.ffmpeg.clone(),
                keyframes: self.keyframes.clone(),
                sessions: self.sessions.clone(),
            },
            session::Options {
                id: id.clone(),
                owner_id: scope.user_id(),
                file: file.clone(),
                decision: decision.clone(),
                burn_text,
                boundaries,
                index_keyframes,
                start_ms,
                dir: self.dir.join(&id),
                capabilities: self.capabilities.get().await,
            },
        );
        self.sessions.sessions.insert(id.clone(), handle);
        Ok(id)
    }

    // The copied video's keyframes, else a fixed grid over the duration; and the stored keyframes
    // when they came from the container's index, for the session to check.
    async fn boundaries(
        &self,
        file: &MediaFile,
        decision: &Decision,
    ) -> ApiResult<(Vec<i64>, Option<crate::db::models::FileKeyframes>)> {
        let Some(duration) = file.duration_ms else {
            return Err(ApiError::unavailable(
                "The file's length isn't known, so it can't be streamed in segments",
            ));
        };
        match &decision.video {
            Some(video) if video.copy => {
                let started = Instant::now();
                let stored = self.keyframes.fetch(file, video.stream_index).await?;
                if stored.keyframes_ms.0.is_empty() {
                    return Err(ApiError::unavailable(
                        "The video has no keyframes to cut it at",
                    ));
                }
                let boundaries: Vec<i64> = segmenting::keyframe_boundaries(&stored.keyframes_ms.0)
                    .into_iter()
                    .filter(|b| *b < duration)
                    .collect();
                tracing::info!(
                    "{}: {} keyframes of stream {} (from its {}, {} ms), cut into {} segments",
                    file.path,
                    stored.keyframes_ms.0.len(),
                    video.stream_index,
                    stored.source,
                    started.elapsed().as_millis(),
                    boundaries.len()
                );
                let index = (stored.source == "index").then_some(stored);
                Ok((boundaries, index))
            }
            _ => {
                let boundaries = segmenting::grid_boundaries(duration);
                tracing::info!(
                    "{}: encoded, so cut on a fixed grid into {} segments",
                    file.path,
                    boundaries.len()
                );
                Ok((boundaries, None))
            }
        }
    }

    /// Deletes every session's segments. For startup, before any session exists: what's there
    /// is left by a server that stopped without closing its sessions (a crash, a killed VM).
    pub async fn sweep(&self) {
        let Ok(entries) = std::fs::read_dir(self.dir.as_path()) else {
            return;
        };
        let left: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        if left.is_empty() {
            return;
        }
        tracing::info!(
            "Deleting {} transcode session(s) left from the last run",
            left.len()
        );
        for path in left {
            let result = if path.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            if let Err(e) = result {
                tracing::warn!("Deleting {} failed: {e}", path.display());
            }
        }
    }

    /// The session, when it exists and `scope` may use it.
    pub fn get_session(&self, scope: &Scope, id: &str) -> Option<SessionHandle> {
        let handle = self.sessions.sessions.get(id)?.clone();
        (handle.owner_id == scope.user_id() || scope.is_admin()).then_some(handle)
    }

    /// Ends a session: its ffmpeg is stopped and its segments deleted. None when there's no such
    /// session for `scope`.
    pub async fn close_session(&self, scope: &Scope, id: &str) -> Option<()> {
        self.get_session(scope, id)?;
        let handle = self.sessions.remove(id)?;
        handle.close().await;
        Some(())
    }
}

#[cfg(test)]
mod tests;
