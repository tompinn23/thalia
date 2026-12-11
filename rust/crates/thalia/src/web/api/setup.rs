//! `GET/POST /api/v1/setup` (public): `POST {token, username, password, client?}` with the token
//! the server printed to its log. Answers the admin's `User`, and with a `client` (a
//! `createClient` body) also `client` and `clientSecret` (always null). 403 for a wrong token,
//! 409 once set up, 429 after too many wrong ones.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::ApiResult;
use crate::setup;
use crate::state::AppState;
use crate::users::NewAccount;
use crate::web::api::clients::{CreateClient, client_json};
use crate::web::api::users::user_json;
use crate::web::extract;

pub fn public_routes() -> Router<AppState> {
    Router::new().route("/v1/setup", get(show).post(create))
}

async fn show(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    Ok(Json(json!({ "open": setup::open(&state).await? })))
}

/// A missing token or account field is blank rather than a bad request, so it counts as a
/// wrong token (and towards the limit) before anything else is looked at.
#[derive(Deserialize)]
struct Setup {
    #[serde(default)]
    token: String,
    #[serde(flatten)]
    account: NewAccount,
    client: Option<CreateClient>,
}

async fn create(
    State(state): State<AppState>,
    connect: Option<Extension<ConnectInfo<SocketAddr>>>,
    extract::Json(req): extract::Json<Setup>,
) -> ApiResult<Response> {
    let client = req.client.map(CreateClient::into_new_client).transpose()?;
    let ip = connect.map(|Extension(ConnectInfo(addr))| addr.ip().to_string());
    let created = setup::create_admin(
        &state,
        &req.token,
        &req.account,
        client.as_ref(),
        ip.as_deref(),
    )
    .await?;
    let mut body = user_json(&created.admin);
    if let (Some(client), Value::Object(map)) = (&created.client, &mut body) {
        map.insert("client".into(), client_json(client));
        map.insert("clientSecret".into(), Value::Null);
    }
    Ok((StatusCode::CREATED, Json(body)).into_response())
}
