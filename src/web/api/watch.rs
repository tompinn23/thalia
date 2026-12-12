//! Watch state (`playback`), each answering with the item and its new `watch`:
//!
//! * `PUT /items/{itemId}/progress` (`reportProgress`): `{"positionMs": n}`, where the player is
//! * `PUT /items/{itemId}/played` (`markPlayed`) and `DELETE` (`markUnplayed`): a movie or
//!   episode, or every episode of a show or season
//! * `PUT /items/{itemId}/watchlist` (`addToWatchlist`) and `DELETE` (`removeFromWatchlist`): a
//!   movie or show; 204. `GET /me/watchlist` lists it
//!

use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::put;
use serde::Deserialize;
use serde_json::Value;

use crate::error::ApiResult;
use crate::media::Media;
use crate::now_playing::NowPlaying;
use crate::state::AppState;
use crate::validation::FieldErrors;
use crate::web::api::items::item_json;
use crate::web::auth::Auth;
use crate::web::extract::Json;
use crate::web::params;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/items/{itemId}/progress", put(progress))
        .route("/items/{itemId}/played", put(played).delete(unplayed))
        .route("/items/{itemId}/watchlist", put(list).delete(unlist))
}

/// The spec's `ProgressReport`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProgressReport {
    position_ms: i64,
}

async fn progress(
    State(media): State<Media>,
    State(now_playing): State<NowPlaying>,
    auth: Auth,
    Path(item_id): Path<String>,
    Json(report): Json<ProgressReport>,
) -> ApiResult<Json<Value>> {
    auth.require("playback")?;
    if report.position_ms < 0 {
        return Err(FieldErrors::one("positionMs", "must be 0 or more").into());
    }
    let id = params::id(&item_id)?;
    let item = media.report_progress(&auth, id, report.position_ms).await?;
    now_playing.progress(auth.user_id(), id, report.position_ms);
    Ok(Json(item_json(&item)))
}

async fn played(
    State(media): State<Media>,
    auth: Auth,
    Path(item_id): Path<String>,
) -> ApiResult<Json<Value>> {
    set_watched(media, auth, item_id, true).await
}

async fn unplayed(
    State(media): State<Media>,
    auth: Auth,
    Path(item_id): Path<String>,
) -> ApiResult<Json<Value>> {
    set_watched(media, auth, item_id, false).await
}

async fn list(
    State(media): State<Media>,
    auth: Auth,
    Path(item_id): Path<String>,
) -> ApiResult<StatusCode> {
    set_watchlisted(media, auth, item_id, true).await
}

async fn unlist(
    State(media): State<Media>,
    auth: Auth,
    Path(item_id): Path<String>,
) -> ApiResult<StatusCode> {
    set_watchlisted(media, auth, item_id, false).await
}

async fn set_watchlisted(
    media: Media,
    auth: Auth,
    item_id: String,
    listed: bool,
) -> ApiResult<StatusCode> {
    auth.require("playback")?;
    let id = params::id(&item_id)?;
    media.set_watchlisted(&auth, id, listed).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn set_watched(
    media: Media,
    auth: Auth,
    item_id: String,
    watched: bool,
) -> ApiResult<Json<Value>> {
    auth.require("playback")?;
    let id = params::id(&item_id)?;
    let item = media.set_watched(&auth, id, watched).await?;
    Ok(Json(item_json(&item)))
}
