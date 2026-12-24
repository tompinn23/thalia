//! Changing libraries (`library:manage`, [`crate::libraries`]):
//!
//! * `POST /libraries` (`createLibrary`)
//! * `PATCH /libraries/{libraryId}` (`renameLibrary`) and `DELETE` (`deleteLibrary`)
//! * `POST /libraries/{libraryId}/refresh` (`refreshLibrary`): asks the metadata providers again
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
use axum::routing::{delete, patch, post, put};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiResult, OrNotFound};
use crate::libraries::{Libraries, LibrarySettings, NewLibrary};
use crate::media::{Library, LibraryNaming, Media};
use crate::metadata::Metadata;
use crate::scanner::Scanner;
use crate::segments::Segments;
use crate::state::AppState;
use crate::trickplay::Trickplay;
use crate::web::api::libraries::library_json;
use crate::web::auth::Auth;
use crate::web::extract::Json;
use crate::web::params;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/libraries", post(create))
        .route("/libraries/{libraryId}", patch(rename).delete(remove))
        .route("/libraries/{libraryId}/refresh", post(refresh))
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

#[derive(Deserialize)]
struct Rename {
    name: String,
}

async fn rename(
    State(libraries): State<Libraries>,
    auth: Auth,
    Path(library_id): Path<String>,
    Json(new): Json<Rename>,
) -> ApiResult<Json<Value>> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let library = libraries.rename_library(id, &new.name).await?;
    Ok(Json(library_json(&library)))
}

async fn remove(
    State(media): State<Media>,
    State(libraries): State<Libraries>,
    State(scanner): State<Scanner>,
    State(metadata): State<Metadata>,
    State(segments): State<Segments>,
    auth: Auth,
    Path(library_id): Path<String>,
) -> ApiResult<StatusCode> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    delete_library(&media, &libraries, &scanner, &metadata, &segments, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn refresh(
    State(metadata): State<Metadata>,
    auth: Auth,
    Path(library_id): Path<String>,
) -> ApiResult<StatusCode> {
    auth.require("library:manage")?;
    metadata.refresh_library(params::id(&library_id)?).await?;
    Ok(StatusCode::ACCEPTED)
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
    State(scanner): State<Scanner>,
    State(libraries): State<Libraries>,
    auth: Auth,
    Path(library_id): Path<String>,
    Json(root): Json<NewRoot>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let library = libraries.add_root(id, &root.path).await?;
    let library = rescan(&scanner, &libraries, library.id).await?;
    Ok((StatusCode::CREATED, Json(library_json(&library))))
}

async fn remove_root(
    State(scanner): State<Scanner>,
    State(libraries): State<Libraries>,
    auth: Auth,
    Path((library_id, root_id)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let root = params::id(&root_id)?;
    let library = libraries.remove_root(id, root).await?;
    let library = rescan(&scanner, &libraries, library.id).await?;
    Ok(Json(library_json(&library)))
}

/// Scans a library whose folders changed, and returns it with its folders now. A scan already
/// queued or running is fine: the folders are saved either way.
async fn rescan(scanner: &Scanner, libraries: &Libraries, library_id: i64) -> ApiResult<Library> {
    let _queued_or_running = scanner.queue_scan(library_id).await?;
    Ok(libraries.fetch_library(library_id).await?)
}

/// Deletes a library: first stops its scan, metadata refresh and intro detection, so they don't
/// write into a library that is going away, then [`Libraries::delete_library`].
pub async fn delete_library(
    media: &Media,
    libraries: &Libraries,
    scanner: &Scanner,
    metadata: &Metadata,
    segments: &Segments,
    library_id: i64,
) -> ApiResult<Library> {
    let library = media.load_library(library_id).await?.or_not_found()?;
    scanner.cancel_scan(library.id).await?;
    metadata.cancel_refresh(library.id);
    segments.cancel(library.id);
    Ok(libraries.delete_library(library.id).await?)
}

async fn trickplay(
    State(trickplay): State<Trickplay>,
    auth: Auth,
    Path(library_id): Path<String>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let queued = trickplay.queue_trickplay(id).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "queued": queued }))))
}
