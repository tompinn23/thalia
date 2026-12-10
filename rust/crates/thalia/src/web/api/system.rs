//! SystemController: who this server is, and where:
//!
//! * `GET /api/v1/system/info` (`getSystemInfo`): [`crate::server::system_info`]. Needs no
//!   credentials, so a client can check an address before it signs in.
//! * `GET /api/v1/system/addresses` (`listDetectedAddresses`, admins): the machine's addresses
//!   with the server's port, as suggestions
//!
//! OWNER: wave-1 media-core agent

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::server;
use crate::state::AppState;
use crate::web::auth::Auth;

/// Under `/api/v1`.
pub fn routes() -> Router<AppState> {
    Router::new().route("/system/addresses", get(addresses))
}

/// Under `/api`.
pub fn public_routes() -> Router<AppState> {
    Router::new().route("/v1/system/info", get(info))
}

async fn info(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let info = server::system_info(&state).map_err(|e| {
        tracing::error!("reading the server's id failed: {e:#}");
        ApiError::failed("The server's id couldn't be read")
    })?;
    Ok(Json(serde_json::to_value(info).unwrap_or(Value::Null)))
}

async fn addresses(State(state): State<AppState>, auth: Auth) -> ApiResult<Json<Value>> {
    auth.require_admin()?;
    let addresses = server::detected_addresses(&state, &auth).await;
    Ok(Json(
        addresses
            .iter()
            .map(|a| json!({ "url": a.url, "interfaceName": a.interface_name }))
            .collect(),
    ))
}
