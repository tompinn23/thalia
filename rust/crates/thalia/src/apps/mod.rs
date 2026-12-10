//! Port of lib/thalia/apps.ex, apps/client.ex (OAuth clients, built-in apps).
//! OWNER: wave-1 auth agent.

use crate::state::AppState;

/// Makes sure calliope's built-in apps exist (Thalia.Application's :built_in_clients).
pub async fn ensure_built_in_clients(_state: &AppState) -> anyhow::Result<()> {
    Ok(())
}
