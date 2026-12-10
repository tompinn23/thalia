//! SetupController: GET/POST /api/v1/setup (public).
//! OWNER: wave-1 auth agent

use axum::Router;

use crate::state::AppState;

pub fn public_routes() -> Router<AppState> {
    Router::new()
}
