//! Who this server is, and where:
//!
//! * `GET /api/v1/system/info` (`getSystemInfo`): [`crate::server::ServerInfo::system_info`].
//!   Needs no credentials, so a client can check an address before it signs in.
//! * `GET /api/v1/system/addresses` (`listDetectedAddresses`, admins): the machine's addresses
//!   with the server's port, as suggestions
//!

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::server::ServerInfo;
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

async fn info(State(server_info): State<ServerInfo>) -> ApiResult<Json<Value>> {
    let info = server_info.system_info().map_err(|e| {
        tracing::error!("reading the server's id failed: {e:#}");
        ApiError::failed("The server's id couldn't be read")
    })?;
    Ok(Json(serde_json::to_value(info).unwrap_or(Value::Null)))
}

async fn addresses(State(server_info): State<ServerInfo>, auth: Auth) -> ApiResult<Json<Value>> {
    auth.require_admin()?;
    let addresses = server_info.detected_addresses().await;
    Ok(Json(
        addresses
            .iter()
            .map(|a| json!({ "url": a.url, "interfaceName": a.interface_name }))
            .collect(),
    ))
}
