//! HealthController: `GET /api/health` (`health`), public: the server is up, for load
//! balancers and monitors.
//!
//! OWNER: wave-1 media-core agent

use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::state::AppState;

/// Under `/api`.
pub fn public_routes() -> Router<AppState> {
    Router::new().route("/health", get(show))
}

async fn show() -> Json<Value> {
    Json(json!({ "status": "ok" }))
}
