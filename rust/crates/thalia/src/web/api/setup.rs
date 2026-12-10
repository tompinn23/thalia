//! SetupController: GET/POST /api/v1/setup (public; Thalia.Setup).
//! `POST {token, username, password, client?}` with the token the server printed to its log.
//! Answers the admin's `User`, and with a `client` (a `createClient` body) also `client` and
//! `clientSecret` (always null). 403 for a wrong token, 409 once set up, 429 after too many
//! wrong ones.
//! OWNER: wave-1 auth agent

use std::net::SocketAddr;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json, Router};
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::setup;
use crate::state::AppState;
use crate::web::api::clients::{client_attrs, client_json, public};
use crate::web::api::me::body_params;
use crate::web::api::users::user_json;

pub fn public_routes() -> Router<AppState> {
    Router::new().route("/v1/setup", get(show).post(create))
}

async fn show(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    Ok(Json(json!({ "open": setup::open(&state).await? })))
}

async fn create(
    State(state): State<AppState>,
    connect: Option<Extension<ConnectInfo<SocketAddr>>>,
    body: Bytes,
) -> ApiResult<Response> {
    let params = body_params(&body)?;
    let mut attrs: serde_json::Map<String, Value> = ["token", "username", "password"]
        .iter()
        .filter_map(|k| params.get(*k).map(|v| (k.to_string(), v.clone())))
        .collect();
    match params.get("client") {
        None | Some(Value::Null) => {}
        Some(Value::Object(client)) => {
            public(client.get("type"))?;
            attrs.insert("client".into(), Value::Object(client_attrs(client)));
        }
        Some(_) => return Err(ApiError::bad_request("client must be an object")),
    }
    let ip = connect.map(|Extension(ConnectInfo(addr))| addr.ip().to_string());
    let created = setup::create_admin(&state, &attrs, ip.as_deref()).await?;
    let mut body = user_json(&created.admin);
    if let (Some(client), Value::Object(map)) = (&created.client, &mut body) {
        map.insert("client".into(), client_json(client));
        map.insert("clientSecret".into(), Value::Null);
    }
    Ok((StatusCode::CREATED, Json(body)).into_response())
}
