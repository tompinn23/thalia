//! Collections (shared, curated by admins) and playlists (each user's own, ordered).
//!
//! Collections hold movies and shows; only admins change them (the handlers check). Playlists
//! hold movies and episodes; only their owner sees or changes them. A list's items are rows of
//! `item_list_items`, in `position` order.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Deserializer};

use crate::db::models;
use crate::db::{Pool, Ts};
use crate::error::ApiError;
use crate::media::{Item, ItemQuery};
use crate::validation::FieldErrors;

#[derive(Debug, thiserror::Error)]
pub enum ListError {
    #[error("not found")]
    NotFound,
    #[error("invalid: {0}")]
    Invalid(FieldErrors),
    /// A collection that follows a TMDB collection can't be changed by hand.
    #[error("the collection follows TMDB")]
    FollowsTmdb,
    #[error("that kind of item can't go in this list")]
    WrongItemType,
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

impl From<FieldErrors> for ListError {
    fn from(e: FieldErrors) -> Self {
        ListError::Invalid(e)
    }
}

impl From<ListError> for ApiError {
    fn from(e: ListError) -> Self {
        match e {
            ListError::NotFound => ApiError::not_found(),
            ListError::Invalid(fields) => fields.into(),
            ListError::FollowsTmdb => ApiError::follows_tmdb(),
            ListError::WrongItemType => ApiError::wrong_item_type(),
            ListError::Db(e) => e.into(),
        }
    }
}

type Result<T> = std::result::Result<T, ListError>;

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

/// A collection or a playlist, with its count and first few items (for the artwork).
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

/// What [`Lists::add_items`] answers.
#[derive(Clone, Debug)]
pub struct Added {
    pub added: i64,
    pub list: ItemList,
}

/// Collections and playlists. Cheap to clone.
#[derive(Clone)]
pub struct Lists {
    db: Pool,
}

impl Lists {
    pub fn new(db: Pool) -> Self {
        Lists { db }
    }

    /// Every collection, or the user's playlists, by name.
    pub async fn list_lists(&self, user_id: i64, kind: Kind) -> Result<Vec<ItemList>> {
        let rows: Vec<models::ItemList> = match kind {
        Kind::Collection => {
            sqlx::query_as(
                "SELECT * FROM item_lists WHERE kind = 'collection' ORDER BY lower(name), id",
            )
            .fetch_all(&self.db)
            .await?
        }
        Kind::Playlist => {
            sqlx::query_as(
                "SELECT * FROM item_lists WHERE kind = 'playlist' AND owner_id = ? ORDER BY lower(name), id",
            )
            .bind(user_id)
            .fetch_all(&self.db)
            .await?
        }
    };
        let mut out = vec![];
        for row in rows {
            out.push(with_counts(&self.db, row).await?);
        }
        Ok(out)
    }

    /// A list and its items, in order.
    pub async fn get_list(&self, user_id: i64, kind: Kind, id: i64) -> Result<ListWithItems> {
        let list = fetch(&self.db, user_id, kind, id).await?;
        let mut q = ItemQuery::new(user_id);
        let l = q.arg(list.id);
        q.join(format!(
            "JOIN item_list_items mem ON mem.item_id = i.id AND mem.list_id = {l}"
        ))
        .order_by("mem.position ASC");
        let items = q.all(&self.db).await?;
        Ok(ListWithItems {
            list: with_counts(&self.db, list).await?,
            items,
        })
    }
}

/// A list's name: 1-200 characters once trimmed.
fn check_name(name: &str) -> std::result::Result<String, FieldErrors> {
    let name = name.trim();
    let mut errors = FieldErrors::new();
    errors.check(!name.is_empty(), "name", "can't be blank");
    errors.check(
        name.chars().count() <= MAX_NAME,
        "name",
        "is too long (at most 200 characters)",
    );
    errors.into_result()?;
    Ok(name.to_string())
}

/// The API's `ListDetails`, to make a list from (`name` is required then).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ListDetails {
    #[serde(default)]
    pub name: Option<String>,
    /// Absent leaves it, null or blank clears it.
    #[serde(default, deserialize_with = "present")]
    pub overview: Option<Option<String>>,
}

fn present<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

impl Lists {
    /// Creates a playlist for the user, or a collection.
    pub async fn create_list(
        &self,
        user_id: i64,
        kind: Kind,
        details: ListDetails,
    ) -> Result<ItemList> {
        let name = check_name(details.name.as_deref().unwrap_or_default())?;
        let overview = details.overview.flatten().filter(|o| !o.trim().is_empty());
        let owner_id = (kind == Kind::Playlist).then_some(user_id);
        let now = Ts::now();
        let row: models::ItemList = sqlx::query_as(
        "INSERT INTO item_lists (kind, owner_id, name, overview, source, created_at, updated_at) \
         VALUES (?, ?, ?, ?, 'manual', ?, ?) RETURNING *",
    )
    .bind(kind.as_str())
    .bind(owner_id)
    .bind(name)
    .bind(overview)
    .bind(now)
    .bind(now)
    .fetch_one(&self.db)
    .await?;
        Ok(with_counts(&self.db, row).await?)
    }

    /// Changes the name and/or overview.
    pub async fn update_list(
        &self,
        user_id: i64,
        kind: Kind,
        id: i64,
        details: ListDetails,
    ) -> Result<ItemList> {
        let list = fetch(&self.db, user_id, kind, id).await?;
        let name = match details.name {
            None => list.name.clone(),
            Some(n) => check_name(&n)?,
        };
        let overview = match details.overview {
            None => list.overview.clone(),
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
        .fetch_one(&self.db)
        .await?
        } else {
            list
        };
        Ok(with_counts(&self.db, list).await?)
    }

    pub async fn delete_list(&self, user_id: i64, kind: Kind, id: i64) -> Result<()> {
        let list = fetch(&self.db, user_id, kind, id).await?;
        sqlx::query("DELETE FROM item_lists WHERE id = ?")
            .bind(list.id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Adds items to the end of a list, skipping ones already in it. Returns how many were new.
    /// Collections that follow TMDB refuse, and items of the wrong type or that don't exist add
    /// nothing.
    pub async fn add_items(
        &self,
        user_id: i64,
        kind: Kind,
        id: i64,
        item_ids: &[i64],
    ) -> Result<Added> {
        let db = &self.db;
        let list = fetch(db, user_id, kind, id).await?;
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

    pub async fn remove_item(&self, user_id: i64, kind: Kind, id: i64, item_id: i64) -> Result<()> {
        let db = &self.db;
        let list = fetch(db, user_id, kind, id).await?;
        manual(&list)?;
        let removed = sqlx::query("DELETE FROM item_list_items WHERE list_id = ? AND item_id = ?")
            .bind(list.id)
            .bind(item_id)
            .execute(db)
            .await?
            .rows_affected();
        if removed == 0 {
            return Err(ListError::NotFound);
        }
        let mut tx = db.begin().await?;
        touch(&mut tx, list.id).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Sets what's in a playlist, and in what order: the whole list of item ids. Use it to reorder,
    /// or to remove several at once.
    pub async fn set_items(
        &self,
        user_id: i64,
        playlist_id: i64,
        item_ids: &[i64],
    ) -> Result<ItemList> {
        let db = &self.db;
        let list = fetch(db, user_id, Kind::Playlist, playlist_id).await?;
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
}

/// A list of this kind the user may see: any collection, their own playlists.
async fn fetch(db: &Pool, user_id: i64, kind: Kind, id: i64) -> Result<models::ItemList> {
    let row = match kind {
        Kind::Collection => {
            sqlx::query_as("SELECT * FROM item_lists WHERE kind = 'collection' AND id = ?")
                .bind(id)
                .fetch_optional(db)
                .await?
        }
        Kind::Playlist => {
            sqlx::query_as(
                "SELECT * FROM item_lists WHERE kind = 'playlist' AND owner_id = ? AND id = ?",
            )
            .bind(user_id)
            .bind(id)
            .fetch_optional(db)
            .await?
        }
    };
    row.ok_or(ListError::NotFound)
}

fn manual(list: &models::ItemList) -> Result<()> {
    if list.source == "tmdb" {
        Err(ListError::FollowsTmdb)
    } else {
        Ok(())
    }
}

async fn check_items(db: &Pool, kind: Kind, item_ids: &[i64]) -> Result<()> {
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
        Err(ListError::NotFound)
    } else if types.values().any(|t| !kind.types().contains(&t.as_str())) {
        Err(ListError::WrongItemType)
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
    use axum::http::StatusCode;
    use serde_json::json;

    use super::*;
    use crate::testing;
    use crate::testing::fixtures::{item_id, library_fixture};

    async fn setup() -> (testing::TestApp, crate::db::models::User) {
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
        (t, user)
    }

    fn named(name: &str) -> ListDetails {
        ListDetails {
            name: Some(name.into()),
            overview: None,
        }
    }

    #[tokio::test]
    async fn a_playlist_keeps_its_owners_episodes_in_order() {
        let (t, user) = setup().await;
        let s = &t.state;
        let uid = user.id;
        let list = s
            .lists
            .create_list(uid, Kind::Playlist, named("  Road trip "))
            .await
            .unwrap();
        assert_eq!(list.name, "Road trip");

        let serenity = item_id(s, "episode", "Serenity").await;
        let train_job = item_id(s, "episode", "The Train Job").await;
        let added = s
            .lists
            .add_items(uid, Kind::Playlist, list.id, &[serenity, train_job])
            .await
            .unwrap();
        assert_eq!(added.added, 2);
        let added = s
            .lists
            .add_items(uid, Kind::Playlist, list.id, &[serenity])
            .await
            .unwrap();
        assert_eq!((added.added, added.list.item_count), (0, 2));

        s.lists
            .set_items(uid, list.id, &[train_job, serenity])
            .await
            .unwrap();
        let view = s
            .lists
            .get_list(uid, Kind::Playlist, list.id)
            .await
            .unwrap();
        let titles: Vec<_> = view.items.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, ["The Train Job", "Serenity"]);
        assert_eq!(view.list.cover_item_ids, [train_job, serenity]);

        let firefly = item_id(s, "show", "Firefly").await;
        let err = s
            .lists
            .add_items(uid, Kind::Playlist, list.id, &[firefly])
            .await
            .unwrap_err();
        assert!(matches!(err, ListError::WrongItemType));

        s.lists
            .remove_item(uid, Kind::Playlist, list.id, serenity)
            .await
            .unwrap();
        let err = s
            .lists
            .remove_item(uid, Kind::Playlist, list.id, serenity)
            .await
            .unwrap_err();
        assert!(matches!(err, ListError::NotFound));

        let other = testing::user(s, "other", "user").await.id;
        assert!(
            s.lists
                .list_lists(other, Kind::Playlist)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            s.lists.get_list(other, Kind::Playlist, list.id).await,
            Err(ListError::NotFound)
        ));
    }

    #[tokio::test]
    async fn names_are_checked_and_overviews_cleared() {
        let (t, user) = setup().await;
        let s = &t.state;
        for name in ["  ", &"x".repeat(201)] {
            let err = s
                .lists
                .create_list(user.id, Kind::Playlist, named(name))
                .await
                .unwrap_err();
            assert!(matches!(&err, ListError::Invalid(e) if e.has("name")));
        }
        let list = s
            .lists
            .create_list(
                user.id,
                Kind::Playlist,
                serde_json::from_value(json!({"name": "A", "overview": "About"})).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list.overview.as_deref(), Some("About"));
        let details: ListDetails = serde_json::from_value(json!({"overview": null})).unwrap();
        let list = s
            .lists
            .update_list(user.id, Kind::Playlist, list.id, details)
            .await
            .unwrap();
        assert_eq!((list.name.as_str(), list.overview), ("A", None));
    }

    #[tokio::test]
    async fn only_admins_change_collections_which_hold_shows() {
        let (t, user) = setup().await;
        let admin = testing::user(&t.state, "admin", "admin").await;
        let res = t
            .post(&user, "/api/v1/collections", json!({"name": "Space"}))
            .await;
        assert_eq!(res.status, StatusCode::FORBIDDEN);

        let res = t
            .post(&admin, "/api/v1/collections", json!({"name": "Space"}))
            .await;
        assert_eq!(res.status, StatusCode::CREATED);
        let list_id = res.json()["id"].as_i64().unwrap();
        let firefly = item_id(&t.state, "show", "Firefly").await;
        let res = t
            .post(
                &admin,
                &format!("/api/v1/collections/{list_id}/items"),
                json!({"itemIds": [firefly]}),
            )
            .await;
        assert_eq!(res.json()["added"], 1);

        let lists = t.get_ok(&user, "/api/v1/collections").await;
        assert_eq!(lists[0]["name"], "Space");
        assert_eq!(lists[0]["itemCount"], 1);
        let res = t
            .delete(&user, &format!("/api/v1/collections/{list_id}"))
            .await;
        assert_eq!(res.status, StatusCode::FORBIDDEN);
        let res = t
            .delete(&admin, &format!("/api/v1/collections/{list_id}"))
            .await;
        assert_eq!(res.status, StatusCode::NO_CONTENT);
    }
}
