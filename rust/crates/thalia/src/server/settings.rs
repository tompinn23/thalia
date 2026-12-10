//! Port of lib/thalia/server/settings.ex, saved_setting.ex, setting.ex.
//! OWNER: wave-1 media-core agent.

use crate::state::AppState;

/// Admins' saved settings over the defaults, into `AppState::settings`.
pub async fn apply_saved(_state: &AppState) -> anyhow::Result<()> {
    Ok(())
}
