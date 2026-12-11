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
//! Scans and trickplay aren't services yet: the handlers that queue them take the whole state
//! for that ([`libraries::queue_scan`], [`libraries::queue_trickplay`]).
//!

use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, post, put};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiResult, OrNotFound};
use crate::libraries::{self, Libraries, LibrarySettings, NewLibrary};
use crate::media::{Library, LibraryNaming};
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
    State(libraries): State<Libraries>,
    auth: Auth,
    Json(attrs): Json<NewLibrary>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require("library:manage")?;
    let library = libraries.create_library(attrs).await?;
    Ok((StatusCode::CREATED, Json(library_json(&library))))
}

async fn naming(
    State(libraries): State<Libraries>,
    auth: Auth,
    Path(library_id): Path<String>,
    Json(naming): Json<LibraryNaming>,
) -> ApiResult<Json<Value>> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let library = libraries.update_naming(id, naming).await?;
    Ok(Json(library_json(&library)))
}

async fn settings(
    State(libraries): State<Libraries>,
    auth: Auth,
    Path(library_id): Path<String>,
    Json(settings): Json<LibrarySettings>,
) -> ApiResult<Json<Value>> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let library = libraries.update_automation(id, settings).await?;
    Ok(Json(library_json(&library)))
}

#[derive(Deserialize)]
struct NewRoot {
    path: String,
}

async fn add_root(
    State(state): State<AppState>,
    State(libraries): State<Libraries>,
    auth: Auth,
    Path(library_id): Path<String>,
    Json(root): Json<NewRoot>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let library = libraries.add_root(id, &root.path).await?;
    let library = rescan(&state, &libraries, library.id).await?;
    Ok((StatusCode::CREATED, Json(library_json(&library))))
}

async fn remove_root(
    State(state): State<AppState>,
    State(libraries): State<Libraries>,
    auth: Auth,
    Path((library_id, root_id)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let root = params::id(&root_id)?;
    let library = libraries.remove_root(id, root).await?;
    let library = rescan(&state, &libraries, library.id).await?;
    Ok(Json(library_json(&library)))
}

/// Scans a library whose folders changed, and returns it with its folders now. A scan already
/// queued or running is fine: the folders are saved either way.
async fn rescan(state: &AppState, libraries: &Libraries, library_id: i64) -> ApiResult<Library> {
    let _queued_or_running = libraries::queue_scan(state, library_id).await?;
    Ok(libraries.fetch_library(library_id).await?)
}

/// Deletes a library: first stops its scan, metadata refresh and intro detection, so they don't
/// write into a library that is going away, then [`Libraries::delete_library`]. No route
/// deletes libraries yet; this is what one calls.
pub async fn delete_library(state: &AppState, library_id: i64) -> ApiResult<Library> {
    let library = state.media.load_library(library_id).await?.or_not_found()?;
    crate::scanner::cancel_scan(state, library.id).await?;
    state.services.metadata_refresher.cancel(library.id);
    crate::segments::cancel(state, library.id);
    Ok(state.libraries.delete_library(library.id).await?)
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
