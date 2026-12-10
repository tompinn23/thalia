//! LibraryManageController: POST /libraries, naming, settings, roots, trickplay.
//! OWNER: wave-1 media-core agent

use axum::Router;

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
}
