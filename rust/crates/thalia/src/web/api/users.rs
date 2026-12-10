//! UserController: /users and /users/{userId}/..., for admins (Thalia.Users).
//! OWNER: wave-1 auth agent

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde_json::{Map, Value, json};

use crate::db::models::User;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::users::{self, Device};
use crate::web::api::me::body_params;
use crate::web::auth::Auth;
use crate::web::params;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/users", get(index).post(create))
        .route("/users/{userId}", patch(update).delete(delete_user))
        .route("/users/{userId}/sign-out", post(sign_out))
        .route("/users/{userId}/devices", get(devices))
        .route(
            "/users/{userId}/devices/{deviceId}",
            axum::routing::delete(revoke_device),
        )
}

/// The API's `User`. Every account may see every library, so `libraries` is null.
pub fn user_json(user: &User) -> Value {
    json!({
        "id": user.id,
        "username": user.username,
        "role": user.role,
        "createdAt": user.inserted_at,
        "disabled": user.disabled,
        "libraries": null,
    })
}

/// The API's `Device`: where an account is signed in.
pub fn device_json(device: &Device) -> Value {
    json!({
        "id": device.id,
        "clientId": device.client_id,
        "device": device.device,
        "signedIn": device.signed_in_at,
        "lastUsed": device.last_used_at,
    })
}

fn take(params: &Map<String, Value>, keys: &[&str]) -> Map<String, Value> {
    keys.iter()
        .filter_map(|k| params.get(*k).map(|v| (k.to_string(), v.clone())))
        .collect()
}

async fn index(State(state): State<AppState>, Auth(scope): Auth) -> ApiResult<Json<Value>> {
    scope.require_admin()?;
    let users = users::list_users(state.db(), &scope).await?;
    Ok(Json(Value::Array(users.iter().map(user_json).collect())))
}

async fn create(
    State(state): State<AppState>,
    Auth(scope): Auth,
    body: Bytes,
) -> ApiResult<Response> {
    scope.require_admin()?;
    let attrs = take(&body_params(&body)?, &["username", "password", "role"]);
    match users::create_user(state.db(), &scope, &attrs).await {
        Ok(user) => Ok((StatusCode::CREATED, Json(user_json(&user))).into_response()),
        Err(e) if users::username_taken(&e) => Err(ApiError::conflict("That username is taken")),
        Err(e) => Err(e.into()),
    }
}

async fn update(
    State(state): State<AppState>,
    Auth(scope): Auth,
    Path(user_id): Path<String>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    scope.require_admin()?;
    let id = params::id(&user_id)?;
    let attrs = take(&body_params(&body)?, &["role", "disabled", "password"]);
    let user = users::update_user(state.db(), &scope, id, &attrs).await?;
    Ok(Json(user_json(&user)))
}

async fn delete_user(
    State(state): State<AppState>,
    Auth(scope): Auth,
    Path(user_id): Path<String>,
) -> ApiResult<Response> {
    scope.require_admin()?;
    let id = params::id(&user_id)?;
    users::delete_user(state.db(), &scope, id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn sign_out(
    State(state): State<AppState>,
    Auth(scope): Auth,
    Path(user_id): Path<String>,
) -> ApiResult<Response> {
    scope.require_admin()?;
    let id = params::id(&user_id)?;
    users::sign_out_everywhere(state.db(), &scope, Some(id)).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn devices(
    State(state): State<AppState>,
    Auth(scope): Auth,
    Path(user_id): Path<String>,
) -> ApiResult<Json<Value>> {
    scope.require_admin()?;
    let id = params::id(&user_id)?;
    users::get_user(state.db(), &scope, id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let devices = users::list_devices(state.db(), &scope, Some(id)).await?;
    Ok(Json(Value::Array(
        devices.iter().map(device_json).collect(),
    )))
}

async fn revoke_device(
    State(state): State<AppState>,
    Auth(scope): Auth,
    Path((user_id, device_id)): Path<(String, String)>,
) -> ApiResult<Response> {
    scope.require_admin()?;
    let id = params::id(&user_id)?;
    let devices = users::list_devices(state.db(), &scope, Some(id)).await?;
    if !devices.iter().any(|d| d.id == device_id) {
        return Err(ApiError::not_found());
    }
    users::sign_out_device(state.db(), &scope, &device_id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
