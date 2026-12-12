//! SegmentController: /files/{fileId}/segments.
//!
//! `GET /files/{fileId}/segments` (`getSegments`, `playback`): a file's intro, credits and recap
//! ([`crate::segments`]), by start.

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

use crate::error::{ApiResult, OrNotFound};
use crate::media::Media;
use crate::segments::Segments;
use crate::state::AppState;
use crate::web::auth::Auth;
use crate::web::params;

pub fn routes() -> Router<AppState> {
    Router::new().route("/files/{fileId}/segments", get(index))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SegmentJson {
    #[serde(rename = "type")]
    kind: String,
    start_ms: i64,
    end_ms: i64,
}

async fn index(
    State(media): State<Media>,
    State(segments): State<Segments>,
    auth: Auth,
    Path(file_id): Path<String>,
) -> ApiResult<Json<Vec<SegmentJson>>> {
    auth.require("playback")?;
    let id = params::id(&file_id)?;
    let file = media.get_file(id).await?.or_not_found()?;
    let list = segments.list_for_file(file.id).await?;
    Ok(Json(
        list.into_iter()
            .map(|s| SegmentJson {
                kind: s.segment_type,
                start_ms: s.start_ms,
                end_ms: s.end_ms,
            })
            .collect(),
    ))
}

#[cfg(test)]
mod tests;
