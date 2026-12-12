//! Libraries, the items in them, and each user's watch progress: what the
//! `/api/v1/libraries`, `/items` and `/search` endpoints read from.
//!
//! [`Media`] holds the database pool; its methods are the queries. Those for a caller take their
//! [`Scope`] first, so results can be per user (watch progress; which libraries they may see
//! isn't modelled yet). Items come with their counts and the
//! caller's watch state (see [`item_query`]). Results are domain structs ([`types`]); the API
//! renders them in calliope's wire format in `web::api::*`.
//!
//! Deciding how to play an item is the playback module's: it
//! builds on [`Media::get_watch_info`], [`Media::with_sidecars`], [`Media::subtitle_source`] and
//! [`Media::save_stream`].
//!

pub mod device;
pub mod item_query;
pub mod sort_titles;
pub mod types;

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;
use sqlx::types::Json;

use crate::db::models;
use crate::db::{Pool, Ts, TsUsec};
use crate::error::{ApiError, ApiResult};
use crate::scope::Scope;
use crate::web::params::Page;

pub use device::{Device, DirectPlayOption, PlaybackRequest, Streaming, SubtitlePolicy};
pub use item_query::ItemQuery;
pub use types::*;

/// The media queries: libraries, items, files and watch state. Cheap to clone.
#[derive(Clone)]
pub struct Media {
    db: Pool,
}

// ---- libraries ----

impl Media {
    pub fn new(db: Pool) -> Self {
        Media { db }
    }

    /// Libraries with their roots, oldest root first.
    async fn with_roots(&self, rows: Vec<models::Library>) -> sqlx::Result<Vec<Library>> {
        let roots: Vec<models::LibraryRoot> =
            sqlx::query_as("SELECT * FROM library_roots ORDER BY id")
                .fetch_all(&self.db)
                .await?;
        let mut by_library: HashMap<i64, Vec<LibraryRoot>> = HashMap::new();
        for r in roots {
            by_library
                .entry(r.library_id)
                .or_default()
                .push(LibraryRoot {
                    id: r.id,
                    path: r.path,
                });
        }
        Ok(rows
            .into_iter()
            .map(|row| {
                let roots = by_library.remove(&row.id).unwrap_or_default();
                Library::from_row(row, roots)
            })
            .collect())
    }

    /// A library by id with its roots, for any caller (the libraries context uses it too).
    pub async fn load_library(&self, library_id: i64) -> sqlx::Result<Option<Library>> {
        let row: Option<models::Library> = sqlx::query_as("SELECT * FROM libraries WHERE id = ?")
            .bind(library_id)
            .fetch_optional(&self.db)
            .await?;
        let Some(row) = row else { return Ok(None) };
        let roots: Vec<models::LibraryRoot> =
            sqlx::query_as("SELECT * FROM library_roots WHERE library_id = ? ORDER BY id")
                .bind(library_id)
                .fetch_all(&self.db)
                .await?;
        let roots = roots
            .into_iter()
            .map(|r| LibraryRoot {
                id: r.id,
                path: r.path,
            })
            .collect();
        Ok(Some(Library::from_row(row, roots)))
    }

    /// The libraries the user can browse, by name, with their roots.
    pub async fn list_libraries(&self) -> sqlx::Result<Vec<Library>> {
        let rows: Vec<models::Library> =
            sqlx::query_as("SELECT * FROM libraries ORDER BY name, id")
                .fetch_all(&self.db)
                .await?;
        self.with_roots(rows).await
    }

    /// A media file by id, or None.
    pub async fn get_file(&self, file_id: i64) -> ApiResult<Option<MediaFile>> {
        Ok(self.load_file(file_id).await?)
    }

    /// A media file by id, for background work with no caller.
    pub async fn load_file(&self, file_id: i64) -> sqlx::Result<Option<MediaFile>> {
        let row: Option<models::MediaFile> =
            sqlx::query_as("SELECT * FROM media_files WHERE id = ?")
                .bind(file_id)
                .fetch_optional(&self.db)
                .await?;
        Ok(row.map(MediaFile::from))
    }

    /// The files behind a movie or episode, by path, without sidecars. For background work.
    pub async fn files_for_item(&self, item_id: i64) -> sqlx::Result<Vec<MediaFile>> {
        let rows: Vec<models::MediaFile> = sqlx::query_as(
            "SELECT f.* FROM media_files f JOIN item_files l ON l.file_id = f.id \
         WHERE l.item_id = ? ORDER BY f.path, f.id",
        )
        .bind(item_id)
        .fetch_all(&self.db)
        .await?;
        Ok(rows.into_iter().map(MediaFile::from).collect())
    }
}

/// How [`Media::list_library_items`] orders. Ties break on id, so pages never overlap or skip an item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Sort {
    #[default]
    Title,
    TitleDesc,
    /// By when the newest file was written.
    Recent,
    YearDesc,
}

impl Sort {
    fn apply(self, q: &mut ItemQuery) {
        match self {
            Sort::Title => q.order_by("i.sort_title ASC").order_by("i.id ASC"),
            Sort::TitleDesc => q.order_by("i.sort_title DESC").order_by("i.id DESC"),
            Sort::Recent => q
                .order_by("i.content_updated_at DESC")
                .order_by("i.sort_title ASC")
                .order_by("i.id ASC"),
            Sort::YearDesc => q
                .order_by("i.year DESC NULLS LAST")
                .order_by("i.sort_title ASC")
                .order_by("i.id ASC"),
        };
    }
}

/// Which items by watch state; a show is watched only when all its episodes are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WatchFilter {
    #[default]
    All,
    Watched,
    Unwatched,
}

/// Options for [`Media::list_library_items`].
#[derive(Clone, Debug)]
pub struct ListOptions {
    pub limit: i64,
    pub offset: i64,
    pub sort: Sort,
    pub watch: WatchFilter,
    /// An exact genre name, ignoring case.
    pub genre: Option<String>,
    /// A release year.
    pub year: Option<i64>,
}

impl Default for ListOptions {
    fn default() -> Self {
        ListOptions {
            limit: 100,
            offset: 0,
            sort: Sort::Title,
            watch: WatchFilter::All,
            genre: None,
            year: None,
        }
    }
}

/// A page of a library's top-level items (shows and movies), filtered and sorted before paging.
/// A `genre` matches ignoring case.
impl Media {
    pub async fn list_library_items(
        &self,
        scope: &Scope,
        library_id: i64,
        opts: &ListOptions,
    ) -> ApiResult<ItemPage> {
        let mut q = ItemQuery::new(scope.user_id());
        let lib = q.arg(library_id);
        q.filter(format!("i.library_id = {lib} AND i.parent_id IS NULL"));
        if let Some(year) = opts.year {
            let y = q.arg(year);
            q.filter(format!("i.year = {y}"));
        }
        if let Some(genre) = &opts.genre {
            let g = q.text_arg(genre.as_str());
            q.filter(format!(
                "EXISTS (SELECT 1 FROM json_each(m.genres) WHERE value = {g} COLLATE NOCASE)"
            ));
        }
        match opts.watch {
            WatchFilter::All => {}
            WatchFilter::Watched => {
                q.filter(item_query::watched());
            }
            WatchFilter::Unwatched => {
                q.filter(format!("NOT {}", item_query::watched()));
            }
        }
        opts.sort.apply(&mut q);
        Ok(q.page(&self.db, opts.limit, opts.offset).await?)
    }
}

// ---- home ----

const RECENT_PER_LIBRARY: i64 = 20;
const HERO_SLIDES: usize = 5;
const CONTINUE_LIMIT: i64 = 20;

/// The home page: what's being watched, and each library's newest additions.
impl Media {
    pub async fn dashboard(&self, scope: &Scope) -> ApiResult<Dashboard> {
        let user_id = scope.user_id();
        let ids = self.continue_ids(user_id, CONTINUE_LIMIT).await?;
        let continue_watching = self.entries_for(user_id, &ids).await?;

        let libraries: Vec<models::Library> =
            sqlx::query_as("SELECT * FROM libraries ORDER BY name, id")
                .fetch_all(&self.db)
                .await?;
        let mut rows = vec![];
        for library in self.with_roots(libraries).await? {
            let opts = ListOptions {
                sort: Sort::Recent,
                limit: RECENT_PER_LIBRARY,
                ..Default::default()
            };
            let page = self.list_library_items(scope, library.id, &opts).await?;
            if !page.items.is_empty() {
                rows.push(LibraryRow {
                    library,
                    recent: page.items,
                    total: page.total,
                });
            }
        }

        let names: HashMap<i64, String> = rows
            .iter()
            .map(|r| (r.library.id, r.library.name.clone()))
            .collect();
        let mut slides: Vec<HeroSlide> = continue_watching
            .iter()
            .map(|entry| HeroSlide {
                kind: "continue",
                entry: entry.clone(),
                library_name: names.get(&entry.item.library_id).cloned(),
            })
            .collect();
        for row in &rows {
            for item in &row.recent {
                slides.push(HeroSlide {
                    kind: "new",
                    entry: WatchEntry {
                        item: item.clone(),
                        season: None,
                        show: None,
                    },
                    library_name: Some(row.library.name.clone()),
                });
            }
        }
        let hero = slides
            .into_iter()
            .filter(|s| {
                s.entry
                    .show
                    .as_ref()
                    .unwrap_or(&s.entry.item)
                    .has_image("backdrop")
            })
            .take(HERO_SLIDES)
            .collect();

        Ok(Dashboard {
            hero,
            rows,
            continue_watching,
        })
    }
}

/// Movies stopped part-way through, and per show either the latest-played episode (if stopped
/// part-way, or left unfinished within a minute) or the next unplayed one after it (specials
/// aside); latest first.
const CONTINUE_WATCHING: &str = "
WITH eps AS (
  SELECT e.id, s.parent_id AS show_id, s.season_number AS sn, e.episode_number AS en
  FROM items e JOIN items s ON s.id = e.parent_id
  WHERE e.type = 'episode' AND s.type = 'season'
),
latest AS (
  SELECT eps.*, ws.played, ws.position_ms, ws.last_played_at,
         row_number() OVER (PARTITION BY eps.show_id
                            ORDER BY ws.last_played_at DESC, eps.sn DESC, eps.en DESC) AS rn
  FROM eps JOIN watch_states ws ON ws.item_id = eps.id AND ws.user_id = ?1
  WHERE ws.last_played_at IS NOT NULL
),
resume AS (
  SELECT CASE
           WHEN l.position_ms > 0 OR NOT l.played THEN l.id
           WHEN l.played THEN (
             SELECT n.id FROM eps n
             LEFT JOIN watch_states nw ON nw.item_id = n.id AND nw.user_id = ?1
             WHERE n.show_id = l.show_id AND n.sn > 0 AND (n.sn, n.en) > (l.sn, l.en)
               AND NOT coalesce(nw.played, 0)
             ORDER BY n.sn, n.en LIMIT 1)
         END AS item_id,
         l.last_played_at AS at
  FROM latest l WHERE l.rn = 1
)
SELECT item_id FROM (
  SELECT item_id, at FROM resume WHERE item_id IS NOT NULL
  UNION ALL
  SELECT ws.item_id, ws.last_played_at FROM watch_states ws
  WHERE ws.user_id = ?1 AND ws.position_ms > 0 AND ws.item_id NOT IN (SELECT id FROM eps)
)
ORDER BY at DESC, item_id
LIMIT ?2
";

impl Media {
    async fn continue_ids(&self, user_id: i64, limit: i64) -> sqlx::Result<Vec<i64>> {
        let rows: Vec<(i64,)> = sqlx::query_as(CONTINUE_WATCHING)
            .bind(user_id)
            .bind(limit)
            .fetch_all(&self.db)
            .await?;
        Ok(rows.into_iter().map(|(id,)| id).collect())
    }

    /// The items with these ids, in this order (each once loaded).
    async fn items_by_ids(&self, user_id: i64, ids: &[i64]) -> sqlx::Result<Vec<Item>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let mut q = ItemQuery::new(user_id);
        let list = ids
            .iter()
            .map(|id| q.arg(*id))
            .collect::<Vec<_>>()
            .join(", ");
        q.filter(format!("i.id IN ({list})"));
        let mut by_id: HashMap<i64, Item> = q
            .all(&self.db)
            .await?
            .into_iter()
            .map(|i| (i.id, i))
            .collect();
        Ok(ids.iter().filter_map(|id| by_id.remove(id)).collect())
    }

    async fn entries_for(&self, user_id: i64, ids: &[i64]) -> sqlx::Result<Vec<WatchEntry>> {
        let mut entries = vec![];
        for item in self.items_by_ids(user_id, ids).await? {
            entries.push(self.entry(item, user_id).await?);
        }
        Ok(entries)
    }

    /// An item with the season and show above it (None for movies).
    async fn entry(&self, item: Item, user_id: i64) -> sqlx::Result<WatchEntry> {
        if item.item_type != ItemType::Episode {
            return Ok(WatchEntry {
                item,
                season: None,
                show: None,
            });
        }
        let season = match item.parent_id {
            Some(id) => self.item_for(id, user_id).await?,
            None => None,
        };
        let show = match season.as_ref().and_then(|s| s.parent_id) {
            Some(id) => self.item_for(id, user_id).await?,
            None => None,
        };
        Ok(WatchEntry { item, season, show })
    }

    /// An item as `user_id` sees it, or None.
    pub async fn item_for(&self, item_id: i64, user_id: i64) -> sqlx::Result<Option<Item>> {
        let mut q = ItemQuery::new(user_id);
        let id = q.arg(item_id);
        q.filter(format!("i.id = {id}"));
        q.one(&self.db).await
    }

    /// An item with its counts, metadata and the caller's watch state, or None.
    pub async fn get_item(&self, scope: &Scope, item_id: i64) -> ApiResult<Option<Item>> {
        Ok(self.item_for(item_id, scope.user_id()).await?)
    }

    /// The item's row as stored, nothing computed, or None.
    pub async fn item_row(&self, item_id: i64) -> sqlx::Result<Option<models::Item>> {
        sqlx::query_as("SELECT * FROM items WHERE id = ?")
            .bind(item_id)
            .fetch_optional(&self.db)
            .await
    }

    // ---- items ----

    /// A movie or episode with its parents and files, or None (also for shows and seasons).
    pub async fn get_watch_info(
        &self,
        scope: &Scope,
        item_id: i64,
    ) -> ApiResult<Option<WatchInfo>> {
        let user_id = scope.user_id();
        let Some(item) = self.item_for(item_id, user_id).await? else {
            return Ok(None);
        };
        if item.item_type.is_container() {
            return Ok(None);
        }
        let files = self.files_for_item(item.id).await?;
        let WatchEntry { item, season, show } = self.entry(item, user_id).await?;
        Ok(Some(WatchInfo {
            item,
            season,
            show,
            files,
        }))
    }

    /// A show with its seasons and one season's episodes, or None.
    ///
    /// `item_id` may be the show or one of its seasons. `season_id` picks the season to show; None
    /// means wherever the viewer is up to.
    pub async fn get_show_page(
        &self,
        scope: &Scope,
        item_id: i64,
        season_id: Option<i64>,
    ) -> ApiResult<Option<ShowPage>> {
        let db = &self.db;
        let user_id = scope.user_id();
        let (show, opened_season) = match self.item_for(item_id, user_id).await? {
            Some(show) if show.item_type == ItemType::Show => (Some(show), None),
            Some(season) if season.item_type == ItemType::Season => {
                let show = match season.parent_id {
                    Some(p) => self.item_for(p, user_id).await?,
                    None => None,
                };
                (show, Some(season.id))
            }
            _ => (None, None),
        };
        let Some(show) = show else { return Ok(None) };

        let mut q = ItemQuery::new(user_id);
        let p = q.arg(show.id);
        q.filter(format!("i.parent_id = {p}"))
            .order_by("i.season_number = 0 ASC")
            .order_by("i.season_number ASC")
            .order_by("i.id ASC");
        let seasons = q.all(db).await?;

        let up_next = self.next_up(&show, user_id).await?.map(|episode| UpNext {
            season: seasons
                .iter()
                .find(|s| Some(s.id) == episode.parent_id)
                .cloned(),
            episode,
        });

        let wanted = season_id.or(opened_season).or_else(|| {
            up_next
                .as_ref()
                .and_then(|u| u.season.as_ref().map(|s| s.id))
        });
        let season = seasons
            .iter()
            .find(|s| Some(s.id) == wanted)
            .or(seasons.first())
            .cloned();

        let episodes = match &season {
            None => vec![],
            Some(season) => {
                let mut q = ItemQuery::new(user_id);
                let p = q.arg(season.id);
                q.filter(format!("i.parent_id = {p}"))
                    .order_by("i.episode_number ASC")
                    .order_by("i.sort_title ASC")
                    .order_by("i.id ASC");
                q.all(db).await?
            }
        };

        Ok(Some(ShowPage {
            show,
            seasons,
            season,
            episodes,
            up_next,
        }))
    }
}

/// Where a show or season (?1) is picked up: the latest episode played, when it's stopped
/// part-way through or wasn't finished (left within a minute, so there's no position to resume
/// at), else the first unplayed one after it, else the first unplayed one. Episodes of seasons
/// numbered below ?3 aside: 1 leaves specials out, except for the specials season itself.
const NEXT_UP: &str = "
WITH eps AS (
  SELECT e.id, s.season_number AS sn, e.episode_number AS en,
         coalesce(ws.played, 0) AS played, coalesce(ws.position_ms, 0) AS position_ms,
         ws.last_played_at
  FROM items e JOIN items s ON s.id = e.parent_id
  LEFT JOIN watch_states ws ON ws.item_id = e.id AND ws.user_id = ?2
  WHERE e.type = 'episode' AND (s.parent_id = ?1 OR s.id = ?1)
),
latest AS (
  SELECT * FROM eps WHERE last_played_at IS NOT NULL
  ORDER BY last_played_at DESC, sn DESC, en DESC LIMIT 1
)
SELECT coalesce(
  (SELECT id FROM latest WHERE position_ms > 0 OR NOT played),
  (SELECT n.id FROM eps n, latest l
   WHERE l.played AND NOT n.played AND n.sn >= ?3 AND (n.sn, n.en) > (l.sn, l.en)
   ORDER BY n.sn, n.en LIMIT 1),
  (SELECT n.id FROM eps n WHERE NOT n.played AND n.sn >= ?3 ORDER BY n.sn, n.en LIMIT 1)
)
";

impl Media {
    async fn next_up(&self, show_or_season: &Item, user_id: i64) -> sqlx::Result<Option<Item>> {
        let min_season = if show_or_season.season_number == Some(0) {
            0
        } else {
            1
        };
        let (id,): (Option<i64>,) = sqlx::query_as(NEXT_UP)
            .bind(show_or_season.id)
            .bind(user_id)
            .bind(min_season)
            .fetch_one(&self.db)
            .await?;
        match id {
            Some(id) => self.item_for(id, user_id).await,
            None => Ok(None),
        }
    }

    /// An item with the items above it, outermost first (an episode's show, then its season), its
    /// cast and crew, and for a show or season the episode to play (see the next-up rules on
    /// [`Media::get_show_page`]); None when there's no such item.
    pub async fn get_item_detail(
        &self,
        scope: &Scope,
        item_id: i64,
    ) -> ApiResult<Option<ItemDetail>> {
        let user_id = scope.user_id();
        let Some(item) = self.item_for(item_id, user_id).await? else {
            return Ok(None);
        };
        let next_up = if item.item_type.is_container() {
            self.next_up(&item, user_id).await?
        } else {
            None
        };
        let mut ancestors = vec![];
        let mut parent_id = item.parent_id;
        while let Some(id) = parent_id {
            let Some(parent) = self.item_row(id).await? else {
                break;
            };
            parent_id = parent.parent_id;
            ancestors.insert(0, Item::from_row(&parent));
        }
        Ok(Some(ItemDetail {
            people: self.people(item.id).await?,
            item,
            ancestors,
            next_up,
        }))
    }

    /// An item's cast and crew, in billing order within each kind.
    pub async fn people(&self, item_id: i64) -> sqlx::Result<Vec<Person>> {
        let row: Option<(Json<Vec<Value>>,)> =
            sqlx::query_as("SELECT people FROM item_metadata WHERE item_id = ?")
                .bind(item_id)
                .fetch_optional(&self.db)
                .await?;
        Ok(row
            .map(|(Json(people),)| {
                people
                    .into_iter()
                    .filter_map(|p| serde_json::from_value(p).ok())
                    .collect()
            })
            .unwrap_or_default())
    }

    /// A page of a show's seasons or a season's episodes, in number order (specials first).
    /// Not found for no such item.
    pub async fn list_children(
        &self,
        scope: &Scope,
        item_id: i64,
        page: Page,
    ) -> ApiResult<ItemPage> {
        let user_id = scope.user_id();
        let item = self
            .item_for(item_id, user_id)
            .await?
            .ok_or_else(ApiError::not_found)?;
        let mut q = ItemQuery::new(user_id);
        let p = q.arg(item.id);
        q.filter(format!("i.parent_id = {p}"))
            .order_by("i.season_number ASC")
            .order_by("i.episode_number ASC")
            .order_by("i.sort_title ASC")
            .order_by("i.id ASC");
        Ok(q.page(&self.db, page.limit, page.offset).await?)
    }

    /// A page of every episode of a show or season, flat, in season then episode order (specials
    /// first). Not found for no such item, `no_episodes` for a movie or an episode.
    pub async fn list_episodes(
        &self,
        scope: &Scope,
        item_id: i64,
        page: Page,
    ) -> ApiResult<ItemPage> {
        let user_id = scope.user_id();
        let item = self
            .item_for(item_id, user_id)
            .await?
            .ok_or_else(ApiError::not_found)?;
        if !item.item_type.is_container() {
            return Err(ApiError::no_episodes());
        }
        let mut q = ItemQuery::new(user_id);
        q.join("JOIN items s ON s.id = i.parent_id");
        let p = q.arg(item.id);
        q.filter(format!(
            "i.type = 'episode' AND (s.parent_id = {p} OR s.id = {p})"
        ))
        .order_by("s.season_number ASC")
        .order_by("i.episode_number ASC")
        .order_by("i.id ASC");
        Ok(q.page(&self.db, page.limit, page.offset).await?)
    }

    /// The files behind a movie or episode, with their streams (subtitle files beside them
    /// included, as external streams), by path. Shows and seasons have none of their own. Not found
    /// for no such item.
    pub async fn list_files(&self, scope: &Scope, item_id: i64) -> ApiResult<Vec<MediaFile>> {
        let item = self
            .item_for(item_id, scope.user_id())
            .await?
            .ok_or_else(ApiError::not_found)?;
        let files = self.files_for_item(item.id).await?;
        Ok(self.with_sidecars(files).await?)
    }
}

/// The genres and years of a library's shows and movies, for filtering by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryFilters {
    /// Sorted, each once.
    pub genres: Vec<String>,
    /// Newest first, each once.
    pub years: Vec<i64>,
}

impl Media {
    pub async fn library_filters(&self, library_id: i64) -> ApiResult<LibraryFilters> {
        let genre_rows: Vec<(Json<Vec<String>>,)> = sqlx::query_as(
            "SELECT m.genres FROM items i JOIN item_metadata m ON m.item_id = i.id \
         WHERE i.library_id = ? AND i.parent_id IS NULL",
        )
        .bind(library_id)
        .fetch_all(&self.db)
        .await?;
        let mut genres: Vec<String> = genre_rows.into_iter().flat_map(|(g,)| g.0).collect();
        genres.sort();
        genres.dedup();
        let year_rows: Vec<(i64,)> = sqlx::query_as(
            "SELECT DISTINCT i.year FROM items i \
         WHERE i.library_id = ? AND i.parent_id IS NULL AND i.year IS NOT NULL \
         ORDER BY i.year DESC",
        )
        .bind(library_id)
        .fetch_all(&self.db)
        .await?;
        Ok(LibraryFilters {
            genres,
            years: year_rows.into_iter().map(|(y,)| y).collect(),
        })
    }

    /// A page of what to watch next, most recently played first (see [`Media::dashboard`]'s
    /// continue watching): movies stopped part-way through, and one episode per show.
    pub async fn continue_watching(&self, scope: &Scope, page: Page) -> ApiResult<ItemPage> {
        // The query has no offset of its own, and what follows the page only counts it.
        let all = self.continue_ids(scope.user_id(), -1).await?;
        let ids: Vec<i64> = all
            .iter()
            .skip(page.offset.max(0) as usize)
            .take(page.limit.max(0) as usize)
            .copied()
            .collect();
        Ok(ItemPage {
            items: self.items_by_ids(scope.user_id(), &ids).await?,
            total: all.len() as i64,
            limit: page.limit,
            offset: page.offset,
        })
    }

    /// A page of the movies and episodes the user played or started, most recently played first:
    /// one entry per item, at its last play.
    pub async fn watch_history(&self, scope: &Scope, page: Page) -> ApiResult<ItemPage> {
        let mut q = ItemQuery::new(scope.user_id());
        q.join("JOIN watch_states h ON h.item_id = i.id AND h.user_id = ?1")
            .filter("i.type IN ('movie', 'episode') AND h.last_played_at IS NOT NULL")
            .order_by("h.last_played_at DESC")
            .order_by("i.id ASC");
        Ok(q.page(&self.db, page.limit, page.offset).await?)
    }

    /// Puts a movie or show on the user's watchlist, or takes it off. Adding one that's on it
    /// keeps its place.
    pub async fn set_watchlisted(
        &self,
        scope: &Scope,
        item_id: i64,
        listed: bool,
    ) -> ApiResult<()> {
        let user_id = scope.user_id();
        let item = self
            .item_for(item_id, user_id)
            .await?
            .ok_or_else(ApiError::not_found)?;
        if !matches!(item.item_type, ItemType::Movie | ItemType::Show) {
            return Err(ApiError::wrong_item_type());
        }
        let sql = if listed {
            "INSERT INTO watchlist (user_id, item_id, added_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT DO NOTHING"
        } else {
            "DELETE FROM watchlist WHERE user_id = ?1 AND item_id = ?2"
        };
        let query = sqlx::query(sql).bind(user_id).bind(item.id);
        let query = if listed {
            query.bind(TsUsec::now())
        } else {
            query
        };
        query.execute(&self.db).await?;
        Ok(())
    }

    pub async fn is_watchlisted(&self, user_id: i64, item_id: i64) -> sqlx::Result<bool> {
        Ok(
            sqlx::query("SELECT 1 FROM watchlist WHERE user_id = ? AND item_id = ?")
                .bind(user_id)
                .bind(item_id)
                .fetch_optional(&self.db)
                .await?
                .is_some(),
        )
    }

    /// A page of the user's watchlist, newest addition first; a negative limit is all of it.
    pub async fn watchlist(&self, scope: &Scope, page: Page) -> ApiResult<ItemPage> {
        let mut q = ItemQuery::new(scope.user_id());
        q.join("JOIN watchlist wl ON wl.item_id = i.id AND wl.user_id = ?1")
            .order_by("wl.added_at DESC")
            .order_by("i.id DESC");
        Ok(q.page(&self.db, page.limit, page.offset).await?)
    }

    /// The episode after this one: the next in its season, else the first of the next numbered
    /// season. None when there is none, or for movies.
    pub async fn next_episode(&self, scope: &Scope, episode: &Item) -> ApiResult<Option<Item>> {
        if episode.item_type != ItemType::Episode {
            return Ok(None);
        }
        let db = &self.db;
        let user_id = scope.user_id();
        let Some(season) = (match episode.parent_id {
            Some(id) => self.item_row(id).await?,
            None => None,
        }) else {
            return Ok(None);
        };

        let mut q = ItemQuery::new(user_id);
        let s = q.arg(season.id);
        let n = q.arg(episode.episode_number.unwrap_or(0));
        q.filter(format!("i.parent_id = {s} AND i.episode_number > {n}"))
            .order_by("i.episode_number ASC")
            .order_by("i.id ASC");
        if let Some(next) = q.one(db).await? {
            return Ok(Some(next));
        }

        let Some(show_id) = season.parent_id else {
            return Ok(None);
        };
        let mut q = ItemQuery::new(user_id);
        q.join("JOIN items s ON s.id = i.parent_id");
        let show = q.arg(show_id);
        let sn = q.arg(season.season_number.unwrap_or(0));
        q.filter(format!(
            "s.parent_id = {show} AND s.season_number > {sn} AND s.season_number > 0"
        ))
        .order_by("s.season_number ASC")
        .order_by("i.episode_number ASC")
        .order_by("i.id ASC");
        Ok(q.one(db).await?)
    }

    /// Shows and movies in any library whose title contains `query`, ignoring case and accents
    /// ("amelie" finds "Amélie").
    pub async fn search(&self, scope: &Scope, query: &str, page: Page) -> ApiResult<ItemPage> {
        let pattern = format!("%{}%", like_escape(&query.trim().to_lowercase()));
        let folded = format!("%{}%", like_escape(&sort_titles::of(query)));
        let mut q = ItemQuery::new(scope.user_id());
        let p = q.text_arg(pattern);
        let f = q.text_arg(folded);
        q.filter(format!(
        "i.parent_id IS NULL AND (lower(i.title) LIKE {p} ESCAPE '!' OR i.sort_title LIKE {f} ESCAPE '!')"
    ));
        Sort::Title.apply(&mut q);
        Ok(q.page(&self.db, page.limit, page.offset).await?)
    }
}

/// '!' escapes LIKE's wildcards, so a search for "100%" means the text.
fn like_escape(text: &str) -> String {
    text.replace('!', "!!")
        .replace('%', "!%")
        .replace('_', "!_")
}

// ---- watch progress ----

const MARK_PLAYED: &str = "
WITH RECURSIVE tree(id) AS (
  SELECT ?2
  UNION ALL
  SELECT c.id FROM items c JOIN tree ON c.parent_id = tree.id
)
INSERT INTO watch_states (user_id, item_id, position_ms, played, play_count, last_played_at, updated_at)
SELECT ?1, i.id, 0, 1, 1, ?3, ?3
FROM items i JOIN tree t ON t.id = i.id
WHERE NOT EXISTS (SELECT 1 FROM items c WHERE c.parent_id = i.id)
ON CONFLICT (user_id, item_id) DO UPDATE SET
  play_count = play_count + 1 - played,
  played = 1,
  position_ms = 0,
  last_played_at = ?3,
  updated_at = ?3
";

const MARK_UNPLAYED: &str = "
WITH RECURSIVE tree(id) AS (
  SELECT ?2
  UNION ALL
  SELECT c.id FROM items c JOIN tree ON c.parent_id = tree.id
)
DELETE FROM watch_states WHERE user_id = ?1 AND item_id IN (SELECT id FROM tree)
";

/// Marks a movie or episode played (`true`) or forgets it was ever played (`false`). For a show
/// or season, every episode in it. Returns the item with its new watch state.
impl Media {
    pub async fn set_watched(&self, scope: &Scope, item_id: i64, watched: bool) -> ApiResult<Item> {
        let db = &self.db;
        let user_id = scope.user_id();
        if self.item_row(item_id).await?.is_none() {
            return Err(ApiError::not_found());
        }
        if watched {
            sqlx::query(MARK_PLAYED)
                .bind(user_id)
                .bind(item_id)
                .bind(Ts::now())
                .execute(db)
                .await?;
        } else {
            sqlx::query(MARK_UNPLAYED)
                .bind(user_id)
                .bind(item_id)
                .execute(db)
                .await?;
        }
        self.item_for(item_id, user_id)
            .await?
            .ok_or_else(ApiError::not_found)
    }
}

/// Under this, a position counts as not started.
const MIN_RESUME_MS: i64 = 60_000;
/// Past this share of the duration, an item counts as finished.
const PLAYED_FRACTION: f64 = 0.9;

/// One statement, so concurrent reports never upgrade a read lock to a write lock. A report past
/// the end of an item already finished and not restarted (played, at 0) isn't a new play.
const PROGRESS: &str = "
INSERT INTO watch_states (user_id, item_id, position_ms, played, play_count, last_played_at, updated_at)
VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?5)
ON CONFLICT (user_id, item_id) DO UPDATE SET
  play_count = play_count + CASE WHEN ?4 AND NOT (played AND position_ms = 0) THEN 1 ELSE 0 END,
  played = max(played, ?4),
  position_ms = ?3,
  last_played_at = ?5,
  updated_at = ?5
";

impl Media {
    /// Records where the player is. Players send this every 10-30 seconds while playing, and on
    /// pause and stop. Under a minute counts as not started; past 90% of the duration counts as
    /// finished (sets `played`, counts one play). An item whose duration isn't known is only
    /// finished by [`Media::set_watched`]. Shows and seasons aren't played themselves
    /// (`not_playable`). Returns the item with its new watch state.
    ///
    /// The caller tells the now-playing list too ([`crate::now_playing::NowPlaying::progress`]).
    pub async fn report_progress(
        &self,
        scope: &Scope,
        item_id: i64,
        position_ms: i64,
    ) -> ApiResult<Item> {
        let db = &self.db;
        let user_id = scope.user_id();
        let item = self
            .item_for(item_id, user_id)
            .await?
            .ok_or_else(ApiError::not_found)?;
        if item.item_type.is_container() {
            return Err(ApiError::not_playable());
        }
        let finished = matches!(item.duration_ms, Some(d) if d > 0 && position_ms as f64 >= d as f64 * PLAYED_FRACTION);
        let resume_at = if finished || position_ms < MIN_RESUME_MS {
            0
        } else {
            position_ms
        };
        sqlx::query(PROGRESS)
            .bind(user_id)
            .bind(item_id)
            .bind(resume_at)
            .bind(i64::from(finished))
            .bind(Ts::now())
            .execute(db)
            .await?;
        self.item_for(item_id, user_id)
            .await?
            .ok_or_else(ApiError::not_found)
    }

    // ---- files ----

    /// Where a media file is on disk, for direct play: not found when there's no such file, or its
    /// path isn't inside one of its library's roots any more.
    pub async fn file_path(&self, file_id: i64) -> ApiResult<PathBuf> {
        let file = self
            .load_file(file_id)
            .await?
            .ok_or_else(ApiError::not_found)?;
        let library = self
            .load_library(file.library_id)
            .await?
            .ok_or_else(ApiError::not_found)?;
        let path = expand(&file.path);
        let inside = library.roots.iter().any(|root| {
            let root = expand(&root.path);
            path != root && path.starts_with(&root)
        });
        if inside {
            Ok(path)
        } else {
            Err(ApiError::not_found())
        }
    }
}

/// Absolute (from the working directory), with `.` and `..` resolved; the filesystem is not
/// consulted, so symlinks stay as they are.
pub fn expand(path: &str) -> PathBuf {
    let p = Path::new(path);
    let p = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Subtitle stream `stream_index` of a media file, embedded or a subtitle file next to it (then
/// `sidecar` is that file).
impl Media {
    pub async fn subtitle_source(
        &self,
        file_id: i64,
        stream_index: i64,
    ) -> ApiResult<SubtitleSource> {
        let file = self
            .load_file(file_id)
            .await?
            .ok_or_else(ApiError::not_found)?;
        if let Some(stream) = file
            .streams
            .iter()
            .find(|s| s.stream_index == stream_index && s.stream_type == StreamType::Subtitle)
        {
            return Ok(SubtitleSource {
                stream: stream.clone(),
                file,
                sidecar: None,
            });
        }
        let sidecars: Vec<models::SubtitleFile> =
            sqlx::query_as("SELECT * FROM subtitle_files WHERE file_id = ? ORDER BY path")
                .bind(file.id)
                .fetch_all(&self.db)
                .await?;
        let found = numbered_sidecars(sidecars, &file)
            .into_iter()
            .find(|(stream, _)| stream.stream_index == stream_index);
        match found {
            Some((stream, sidecar)) => Ok(SubtitleSource {
                file,
                stream,
                sidecar: Some(sidecar),
            }),
            None => Err(ApiError::not_found()),
        }
    }

    /// Each file's sidecar subtitles, appended to its streams as external subtitle streams.
    pub async fn with_sidecars(&self, files: Vec<MediaFile>) -> sqlx::Result<Vec<MediaFile>> {
        let mut by_file: HashMap<i64, Vec<models::SubtitleFile>> = HashMap::new();
        for chunk in files.chunks(500) {
            let marks = vec!["?"; chunk.len()].join(", ");
            let sql = format!(
                "SELECT * FROM subtitle_files WHERE file_id IN ({marks}) ORDER BY file_id, path"
            );
            let mut query = sqlx::query_as::<_, models::SubtitleFile>(sqlx::AssertSqlSafe(sql));
            for file in chunk {
                query = query.bind(file.id);
            }
            for r in query.fetch_all(&self.db).await? {
                by_file.entry(r.file_id).or_default().push(r);
            }
        }
        Ok(files
            .into_iter()
            .map(|mut file| {
                let sidecars = by_file.remove(&file.id).unwrap_or_default();
                let external: Vec<MediaStream> = numbered_sidecars(sidecars, &file)
                    .into_iter()
                    .map(|(s, _)| s)
                    .collect();
                file.streams.extend(external);
                file
            })
            .collect())
    }
}

/// A file's sidecars (in path order) as external subtitle streams numbered after its own.
pub fn numbered_sidecars(
    sidecars: Vec<models::SubtitleFile>,
    file: &MediaFile,
) -> Vec<(MediaStream, models::SubtitleFile)> {
    let first = file
        .streams
        .iter()
        .map(|s| s.stream_index)
        .max()
        .unwrap_or(-1);
    sidecars
        .into_iter()
        .enumerate()
        .map(|(i, sidecar)| {
            let stream = MediaStream {
                stream_index: first + 1 + i as i64,
                stream_type: StreamType::Subtitle,
                codec: Some(sidecar.codec.clone()),
                language: sidecar.language.clone(),
                title: sidecar.title.clone(),
                default: sidecar.default,
                forced: sidecar.forced,
                external: true,
                ..Default::default()
            };
            (stream, sidecar)
        })
        .collect()
}

/// Changes one stream of a stored file (a subtitle's measured complexity, a PGS canvas size) and
/// saves the file's streams. A file or stream that isn't there is left alone.
impl Media {
    pub async fn save_stream(
        &self,
        file_id: i64,
        stream_index: i64,
        change: impl FnOnce(&mut MediaStream),
    ) -> sqlx::Result<()> {
        let Some(mut file) = self.load_file(file_id).await? else {
            return Ok(());
        };
        let Some(stream) = file
            .streams
            .iter_mut()
            .find(|s| s.stream_index == stream_index)
        else {
            return Ok(());
        };
        change(stream);
        sqlx::query("UPDATE media_files SET streams = ?, updated_at = ? WHERE id = ?")
            .bind(streams_json(&file.streams))
            .bind(Ts::now())
            .bind(file_id)
            .execute(&self.db)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
