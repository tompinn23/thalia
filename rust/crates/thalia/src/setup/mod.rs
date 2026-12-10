//! Port of lib/thalia/setup.ex (the first-run setup token).
//! OWNER: wave-1 auth agent.

use crate::state::AppState;

/// Handle kept in `AppState::services`.
pub struct Setup {}

impl Setup {
    pub fn new() -> Self {
        Setup {}
    }
}

impl Default for Setup {
    fn default() -> Self {
        Self::new()
    }
}

/// Starts the background work (from `AppState::start`).
pub async fn start(_state: &AppState) -> anyhow::Result<()> {
    Ok(())
}
