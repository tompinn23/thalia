//! The HTTP side (ThaliaWeb): the router, auth, and the JSON API's handlers.
//!
//! Route layout follows lib/thalia_web/router.ex. Path parameters keep the Phoenix names
//! (`{libraryId}`, `{itemId}`, ...), so handlers read them under the same names.

pub mod api;
pub mod auth;
pub mod byte_range;
pub mod json;
pub mod oauth;
pub mod pages;
pub mod params;

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::IntoResponse;
use axum::{middleware, Json, Router};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

use crate::error::status_body;
use crate::state::AppState;

pub fn no_store() -> SetResponseHeaderLayer<HeaderValue> {
    SetResponseHeaderLayer::overriding(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))
}

/// The whole app.
pub fn router(state: AppState) -> Router {
    // /api/health, /api/v1/system/info, /api/v1/setup: anyone, never cached.
    let public_api = api::public_routes().layer(no_store());

    // /api/v1: a signed-in user (bearer token, media token or cookie): ThaliaWeb.API.Auth.
    let api = api::routes().layer(middleware::from_fn_with_state(state.clone(), auth::api_pipeline));

    Router::new()
        .nest("/api", public_api)
        .nest("/api/v1", api)
        .merge(oauth::routes(state.clone()))
        .merge(pages::routes(state.clone()))
        .fallback(not_found)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn not_found() -> impl IntoResponse {
    (StatusCode::NOT_FOUND, Json(status_body(StatusCode::NOT_FOUND)))
}
