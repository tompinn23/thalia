//! Where metadata comes from ([`crate::metadata`]), for admins:
//!
//! * `GET /metadata` (`getMetadataSources`): the chain of providers, fanart.tv, and what to put in
//!   Sonarr's and Radarr's webhook settings
//! * `POST /metadata/providers`, `PATCH`, `DELETE /metadata/providers/{providerId}`,
//!   `PUT /metadata/providers/order`: the chain
//! * `PUT`, `PATCH`, `DELETE /metadata/fanart`: fanart.tv's key, whether it's used, and neither
//! * `POST .../test`: whether one answers
//!
//! API keys are only ever written: a provider's never leaves the server.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post, put};
use axum::{Json as JsonOut, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::db::models::MetadataProvider;
use crate::error::{ApiResult, OrNotFound};
use crate::metadata::{Metadata, NewKind, NewProvider, ProviderUpdate, test_provider};
use crate::state::AppState;
use crate::web::auth::Auth;
use crate::web::extract::Json;
use crate::web::params;
use crate::webhooks::Webhooks;

/// The webhook takes any username.
const WEBHOOK_USERNAME: &str = "thalia";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/metadata", get(index))
        .route("/metadata/providers", post(create))
        .route("/metadata/providers/order", put(reorder))
        .route(
            "/metadata/providers/{providerId}",
            patch(update).delete(remove),
        )
        .route("/metadata/providers/{providerId}/test", post(test))
        .route(
            "/metadata/fanart",
            put(save_fanart).patch(switch_fanart).delete(remove_fanart),
        )
        .route("/metadata/fanart/test", post(test_fanart))
}

/// The API's `MetadataProvider`: without the key.
fn provider_json(provider: &MetadataProvider) -> Value {
    json!({
        "id": provider.id,
        "kind": provider.kind,
        "name": provider.name,
        "url": provider.url,
        "enabled": provider.enabled,
    })
}

async fn index(
    State(metadata): State<Metadata>,
    State(webhooks): State<Webhooks>,
    auth: Auth,
) -> ApiResult<JsonOut<Value>> {
    auth.require_admin()?;
    let providers = metadata.list_providers().await?;
    let fanart = metadata.fanart().await?;
    Ok(JsonOut(json!({
        "providers": providers.iter().map(provider_json).collect::<Vec<_>>(),
        "fanart": fanart.map(|fanart| json!({ "enabled": fanart.enabled })),
        "webhook": {
            "url": webhooks.url(),
            "username": WEBHOOK_USERNAME,
            "password": webhooks.password(),
        },
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateProvider {
    kind: NewKind,
    name: String,
    url: String,
    api_key: String,
}

async fn create(
    State(metadata): State<Metadata>,
    auth: Auth,
    Json(req): Json<CreateProvider>,
) -> ApiResult<(StatusCode, JsonOut<Value>)> {
    auth.require_admin()?;
    let new = NewProvider {
        kind: req.kind,
        name: req.name,
        url: Some(req.url),
        api_key: Some(req.api_key),
        enabled: None,
    };
    let provider = metadata.create_provider(new).await?;
    Ok((StatusCode::CREATED, JsonOut(provider_json(&provider))))
}

/// What's left out stays as it is.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateProvider {
    name: Option<String>,
    url: Option<String>,
    api_key: Option<String>,
    enabled: Option<bool>,
}

async fn update(
    State(metadata): State<Metadata>,
    auth: Auth,
    Path(provider_id): Path<String>,
    Json(req): Json<UpdateProvider>,
) -> ApiResult<JsonOut<Value>> {
    auth.require_admin()?;
    let id = params::id(&provider_id)?;
    let changes = ProviderUpdate {
        name: req.name,
        url: req.url,
        api_key: req.api_key,
        enabled: req.enabled,
    };
    let provider = metadata.update_provider(id, changes).await?;
    Ok(JsonOut(provider_json(&provider)))
}

async fn remove(
    State(metadata): State<Metadata>,
    auth: Auth,
    Path(provider_id): Path<String>,
) -> ApiResult<StatusCode> {
    auth.require_admin()?;
    metadata.delete_provider(params::id(&provider_id)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Every provider's id, once.
#[derive(Deserialize)]
struct Order {
    ids: Vec<i64>,
}

async fn reorder(
    State(metadata): State<Metadata>,
    auth: Auth,
    Json(order): Json<Order>,
) -> ApiResult<StatusCode> {
    auth.require_admin()?;
    metadata.reorder_providers(&order.ids).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn test(
    State(metadata): State<Metadata>,
    auth: Auth,
    Path(provider_id): Path<String>,
) -> ApiResult<JsonOut<Value>> {
    auth.require_admin()?;
    let id = params::id(&provider_id)?;
    let providers = metadata.list_providers().await?;
    let provider = providers.into_iter().find(|p| p.id == id).or_not_found()?;
    Ok(tested(&provider).await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FanartKey {
    api_key: String,
}

async fn save_fanart(
    State(metadata): State<Metadata>,
    auth: Auth,
    Json(req): Json<FanartKey>,
) -> ApiResult<StatusCode> {
    auth.require_admin()?;
    metadata.save_fanart_key(&req.api_key).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Switch {
    enabled: bool,
}

async fn switch_fanart(
    State(metadata): State<Metadata>,
    auth: Auth,
    Json(switch): Json<Switch>,
) -> ApiResult<StatusCode> {
    auth.require_admin()?;
    metadata.fanart().await?.or_not_found()?;
    metadata.set_fanart_enabled(switch.enabled).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_fanart(State(metadata): State<Metadata>, auth: Auth) -> ApiResult<StatusCode> {
    auth.require_admin()?;
    metadata.fanart().await?.or_not_found()?;
    metadata.remove_fanart().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn test_fanart(State(metadata): State<Metadata>, auth: Auth) -> ApiResult<JsonOut<Value>> {
    auth.require_admin()?;
    let fanart = metadata.fanart().await?.or_not_found()?;
    Ok(tested(&fanart).await)
}

/// The API's `ProviderTest`: `error` says why it didn't answer.
async fn tested(provider: &MetadataProvider) -> JsonOut<Value> {
    JsonOut(json!({ "error": test_provider(provider).await.err() }))
}
