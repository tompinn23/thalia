//! `GET /media/items/{id}/images/{kind}?width=` and `/people/{index}/image`: artwork for the
//! web UI's `<img>` tags, by the session cookie (the API's routes want a token).

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde::Deserialize;

use crate::error::{ApiError, ApiResult};
use crate::image_resizer::{ImageResizer, MAX_WIDTH};
use crate::metadata::Metadata;
use crate::state::AppState;
use crate::web::api::images::{KINDS, send_source};
use crate::web::auth::Browser;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/media/items/{id}/images/{kind}", get(artwork))
        .route("/media/items/{id}/people/{index}/image", get(person))
}

#[derive(Deserialize)]
struct Size {
    width: Option<u32>,
}

impl Size {
    fn checked(&self) -> ApiResult<Option<u32>> {
        match self.width {
            Some(width) if !(1..=MAX_WIDTH).contains(&width) => Err(ApiError::bad_request(
                format!("width must be a whole number from 1 to {MAX_WIDTH}"),
            )),
            width => Ok(width),
        }
    }
}

async fn artwork(
    State(metadata): State<Metadata>,
    State(resizer): State<ImageResizer>,
    browser: Browser,
    headers: HeaderMap,
    Path((id, kind)): Path<(i64, String)>,
    Query(size): Query<Size>,
) -> ApiResult<Response> {
    if browser.user().is_none() {
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    }
    let width = size.checked()?;
    if !KINDS.contains(&kind.as_str()) {
        return Err(ApiError::not_found());
    }
    let source = metadata
        .image_source(id, &kind)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let what = format!("The {kind} image of item {id}");
    send_source(&metadata, &resizer, &headers, &source, &what, (width, None)).await
}

async fn person(
    State(metadata): State<Metadata>,
    State(resizer): State<ImageResizer>,
    browser: Browser,
    headers: HeaderMap,
    Path((id, index)): Path<(i64, usize)>,
    Query(size): Query<Size>,
) -> ApiResult<Response> {
    if browser.user().is_none() {
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    }
    let width = size.checked()?;
    let source = metadata
        .person_image_source(id, index)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let what = format!("The image of person {index} of item {id}");
    send_source(&metadata, &resizer, &headers, &source, &what, (width, None)).await
}
