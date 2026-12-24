//! `/audit`, `/keys` and `/keys/rotate`, for admins.

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::security::{Security, alarming};
use crate::state::AppState;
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
    State(security): State<Security>,
    Auth(scope): Auth,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    scope.require_admin()?;
    let page = security.list_audit_events(q.page()?).await?;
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
                "alarming": alarming(&e.event_type),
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
async fn keys(State(security): State<Security>, Auth(scope): Auth) -> ApiResult<Json<Value>> {
    scope.require_admin()?;
    let keys = security.list_keys().await?;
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

#[derive(Default, Deserialize)]
struct Rotate {
    #[serde(default)]
    immediate: Option<bool>,
}

/// `{"immediate": true}` for a key that got out. The body may be left out.
async fn rotate(
    State(security): State<Security>,
    Auth(scope): Auth,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    scope.require_admin()?;
    let req: Rotate = if body.iter().all(u8::is_ascii_whitespace) {
        Rotate::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| ApiError::invalid_field("body", &e.to_string()))?
    };
    let immediate = req.immediate.unwrap_or(false);
    let kid = security.rotate_keys(&scope, immediate).await.map_err(|e| {
        tracing::error!(error = %e, "rotating the signing keys failed");
        ApiError::failed("Rotating the keys failed")
    })?;
    Ok(Json(json!({ "kid": kid })))
}
