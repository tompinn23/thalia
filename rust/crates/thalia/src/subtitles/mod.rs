//! Port of lib/thalia/subtitles.ex, subtitles/*.ex.
//! OWNER: wave-2 background-jobs agent.

use crate::state::AppState;

/// Handle kept in `AppState::services`.
pub struct Jobs {}

impl Jobs {
    pub fn new() -> Self {
        Jobs {}
    }
}

impl Default for Jobs {
    fn default() -> Self {
        Self::new()
    }
}

/// Starts the background work (from `AppState::start`).
pub async fn start(_state: &AppState) -> anyhow::Result<()> {
    Ok(())
}
