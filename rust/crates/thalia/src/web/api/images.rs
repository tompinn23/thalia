//! ImageController (API):
//!
//! * `GET /items/{itemId}/images/{kind}` (`getItemImage`, `library:read`): an item's artwork
//! * `GET /items/{itemId}/people/{index}/image` (`getPersonImage`): the headshot of someone in
//!   its cast or crew
//!
//! An image file beside the media or provider artwork (see [`crate::metadata::images`]), scaled
//! down to fit `maxWidth` and/or `maxHeight` (1..4096) by [`crate::image_resizer`], or sent as it
//! is without them. The ETag is the image's version and the bounds, and the client may keep it
//! for a day.
//!
//! OWNER: wave-2 scanner/metadata agent

use std::path::Path as FsPath;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use serde::Deserialize;

use crate::error::{ApiError, ApiResult};
use crate::image_resizer::{self, MAX_WIDTH};
use crate::metadata::images;
use crate::state::AppState;
use crate::web::auth::Auth;
use crate::web::params;

const KINDS: [&str; 5] = ["backdrop", "banner", "logo", "poster", "thumb"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/items/{itemId}/images/{kind}", get(show))
        .route("/items/{itemId}/people/{index}/image", get(person))
}

#[derive(Debug, Default, Deserialize)]
struct BoxQuery {
    #[serde(rename = "maxWidth")]
    max_width: Option<String>,
    #[serde(rename = "maxHeight")]
    max_height: Option<String>,
}

impl BoxQuery {
    fn bounds(&self) -> ApiResult<(Option<u32>, Option<u32>)> {
        Ok((
            bound("maxWidth", self.max_width.as_deref())?,
            bound("maxHeight", self.max_height.as_deref())?,
        ))
    }
}

/// A `maxWidth`/`maxHeight` parameter: None for none, else 1..=4096.
fn bound(name: &str, param: Option<&str>) -> ApiResult<Option<u32>> {
    let Some(text) = param else { return Ok(None) };
    match text.parse::<i64>() {
        Ok(n) if (1..=MAX_WIDTH as i64).contains(&n) && !text.starts_with('+') => {
            Ok(Some(n as u32))
        }
        _ => Err(ApiError::bad_request(format!(
            "{name} must be a whole number from 1 to {MAX_WIDTH}"
        ))),
    }
}

async fn show(
    State(state): State<AppState>,
    auth: Auth,
    headers: HeaderMap,
    Path((item_id, kind)): Path<(String, String)>,
    Query(query): Query<BoxQuery>,
) -> ApiResult<Response> {
    auth.require("library:read")?;
    let id = params::id(&item_id)?;
    let bounds = query.bounds()?;

    if !KINDS.contains(&kind.as_str()) {
        return Err(ApiError::not_found());
    }
    let source = images::source(&state, id, &kind)
        .await?
        .ok_or_else(ApiError::not_found)?;
    send_source(
        &state,
        &headers,
        &source,
        &format!("The {kind} image of item {id}"),
        bounds,
    )
    .await
}

async fn person(
    State(state): State<AppState>,
    auth: Auth,
    headers: HeaderMap,
    Path((item_id, index)): Path<(String, String)>,
    Query(query): Query<BoxQuery>,
) -> ApiResult<Response> {
    auth.require("library:read")?;
    let id = params::id(&item_id)?;
    let index = match index.parse::<i64>() {
        Ok(n) if n >= 0 && !index.starts_with('+') => n as usize,
        _ => {
            return Err(ApiError::bad_request(
                "index must be a whole number from 0",
            ));
        }
    };
    let bounds = query.bounds()?;

    let source = images::person_source(&state, id, index)
        .await?
        .ok_or_else(ApiError::not_found)?;
    send_source(
        &state,
        &headers,
        &source,
        &format!("The image of person {index} of item {id}"),
        bounds,
    )
    .await
}

/// `what` names the image in errors, e.g. "The poster image of item 42".
async fn send_source(
    state: &AppState,
    headers: &HeaderMap,
    source: &str,
    what: &str,
    (width, height): (Option<u32>, Option<u32>),
) -> ApiResult<Response> {
    let version = images::version(source)
        .await
        .ok_or_else(ApiError::not_found)?;
    let etag = format!(
        "\"{version}{}{}\"",
        width.map(|w| format!("-{w}")).unwrap_or_default(),
        height.map(|h| format!("-h{h}")).unwrap_or_default()
    );

    let mut response = Response::new(axum::body::Body::empty());
    let h = response.headers_mut();
    h.insert(header::ETAG, HeaderValue::from_str(&etag).unwrap());
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );

    let matches = headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .any(|v| v.to_str().is_ok_and(|v| v == etag));
    if matches {
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        return Ok(response);
    }

    let fail = |reason: String| {
        tracing::warn!("{what} could not be sent: {reason}");
        ApiError::failed(format!("{what} could not be sent: {reason}"))
    };
    let original = images::file(state, source).await.map_err(&fail)?;
    let path = if width.is_none() && height.is_none() {
        original
    } else {
        image_resizer::resize(state, &original, (width, height))
            .await
            .map_err(&fail)?
    };
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| fail(format!("could not read {}: {e}", path.display())))?;

    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(content_type(&path)),
    );
    response.headers_mut().insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&bytes.len().to_string()).unwrap(),
    );
    *response.body_mut() = axum::body::Body::from(bytes);
    Ok(response)
}

/// `MIME.from_path`, for the extensions artwork has.
fn content_type(path: &FsPath) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase)
        .as_deref()
    {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("bmp") => "image/bmp",
        Some("avif") => "image/avif",
        Some("tif" | "tiff") => "image/tiff",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests;
