//! Collections (shared, curated by admins) and playlists (each user's own, ordered)
//! (Thalia.Lists, Thalia.Lists.ItemList).
//!
//! Collections hold movies and shows; only admins change them. Playlists hold movies and
//! episodes; only their owner sees or changes them. A list's items are rows of
//! `item_list_items`, in `position` order.
//!
//! OWNER: wave-1 media-core agent.

use std::collections::{HashMap, HashSet};

use crate::db::models;
use crate::db::{Pool, Ts};
use crate::error::{ApiError, ApiResult};
use crate::media::{Item, ItemQuery};
use crate::scope::Scope;
use crate::state::AppState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Collection,
    Playlist,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Collection => "collection",
            Kind::Playlist => "playlist",
        }
    }

    /// The item types a list of this kind holds.
    fn types(self) -> &'static [&'static str] {
        match self {
            Kind::Collection => &["movie", "show"],
            Kind::Playlist => &["movie", "episode"],
        }
    }
}

const COVERS: i64 = 4;
const MAX_NAME: usize = 200;

/// A collection or a playlist, with its count and first few items (for the artwork). Renders as
/// the API's `ItemList`.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemList {
    pub id: i64,
    pub kind: String,
    /// Playlists: whose it is; None for collections.
    pub owner_id: Option<i64>,
    pub name: String,
    pub overview: Option<String>,
    /// manual, or tmdb: follows a TMDB collection (`external_id`) and can't be changed by hand.
    pub source: String,
    pub external_id: Option<String>,
    pub item_count: i64,
    pub cover_item_ids: Vec<i64>,
    pub created_at: Ts,
    pub updated_at: Ts,
}

/// A list and its items, in order.
#[derive(Clone, Debug)]
pub struct ListWithItems {
    pub list: ItemList,
    pub items: Vec<Item>,
}

/// What [`add_items`] answers.
#[derive(Clone, Debug)]
pub struct Added {
    pub added: i64,
    pub list: ItemList,
}

/// Every collection, or the user's playlists, by name.
pub async fn list_lists(state: &AppState, scope: &Scope, kind: Kind) -> ApiResult<Vec<ItemList>> {
    let rows: Vec<models::ItemList> = match kind {
        Kind::Collection => {
            sqlx::query_as(
                "SELECT * FROM item_lists WHERE kind = 'collection' ORDER BY lower(name), id",
            )
            .fetch_all(state.db())
            .await?
        }
        Kind::Playlist => {
            sqlx::query_as(
                "SELECT * FROM item_lists WHERE kind = 'playlist' AND owner_id = ? ORDER BY lower(name), id",
            )
            .bind(scope.user_id())
            .fetch_all(state.db())
            .await?
        }
    };
    let mut out = vec![];
    for row in rows {
        out.push(with_counts(state.db(), row).await?);
    }
    Ok(out)
}

/// A list and its items, in order, or None.
pub async fn get_list(
    state: &AppState,
    scope: &Scope,
    kind: Kind,
    id: i64,
) -> ApiResult<Option<ListWithItems>> {
    let Some(list) = fetch(state.db(), scope, kind, id).await? else {
        return Ok(None);
    };
    let mut q = ItemQuery::new(scope.user_id());
    let l = q.arg(list.id);
    q.join(format!(
        "JOIN item_list_items mem ON mem.item_id = i.id AND mem.list_id = {l}"
    ))
    .order_by("mem.position ASC");
    let items = q.all(state.db()).await?;
    Ok(Some(ListWithItems {
        list: with_counts(state.db(), list).await?,
        items,
    }))
}

/// `"name"`: 1-200 characters once trimmed.
fn check_name(name: Option<&str>) -> ApiResult<Option<String>> {
    match name.map(str::trim) {
        None => Ok(None),
        Some("") => Err(ApiError::invalid_field("name", "can't be blank")),
        Some(n) if n.chars().count() > MAX_NAME => Err(ApiError::invalid_field(
            "name",
            "should be at most 200 character(s)",
        )),
        Some(n) => Ok(Some(n.to_string())),
    }
}

/// Creates a playlist for the user, or (admins only) a collection.
pub async fn create_list(
    state: &AppState,
    scope: &Scope,
    kind: Kind,
    name: &str,
) -> ApiResult<ItemList> {
    may_edit(scope, kind)?;
    let name = check_name(Some(name))?.expect("a name");
    let owner_id = (kind == Kind::Playlist).then(|| scope.user_id());
    let now = Ts::now();
    let row: models::ItemList = sqlx::query_as(
        "INSERT INTO item_lists (kind, owner_id, name, source, created_at, updated_at) \
         VALUES (?, ?, ?, 'manual', ?, ?) RETURNING *",
    )
    .bind(kind.as_str())
    .bind(owner_id)
    .bind(name)
    .bind(now)
    .bind(now)
    .fetch_one(state.db())
    .await?;
    Ok(with_counts(state.db(), row).await?)
}

/// What [`update_list`] changes: `name` and/or `overview` (`Some(None)` or blank clears it).
#[derive(Clone, Debug, Default)]
pub struct ListDetails {
    pub name: Option<String>,
    pub overview: Option<Option<String>>,
}

/// Changes the name and/or overview.
pub async fn update_list(
    state: &AppState,
    scope: &Scope,
    kind: Kind,
    id: i64,
    details: ListDetails,
) -> ApiResult<ItemList> {
    let list = fetch_editable(state.db(), scope, kind, id).await?;
    let name = match details.name {
        None => list.name.clone(),
        Some(n) => check_name(Some(&n))?.expect("a name"),
    };
    let overview = match details.overview {
        None => list.overview.clone(),
        // A blank overview clears it.
        Some(o) => o.filter(|o| !o.trim().is_empty()),
    };
    let list = if (&name, &overview) != (&list.name, &list.overview) {
        sqlx::query_as(
            "UPDATE item_lists SET name = ?, overview = ?, updated_at = ? WHERE id = ? RETURNING *",
        )
        .bind(name)
        .bind(overview)
        .bind(Ts::now())
        .bind(list.id)
        .fetch_one(state.db())
        .await?
    } else {
        list
    };
    Ok(with_counts(state.db(), list).await?)
}

pub async fn delete_list(state: &AppState, scope: &Scope, kind: Kind, id: i64) -> ApiResult<()> {
    let list = fetch_editable(state.db(), scope, kind, id).await?;
    sqlx::query("DELETE FROM item_lists WHERE id = ?")
        .bind(list.id)
        .execute(state.db())
        .await?;
    Ok(())
}

/// Adds items to the end of a list, skipping ones already in it. Returns how many were new.
/// Collections that follow TMDB refuse (`follows_tmdb`), and items of the wrong type
/// (`wrong_item_type`) or that don't exist (not found) add nothing.
pub async fn add_items(
    state: &AppState,
    scope: &Scope,
    kind: Kind,
    id: i64,
    item_ids: &[i64],
) -> ApiResult<Added> {
    let db = state.db();
    let list = fetch_editable(db, scope, kind, id).await?;
    manual(&list)?;
    check_items(db, kind, item_ids).await?;
    let mut tx = db.begin().await?;
    let present: HashSet<i64> =
        sqlx::query_as::<_, (i64,)>("SELECT item_id FROM item_list_items WHERE list_id = ?")
            .bind(list.id)
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .map(|(id,)| id)
            .collect();
    let mut seen = HashSet::new();
    let new: Vec<i64> = item_ids
        .iter()
        .copied()
        .filter(|id| seen.insert(*id) && !present.contains(id))
        .collect();
    let (next,): (i64,) = sqlx::query_as(
        "SELECT coalesce(max(position) + 1, 0) FROM item_list_items WHERE list_id = ?",
    )
    .bind(list.id)
    .fetch_one(&mut *tx)
    .await?;
    insert_members(&mut tx, list.id, &new, next).await?;
    let list = touch(&mut tx, list.id).await?;
    tx.commit().await?;
    Ok(Added {
        added: new.len() as i64,
        list: with_counts(db, list).await?,
    })
}

pub async fn remove_item(
    state: &AppState,
    scope: &Scope,
    kind: Kind,
    id: i64,
    item_id: i64,
) -> ApiResult<()> {
    let db = state.db();
    let list = fetch_editable(db, scope, kind, id).await?;
    manual(&list)?;
    let removed = sqlx::query("DELETE FROM item_list_items WHERE list_id = ? AND item_id = ?")
        .bind(list.id)
        .bind(item_id)
        .execute(db)
        .await?
        .rows_affected();
    if removed == 0 {
        return Err(ApiError::not_found());
    }
    let mut tx = db.begin().await?;
    touch(&mut tx, list.id).await?;
    tx.commit().await?;
    Ok(())
}

/// Sets what's in a playlist, and in what order: the whole list of item ids. Use it to reorder,
/// or to remove several at once.
pub async fn set_items(
    state: &AppState,
    scope: &Scope,
    playlist_id: i64,
    item_ids: &[i64],
) -> ApiResult<ItemList> {
    let db = state.db();
    let list = fetch_editable(db, scope, Kind::Playlist, playlist_id).await?;
    check_items(db, Kind::Playlist, item_ids).await?;
    let mut seen = HashSet::new();
    let ids: Vec<i64> = item_ids
        .iter()
        .copied()
        .filter(|id| seen.insert(*id))
        .collect();
    let mut tx = db.begin().await?;
    sqlx::query("DELETE FROM item_list_items WHERE list_id = ?")
        .bind(list.id)
        .execute(&mut *tx)
        .await?;
    insert_members(&mut tx, list.id, &ids, 0).await?;
    let list = touch(&mut tx, list.id).await?;
    tx.commit().await?;
    Ok(with_counts(db, list).await?)
}

// The lists of this kind the user may see: every collection, their own playlists.
async fn fetch(
    db: &Pool,
    scope: &Scope,
    kind: Kind,
    id: i64,
) -> sqlx::Result<Option<models::ItemList>> {
    match kind {
        Kind::Collection => {
            sqlx::query_as("SELECT * FROM item_lists WHERE kind = 'collection' AND id = ?")
                .bind(id)
                .fetch_optional(db)
                .await
        }
        Kind::Playlist => {
            sqlx::query_as(
                "SELECT * FROM item_lists WHERE kind = 'playlist' AND owner_id = ? AND id = ?",
            )
            .bind(scope.user_id())
            .bind(id)
            .fetch_optional(db)
            .await
        }
    }
}

async fn fetch_editable(
    db: &Pool,
    scope: &Scope,
    kind: Kind,
    id: i64,
) -> ApiResult<models::ItemList> {
    may_edit(scope, kind)?;
    fetch(db, scope, kind, id)
        .await?
        .ok_or_else(ApiError::not_found)
}

/// Playlists are their owner's (`fetch` only finds those); collections are admins'.
fn may_edit(scope: &Scope, kind: Kind) -> ApiResult<()> {
    match kind {
        Kind::Playlist => Ok(()),
        Kind::Collection if scope.is_admin() => Ok(()),
        Kind::Collection => Err(ApiError::forbidden()),
    }
}

fn manual(list: &models::ItemList) -> ApiResult<()> {
    if list.source == "tmdb" {
        Err(ApiError::follows_tmdb())
    } else {
        Ok(())
    }
}

async fn check_items(db: &Pool, kind: Kind, item_ids: &[i64]) -> ApiResult<()> {
    let mut types: HashMap<i64, String> = HashMap::new();
    for chunk in item_ids.chunks(500) {
        let list = chunk
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!("SELECT id, type FROM items WHERE id IN ({list})");
        let rows: Vec<(i64, String)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .fetch_all(db)
            .await?;
        types.extend(rows);
    }
    if item_ids.iter().any(|id| !types.contains_key(id)) {
        Err(ApiError::not_found())
    } else if types.values().any(|t| !kind.types().contains(&t.as_str())) {
        Err(ApiError::wrong_item_type())
    } else {
        Ok(())
    }
}

async fn insert_members(
    tx: &mut sqlx::SqliteConnection,
    list_id: i64,
    item_ids: &[i64],
    first_position: i64,
) -> sqlx::Result<()> {
    let now = Ts::now();
    for (i, item_id) in item_ids.iter().enumerate() {
        sqlx::query(
            "INSERT INTO item_list_items (list_id, item_id, position, added_at) VALUES (?, ?, ?, ?)",
        )
        .bind(list_id)
        .bind(item_id)
        .bind(first_position + i as i64)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

async fn touch(tx: &mut sqlx::SqliteConnection, list_id: i64) -> sqlx::Result<models::ItemList> {
    sqlx::query_as("UPDATE item_lists SET updated_at = ? WHERE id = ? RETURNING *")
        .bind(Ts::now())
        .bind(list_id)
        .fetch_one(&mut *tx)
        .await
}

async fn with_counts(db: &Pool, list: models::ItemList) -> sqlx::Result<ItemList> {
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM item_list_items WHERE list_id = ?")
        .bind(list.id)
        .fetch_one(db)
        .await?;
    let covers: Vec<(i64,)> = sqlx::query_as(
        "SELECT item_id FROM item_list_items WHERE list_id = ? ORDER BY position LIMIT ?",
    )
    .bind(list.id)
    .bind(COVERS)
    .fetch_all(db)
    .await?;
    Ok(ItemList {
        id: list.id,
        kind: list.kind,
        owner_id: list.owner_id,
        name: list.name,
        overview: list.overview,
        source: list.source,
        external_id: list.external_id,
        item_count: count,
        cover_item_ids: covers.into_iter().map(|(id,)| id).collect(),
        created_at: list.created_at,
        updated_at: list.updated_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::fixtures::{item_id, library_fixture};
    use crate::testing;

    async fn setup() -> (testing::TestApp, Scope) {
        let t = testing::app().await;
        library_fixture(
            &t.state,
            "shows",
            "E:/TV",
            &[
                "Firefly/Season 01/Firefly - S01E01 - Serenity.mkv",
                "Firefly/Season 01/Firefly - S01E02 - The Train Job.mkv",
            ],
            1_500_000,
        )
        .await;
        let user = testing::user(&t.state, "viewer", "user").await;
        (t, Scope::for_user(user))
    }

    #[tokio::test]
    async fn a_playlist_keeps_its_owners_episodes_in_order() {
        let (t, scope) = setup().await;
        let s = &t.state;
        let list = create_list(s, &scope, Kind::Playlist, "  Road trip ")
            .await
            .unwrap();
        assert_eq!(list.name, "Road trip");

        let serenity = item_id(s, "episode", "Serenity").await;
        let train_job = item_id(s, "episode", "The Train Job").await;
        let added = add_items(s, &scope, Kind::Playlist, list.id, &[serenity, train_job])
            .await
            .unwrap();
        assert_eq!(added.added, 2);
        let added = add_items(s, &scope, Kind::Playlist, list.id, &[serenity])
            .await
            .unwrap();
        assert_eq!((added.added, added.list.item_count), (0, 2));

        set_items(s, &scope, list.id, &[train_job, serenity])
            .await
            .unwrap();
        let view = get_list(s, &scope, Kind::Playlist, list.id)
            .await
            .unwrap()
            .unwrap();
        let titles: Vec<_> = view.items.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, ["The Train Job", "Serenity"]);
        assert_eq!(view.list.cover_item_ids, [train_job, serenity]);

        let firefly = item_id(s, "show", "Firefly").await;
        let err = add_items(s, &scope, Kind::Playlist, list.id, &[firefly])
            .await
            .unwrap_err();
        assert_eq!(err.title, ApiError::wrong_item_type().title);

        remove_item(s, &scope, Kind::Playlist, list.id, serenity)
            .await
            .unwrap();
        let err = remove_item(s, &scope, Kind::Playlist, list.id, serenity)
            .await
            .unwrap_err();
        assert_eq!(err.status, axum::http::StatusCode::NOT_FOUND);

        let other = Scope::for_user(testing::user(s, "other", "user").await);
        assert!(
            list_lists(s, &other, Kind::Playlist)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            get_list(s, &other, Kind::Playlist, list.id)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn only_admins_change_collections_which_hold_shows() {
        let (t, scope) = setup().await;
        let s = &t.state;
        let err = create_list(s, &scope, Kind::Collection, "Space")
            .await
            .unwrap_err();
        assert_eq!(err.status, axum::http::StatusCode::FORBIDDEN);

        let admin = Scope::for_user(testing::user(s, "admin", "admin").await);
        let list = create_list(s, &admin, Kind::Collection, "Space")
            .await
            .unwrap();
        let firefly = item_id(s, "show", "Firefly").await;
        let added = add_items(s, &admin, Kind::Collection, list.id, &[firefly])
            .await
            .unwrap();
        assert_eq!(added.added, 1);

        let lists = list_lists(s, &scope, Kind::Collection).await.unwrap();
        assert_eq!(lists.len(), 1);
        assert_eq!((lists[0].name.as_str(), lists[0].item_count), ("Space", 1));
        let err = delete_list(s, &scope, Kind::Collection, list.id)
            .await
            .unwrap_err();
        assert_eq!(err.status, axum::http::StatusCode::FORBIDDEN);
        delete_list(s, &admin, Kind::Collection, list.id)
            .await
            .unwrap();
    }
}
