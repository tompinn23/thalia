//! Port of lib/thalia/now_playing.ex.
//! OWNER: wave-1 media-core agent.

use crate::state::AppState;

/// Handle kept in `AppState::services`.
pub struct NowPlaying {}

impl NowPlaying {
    pub fn new() -> Self {
        NowPlaying {}
    }
}

impl Default for NowPlaying {
    fn default() -> Self {
        Self::new()
    }
}

/// Starts the background work (from `AppState::start`).
pub async fn start(_state: &AppState) -> anyhow::Result<()> {
    Ok(())
}
