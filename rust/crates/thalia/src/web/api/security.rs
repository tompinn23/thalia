//! SecurityController: /audit, /keys, /keys/rotate, for admins (Thalia.Security).
//! OWNER: wave-1 auth agent

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::security;
use crate::state::AppState;
use crate::web::api::me::body_params;
use crate::web::auth::Auth;
use crate::web::params::PageQuery;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/audit", get(audit))
        .route("/keys", get(keys))
        .route("/keys/rotate", post(rotate))
}

/// The API's `AuditPage`, newest first.
async fn audit(
    State(state): State<AppState>,
    Auth(scope): Auth,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    scope.require_admin()?;
    let page = security::list_audit_events(state.db(), &scope, q.page()?).await?;
    let items: Vec<Value> = page
        .items
        .iter()
        .map(|e| {
            json!({
                "id": e.id,
                "at": e.inserted_at,
                "type": e.event_type,
                "userId": e.user_id,
                "username": e.username,
                "actorId": e.actor_id,
                "ip": e.ip,
                "detail": e.detail,
            })
        })
        .collect();
    Ok(Json(json!({
        "items": items,
        "total": page.total,
        "limit": page.limit,
        "offset": page.offset,
    })))
}

/// The API's `KeyInfo`s.
async fn keys(State(state): State<AppState>, Auth(scope): Auth) -> ApiResult<Json<Value>> {
    scope.require_admin()?;
    let keys = security::list_keys(state.db(), &scope).await?;
    Ok(Json(Value::Array(
        keys.iter()
            .map(|k| {
                json!({
                    "kid": k.kid,
                    "use": k.key_use.replace('_', "-"),
                    "createdAt": k.created_at,
                    "activatesAt": k.activates_at,
                    "retiredAt": k.retired_at,
                })
            })
            .collect(),
    )))
}

/// `{"immediate": true}` for a key that got out.
async fn rotate(
    State(state): State<AppState>,
    Auth(scope): Auth,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    scope.require_admin()?;
    let params = body_params(&body)?;
    let immediate = match params.get("immediate") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(ApiError::bad_request("immediate must be true or false")),
    };
    let kid = security::rotate_keys(state.db(), &scope, immediate)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "rotating the signing keys failed");
            ApiError::failed("Rotating the keys failed")
        })?;
    Ok(Json(json!({ "kid": kid })))
}
