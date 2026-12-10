//! Port of lib/thalia/chapter_images.ex, chapter_images/queue.ex.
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
