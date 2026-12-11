//! PlaybackController: `POST /items/{itemId}/playback` (`startPlayback`): how to play a movie or
//! episode on the device that asks, and from where ([`crate::playback::Playback::start_playback`]). An
//! item nothing on the device can play is 422, with the reasons.
//!
//! The body is the spec's camelCase `PlaybackRequest`; the response its `PlaybackResponse`
//! (PlaybackJSON).
//!

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::error::ApiResult;
use crate::media::{Playback, PlaybackRequest, SubtitleTrack};
use crate::playback::Playback as PlaybackService;
use crate::state::AppState;
use crate::web::auth::Auth;
use crate::web::extract;
use crate::web::params;

pub fn routes() -> Router<AppState> {
    Router::new().route("/items/{itemId}/playback", post(start))
}

async fn start(
    State(playback): State<PlaybackService>,
    auth: Auth,
    Path(item_id): Path<String>,
    extract::Json(request): extract::Json<PlaybackRequest>,
) -> ApiResult<Response> {
    auth.require("playback")?;
    request.validate()?;
    let id = params::id(&item_id)?;
    let started = playback.start_playback(&auth, id, &request).await?;
    let status = if started.method == "unplayable" {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };
    Ok((status, Json(playback_json(&started))).into_response())
}

/// `Playback` as the spec's `PlaybackResponse`.
pub fn playback_json(playback: &Playback) -> Value {
    json!({
        "method": playback.method.to_uppercase(),
        "fileId": playback.file_id,
        "url": playback.url,
        "session": playback.session,
        "audioStream": playback.audio_stream,
        "subtitle": playback.subtitle.as_ref().map(subtitle_json),
        "reasons": playback.reasons,
    })
}

fn subtitle_json(track: &SubtitleTrack) -> Value {
    json!({
        "streamIndex": track.stream_index,
        "delivery": track.delivery.to_uppercase(),
        "format": track.format,
        "url": track.url,
        "fonts": track.fonts,
    })
}

#[cfg(test)]
mod tests;
