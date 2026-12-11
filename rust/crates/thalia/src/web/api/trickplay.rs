//! TrickplayController: /files/{fileId}/trickplay[/{name}].
//!
//! A file's scrub-bar thumbnails ([`crate::trickplay`]): `GET /files/{fileId}/trickplay`
//! (`getTrickplay`) says how they're laid out and where the sheets are, and
//! `GET /files/{fileId}/trickplay/{name}` (`getTrickplaySheet`) is one sheet, `<n>.jpg`. Both
//! serve only what the trickplay queue has made: until then, 404.
//!
//! With `?mediaTokens=true` the sheet URLs carry a media token (`?t=`), for a player that can't
//! send an `Authorization` header.

use std::path::Path as FsPath;
use std::sync::LazyLock;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, header};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::error::{ApiError, ApiResult, OrNotFound};
use crate::media::{self, MediaFile};
use crate::media_tokens::{self, Grant};
use crate::state::AppState;
use crate::trickplay::{self, LayoutError};
use crate::web::auth::Auth;
use crate::web::params;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/files/{fileId}/trickplay", get(show))
        .route("/files/{fileId}/trickplay/{name}", get(sheet))
}

#[derive(Debug, Default, Deserialize)]
struct ShowQuery {
    #[serde(rename = "mediaTokens")]
    media_tokens: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Trickplay {
    width: u32,
    height: u32,
    tile_columns: u32,
    tile_rows: u32,
    thumbnail_count: i64,
    interval_ms: i64,
    sheets: Vec<String>,
}

async fn show(
    State(state): State<AppState>,
    auth: Auth,
    Path(file_id): Path<String>,
    Query(query): Query<ShowQuery>,
) -> ApiResult<Json<Trickplay>> {
    auth.require("playback")?;
    let file = file(&state, &auth, &file_id).await?;
    let layout = trickplay::made_layout(&state, &file)
        .await
        .map_err(|e| match e {
            LayoutError::Unavailable(message) => ApiError::unavailable(message),
            LayoutError::NotFound => ApiError::not_found(),
        })?;
    let suffix = if query.media_tokens.as_deref() == Some("true") {
        let token = media_tokens::issue(
            &state.config.secret_key_base,
            &Grant::Trickplay(file.id),
            auth.user.id,
        );
        format!("?t={token}")
    } else {
        String::new()
    };
    let sheets: Vec<String> = (0..layout.sheets())
        .map(|n| format!("/api/v1/files/{}/trickplay/{n}.jpg{suffix}", file.id))
        .collect();
    Ok(Json(Trickplay {
        width: layout.width,
        height: layout.height,
        tile_columns: layout.columns,
        tile_rows: layout.rows,
        thumbnail_count: layout.thumbnail_count,
        interval_ms: layout.interval_ms,
        sheets,
    }))
}

async fn sheet(
    State(state): State<AppState>,
    auth: Auth,
    Path((file_id, name)): Path<(String, String)>,
) -> ApiResult<Response> {
    auth.require("playback")?;
    let file = file(&state, &auth, &file_id).await?;
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{1,6})\.jpg$").unwrap());
    let n: u64 = NAME
        .captures(&name)
        .and_then(|c| c[1].parse().ok())
        .or_not_found()?;
    let path = trickplay::sheet(&state, &file, n).or_not_found()?;
    // Changes only when the file does, and then its sheets are made afresh under a new name.
    send_file(&path, "image/jpeg").await
}

async fn file(state: &AppState, auth: &Auth, param: &str) -> ApiResult<MediaFile> {
    let id = params::id(param)?;
    media::get_file(state, auth, id).await?.or_not_found()
}

/// A cached file as the response, for a day: `send_file` with `private, max-age=86400`.
pub(crate) async fn send_file(path: &FsPath, content_type: &str) -> ApiResult<Response> {
    let bytes = tokio::fs::read(path).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ApiError::not_found()
        } else {
            ApiError::failed(format!("{}: {e}", path.display()))
        }
    })?;
    let mut response = Response::new(Body::from(bytes));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(content_type).map_err(|e| ApiError::failed(e.to_string()))?,
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    Ok(response)
}

#[cfg(test)]
mod tests;
