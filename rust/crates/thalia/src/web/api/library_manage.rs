//! LibraryManageController: changing libraries (`library:manage`, [`crate::libraries`]):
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
//! OWNER: wave-1 media-core agent

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, post, put};
use axum::{Json, Router};
use serde_json::{Map, Value, json};

use crate::error::{ApiError, ApiResult};
use crate::libraries::{self, NewLibrary};
use crate::media::LibraryNaming;
use crate::state::AppState;
use crate::web::api::libraries::library_json;
use crate::web::auth::Auth;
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

/// A request's JSON body as Phoenix's params: an empty body is no params; a body that isn't
/// JSON is 400. A body that is JSON but not an object is Phoenix's `_json` param, so no named
/// params either.
pub(crate) fn body_params(body: &Bytes) -> ApiResult<Map<String, Value>> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(Map::new());
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Ok(Map::new()),
        Err(_) => Err(ApiError::new(StatusCode::BAD_REQUEST, "Bad Request")),
    }
}

fn invalid(field: &str) -> ApiError {
    ApiError::invalid([(field.to_string(), vec!["is invalid".to_string()])])
}

fn opt_string(params: &Map<String, Value>, key: &str) -> ApiResult<Option<String>> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(invalid(key)),
    }
}

fn opt_int(params: &Map<String, Value>, key: &str, field: &str) -> ApiResult<Option<i64>> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_i64().map(Some).ok_or_else(|| invalid(field)),
        // Ecto casts an integer from a string too.
        Some(Value::String(s)) => s.parse().map(Some).map_err(|_| invalid(field)),
        Some(_) => Err(invalid(field)),
    }
}

/// The spec's camelCase Naming as the schema's; null stays null (the built-in patterns).
fn naming_param(value: Option<&Value>) -> ApiResult<Option<LibraryNaming>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(n)) => {
            let field = |k: &str| -> ApiResult<Option<String>> {
                match n.get(k) {
                    None | Some(Value::Null) => Ok(None),
                    Some(Value::String(s)) => Ok(Some(s.clone())),
                    Some(_) => Err(invalid("naming")),
                }
            };
            Ok(Some(LibraryNaming {
                show_folder: field("showFolder")?,
                season_folder: field("seasonFolder")?,
                episode: field("episode")?,
                movie_folder: field("movieFolder")?,
                movie_file: field("movieFile")?,
            }))
        }
        Some(_) => Err(invalid("naming")),
    }
}

async fn create(
    State(state): State<AppState>,
    auth: Auth,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require("library:manage")?;
    let p = body_params(&body)?;
    let roots = match p.get("roots") {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(a)) => a
            .iter()
            .map(|r| {
                r.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| invalid("roots"))
            })
            .collect::<ApiResult<Vec<_>>>()?,
        Some(_) => return Err(invalid("roots")),
    };
    let auto_trickplay = match p.get("autoTrickplay") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(_) => return Err(invalid("auto_trickplay")),
    };
    let attrs = NewLibrary {
        name: opt_string(&p, "name")?,
        library_type: opt_string(&p, "type")?,
        roots,
        naming: naming_param(p.get("naming"))?,
        scan_interval_minutes: opt_int(&p, "scanIntervalMinutes", "scan_interval_minutes")?,
        auto_trickplay,
    };
    let library = libraries::create_library(&state, &auth, attrs).await?;
    Ok((StatusCode::CREATED, Json(library_json(&library))))
}

async fn naming(
    State(state): State<AppState>,
    auth: Auth,
    Path(library_id): Path<String>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    auth.require("library:manage")?;
    let p = body_params(&body)?;
    let id = params::id(&library_id)?;
    let naming = naming_param(Some(&Value::Object(p)))?;
    let library = libraries::update_naming(&state, &auth, id, naming).await?;
    Ok(Json(library_json(&library)))
}

async fn settings(
    State(state): State<AppState>,
    auth: Auth,
    Path(library_id): Path<String>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    auth.require("library:manage")?;
    let p = body_params(&body)?;
    let interval = opt_int(&p, "scanIntervalMinutes", "scan_interval_minutes")?;
    // Map.get(params, "autoTrickplay", false): missing is false, null is "can't be blank".
    let auto_trickplay = match p.get("autoTrickplay") {
        None => Some(false),
        Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(invalid("auto_trickplay")),
    };
    let id = params::id(&library_id)?;
    let library = libraries::update_automation(&state, &auth, id, interval, auto_trickplay).await?;
    Ok(Json(library_json(&library)))
}

async fn add_root(
    State(state): State<AppState>,
    auth: Auth,
    Path(library_id): Path<String>,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require("library:manage")?;
    let p = body_params(&body)?;
    let Some(Value::String(path)) = p.get("path") else {
        return Err(ApiError::bad_request("path is required"));
    };
    let id = params::id(&library_id)?;
    let library = libraries::add_root(&state, &auth, id, path).await?;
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
    let library = libraries::remove_root(&state, &auth, id, root).await?;
    Ok(Json(library_json(&library)))
}

async fn trickplay(
    State(state): State<AppState>,
    auth: Auth,
    Path(library_id): Path<String>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let queued = libraries::queue_trickplay(&state, &auth, id).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "queued": queued }))))
}
