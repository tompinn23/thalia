//! Loads items with what isn't stored on their row how many children
//! and episodes they have, how long they play, what the metadata providers know about them
//! (`item_metadata`), and one user's watch state (for shows and seasons, rolled up from their
//! episodes) and whether it's on their watchlist.
//!
//! Build a query with [`ItemQuery::new`] (aliases `i` for the item, `m` for its metadata and
//! `w` for the user's watch row, which may be missing), add `filter`/`order_by`/`join`, and load
//! it with [`ItemQuery::all`], [`ItemQuery::one`] or [`ItemQuery::page`]. [`watched`] filters by
//! the same played rule the watch state uses. The user's id is always `?1`.

use serde_json::Value;
use sqlx::types::Json;
use sqlx::{AssertSqlSafe, FromRow};

use super::types::{Item, ItemPage, ItemType, Rating, WatchState};
use crate::db::{Pool, Ts};

/// A show's episodes (through its seasons) or a season's; NULL for movies and episodes.
const EPISODE_COUNT: &str = "(CASE i.type \
     WHEN 'show' THEN (SELECT count(*) FROM items s JOIN items e ON e.parent_id = s.id WHERE s.parent_id = i.id) \
     WHEN 'season' THEN (SELECT count(*) FROM items e WHERE e.parent_id = i.id) END)";

const EPISODES_PLAYED: &str = "(SELECT count(*) FROM items e \
     JOIN watch_states ws ON ws.item_id = e.id AND ws.user_id = ?1 AND ws.played \
     WHERE e.type = 'episode' \
       AND (e.parent_id = i.id OR e.parent_id IN (SELECT s.id FROM items s WHERE s.parent_id = i.id)))";

/// True for played movies and episodes, and for shows and seasons whose episodes are all played.
/// Use in `filter`, or negated (`NOT (...)`) for unplayed.
pub fn watched() -> String {
    format!(
        "(CASE WHEN i.type IN ('show', 'season') THEN {EPISODE_COUNT} > 0 AND {EPISODES_PLAYED} = {EPISODE_COUNT} ELSE coalesce(w.played, 0) END)"
    )
}

fn select_list() -> String {
    format!(
        "i.id, i.library_id, i.parent_id, i.key, i.type AS item_type, i.title, i.sort_title, i.year, \
         i.season_number, i.episode_number, i.imdb_id, i.tmdb_id, i.tvdb_id, i.content_updated_at, \
         i.added_at, i.updated_at, \
         m.item_id AS m_item_id, m.title AS m_title, m.overview AS m_overview, m.genres AS m_genres, \
         CAST(m.rating AS REAL) AS m_rating, m.air_date AS m_air_date, m.network AS m_network, \
         m.imdb_id AS m_imdb_id, m.tmdb_id AS m_tmdb_id, m.tvdb_id AS m_tvdb_id, \
         m.content_rating AS m_content_rating, m.original_title AS m_original_title, \
         m.status AS m_status, m.trailer_url AS m_trailer_url, m.ratings AS m_ratings, \
         m.images AS m_images, \
         (SELECT count(*) FROM items c WHERE c.parent_id = i.id) AS child_count, \
         {EPISODE_COUNT} AS episode_count, \
         (SELECT max(f.duration_ms) FROM item_files l JOIN media_files f ON f.id = l.file_id WHERE l.item_id = i.id) AS duration_ms, \
         coalesce(w.position_ms, 0) AS position_ms, \
         coalesce(w.played, 0) AS played, \
         coalesce(w.play_count, 0) AS play_count, \
         EXISTS (SELECT 1 FROM watchlist wls WHERE wls.user_id = ?1 AND wls.item_id = i.id) AS watchlisted, \
         w.last_played_at AS last_played_at, \
         {EPISODES_PLAYED} AS episodes_played, \
         (SELECT coalesce(sum(ws.play_count), 0) FROM items e \
          JOIN watch_states ws ON ws.item_id = e.id AND ws.user_id = ?1 \
          WHERE e.type = 'episode' \
            AND (e.parent_id = i.id OR e.parent_id IN (SELECT s.id FROM items s WHERE s.parent_id = i.id))) AS episodes_play_count, \
         (SELECT max(ws.last_played_at) FROM items e \
          JOIN watch_states ws ON ws.item_id = e.id AND ws.user_id = ?1 \
          WHERE e.type = 'episode' \
            AND (e.parent_id = i.id OR e.parent_id IN (SELECT s.id FROM items s WHERE s.parent_id = i.id))) AS episodes_last_played_at"
    )
}

const FROM: &str = "FROM items i \
     LEFT JOIN item_metadata m ON m.item_id = i.id \
     LEFT JOIN watch_states w ON w.item_id = i.id AND w.user_id = ?1";

#[derive(Clone, Debug)]
enum Arg {
    Int(i64),
    Text(String),
}

/// A query for items, as one user sees them.
#[derive(Clone, Debug)]
pub struct ItemQuery {
    args: Vec<Arg>,
    joins: Vec<String>,
    filters: Vec<String>,
    order: Vec<String>,
}

impl ItemQuery {
    /// Every item, with its metadata (`m`) and `user_id`'s watch row (`w`).
    pub fn new(user_id: i64) -> Self {
        ItemQuery {
            args: vec![Arg::Int(user_id)],
            joins: vec![],
            filters: vec![],
            order: vec![],
        }
    }

    /// Binds an integer; returns its placeholder (`?2`, ...) to use in SQL.
    pub fn arg(&mut self, value: i64) -> String {
        self.args.push(Arg::Int(value));
        format!("?{}", self.args.len())
    }

    /// Binds text; returns its placeholder.
    pub fn text_arg(&mut self, value: impl Into<String>) -> String {
        self.args.push(Arg::Text(value.into()));
        format!("?{}", self.args.len())
    }

    /// Adds a join (`JOIN items s ON s.id = i.parent_id`).
    pub fn join(&mut self, sql: impl Into<String>) -> &mut Self {
        self.joins.push(sql.into());
        self
    }

    /// Adds a condition, ANDed with the others.
    pub fn filter(&mut self, sql: impl Into<String>) -> &mut Self {
        self.filters.push(sql.into());
        self
    }

    /// Adds an ordering term (`i.sort_title ASC`).
    pub fn order_by(&mut self, sql: impl Into<String>) -> &mut Self {
        self.order.push(sql.into());
        self
    }

    fn body(&self) -> String {
        let mut sql = String::from(FROM);
        for j in &self.joins {
            sql.push(' ');
            sql.push_str(j);
        }
        if !self.filters.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(
                &self
                    .filters
                    .iter()
                    .map(|f| format!("({f})"))
                    .collect::<Vec<_>>()
                    .join(" AND "),
            );
        }
        sql
    }

    fn bind_all<'q, O>(
        &self,
        mut q: sqlx::query::QueryAs<'q, sqlx::Sqlite, O, sqlx::sqlite::SqliteArguments>,
    ) -> sqlx::query::QueryAs<'q, sqlx::Sqlite, O, sqlx::sqlite::SqliteArguments> {
        for arg in &self.args {
            q = match arg {
                Arg::Int(n) => q.bind(*n),
                Arg::Text(s) => q.bind(s.clone()),
            };
        }
        q
    }

    /// Loads the query's items, `limit`/`offset` applied when given.
    pub async fn fetch(
        &self,
        db: &Pool,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> sqlx::Result<Vec<Item>> {
        let mut sql = format!("SELECT {} {}", select_list(), self.body());
        if !self.order.is_empty() {
            sql.push_str(" ORDER BY ");
            sql.push_str(&self.order.join(", "));
        }
        if let Some(limit) = limit {
            sql.push_str(&format!(" LIMIT {limit}"));
            if let Some(offset) = offset {
                sql.push_str(&format!(" OFFSET {offset}"));
            }
        }
        let rows = self
            .bind_all(sqlx::query_as::<_, ItemRow>(AssertSqlSafe(sql)))
            .fetch_all(db)
            .await?;
        Ok(rows.into_iter().map(ItemRow::load).collect())
    }

    /// Every item the query matches.
    pub async fn all(&self, db: &Pool) -> sqlx::Result<Vec<Item>> {
        self.fetch(db, None, None).await
    }

    /// At most one item; None when there's none.
    pub async fn one(&self, db: &Pool) -> sqlx::Result<Option<Item>> {
        Ok(self.fetch(db, Some(1), None).await?.into_iter().next())
    }

    /// How many items the query matches.
    pub async fn count(&self, db: &Pool) -> sqlx::Result<i64> {
        let sql = format!("SELECT count(*) {}", self.body());
        let (n,): (i64,) = self
            .bind_all(sqlx::query_as::<_, (i64,)>(AssertSqlSafe(sql)))
            .fetch_one(db)
            .await?;
        Ok(n)
    }

    /// One page of the query, in its order, with the count of everything it matches.
    pub async fn page(&self, db: &Pool, limit: i64, offset: i64) -> sqlx::Result<ItemPage> {
        Ok(ItemPage {
            items: self.fetch(db, Some(limit), Some(offset)).await?,
            total: self.count(db).await?,
            limit,
            offset,
        })
    }
}

#[derive(FromRow)]
struct ItemRow {
    id: i64,
    library_id: i64,
    parent_id: Option<i64>,
    key: String,
    item_type: String,
    title: String,
    sort_title: String,
    year: Option<i64>,
    season_number: Option<i64>,
    episode_number: Option<i64>,
    imdb_id: Option<String>,
    tmdb_id: Option<String>,
    tvdb_id: Option<String>,
    content_updated_at: Option<Ts>,
    added_at: Ts,
    updated_at: Ts,
    m_item_id: Option<i64>,
    m_title: Option<String>,
    m_overview: Option<String>,
    m_genres: Option<Json<Vec<String>>>,
    m_rating: Option<f64>,
    m_air_date: Option<chrono::NaiveDate>,
    m_network: Option<String>,
    m_imdb_id: Option<String>,
    m_tmdb_id: Option<String>,
    m_tvdb_id: Option<String>,
    m_content_rating: Option<String>,
    m_original_title: Option<String>,
    m_status: Option<String>,
    m_trailer_url: Option<String>,
    m_ratings: Option<Json<Vec<Value>>>,
    m_images: Option<Json<Value>>,
    child_count: i64,
    episode_count: Option<i64>,
    duration_ms: Option<i64>,
    position_ms: i64,
    played: bool,
    play_count: i64,
    watchlisted: bool,
    last_played_at: Option<Ts>,
    episodes_played: i64,
    episodes_play_count: i64,
    episodes_last_played_at: Option<Ts>,
}

const IMAGE_KINDS: &[&str] = &["backdrop", "banner", "logo", "poster", "thumb"];

impl ItemRow {
    fn load(self) -> Item {
        let item_type = ItemType::parse(&self.item_type).unwrap_or(ItemType::Movie);
        let watch = if item_type.is_container() {
            let episodes = self.episode_count.unwrap_or(0);
            WatchState {
                position_ms: 0,
                played: episodes > 0 && self.episodes_played == episodes,
                play_count: self.episodes_play_count,
                last_played_at: self.episodes_last_played_at,
                unplayed_count: Some(episodes - self.episodes_played),
            }
        } else {
            WatchState {
                position_ms: self.position_ms,
                played: self.played,
                play_count: self.play_count,
                last_played_at: self.last_played_at,
                unplayed_count: None,
            }
        };
        let mut item = Item {
            id: self.id,
            library_id: self.library_id,
            parent_id: self.parent_id,
            key: self.key,
            item_type,
            title: self.title,
            sort_title: self.sort_title,
            year: self.year,
            season_number: self.season_number,
            episode_number: self.episode_number,
            imdb_id: self.imdb_id,
            tmdb_id: self.tmdb_id,
            tvdb_id: self.tvdb_id,
            added_at: self.added_at,
            updated_at: self.updated_at,
            content_updated_at: self.content_updated_at,
            child_count: self.child_count,
            episode_count: self.episode_count,
            duration_ms: self.duration_ms,
            images: vec![],
            overview: None,
            genres: vec![],
            rating: None,
            air_date: None,
            network: None,
            content_rating: None,
            original_title: None,
            status: None,
            trailer_url: None,
            ratings: vec![],
            watch: Some(watch),
            watchlisted: self.watchlisted,
        };
        // The providers' title wins over the one from the file name; ids found from the names
        // stay, and the providers' fill the gaps.
        if self.m_item_id.is_some() {
            use chrono::Datelike;
            item.title = self.m_title.unwrap_or(item.title);
            item.year = item.year.or(self.m_air_date.map(|d| i64::from(d.year())));
            item.imdb_id = item.imdb_id.or(self.m_imdb_id);
            item.tmdb_id = item.tmdb_id.or(self.m_tmdb_id);
            item.tvdb_id = item.tvdb_id.or(self.m_tvdb_id);
            item.overview = self.m_overview;
            item.genres = self.m_genres.map(|g| g.0).unwrap_or_default();
            item.rating = self.m_rating;
            item.air_date = self.m_air_date;
            item.network = self.m_network;
            item.content_rating = self.m_content_rating;
            item.original_title = self.m_original_title;
            item.status = self.m_status;
            item.trailer_url = self.m_trailer_url;
            item.ratings = self
                .m_ratings
                .map(|r| {
                    r.0.into_iter()
                        .filter_map(|v| serde_json::from_value::<Rating>(v).ok())
                        .collect()
                })
                .unwrap_or_default();
            let mut images: Vec<String> = match self.m_images {
                Some(Json(Value::Object(map))) => map
                    .keys()
                    .filter(|k| IMAGE_KINDS.contains(&k.as_str()))
                    .cloned()
                    .collect(),
                _ => vec![],
            };
            images.sort();
            item.images = images;
        }
        item
    }
}
