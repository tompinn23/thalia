//! ScanController: /libraries/{libraryId}/scans, /scans/events (SSE), /scans/{scanId}.
//! OWNER: wave-1 media-core agent

use axum::Router;

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
}
