//! Port of lib/thalia/transcode/capabilities.ex, hw_device.ex.
//! OWNER: wave-2 transcode agent.

use crate::state::AppState;

/// Handle kept in `AppState::services`.
pub struct Capabilities {}

impl Capabilities {
    pub fn new() -> Self {
        Capabilities {}
    }
}

impl Default for Capabilities {
    fn default() -> Self {
        Self::new()
    }
}

/// Starts the background work (from `AppState::start`).
pub async fn start(_state: &AppState) -> anyhow::Result<()> {
    Ok(())
}
