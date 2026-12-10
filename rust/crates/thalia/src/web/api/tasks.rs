//! TaskController: GET /tasks, DELETE /trickplay/queue.
//! OWNER: wave-2 background-jobs agent

use axum::Router;

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
}
