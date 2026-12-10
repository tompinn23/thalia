//! ClientController: /clients, for admins (Thalia.Apps). The server picks a new client's id (a
//! UUID); every client is public, and `"type": "confidential"` is refused. A client asks for
//! every scope when `scopes` is left out, and for the sign-in page and refresh tokens when
//! `grantTypes` is.
//! OWNER: wave-1 auth agent

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use serde_json::{Map, Value, json};

use crate::apps::{self, Client};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::web::api::me::body_params;
use crate::web::auth::Auth;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/clients", get(index).post(create))
        .route("/clients/{clientId}", delete(delete_client))
}

/// The API's `OAuthClient`.
pub fn client_json(client: &Client) -> Value {
    json!({
        "clientId": client.client_id,
        "name": client.name,
        "type": "public",
        "redirectUris": client.redirect_uris.0,
        "scopes": client.scopes.0,
        "grantTypes": client.grant_types.0,
        "builtIn": client.built_in,
        "createdAt": client.inserted_at,
    })
}

// Elixir's `inspect/1` of a JSON value, for the error message (close enough for lists and
// maps, exact for strings, numbers and booleans).
fn inspect(value: &Value) -> String {
    match value {
        Value::Null => "nil".into(),
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(inspect).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(map) => format!(
            "%{{{}}}",
            map.iter()
                .map(|(k, v)| format!("{} => {}", inspect(&Value::String(k.clone())), inspect(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => other.to_string(),
    }
}

/// Ok for a public client, the only kind thalia has; a 400 for anything else.
pub fn public(client_type: Option<&Value>) -> ApiResult<()> {
    match client_type {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(s)) if s == "public" => Ok(()),
        Some(other) => Err(ApiError::bad_request(format!(
            "type is {}: only public clients are supported",
            inspect(other)
        ))),
    }
}

fn or_default(params: &Map<String, Value>, key: &str, default: Value) -> Value {
    match params.get(key) {
        None | Some(Value::Null) | Some(Value::Bool(false)) => default,
        Some(v) => v.clone(),
    }
}

/// The spec's camelCase `createClient` body as `apps::create_client`'s attrs, with calliope's
/// defaults.
pub fn client_attrs(params: &Map<String, Value>) -> Map<String, Value> {
    let mut attrs = Map::new();
    let name = or_default(
        params,
        "name",
        params.get("clientId").cloned().unwrap_or(Value::Null),
    );
    attrs.insert("name".into(), name);
    attrs.insert(
        "redirect_uris".into(),
        or_default(params, "redirectUris", json!([])),
    );
    attrs.insert(
        "grant_types".into(),
        or_default(
            params,
            "grantTypes",
            json!(["authorization_code", "refresh_token"]),
        ),
    );
    attrs.insert(
        "scopes".into(),
        or_default(params, "scopes", json!(apps::scopes())),
    );
    attrs
}

async fn index(State(state): State<AppState>, Auth(scope): Auth) -> ApiResult<Json<Value>> {
    scope.require_admin()?;
    let clients = apps::list_clients(state.db(), &scope).await?;
    Ok(Json(Value::Array(
        clients.iter().map(client_json).collect(),
    )))
}

async fn create(
    State(state): State<AppState>,
    Auth(scope): Auth,
    body: Bytes,
) -> ApiResult<Response> {
    scope.require_admin()?;
    let params = body_params(&body)?;
    public(params.get("type"))?;
    let mut conn = state.db().acquire().await?;
    let client = apps::create_client(&mut conn, &scope, &client_attrs(&params)).await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({"client": client_json(&client), "clientSecret": null})),
    )
        .into_response())
}

async fn delete_client(
    State(state): State<AppState>,
    Auth(scope): Auth,
    Path(client_id): Path<String>,
) -> ApiResult<Response> {
    scope.require_admin()?;
    apps::delete_client(state.db(), &scope, &client_id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
