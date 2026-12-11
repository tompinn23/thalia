//! HLS sessions for remuxes and transcodes (Thalia.Transcode): each a [`session`] task, found by
//! id in [`Sessions`].
//!
//! A session is its owner's (and admins'): to anyone else it doesn't exist. Its segments go in
//! `<data_dir>/transcodes/<id>`, deleted when it closes.

pub mod capabilities;
pub mod codec_levels;
pub mod hw_device;
use crate::keyframes;
pub mod plan;
pub mod playlist;
pub mod segmenting;
pub mod session;

use std::path::PathBuf;
use std::time::Instant;

use dashmap::DashMap;

use crate::error::{ApiError, ApiResult};
use crate::media::MediaFile;
use crate::playback::decision::{Decision, Method};
use crate::scope::Scope;
use crate::state::AppState;

pub use plan::BurnText;
pub use session::{SessionHandle, WaitError};

/// The HLS sessions running, by id.
pub struct Sessions {
    sessions: DashMap<String, SessionHandle>,
}

impl Sessions {
    pub fn new() -> Self {
        Sessions {
            sessions: DashMap::new(),
        }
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

impl Default for Sessions {
    fn default() -> Self {
        Self::new()
    }
}

/// Where sessions write their segments: `<data_dir>/transcodes`.
pub fn transcodes_dir(state: &AppState) -> PathBuf {
    state.config.data_dir().join("transcodes")
}

/// What the server can do, for the decider: the codecs it encodes to, and whether it paints text
/// subtitles in (ffmpeg's libass `subtitles` filter).
pub async fn capabilities(state: &AppState) -> crate::playback::decider::Capabilities {
    capabilities::get(state).await.for_decider()
}

/// Starts a session streaming `decision` (a remux or transcode of `file`) from `start_ms`, its
/// first segments already being written. `burn_text` is the ASS file and fonts folder of a text
/// subtitle the decision burns in, else None. A remux cuts copied video at its keyframes, which
/// the library scan stored; a file the scan hasn't read yet is read now. When they came from the
/// container's index, the session checks them against what ffmpeg cuts.
///
/// 422 (`unavailable`) for a file whose length isn't known or whose video has no keyframes; the
/// probe's errors when the keyframes can't be read.
pub async fn start_session(
    state: &AppState,
    scope: &Scope,
    file: &MediaFile,
    decision: &Decision,
    burn_text: Option<BurnText>,
    start_ms: i64,
) -> ApiResult<String> {
    assert!(matches!(decision.method, Method::Remux | Method::Transcode));
    let (boundaries, index_keyframes) = boundaries(state, file, decision).await?;
    let id = uuid::Uuid::new_v4().to_string();
    let handle = session::start(
        state,
        session::Options {
            id: id.clone(),
            owner_id: scope.user_id(),
            file: file.clone(),
            decision: decision.clone(),
            burn_text,
            boundaries,
            index_keyframes,
            start_ms,
            dir: transcodes_dir(state).join(&id),
            capabilities: capabilities::get(state).await,
        },
    );
    state.services.transcode.sessions.insert(id.clone(), handle);
    Ok(id)
}

// The copied video's keyframes, else a fixed grid over the duration; and the stored keyframes
// when they came from the container's index, for the session to check.
async fn boundaries(
    state: &AppState,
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
            let stored = keyframes::fetch(state, file, video.stream_index).await?;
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

/// Deletes every session's segments. For startup, before any session exists: what's there is
/// left by a server that stopped without closing its sessions (a crash, a killed VM).
pub async fn sweep(state: &AppState) {
    let dir = transcodes_dir(state);
    let Ok(entries) = std::fs::read_dir(&dir) else {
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
pub fn get_session(state: &AppState, scope: &Scope, id: &str) -> Option<SessionHandle> {
    let handle = state.services.transcode.sessions.get(id)?.clone();
    (handle.owner_id == scope.user_id() || scope.is_admin()).then_some(handle)
}

/// Ends a session: its ffmpeg is stopped and its segments deleted. None when there's no such
/// session for `scope`.
pub async fn close_session(state: &AppState, scope: &Scope, id: &str) -> Option<()> {
    get_session(state, scope, id)?;
    let handle = state.services.transcode.remove(id)?;
    handle.close().await;
    Some(())
}

#[cfg(test)]
pub(crate) mod test_media;
#[cfg(test)]
mod tests;
