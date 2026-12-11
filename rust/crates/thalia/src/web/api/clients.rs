//! `/clients`: the OAuth apps, for admins. The server picks a new client's id (a UUID); every
//! client is public, and `"type": "confidential"` is refused. A client asks for every scope when
//! `scopes` is left out, and for the sign-in page and refresh tokens when `grantTypes` is.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::apps::{self, Client, NewClient};
use crate::error::ApiResult;
use crate::state::AppState;
use crate::validation::FieldErrors;
use crate::web::auth::Auth;
use crate::web::extract;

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

/// The spec's `createClient` body.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateClient {
    /// Ignored, as the server picks the id; the name when `name` is left out.
    client_id: Option<String>,
    name: Option<String>,
    #[serde(rename = "type")]
    client_type: Option<String>,
    redirect_uris: Option<Vec<String>>,
    grant_types: Option<Vec<String>>,
    scopes: Option<Vec<String>>,
}

impl CreateClient {
    /// The client to register, with the defaults filled in; a 400 for anything but a public
    /// client.
    pub fn into_new_client(self) -> Result<NewClient, FieldErrors> {
        if self.client_type.as_deref().is_some_and(|t| t != "public") {
            return Err(FieldErrors::one(
                "type",
                "only public clients are supported",
            ));
        }
        Ok(NewClient {
            name: self.name.or(self.client_id).unwrap_or_default(),
            redirect_uris: self.redirect_uris.unwrap_or_default(),
            grant_types: self
                .grant_types
                .unwrap_or_else(|| vec!["authorization_code".into(), "refresh_token".into()]),
            scopes: self.scopes.unwrap_or_else(apps::scopes),
        })
    }
}

async fn index(State(state): State<AppState>, Auth(scope): Auth) -> ApiResult<Json<Value>> {
    scope.require_admin()?;
    let clients = apps::list_clients(state.db()).await?;
    Ok(Json(Value::Array(
        clients.iter().map(client_json).collect(),
    )))
}

async fn create(
    State(state): State<AppState>,
    Auth(scope): Auth,
    extract::Json(req): extract::Json<CreateClient>,
) -> ApiResult<Response> {
    scope.require_admin()?;
    let new = req.into_new_client()?;
    let mut conn = state.db().acquire().await?;
    let client = apps::create_client(&mut conn, &scope, &new).await?;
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
