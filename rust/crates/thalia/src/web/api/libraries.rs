//! LibraryController: /libraries, /libraries/{libraryId}, /filters, /recent.
//! OWNER: wave-1 media-core agent

use axum::Router;

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
}
