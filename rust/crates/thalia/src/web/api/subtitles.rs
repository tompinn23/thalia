//! SubtitleController: /files/{fileId}/subtitles/{name}, /files/{fileId}/fonts/{streamIndex}.
//! OWNER: wave-2 background-jobs agent
//!
//! A file's text subtitles and fonts ([`crate::subtitles`]):
//!
//! * `GET /files/{fileId}/subtitles/{name}` (`getSubtitle`): `<streamIndex>.srt`, `.ass` or
//!   `.vtt`, the stream index as the file's streams list it, embedded streams and subtitle files
//!   beside it alike. A picture format is 422: it can only be burned in.
//! * `GET /files/{fileId}/fonts/{streamIndex}` (`getFont`): a font attachment, for the file's ASS
//!   subtitles.
//!
//! The first request for a file's subtitles reads the whole file, so it can take a while. The
//! playback response's URLs carry a media token (`?t=`), for players that can't send an
//! `Authorization` header.

use std::sync::LazyLock;

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::get;
use regex::Regex;

use super::trickplay::send_file;
use crate::error::{ApiError, ApiResult, OrNotFound};
use crate::media;
use crate::state::AppState;
use crate::subtitles::{self, Error};
use crate::web::auth::Auth;
use crate::web::params;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/files/{fileId}/subtitles/{name}", get(show))
        .route("/files/{fileId}/fonts/{streamIndex}", get(font))
}

fn failure(e: Error) -> ApiError {
    match e {
        Error::NotFound => ApiError::not_found(),
        Error::Failed(message) => ApiError::failed(message),
        // Only `show` can say which stream: it replaces this.
        Error::ImageSubtitle => ApiError::unavailable("That subtitle is pictures"),
    }
}

async fn show(
    State(state): State<AppState>,
    auth: Auth,
    Path((file_id, name)): Path<(String, String)>,
) -> ApiResult<Response> {
    auth.require("playback")?;
    let id = params::id(&file_id)?;
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{1,5})\.([a-z]+)$").unwrap());
    let captures = NAME.captures(&name).or_not_found()?;
    let index: i64 = captures[1].parse().map_err(|_| ApiError::not_found())?;
    let format = subtitles::format_of_extension(&captures[2]).or_not_found()?;
    let source = media::subtitle_source(&state, &auth, id, index).await?;
    let path = subtitles::subtitle(
        &state,
        &source.file,
        &source.stream,
        source.sidecar.as_ref(),
        format,
    )
    .await
    .map_err(|e| match e {
        Error::ImageSubtitle => ApiError::unavailable(format!(
            "Subtitle {} ({}) is pictures; it can only be burned into the video",
            source.stream.stream_index,
            source.stream.codec.as_deref().unwrap_or("")
        )),
        other => failure(other),
    })?;
    // Changes only when the file does, and then its cache entry (and stream list) with it.
    send_file(&path, &subtitles::content_type(format)).await
}

async fn font(
    State(state): State<AppState>,
    auth: Auth,
    Path((file_id, stream_index)): Path<(String, String)>,
) -> ApiResult<Response> {
    auth.require("playback")?;
    let id = params::id(&file_id)?;
    let index: i64 = match stream_index.parse::<i64>() {
        Ok(n) if n >= 0 => n,
        _ => return Err(ApiError::not_found()),
    };
    let file = media::get_file(&state, &auth, id).await?.or_not_found()?;
    let path = subtitles::font(&state, &file, index)
        .await
        .map_err(failure)?;
    let content_type = subtitles::fonts(&file)
        .get(&index)
        .copied()
        .or_not_found()?;
    send_file(&path, content_type).await
}

#[cfg(test)]
mod tests;
