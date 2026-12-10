//! WatchController: watch state (`playback`), each answering with the item and its new `watch`:
//!
//! * `PUT /items/{itemId}/progress` (`reportProgress`): `{"positionMs": n}`, where the player is
//! * `PUT /items/{itemId}/played` (`markPlayed`) and `DELETE` (`markUnplayed`): a movie or
//!   episode, or every episode of a show or season
//!
//! OWNER: wave-1 media-core agent

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::routing::put;
use axum::{Json, Router};
use serde_json::{Map, Value};

use crate::error::{ApiError, ApiResult};
use crate::media;
use crate::state::AppState;
use crate::web::api::items::item_json;
use crate::web::api::library_manage::body_params;
use crate::web::auth::Auth;
use crate::web::params;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/items/{itemId}/progress", put(progress))
        .route("/items/{itemId}/played", put(played).delete(unplayed))
}

async fn progress(
    State(state): State<AppState>,
    auth: Auth,
    Path(item_id): Path<String>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    auth.require("playback")?;
    let p = body_params(&body)?;
    let id = params::id(&item_id)?;
    let position_ms = position(&p)?;
    let item = media::report_progress(&state, &auth, id, position_ms).await?;
    Ok(Json(item_json(&item)))
}

async fn played(
    State(state): State<AppState>,
    auth: Auth,
    Path(item_id): Path<String>,
) -> ApiResult<Json<Value>> {
    set_watched(state, auth, item_id, true).await
}

async fn unplayed(
    State(state): State<AppState>,
    auth: Auth,
    Path(item_id): Path<String>,
) -> ApiResult<Json<Value>> {
    set_watched(state, auth, item_id, false).await
}

async fn set_watched(
    state: AppState,
    auth: Auth,
    item_id: String,
    watched: bool,
) -> ApiResult<Json<Value>> {
    auth.require("playback")?;
    let id = params::id(&item_id)?;
    let item = media::set_watched(&state, &auth, id, watched).await?;
    Ok(Json(item_json(&item)))
}

/// The spec's ProgressReport: `positionMs`, a whole number of 0 or more.
fn position(p: &Map<String, Value>) -> ApiResult<i64> {
    let error = |m: &str| ApiError::invalid([("positionMs".to_string(), vec![m.to_string()])]);
    let n = match p.get("positionMs") {
        None | Some(Value::Null) => return Err(error("can't be blank")),
        Some(Value::String(s)) if s.is_empty() => return Err(error("can't be blank")),
        Some(Value::Number(n)) => n.as_i64().ok_or_else(|| error("is invalid"))?,
        Some(Value::String(s)) => s.parse::<i64>().map_err(|_| error("is invalid"))?,
        Some(_) => return Err(error("is invalid")),
    };
    if n < 0 {
        return Err(error("must be greater than or equal to 0"));
    }
    Ok(n)
}
