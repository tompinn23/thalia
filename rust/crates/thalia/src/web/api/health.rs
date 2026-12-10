//! HealthController: GET /api/health (public).
//! OWNER: wave-1 media-core agent

use axum::Router;

use crate::state::AppState;

pub fn public_routes() -> Router<AppState> {
    Router::new()
}
