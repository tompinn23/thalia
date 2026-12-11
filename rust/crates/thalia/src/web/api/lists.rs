//! Collections and playlists ([`crate::lists`]),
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

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json as JsonOut, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::ApiResult;
use crate::lists::{self, ItemList, Kind, ListDetails};
use crate::media::ItemPage;
use crate::scope::Scope;
use crate::state::AppState;
use crate::validation::FieldErrors;
use crate::web::api::items::page_json;
use crate::web::auth::Auth;
use crate::web::extract::Json;
use crate::web::params::{self, PageQuery};

const MAX_MEMBERS: usize = 5000;

pub fn routes() -> Router<AppState> {
    let mut r = Router::new();
    for (path, kind) in [
        ("/collections", Kind::Collection),
        ("/playlists", Kind::Playlist),
    ] {
        r = r
            .route(
                path,
                get(move |s, a| index(s, a, kind)).post(move |s, a, b| create(s, a, kind, b)),
            )
            .route(
                &format!("{path}/{{listId}}"),
                get(move |s, a, p| show(s, a, p, kind))
                    .patch(move |s, a, p, b| update(s, a, p, kind, b))
                    .delete(move |s, a, p| delete(s, a, p, kind)),
            )
            .route(
                &format!("{path}/{{listId}}/items/{{itemId}}"),
                axum::routing::delete(move |s, a, p| remove_item(s, a, p, kind)),
            );
        let items = get(move |s, a, p, q| items(s, a, p, q, kind))
            .post(move |s, a, p, b| add_items(s, a, p, kind, b));
        let items = if kind == Kind::Playlist {
            items.put(set_items)
        } else {
            items
        };
        r = r.route(&format!("{path}/{{listId}}/items"), items);
    }
    r
}

/// Collections: reads take `library:read`, changes `library:manage` and an admin. Playlists
/// need no scope, and are their owner's alone (the queries only find those).
fn require(scope: &Scope, kind: Kind, read: bool) -> ApiResult<()> {
    match (kind, read) {
        (Kind::Collection, true) => scope.require("library:read"),
        (Kind::Collection, false) => {
            scope.require("library:manage")?;
            scope.require_admin()
        }
        (Kind::Playlist, _) => Ok(()),
    }
}

async fn index(State(state): State<AppState>, auth: Auth, kind: Kind) -> ApiResult<JsonOut<Value>> {
    require(&auth, kind, true)?;
    let lists = lists::list_lists(&state, auth.user_id(), kind).await?;
    Ok(JsonOut(lists.iter().map(list_json).collect()))
}

async fn create(
    State(state): State<AppState>,
    auth: Auth,
    kind: Kind,
    Json(details): Json<ListDetails>,
) -> ApiResult<(StatusCode, JsonOut<Value>)> {
    require(&auth, kind, false)?;
    let list = lists::create_list(&state, auth.user_id(), kind, details).await?;
    Ok((StatusCode::CREATED, JsonOut(list_json(&list))))
}

async fn show(
    State(state): State<AppState>,
    auth: Auth,
    Path(list_id): Path<String>,
    kind: Kind,
) -> ApiResult<JsonOut<Value>> {
    require(&auth, kind, true)?;
    let id = params::id(&list_id)?;
    let list = lists::get_list(&state, auth.user_id(), kind, id).await?;
    Ok(JsonOut(list_json(&list.list)))
}

async fn update(
    State(state): State<AppState>,
    auth: Auth,
    Path(list_id): Path<String>,
    kind: Kind,
    Json(details): Json<ListDetails>,
) -> ApiResult<JsonOut<Value>> {
    require(&auth, kind, false)?;
    let id = params::id(&list_id)?;
    let list = lists::update_list(&state, auth.user_id(), kind, id, details).await?;
    Ok(JsonOut(list_json(&list)))
}

async fn delete(
    State(state): State<AppState>,
    auth: Auth,
    Path(list_id): Path<String>,
    kind: Kind,
) -> ApiResult<Response> {
    require(&auth, kind, false)?;
    let id = params::id(&list_id)?;
    lists::delete_list(&state, auth.user_id(), kind, id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn items(
    State(state): State<AppState>,
    auth: Auth,
    Path(list_id): Path<String>,
    Query(page): Query<PageQuery>,
    kind: Kind,
) -> ApiResult<JsonOut<Value>> {
    require(&auth, kind, true)?;
    let page = page.page()?;
    let id = params::id(&list_id)?;
    let list = lists::get_list(&state, auth.user_id(), kind, id).await?;
    let total = list.items.len() as i64;
    let items = list
        .items
        .into_iter()
        .skip(page.offset as usize)
        .take(page.limit as usize)
        .collect();
    Ok(JsonOut(page_json(&ItemPage {
        items,
        total,
        limit: page.limit,
        offset: page.offset,
    })))
}

/// The spec's `ListMembers`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListMembers {
    item_ids: Vec<i64>,
}

impl ListMembers {
    fn validate(&self) -> Result<(), FieldErrors> {
        let mut errors = FieldErrors::new();
        errors.check(
            self.item_ids.len() <= MAX_MEMBERS,
            "itemIds",
            "can have at most 5000 items",
        );
        errors.into_result()
    }
}

async fn add_items(
    State(state): State<AppState>,
    auth: Auth,
    Path(list_id): Path<String>,
    kind: Kind,
    Json(members): Json<ListMembers>,
) -> ApiResult<JsonOut<Value>> {
    require(&auth, kind, false)?;
    members.validate()?;
    let id = params::id(&list_id)?;
    let added = lists::add_items(&state, auth.user_id(), kind, id, &members.item_ids).await?;
    Ok(JsonOut(
        json!({ "added": added.added, "list": list_json(&added.list) }),
    ))
}

async fn set_items(
    State(state): State<AppState>,
    auth: Auth,
    Path(list_id): Path<String>,
    Json(members): Json<ListMembers>,
) -> ApiResult<JsonOut<Value>> {
    members.validate()?;
    let id = params::id(&list_id)?;
    let list = lists::set_items(&state, auth.user_id(), id, &members.item_ids).await?;
    Ok(JsonOut(list_json(&list)))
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
    lists::remove_item(&state, auth.user_id(), kind, id, item_id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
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
