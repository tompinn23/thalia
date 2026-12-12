//! TaskController: GET /tasks, DELETE /trickplay/queue.
//!
//! What the server is doing in the background (`library:manage`, [`crate::tasks`]):
//!
//! * `GET /tasks` (`getTasks`): a snapshot, with thalia's metadata refreshes added
//! * `DELETE /trickplay/queue` (`clearTrickplayQueue`): the waiting files; the ones being made
//!   carry on

use axum::extract::State;
use axum::routing::{delete, get};
use axum::{Json, Router};
use serde::Serialize;
use serde_json::Value;

use crate::error::ApiResult;
use crate::scanner::scan_json;
use crate::state::AppState;
use crate::tasks::{self, Tasks as Background};
use crate::web::auth::Auth;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/tasks", get(index))
        .route("/trickplay/queue", delete(clear_trickplay))
}

#[derive(Serialize)]
struct Tasks {
    scans: Vec<Value>,
    timers: Vec<tasks::Timer>,
    trickplay: crate::trickplay::TrickplayStatus,
    segments: crate::segments::SegmentStatus,
    metadata: tasks::MetadataStatus,
}

#[derive(Serialize)]
struct Dropped {
    dropped: usize,
}

async fn index(State(tasks): State<Background>, auth: Auth) -> ApiResult<Json<Tasks>> {
    auth.require("library:manage")?;
    let overview = tasks.overview().await?;
    Ok(Json(Tasks {
        scans: overview.scans.iter().map(scan_json).collect(),
        timers: overview.timers,
        trickplay: overview.trickplay,
        segments: overview.segments,
        metadata: overview.metadata,
    }))
}

async fn clear_trickplay(State(tasks): State<Background>, auth: Auth) -> ApiResult<Json<Dropped>> {
    auth.require("library:manage")?;
    let dropped = tasks.clear_trickplay_queue();
    Ok(Json(Dropped { dropped }))
}
