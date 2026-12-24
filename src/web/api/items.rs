//! Items and their wire format, `library:read`:
//!
//! * `GET /libraries/{libraryId}/items` (`listLibraryItems`): a library's shows and movies,
//!   filtered and sorted before paging
//! * `GET /items/{itemId}` (`getItem`): an `ItemDetail`
//! * `GET /items/{itemId}/children`, `.../episodes`, `.../files`
//! * `GET /search/{query}` (`search`)
//!
//! [`item_json`] and [`page_json`] are the one place that knows the wire format for items; the
//! other handlers (watch, lists, me, now playing) render items with them.
//!

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiResult, OrNotFound};
use crate::media::{
    Item, ItemDetail, ItemPage, ListOptions, Media, MediaFile, MediaStream, Person, Rating, Sort,
    WatchFilter, WatchState,
};
use crate::state::AppState;
use crate::validation::FieldErrors;
use crate::web::auth::Auth;
use crate::web::extract::Query;
use crate::web::params::{self, PageQuery};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/libraries/{libraryId}/items", get(index))
        .route("/search/{query}", get(search))
        .route("/items/{itemId}", get(show))
        .route("/items/{itemId}/children", get(children))
        .route("/items/{itemId}/episodes", get(episodes))
        .route("/items/{itemId}/files", get(files))
}

async fn index(
    State(media): State<Media>,
    auth: Auth,
    Path(library_id): Path<String>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<Value>> {
    auth.require("library:read")?;
    let opts = query.options()?;
    let id = params::id(&library_id)?;
    let library = media.load_library(id).await?.or_not_found()?;
    let page = media.list_library_items(&auth, library.id, &opts).await?;
    Ok(Json(page_json(&page)))
}

async fn show(
    State(media): State<Media>,
    auth: Auth,
    Path(item_id): Path<String>,
) -> ApiResult<Json<Value>> {
    auth.require("library:read")?;
    let id = params::id(&item_id)?;
    let detail = media.get_item_detail(&auth, id).await?.or_not_found()?;
    Ok(Json(detail_json(&detail)))
}

async fn children(
    State(media): State<Media>,
    auth: Auth,
    Path(item_id): Path<String>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    auth.require("library:read")?;
    let id = params::id(&item_id)?;
    let page = page.page()?;
    Ok(Json(page_json(
        &media.list_children(&auth, id, page).await?,
    )))
}

async fn episodes(
    State(media): State<Media>,
    auth: Auth,
    Path(item_id): Path<String>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    auth.require("library:read")?;
    let id = params::id(&item_id)?;
    let page = page.page()?;
    Ok(Json(page_json(
        &media.list_episodes(&auth, id, page).await?,
    )))
}

async fn files(
    State(media): State<Media>,
    auth: Auth,
    Path(item_id): Path<String>,
) -> ApiResult<Json<Value>> {
    auth.require("library:read")?;
    let id = params::id(&item_id)?;
    let files = media.list_files(&auth, id).await?;
    Ok(Json(Value::Array(files.iter().map(file_json).collect())))
}

async fn search(
    State(media): State<Media>,
    auth: Auth,
    Path(query): Path<String>,
    Query(page): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    auth.require("library:read")?;
    let page = page.page()?;
    Ok(Json(page_json(&media.search(&auth, &query, page).await?)))
}

/// The query of `listLibraryItems`.
#[derive(Default, Deserialize)]
struct ListQuery {
    limit: Option<String>,
    offset: Option<String>,
    #[serde(default)]
    sort: Sort,
    #[serde(default)]
    watch: WatchFilter,
    genre: Option<String>,
    year: Option<i64>,
}

impl ListQuery {
    fn options(self) -> Result<ListOptions, FieldErrors> {
        let page = PageQuery {
            limit: self.limit,
            offset: self.offset,
        }
        .page();
        let mut errors = page.as_ref().err().cloned().unwrap_or_default();
        errors.check(
            self.year.is_none_or(|y| (1..=9999).contains(&y)),
            "year",
            "must be between 1 and 9999",
        );
        errors.check(
            self.genre.as_ref().is_none_or(|g| g.chars().count() <= 200),
            "genre",
            "is too long (at most 200 characters)",
        );
        errors.into_result()?;
        let page = page?;
        Ok(ListOptions {
            limit: page.limit,
            offset: page.offset,
            sort: self.sort,
            watch: self.watch,
            genre: self.genre.filter(|g| !g.is_empty()),
            year: self.year,
        })
    }
}

// -- views --

/// An `ItemPage`.
pub fn page_json(page: &ItemPage) -> Value {
    json!({
        "items": page.items.iter().map(item_json).collect::<Vec<_>>(),
        "total": page.total,
        "limit": page.limit,
        "offset": page.offset,
    })
}

/// An `ItemDetail`: the item, the items above it, its cast and crew, for a show or season what
/// to play, and for an episode the one after it.
pub fn detail_json(detail: &ItemDetail) -> Value {
    let mut out = item_json(&detail.item);
    let map = out.as_object_mut().expect("an object");
    map.insert(
        "ancestors".into(),
        detail
            .ancestors
            .iter()
            .map(|a| {
                json!({
                    "id": a.id,
                    "type": a.item_type.as_str(),
                    "title": a.title,
                    "seasonNumber": a.season_number,
                })
            })
            .collect(),
    );
    map.insert(
        "people".into(),
        detail.people.iter().map(person_json).collect(),
    );
    map.insert(
        "nextUp".into(),
        detail
            .next_up
            .as_ref()
            .map(item_json)
            .unwrap_or(Value::Null),
    );
    map.insert(
        "nextEpisode".into(),
        detail
            .next_episode
            .as_ref()
            .map(item_json)
            .unwrap_or(Value::Null),
    );
    out
}

/// A `Person`; its headshot is at its position in `people` (getPersonImage).
fn person_json(p: &Person) -> Value {
    json!({
        "name": p.name,
        "kind": p.kind,
        "role": p.role,
        "tmdbId": p.tmdb_id,
        "hasImage": p.image.is_some(),
    })
}

/// A `Rating`: its source in lower camel case (`rotten_tomatoes` is `rottenTomatoes`).
fn rating_json(r: &Rating) -> Value {
    json!({
        "source": lower_camel(&r.source),
        "value": r.value,
        "votes": r.votes,
    })
}

/// `snake_case` to `camelCase`.
fn lower_camel(s: &str) -> String {
    let mut out = String::new();
    for (i, part) in s.split('_').filter(|p| !p.is_empty()).enumerate() {
        if i == 0 {
            let mut chars = part.chars();
            if let Some(c) = chars.next() {
                out.extend(c.to_lowercase());
                out.push_str(chars.as_str());
            }
        } else {
            let mut chars = part.chars();
            if let Some(c) = chars.next() {
                out.extend(c.to_uppercase());
                out.push_str(chars.as_str());
            }
        }
    }
    out
}

/// A `WatchState`. The spec requires `watch` on every item, so "not loaded" renders as "never
/// watched" rather than null.
pub fn watch_json(watch: Option<&WatchState>) -> Value {
    let default = WatchState::default();
    let w = watch.unwrap_or(&default);
    json!({
        "positionMs": w.position_ms,
        "played": w.played,
        "playCount": w.play_count,
        "lastPlayedAt": w.last_played_at,
        "unplayedCount": w.unplayed_count,
    })
}

/// One `Item`.
pub fn item_json(item: &Item) -> Value {
    let mut images = item.images.clone();
    images.sort();
    json!({
        "id": item.id,
        "libraryId": item.library_id,
        "parentId": item.parent_id,
        "type": item.item_type.as_str(),
        "title": item.title,
        "sortTitle": item.sort_title,
        "year": item.year,
        "seasonNumber": item.season_number,
        "episodeNumber": item.episode_number,
        "imdbId": item.imdb_id,
        "tmdbId": item.tmdb_id,
        "tvdbId": item.tvdb_id,
        "addedAt": item.added_at,
        "updatedAt": item.updated_at,
        "contentUpdatedAt": item.content_updated_at,
        "childCount": item.child_count,
        "episodeCount": item.episode_count,
        "durationMs": item.duration_ms,
        "images": images,
        "overview": item.overview,
        "genres": item.genres,
        "rating": item.rating,
        "airDate": item.air_date.map(|d| d.format("%Y-%m-%d").to_string()),
        "network": item.network,
        "contentRating": item.content_rating,
        "originalTitle": item.original_title,
        "status": item.status,
        "trailerUrl": item.trailer_url,
        "ratings": item.ratings.iter().map(rating_json).collect::<Vec<_>>(),
        "watch": watch_json(item.watch.as_ref()),
        "watchlisted": item.watchlisted,
    })
}

/// A `MediaFile` with its streams.
pub fn file_json(file: &MediaFile) -> Value {
    json!({
        "id": file.id,
        "libraryId": file.library_id,
        "path": file.path,
        "sizeBytes": file.size_bytes,
        "mtime": file.mtime,
        "container": file.container,
        "durationMs": file.duration_ms,
        "bitRate": file.bit_rate,
        "probeError": file.probe_error,
        "probedAt": file.probed_at,
        "addedAt": file.added_at,
        "updatedAt": file.updated_at,
        "streams": file.streams.iter().map(stream_json).collect::<Vec<_>>(),
    })
}

fn stream_json(s: &MediaStream) -> Value {
    json!({
        "streamIndex": s.stream_index,
        "type": s.stream_type.as_str(),
        "codec": s.codec,
        "profile": s.profile,
        "language": s.language,
        "title": s.title,
        "isDefault": s.default,
        "isForced": s.forced,
        "isAttachedPic": s.attached_pic,
        "bitRate": s.bit_rate,
        "width": s.width,
        "height": s.height,
        "frameRate": s.frame_rate,
        "dynamicRange": s.dynamic_range.map(|d| d.as_str().to_uppercase()),
        "bitDepth": s.bit_depth,
        "channels": s.channels,
        "channelLayout": s.channel_layout,
        "sampleRate": s.sample_rate,
        "level": s.level,
        "fieldOrder": s.field_order.map(|f| f.as_str()),
        "isExternal": s.external,
        "complexity": s.complexity.map(|c| c.as_str()),
    })
}

#[cfg(test)]
pub(crate) mod openapi_check;
#[cfg(test)]
mod tests;
