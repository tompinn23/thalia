//! Port of lib/thalia/scanner.ex, scanner/*.ex.
//! OWNER: wave-2 scanner/metadata agent.

use crate::state::AppState;

/// Handle kept in `AppState::services`.
pub struct Scanner {}

impl Scanner {
    pub fn new() -> Self {
        Scanner {}
    }
}

impl Default for Scanner {
    fn default() -> Self {
        Self::new()
    }
}

/// Starts the background work (from `AppState::start`).
pub async fn start(_state: &AppState) -> anyhow::Result<()> {
    Ok(())
}

/// Hands a queued scan (its `scans` row, made by `libraries::queue_scan`) to the scanner.
/// Added by the wave-1 media-core agent as a no-op; the scanner agent fills it in.
pub fn enqueue(_state: &AppState, _scan_id: i64) {}
