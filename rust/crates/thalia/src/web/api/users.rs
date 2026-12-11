//! `/users` and `/users/{userId}/...`: managing accounts, for admins.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::accounts;
use crate::db::models::User;
use crate::error::{ApiError, ApiResult, OrNotFound};
use crate::state::AppState;
use crate::users::{self, Device, NewAccount, Role, UserChanges};
use crate::web::auth::Auth;
use crate::web::extract;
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
fn device_json(device: &Device) -> Value {
    json!({
        "id": device.id,
        "clientId": device.client_id,
        "device": device.device,
        "signedIn": device.signed_in_at,
        "lastUsed": device.last_used_at,
    })
}

#[derive(Deserialize)]
struct CreateUser {
    #[serde(flatten)]
    account: NewAccount,
    #[serde(default)]
    role: Role,
}

pub fn devices_json(devices: &[Device]) -> Json<Value> {
    Json(Value::Array(devices.iter().map(device_json).collect()))
}

async fn index(State(state): State<AppState>, Auth(scope): Auth) -> ApiResult<Json<Value>> {
    scope.require_admin()?;
    let users = users::list_users(state.db()).await?;
    Ok(Json(Value::Array(users.iter().map(user_json).collect())))
}

async fn create(
    State(state): State<AppState>,
    Auth(scope): Auth,
    extract::Json(req): extract::Json<CreateUser>,
) -> ApiResult<Response> {
    scope.require_admin()?;
    let user = users::create_user(state.db(), &scope, &req.account, req.role).await?;
    Ok((StatusCode::CREATED, Json(user_json(&user))).into_response())
}

async fn update(
    State(state): State<AppState>,
    Auth(scope): Auth,
    Path(user_id): Path<String>,
    extract::Json(changes): extract::Json<UserChanges>,
) -> ApiResult<Json<Value>> {
    scope.require_admin()?;
    let id = params::id(&user_id)?;
    let user = users::update_user(state.db(), &scope, id, &changes).await?;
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
    users::sign_out_everywhere(state.db(), &scope, id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn devices(
    State(state): State<AppState>,
    Auth(scope): Auth,
    Path(user_id): Path<String>,
) -> ApiResult<Json<Value>> {
    scope.require_admin()?;
    let id = params::id(&user_id)?;
    accounts::get_user(state.db(), id).await?.or_not_found()?;
    Ok(devices_json(&users::list_devices(state.db(), id).await?))
}

async fn revoke_device(
    State(state): State<AppState>,
    Auth(scope): Auth,
    Path((user_id, device_id)): Path<(String, String)>,
) -> ApiResult<Response> {
    scope.require_admin()?;
    let id = params::id(&user_id)?;
    let devices = users::list_devices(state.db(), id).await?;
    if !devices.iter().any(|d| d.id == device_id) {
        return Err(ApiError::not_found());
    }
    users::sign_out_device(state.db(), &scope, &device_id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
