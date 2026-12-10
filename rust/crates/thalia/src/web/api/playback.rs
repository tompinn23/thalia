//! PlaybackController: POST /items/{itemId}/playback.
//! OWNER: wave-2 transcode agent

use axum::Router;

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
}
