//! PlaybackController: `POST /items/{itemId}/playback` (`startPlayback`): how to play a movie or
//! episode on the device that asks, and from where ([`crate::playback::start_playback`]). An
//! item nothing on the device can play is 422, with the reasons.
//!
//! The body is the spec's camelCase `PlaybackRequest`; the response its `PlaybackResponse`
//! (PlaybackJSON).
//!
//! OWNER: wave-2 transcode agent

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Map, Value, json};

use crate::error::ApiResult;
use crate::media::{Playback, PlaybackRequest, SubtitleTrack};
use crate::playback;
use crate::state::AppState;
use crate::web::api::library_manage::body_params;
use crate::web::auth::Auth;
use crate::web::params;

pub fn routes() -> Router<AppState> {
    Router::new().route("/items/{itemId}/playback", post(start))
}

async fn start(
    State(state): State<AppState>,
    auth: Auth,
    Path(item_id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    auth.require("playback")?;
    let params = body_params(&body)?;
    let id = params::id(&item_id)?;
    let request = PlaybackRequest::new(&request_params(params))?;
    let playback = playback::start_playback(&state, &auth, id, &request).await?;
    let status = if playback.method == "unplayable" {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };
    Ok((status, Json(playback_json(&playback))).into_response())
}

// The spec's camelCase names as PlaybackRequest's; codec limits keep theirs.
fn request_params(params: Map<String, Value>) -> Value {
    let mut params: Map<String, Value> = rename(
        params,
        &[
            ("fileId", "file_id"),
            ("audioStream", "audio_stream"),
            ("subtitleStream", "subtitle_stream"),
            ("startMs", "start_ms"),
            ("maxBitrate", "max_bitrate"),
            ("mediaTokens", "media_tokens"),
        ],
    );
    // A device that isn't an object is left for PlaybackRequest to refuse.
    if let Some(Value::Object(device)) = params.get_mut("device") {
        let mut renamed = rename(std::mem::take(device), &[("directPlay", "direct_play")]);
        if let Some(Value::Object(subtitles)) = renamed.get_mut("subtitles") {
            *subtitles = rename(std::mem::take(subtitles), &[("burnText", "burn_text")]);
        }
        *device = renamed;
    }
    Value::Object(params)
}

fn rename(map: Map<String, Value>, names: &[(&str, &str)]) -> Map<String, Value> {
    map.into_iter()
        .map(|(k, v)| {
            let k = names
                .iter()
                .find(|(from, _)| *from == k)
                .map_or(k, |(_, to)| to.to_string());
            (k, v)
        })
        .collect()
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
