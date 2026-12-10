//! ListController and ItemListJSON: collections and playlists ([`crate::lists`]),
//! `/collections` and `/playlists`. For each:
//!
//! * `GET /` (`listCollections`, `listPlaylists`), `POST /` (`create...`)
//! * `GET`, `PATCH`, `DELETE /{listId}`
//! * `GET /{listId}/items`: an `ItemPage`, in the list's order
//! * `POST /{listId}/items` (`addTo...`), `DELETE /{listId}/items/{itemId}`
//! * playlists only: `PUT /{listId}/items` (`setPlaylistItems`), every item in order
//!
//! Collections are everybody's: reading them takes `library:read`, changing them
//! `library:manage` (and an admin). Playlists are their owner's, and need no scope.
//!
//! OWNER: wave-1 media-core agent

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Map, Value, json};

use crate::error::{ApiError, ApiResult};
use crate::lists::{self, ItemList, Kind, ListDetails};
use crate::media::ItemPage;
use crate::scope::Scope;
use crate::state::AppState;
use crate::web::api::items::page_json;
use crate::web::api::library_manage::body_params;
use crate::web::auth::Auth;
use crate::web::params::{self, PageQuery};

pub fn routes() -> Router<AppState> {
    let mut r = Router::new();
    for (path, kind) in [
        ("/collections", Kind::Collection),
        ("/playlists", Kind::Playlist),
    ] {
        r = r
            .route(
                path,
                get(move |s, a| index(s, a, kind)).post(move |s, a, b| create(s, a, b, kind)),
            )
            .route(
                &format!("{path}/{{listId}}"),
                get(move |s, a, p| show(s, a, p, kind))
                    .patch(move |s, a, p, b| update(s, a, p, b, kind))
                    .delete(move |s, a, p| delete(s, a, p, kind)),
            )
            .route(
                &format!("{path}/{{listId}}/items/{{itemId}}"),
                axum::routing::delete(move |s, a, p| remove_item(s, a, p, kind)),
            );
        let items = get(move |s, a, p, q| items(s, a, p, q, kind))
            .post(move |s, a, p, b| add_items(s, a, p, b, kind));
        let items = if kind == Kind::Playlist {
            items.put(set_items)
        } else {
            items
        };
        r = r.route(&format!("{path}/{{listId}}/items"), items);
    }
    r
}

/// Collections: reads take `library:read`, changes `library:manage`. Playlists need no scope.
fn require(scope: &Scope, kind: Kind, read: bool) -> ApiResult<()> {
    match (kind, read) {
        (Kind::Collection, true) => scope.require("library:read"),
        (Kind::Collection, false) => scope.require("library:manage"),
        (Kind::Playlist, _) => Ok(()),
    }
}

async fn index(State(state): State<AppState>, auth: Auth, kind: Kind) -> ApiResult<Json<Value>> {
    require(&auth, kind, true)?;
    let lists = lists::list_lists(&state, &auth, kind).await?;
    Ok(Json(lists.iter().map(list_json).collect()))
}

async fn create(
    State(state): State<AppState>,
    auth: Auth,
    body: Bytes,
    kind: Kind,
) -> ApiResult<(StatusCode, Json<Value>)> {
    require(&auth, kind, false)?;
    let p = body_params(&body)?;
    let name = match p.get("name") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(_) => return Err(ApiError::invalid_field("name", "is invalid")),
    };
    let list = lists::create_list(&state, &auth, kind, &name).await?;
    let details = ListDetails {
        name: None,
        overview: overview(&p)?,
    };
    let list = lists::update_list(&state, &auth, kind, list.id, details).await?;
    Ok((StatusCode::CREATED, Json(list_json(&list))))
}

async fn show(
    State(state): State<AppState>,
    auth: Auth,
    Path(list_id): Path<String>,
    kind: Kind,
) -> ApiResult<Json<Value>> {
    require(&auth, kind, true)?;
    let id = params::id(&list_id)?;
    let list = lists::get_list(&state, &auth, kind, id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(list_json(&list.list)))
}

async fn update(
    State(state): State<AppState>,
    auth: Auth,
    Path(list_id): Path<String>,
    body: Bytes,
    kind: Kind,
) -> ApiResult<Json<Value>> {
    require(&auth, kind, false)?;
    let p = body_params(&body)?;
    let id = params::id(&list_id)?;
    let name = match p.get("name") {
        None => None,
        // null is blank, as Ecto casts it.
        Some(Value::Null) => Some(String::new()),
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => return Err(ApiError::invalid_field("name", "is invalid")),
    };
    let details = ListDetails {
        name,
        overview: overview(&p)?,
    };
    let list = lists::update_list(&state, &auth, kind, id, details).await?;
    Ok(Json(list_json(&list)))
}

fn overview(p: &Map<String, Value>) -> ApiResult<Option<Option<String>>> {
    match p.get("overview") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) => Ok(Some(Some(s.clone()))),
        Some(_) => Err(ApiError::invalid_field("overview", "is invalid")),
    }
}

async fn delete(
    State(state): State<AppState>,
    auth: Auth,
    Path(list_id): Path<String>,
    kind: Kind,
) -> ApiResult<Response> {
    require(&auth, kind, false)?;
    let id = params::id(&list_id)?;
    lists::delete_list(&state, &auth, kind, id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn items(
    State(state): State<AppState>,
    auth: Auth,
    Path(list_id): Path<String>,
    Query(page): Query<PageQuery>,
    kind: Kind,
) -> ApiResult<Json<Value>> {
    require(&auth, kind, true)?;
    let page = page.page()?;
    let id = params::id(&list_id)?;
    let list = lists::get_list(&state, &auth, kind, id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let total = list.items.len() as i64;
    let items = list
        .items
        .into_iter()
        .skip(page.offset as usize)
        .take(page.limit as usize)
        .collect();
    Ok(Json(page_json(&ItemPage {
        items,
        total,
        limit: page.limit,
        offset: page.offset,
    })))
}

async fn add_items(
    State(state): State<AppState>,
    auth: Auth,
    Path(list_id): Path<String>,
    body: Bytes,
    kind: Kind,
) -> ApiResult<Json<Value>> {
    require(&auth, kind, false)?;
    let p = body_params(&body)?;
    let id = params::id(&list_id)?;
    let item_ids = item_ids(&p)?;
    let added = lists::add_items(&state, &auth, kind, id, &item_ids).await?;
    Ok(Json(
        json!({ "added": added.added, "list": list_json(&added.list) }),
    ))
}

async fn set_items(
    State(state): State<AppState>,
    auth: Auth,
    Path(list_id): Path<String>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let p = body_params(&body)?;
    let id = params::id(&list_id)?;
    let item_ids = item_ids(&p)?;
    let list = lists::set_items(&state, &auth, id, &item_ids).await?;
    Ok(Json(list_json(&list)))
}

async fn remove_item(
    State(state): State<AppState>,
    auth: Auth,
    Path((list_id, item_id)): Path<(String, String)>,
    kind: Kind,
) -> ApiResult<Response> {
    require(&auth, kind, false)?;
    let id = params::id(&list_id)?;
    let item_id = params::id(&item_id)?;
    lists::remove_item(&state, &auth, kind, id, item_id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// The spec's ListMembers.
fn item_ids(p: &Map<String, Value>) -> ApiResult<Vec<i64>> {
    match p.get("itemIds") {
        Some(Value::Array(ids)) if ids.len() <= 5000 => ids
            .iter()
            .map(|v| v.as_i64())
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| ApiError::bad_request("itemIds must be item ids (integers)")),
        _ => Err(ApiError::bad_request(
            "itemIds must be a list of up to 5000 item ids",
        )),
    }
}

/// The API's `ItemList`.
pub fn list_json(list: &ItemList) -> Value {
    json!({
        "id": list.id,
        "kind": list.kind,
        "ownerId": list.owner_id,
        "name": list.name,
        "overview": list.overview,
        "source": list.source,
        "itemCount": list.item_count,
        "coverItemIds": list.cover_item_ids,
        "createdAt": list.created_at,
        "updatedAt": list.updated_at,
    })
}
