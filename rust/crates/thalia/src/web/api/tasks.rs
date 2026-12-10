//! TaskController: GET /tasks, DELETE /trickplay/queue.
//! OWNER: wave-2 background-jobs agent
//!
//! What the server is doing in the background (`library:manage`, [`crate::tasks`]):
//!
//! * `GET /tasks` (`getTasks`): a snapshot, with thalia's metadata refreshes added
//! * `DELETE /trickplay/queue` (`clearTrickplayQueue`): the waiting files; the ones being made
//!   carry on

use axum::extract::State;
use axum::routing::{delete, get};
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::error::ApiResult;
use crate::libraries::scan_json;
use crate::state::AppState;
use crate::tasks;
use crate::web::auth::Auth;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/tasks", get(index))
        .route("/trickplay/queue", delete(clear_trickplay))
}

async fn index(State(state): State<AppState>, auth: Auth) -> ApiResult<Json<Value>> {
    auth.require("library:manage")?;
    let overview = tasks::overview(&state, &auth).await?;
    Ok(Json(json!({
        "scans": overview.scans.iter().map(scan_json).collect::<Vec<_>>(),
        "timers": overview.timers,
        "trickplay": overview.trickplay,
        "segments": overview.segments,
        "metadata": overview.metadata,
    })))
}

async fn clear_trickplay(State(state): State<AppState>, auth: Auth) -> ApiResult<Json<Value>> {
    auth.require("library:manage")?;
    let dropped = tasks::clear_trickplay_queue(&state, &auth);
    Ok(Json(json!({ "dropped": dropped })))
}
