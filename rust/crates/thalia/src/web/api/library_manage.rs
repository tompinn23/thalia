//! Changing libraries (`library:manage`, [`crate::libraries`]):
//!
//! * `POST /libraries` (`createLibrary`)
//! * `PUT /libraries/{libraryId}/naming` (`setNaming`) and `.../settings`
//!   (`setLibrarySettings`): each replaced as a whole
//! * `POST /libraries/{libraryId}/roots` (`addRoot`) and
//!   `DELETE /libraries/{libraryId}/roots/{rootId}` (`removeRoot`): each starts a scan
//! * `POST /libraries/{libraryId}/trickplay` (`queueTrickplay`)
//!
//! A folder overlapping one a library already reads is 409, as is removing a library's only
//! folder and queueing trickplay while it's turned off.
//!

use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, post, put};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::ApiResult;
use crate::libraries::{self, LibrarySettings, NewLibrary};
use crate::media::LibraryNaming;
use crate::state::AppState;
use crate::web::api::libraries::library_json;
use crate::web::auth::Auth;
use crate::web::extract::Json;
use crate::web::params;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/libraries", post(create))
        .route("/libraries/{libraryId}/naming", put(naming))
        .route("/libraries/{libraryId}/settings", put(settings))
        .route("/libraries/{libraryId}/roots", post(add_root))
        .route("/libraries/{libraryId}/roots/{rootId}", delete(remove_root))
        .route("/libraries/{libraryId}/trickplay", post(trickplay))
}

async fn create(
    State(state): State<AppState>,
    auth: Auth,
    Json(attrs): Json<NewLibrary>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require("library:manage")?;
    let library = libraries::create_library(&state, attrs).await?;
    Ok((StatusCode::CREATED, Json(library_json(&library))))
}

async fn naming(
    State(state): State<AppState>,
    auth: Auth,
    Path(library_id): Path<String>,
    Json(naming): Json<LibraryNaming>,
) -> ApiResult<Json<Value>> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let library = libraries::update_naming(&state, id, naming).await?;
    Ok(Json(library_json(&library)))
}

async fn settings(
    State(state): State<AppState>,
    auth: Auth,
    Path(library_id): Path<String>,
    Json(settings): Json<LibrarySettings>,
) -> ApiResult<Json<Value>> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let library = libraries::update_automation(&state, id, settings).await?;
    Ok(Json(library_json(&library)))
}

#[derive(Deserialize)]
struct NewRoot {
    path: String,
}

async fn add_root(
    State(state): State<AppState>,
    auth: Auth,
    Path(library_id): Path<String>,
    Json(root): Json<NewRoot>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let library = libraries::add_root(&state, id, &root.path).await?;
    Ok((StatusCode::CREATED, Json(library_json(&library))))
}

async fn remove_root(
    State(state): State<AppState>,
    auth: Auth,
    Path((library_id, root_id)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let root = params::id(&root_id)?;
    let library = libraries::remove_root(&state, id, root).await?;
    Ok(Json(library_json(&library)))
}

async fn trickplay(
    State(state): State<AppState>,
    auth: Auth,
    Path(library_id): Path<String>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let queued = libraries::queue_trickplay(&state, id).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "queued": queued }))))
}
