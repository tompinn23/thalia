//! Authentication for `/api/v1` and `/oauth/userinfo` (ThaliaWeb.API.Auth, ThaliaWeb.UserAuth).
//!
//! [`api_pipeline`] runs on every `/api/v1` request: it works out the caller from a bearer token,
//! a media token (`?t=`) or the browser's session cookie, refuses requests with no user (401) or
//! a cross-site cookie request (403), and puts the [`Scope`] in the request's extensions.
//! Handlers take it with the [`Auth`] extractor.
//!
//! OWNER: wave-1 auth agent. Until then the pipeline only knows the test header below.

use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::error::ApiError;
use crate::scope::Scope;
use crate::state::AppState;

/// The caller of an `/api/v1` handler: always a signed-in, enabled user.
#[derive(Clone, Debug)]
pub struct Auth(pub Scope);

impl<S: Send + Sync> FromRequestParts<S> for Auth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, ApiError> {
        parts
            .extensions
            .get::<Scope>()
            .cloned()
            .map(Auth)
            .ok_or_else(ApiError::unauthorized)
    }
}

impl std::ops::Deref for Auth {
    type Target = Scope;
    fn deref(&self) -> &Scope {
        &self.0
    }
}

/// The media token the request came with, if any: playlists put it on the URLs they list.
#[derive(Clone, Debug)]
pub struct MediaToken(pub String);

/// Tests (in-crate only): `x-test-user-id: <id>` signs that user in with their role's scopes.
#[cfg(test)]
pub const TEST_USER_HEADER: &str = "x-test-user-id";

pub async fn api_pipeline(
    State(state): State<AppState>,
    mut req: Request,
    #[allow(unused)] next: Next,
) -> Response {
    #[cfg(test)]
    if let Some(id) = req
        .headers()
        .get(TEST_USER_HEADER)
        .and_then(|v| v.to_str().ok()?.parse::<i64>().ok())
    {
        let user = sqlx::query_as::<_, crate::db::models::User>("SELECT * FROM users WHERE id = ?")
            .bind(id)
            .fetch_optional(state.db())
            .await
            .ok()
            .flatten();
        if let Some(user) = user {
            req.extensions_mut().insert(Scope::for_user(user));
            return next.run(req).await;
        }
    }
    let _ = &state;
    let _ = &mut req;
    ApiError::unauthorized().into_response()
}
