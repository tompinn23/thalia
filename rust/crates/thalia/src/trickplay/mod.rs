//! Port of lib/thalia/trickplay.ex, trickplay/*.ex.
//! OWNER: wave-2 background-jobs agent.

use crate::state::AppState;

/// Handle kept in `AppState::services`.
pub struct Queue {}

impl Queue {
    pub fn new() -> Self {
        Queue {}
    }
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

/// Starts the background work (from `AppState::start`).
pub async fn start(_state: &AppState) -> anyhow::Result<()> {
    Ok(())
}

/// Queues trickplay for a library's files that have none, retrying those that failed; how many
/// were queued (Thalia.Trickplay.Queue.queue_library/1). `libraries::queue_trickplay` checks that
/// trickplay is on first. Added by the wave-1 media-core agent as a no-op; the background-jobs
/// agent fills it in.
pub async fn enqueue_library(_state: &AppState, _library_id: i64) -> anyhow::Result<usize> {
    Ok(0)
}
