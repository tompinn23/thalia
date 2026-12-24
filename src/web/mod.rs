//! The HTTP side (ThaliaWeb): the router, auth, and the JSON API's handlers.
//!
//! Route layout follows lib/thalia_web/router.ex. Path parameters keep the Phoenix names
//! (`{libraryId}`, `{itemId}`, ...), so handlers read them under the same names.

pub mod api;
mod app;
mod assets;
pub mod auth;
pub mod byte_range;
pub mod extract;
mod forwarded;
mod images;
pub mod json;
pub mod oauth;
pub mod pages;
pub mod params;

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::IntoResponse;
use axum::{Json, Router, middleware};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

use crate::error::status_body;
use crate::state::AppState;

pub fn no_store() -> SetResponseHeaderLayer<HeaderValue> {
    SetResponseHeaderLayer::overriding(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))
}

/// The whole app.
pub fn router(state: AppState) -> Router {
    // /api/health, /api/v1/system/info, /api/v1/setup: anyone, never cached. /api/hooks/arr
    // checks its own password.
    let public_api = api::public_routes().layer(no_store());

    // /api/v1: a signed-in user (bearer token, media token or cookie): ThaliaWeb.API.Auth.
    let api = api::routes().layer(middleware::from_fn_with_state(
        state.clone(),
        auth::api_pipeline,
    ));

    Router::new()
        .nest("/api", public_api)
        .nest("/api/v1", api)
        .merge(oauth::routes(state.clone()))
        .merge(pages::routes(state.clone()))
        .merge(
            app::routes(&state)
                .merge(assets::routes())
                .merge(images::routes())
                .layer(middleware::map_response(pages::secure_browser_headers)),
        )
        .fallback(not_found)
        .layer(middleware::from_fn_with_state(
            state.config.trusted_proxies.clone().into(),
            forwarded::forwarded_client,
        ))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn not_found() -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        Json(status_body(StatusCode::NOT_FOUND)),
    )
}

#[cfg(test)]
mod tests {
    use axum::http::{Method, StatusCode};

    use crate::testing;

    #[tokio::test]
    async fn unknown_routes_are_json_404s() {
        let t = testing::app().await;
        let res = testing::request(&t.state, Method::GET, "/nope", None, None).await;
        assert_eq!(res.status, StatusCode::NOT_FOUND);
        assert_eq!(res.json()["title"], "Not Found");
        // Signed-out /api/v1 requests (401) are tested with the auth pipeline (web::auth).
    }
}
