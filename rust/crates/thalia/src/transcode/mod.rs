//! Port of lib/thalia/transcode.ex, transcode/*.ex (HLS sessions).
//! OWNER: wave-2 transcode agent.

pub mod capabilities;

use crate::state::AppState;

/// The HLS sessions running, by id.
pub struct Sessions {}

impl Sessions {
    pub fn new() -> Self {
        Sessions {}
    }
}

impl Default for Sessions {
    fn default() -> Self {
        Self::new()
    }
}

/// Removes what sessions left behind (before any session starts).
pub async fn sweep(_state: &AppState) {}
