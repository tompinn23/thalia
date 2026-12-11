//! The OAuth 2 / OpenID Connect server's endpoints:
//! `/.well-known/openid-configuration`, `/.well-known/oauth-authorization-server`, `/oauth/jwks`
//! (cached 5 minutes), `/oauth/token`, `/oauth/device_authorization`, `/oauth/revoke`
//! (no-store), `/oauth/authorize` and `/oauth/device` (browser pages), `/oauth/userinfo` (bearer).

mod authorize;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router, middleware};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tower_http::set_header::SetResponseHeaderLayer;

use crate::oauth::{DeviceRequest, OAuth, OAuthError, Params, RevokeRequest, TokenRequest, uri};
use crate::scope::Scope;
use crate::state::AppState;
use crate::web::{auth, no_store};

pub fn routes(state: AppState) -> Router<AppState> {
    let public = Router::new()
        .route("/.well-known/openid-configuration", get(metadata))
        .route("/.well-known/oauth-authorization-server", get(metadata))
        .route("/oauth/jwks", get(jwks))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=300"),
        ));
    let apps = Router::new()
        .route("/oauth/token", post(token))
        .route("/oauth/device_authorization", post(device_authorization))
        .route("/oauth/revoke", post(revoke))
        .layer(no_store());
    let bearer = Router::new()
        .route("/oauth/userinfo", get(userinfo).post(userinfo))
        .layer(middleware::from_fn_with_state(state, auth::bearer_pipeline));
    let browser = Router::new()
        .route(
            "/oauth/authorize",
            get(authorize::authorize).post(authorize::consent),
        )
        .route("/oauth/device", get(authorize::device));
    public.merge(apps).merge(bearer).merge(browser)
}

/// A request's params: the query, then a form (or JSON object) body over it. Only string values
/// are kept, as the OAuth endpoints and the pages only read strings.
pub(crate) fn request_params(uri: &Uri, headers: &HeaderMap, body: &[u8]) -> Params {
    let mut params = uri.query().map(uri::decode_query).unwrap_or_default();
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if content_type.starts_with("application/json") {
        if let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(body) {
            for (k, v) in map {
                if let Value::String(s) = v {
                    params.insert(k, s);
                }
            }
        }
    } else if let Ok(text) = std::str::from_utf8(body) {
        params.extend(uri::decode_query(text));
    }
    params
}

/// [`request_params`] read into `T`, a struct of optional (or defaulted) strings. Anything that
/// doesn't fit is left out, as a missing parameter is.
pub(crate) fn request_form<T: DeserializeOwned + Default>(
    uri: &Uri,
    headers: &HeaderMap,
    body: &[u8],
) -> T {
    let params = request_params(uri, headers, body);
    serde_json::to_value(params)
        .and_then(serde_json::from_value)
        .unwrap_or_default()
}

fn metadata_json(issuer: &str) -> Value {
    json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/oauth/authorize"),
        "token_endpoint": format!("{issuer}/oauth/token"),
        "device_authorization_endpoint": format!("{issuer}/oauth/device_authorization"),
        "revocation_endpoint": format!("{issuer}/oauth/revoke"),
        "userinfo_endpoint": format!("{issuer}/oauth/userinfo"),
        "jwks_uri": format!("{issuer}/oauth/jwks"),
        "end_session_endpoint": format!("{issuer}/oauth/logout"),
        "scopes_supported": crate::apps::scopes(),
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": crate::apps::GRANT_TYPES,
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "revocation_endpoint_auth_methods_supported": ["none"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["RS256"],
        "claims_supported": [
            "iss", "sub", "aud", "exp", "iat", "auth_time", "nonce", "preferred_username", "role"
        ],
        "prompt_values_supported": ["none", "login"],
        "authorization_response_iss_parameter_supported": true
    })
}

async fn metadata(State(oauth): State<OAuth>) -> Json<Value> {
    Json(metadata_json(&oauth.issuer()))
}

// RFC 7517 names a media type for JWK Sets.
async fn jwks(State(oauth): State<OAuth>) -> Response {
    match oauth.jwks().await {
        Ok(set) => (
            [(header::CONTENT_TYPE, "application/jwk-set+json")],
            serde_json::to_vec(&set).unwrap_or_default(),
        )
            .into_response(),
        Err(e) => {
            tracing::error!(error = %e, "reading the signing keys failed");
            crate::error::ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong")
                .into_response()
        }
    }
}

// RFC 6749 §5.2: only a client that can't be identified gets a 401.
fn oauth_error(error: OAuthError) -> Response {
    let status = if error.error == "invalid_client" {
        StatusCode::UNAUTHORIZED
    } else {
        StatusCode::BAD_REQUEST
    };
    (status, Json(error)).into_response()
}

fn peer_ip(connect: Option<Extension<ConnectInfo<std::net::SocketAddr>>>) -> Option<String> {
    connect.map(|Extension(ConnectInfo(addr))| addr.ip().to_string())
}

async fn token(
    State(oauth): State<OAuth>,
    connect: Option<Extension<ConnectInfo<std::net::SocketAddr>>>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let req: TokenRequest = request_form(&uri, &headers, &body);
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok());
    let ip = peer_ip(connect);
    match oauth.token(&req, user_agent, ip.as_deref()).await {
        Ok(tokens) => Json(tokens).into_response(),
        Err(e) => oauth_error(e),
    }
}

/// The host the request was sent to, without its port.
fn request_host(headers: &HeaderMap, uri: &Uri) -> Option<String> {
    if let Some(host) = uri.host() {
        return Some(
            host.trim_start_matches('[')
                .trim_end_matches(']')
                .to_string(),
        );
    }
    let host = headers.get(header::HOST)?.to_str().ok()?;
    let host = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or(rest)
    } else {
        host.split(':').next().unwrap_or(host)
    };
    Some(host.to_string())
}

// The state is for `server::endpoints`, which isn't a service yet.
async fn device_authorization(
    State(oauth): State<OAuth>,
    State(state): State<AppState>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let req: DeviceRequest = request_form(&uri, &headers, &body);
    let host = request_host(&headers, &uri);
    let endpoints = crate::server::endpoints(&state);
    match oauth.start_device(&req, host.as_deref(), &endpoints).await {
        Ok(device) => Json(device).into_response(),
        Err(e) => oauth_error(e),
    }
}

// RFC 7009 §2.2: 200 with an empty body, whether or not there was a token.
async fn revoke(State(oauth): State<OAuth>, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    let req: RevokeRequest = request_form(&uri, &headers, &body);
    match oauth.revoke(&req).await {
        Ok(()) => StatusCode::OK.into_response(),
        Err(e) => oauth_error(e),
    }
}

/// `/oauth/userinfo` (OpenID Connect Core §5.3): who an access token is for.
async fn userinfo(Extension(scope): Extension<Scope>) -> Response {
    if scope.allows("openid") {
        Json(json!({
            "sub": scope.user.id.to_string(),
            "preferred_username": scope.user.username,
            "role": scope.user.role,
        }))
        .into_response()
    } else {
        (
            StatusCode::FORBIDDEN,
            [(
                header::WWW_AUTHENTICATE,
                r#"Bearer error="insufficient_scope", scope="openid""#,
            )],
            Json(json!({
                "error": "insufficient_scope",
                "error_description": "Needs the openid scope"
            })),
        )
            .into_response()
    }
}

#[cfg(test)]
mod tests;
