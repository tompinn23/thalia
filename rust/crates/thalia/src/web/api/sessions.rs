//! SessionController: an HLS session ([`crate::transcode`]): `GET /sessions/{sessionId}/master.m3u8`,
//! `index.m3u8`, `init.mp4` and `<n>.m4s` / `<n>.ts`, and `DELETE /sessions/{sessionId}`. A
//! session is its owner's (and admins'): to anyone else it's a 404.
//!
//! A segment not written yet is waited for up to 20 s, then 503 with `Retry-After`; a failed
//! session is 500 with ffmpeg's last words, and one closed meanwhile 410.
//!
//! Players fetch it with the bearer token, the browser's cookie, or the media token (`?t=`) the
//! playback response's URL carries; the playlists put that token on every URI they list.
//!
//! OWNER: wave-2 transcode agent

use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Extension, Router};
use bytes::Bytes;
use futures::StreamExt as _;
use regex::Regex;

use crate::error::{ApiError, ApiResult, OrNotFound};
use crate::state::AppState;
use crate::transcode::{self, session::SessionHandle, session::WaitError};
use crate::web::auth::{Auth, MediaToken};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/sessions/{sessionId}", delete(remove))
        .route("/sessions/{sessionId}/{name}", get(show))
}

const WAIT: Duration = Duration::from_secs(20);
const M3U8: &str = "application/vnd.apple.mpegurl";

static SEGMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A(\d{1,9})\.(m4s|ts)\z").unwrap());

async fn show(
    State(state): State<AppState>,
    auth: Auth,
    token: Option<Extension<MediaToken>>,
    Path((id, name)): Path<(String, String)>,
) -> ApiResult<Response> {
    auth.require("playback")?;
    let session = transcode::get_session(&state, &auth, &id).or_not_found()?;
    // The player came with a media token: hand it on in every URI, so it sends it back.
    let query = token.map_or(String::new(), |Extension(MediaToken(t))| format!("?t={t}"));
    serve(&session, &name, &query).await
}

async fn remove(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    auth.require("playback")?;
    transcode::close_session(&state, &auth, &id)
        .await
        .or_not_found()?;
    Ok(StatusCode::NO_CONTENT)
}

async fn serve(session: &SessionHandle, name: &str, query: &str) -> ApiResult<Response> {
    match name {
        "master.m3u8" => playlist(session.master_playlist(query).await),
        "index.m3u8" => playlist(session.media_playlist(query).await),
        "init.mp4" => {
            let path = session.init_segment(WAIT).await.map_err(wait_error)?;
            send_files(vec![path], "video/mp4").await
        }
        name => {
            let c = SEGMENT.captures(name).or_not_found()?;
            let n: i64 = c[1].parse().map_err(|_| ApiError::not_found())?;
            let extension = &c[2];
            let paths = session.segment(n, WAIT).await.map_err(wait_error)?;
            let first = paths.first().or_not_found()?;
            if first.extension().and_then(|e| e.to_str()) != Some(extension) {
                return Err(ApiError::not_found());
            }
            let content_type = if extension == "ts" {
                "video/mp2t"
            } else {
                "video/mp4"
            };
            send_files(paths, content_type).await
        }
    }
}

// A session that closed between the lookup and the call is gone.
fn playlist(text: Option<String>) -> ApiResult<Response> {
    let text = text.ok_or_else(ApiError::gone)?;
    Ok((
        [
            (header::CONTENT_TYPE, M3U8),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        text,
    )
        .into_response())
}

// The session's answers as the API's errors.
fn wait_error(e: WaitError) -> ApiError {
    match e {
        WaitError::NotFound => ApiError::not_found(),
        WaitError::Timeout => ApiError::not_ready(),
        WaitError::Closed => ApiError::gone(),
        WaitError::Failed(why) => ApiError::failed(format!("The session failed: {why}")),
    }
}

// The files one after another as one response. Segments never change once written, and their
// URLs are per session, so they cache.
async fn send_files(paths: Vec<PathBuf>, content_type: &'static str) -> ApiResult<Response> {
    let mut size = 0;
    for path in &paths {
        size += tokio::fs::metadata(path)
            .await
            .map_err(|e| anyhow::anyhow!("could not read {}: {e}", path.display()))?
            .len();
    }
    let body = if paths.len() == 1 {
        let bytes = tokio::fs::read(&paths[0])
            .await
            .map_err(|e| anyhow::anyhow!("could not read {}: {e}", paths[0].display()))?;
        Body::from(bytes)
    } else {
        Body::from_stream(
            futures::stream::iter(paths)
                .then(|path| async move { tokio::fs::read(&path).await.map(Bytes::from) }),
        )
    };
    let mut response = (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "private, max-age=3600"),
        ],
        body,
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_LENGTH, HeaderValue::from(size));
    Ok(response)
}

#[cfg(test)]
mod tests;
