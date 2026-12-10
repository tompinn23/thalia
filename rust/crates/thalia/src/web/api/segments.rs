//! SegmentController: /files/{fileId}/segments.
//! OWNER: wave-2 background-jobs agent
//!
//! `GET /files/{fileId}/segments` (`getSegments`, `playback`): a file's intro, credits and recap
//! ([`crate::segments`]), by start.

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::error::{ApiResult, OrNotFound};
use crate::media;
use crate::segments;
use crate::state::AppState;
use crate::web::auth::Auth;
use crate::web::params;

pub fn routes() -> Router<AppState> {
    Router::new().route("/files/{fileId}/segments", get(index))
}

async fn index(
    State(state): State<AppState>,
    auth: Auth,
    Path(file_id): Path<String>,
) -> ApiResult<Json<Value>> {
    auth.require("playback")?;
    let id = params::id(&file_id)?;
    let file = media::get_file(&state, &auth, id).await?.or_not_found()?;
    let list = segments::list_for_file(state.db(), &auth, file.id).await?;
    Ok(Json(
        list.iter()
            .map(|s| json!({ "type": s.segment_type, "startMs": s.start_ms, "endMs": s.end_ms }))
            .collect(),
    ))
}

#[cfg(test)]
mod tests;
