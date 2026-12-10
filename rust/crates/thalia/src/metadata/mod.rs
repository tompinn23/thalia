//! Port of lib/thalia/metadata.ex, metadata/*.ex (NFO, Sonarr/Radarr, fanart, refresh).
//! OWNER: wave-2 scanner/metadata agent.

use crate::state::AppState;

/// Handle kept in `AppState::services`.
pub struct Refresher {}

impl Refresher {
    pub fn new() -> Self {
        Refresher {}
    }
}

impl Default for Refresher {
    fn default() -> Self {
        Self::new()
    }
}

/// Starts the background work (from `AppState::start`).
pub async fn start(_state: &AppState) -> anyhow::Result<()> {
    Ok(())
}
