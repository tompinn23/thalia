//! LibraryController and LibraryJSON: libraries, for browsing (`library:read`):
//!
//! * `GET /libraries` (`listLibraries`): all of them, by name
//! * `GET /libraries/{libraryId}` (`getLibrary`)
//! * `GET /libraries/{libraryId}/filters` (`libraryFilters`): the genres and years to filter by
//! * `GET /libraries/{libraryId}/recent` (`listRecentlyAdded`): shows and movies, newest first
//!
//! OWNER: wave-1 media-core agent

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::media::{self, Library, LibraryNaming, ListOptions, Sort};
use crate::scope::Scope;
use crate::state::AppState;
use crate::web::api::items::page_json;
use crate::web::auth::Auth;
use crate::web::params::{self, PageQuery};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/libraries", get(index))
        .route("/libraries/{libraryId}", get(show))
        .route("/libraries/{libraryId}/filters", get(filters))
        .route("/libraries/{libraryId}/recent", get(recent))
}

async fn index(State(state): State<AppState>, auth: Auth) -> ApiResult<Json<Value>> {
    auth.require("library:read")?;
    let libraries = media::list_libraries(&state, &auth).await?;
    Ok(Json(libraries.iter().map(library_json).collect()))
}

async fn show(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    auth.require("library:read")?;
    Ok(Json(library_json(&library(&state, &auth, &id).await?)))
}

async fn filters(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    auth.require("library:read")?;
    let library = library(&state, &auth, &id).await?;
    let f = media::library_filters(&state, &auth, library.id).await?;
    Ok(Json(json!({ "genres": f.genres, "years": f.years })))
}

async fn recent(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<String>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    auth.require("library:read")?;
    let page = page.page()?;
    let library = library(&state, &auth, &id).await?;
    let opts = ListOptions {
        sort: Sort::Recent,
        limit: page.limit,
        offset: page.offset,
        ..ListOptions::default()
    };
    let page = media::list_library_items(&state, &auth, library.id, &opts).await?;
    Ok(Json(page_json(&page)))
}

async fn library(state: &AppState, scope: &Scope, param: &str) -> ApiResult<Library> {
    let id = params::id(param)?;
    media::get_library(state, scope, id)
        .await?
        .ok_or_else(ApiError::not_found)
}

/// The API's `Library`.
pub fn library_json(library: &Library) -> Value {
    json!({
        "id": library.id,
        "name": library.name,
        "type": library.library_type,
        "roots": library.roots.iter().map(|r| json!({"id": r.id, "path": r.path})).collect::<Vec<_>>(),
        "createdAt": library.created_at,
        "naming": library.naming.as_ref().map(naming_json),
        "scanIntervalMinutes": library.scan_interval_minutes,
        "autoTrickplay": library.auto_trickplay,
    })
}

fn naming_json(n: &LibraryNaming) -> Value {
    json!({
        "showFolder": n.show_folder,
        "seasonFolder": n.season_folder,
        "episode": n.episode,
        "movieFolder": n.movie_folder,
        "movieFile": n.movie_file,
    })
}
