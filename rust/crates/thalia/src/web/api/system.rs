//! SystemController: GET /api/v1/system/info (public), GET /system/addresses.
//! OWNER: wave-1 media-core agent

use axum::Router;

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
}

pub fn public_routes() -> Router<AppState> {
    Router::new()
}
