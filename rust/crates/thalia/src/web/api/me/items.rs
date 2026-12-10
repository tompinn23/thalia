//! `/me/continue` and `/me/history` as `ItemPage`s: Thalia.Media.continue_watching/2 and
//! watch_history/2, items loaded as Thalia.Media.ItemQuery does (counts, duration, metadata
//! merged over the row, the user's watch state rolled up for shows and seasons), and rendered as
//! ThaliaWeb.API.ItemJSON does.
//!
//! A private copy, written before the media core's item queries existed: dedupe onto those
//! (media::continue_watching, media::watch_history, the shared ItemJSON) once they land.

use serde_json::{Value, json};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;
use sqlx::types::Json;

use crate::db::{Pool, Ts};
use crate::web::params::Page;

// The user is ?1 throughout.
const SELECT: &str = r#"
SELECT i.id, i.library_id, i.parent_id, i.type, i.title, i.sort_title, i.year,
       i.season_number, i.episode_number, i.imdb_id, i.tmdb_id, i.tvdb_id,
       i.added_at, i.updated_at, i.content_updated_at,
       m.item_id AS m_item_id, m.title AS m_title, m.overview AS m_overview,
       m.genres AS m_genres, CAST(m.rating AS REAL) AS m_rating, m.air_date AS m_air_date,
       m.network AS m_network, m.imdb_id AS m_imdb_id, m.tmdb_id AS m_tmdb_id,
       m.tvdb_id AS m_tvdb_id, m.content_rating AS m_content_rating,
       m.original_title AS m_original_title, m.status AS m_status,
       m.trailer_url AS m_trailer_url, m.ratings AS m_ratings, m.images AS m_images,
       (SELECT count(*) FROM items c WHERE c.parent_id = i.id) AS child_count,
       CASE i.type
         WHEN 'show' THEN (SELECT count(*) FROM items s JOIN items e ON e.parent_id = s.id WHERE s.parent_id = i.id)
         WHEN 'season' THEN (SELECT count(*) FROM items e WHERE e.parent_id = i.id)
       END AS episode_count,
       (SELECT max(f.duration_ms) FROM item_files l JOIN media_files f ON f.id = l.file_id WHERE l.item_id = i.id) AS duration_ms,
       coalesce(w.position_ms, 0) AS position_ms,
       coalesce(w.played, 0) AS played,
       coalesce(w.play_count, 0) AS play_count,
       w.last_played_at AS last_played_at,
       (SELECT count(*) FROM items e
         JOIN watch_states ws ON ws.item_id = e.id AND ws.user_id = ?1 AND ws.played
         WHERE e.type = 'episode'
           AND (e.parent_id = i.id OR e.parent_id IN (SELECT s.id FROM items s WHERE s.parent_id = i.id))) AS episodes_played,
       (SELECT coalesce(sum(ws.play_count), 0) FROM items e
         JOIN watch_states ws ON ws.item_id = e.id AND ws.user_id = ?1
         WHERE e.type = 'episode'
           AND (e.parent_id = i.id OR e.parent_id IN (SELECT s.id FROM items s WHERE s.parent_id = i.id))) AS episodes_play_count,
       (SELECT max(ws.last_played_at) FROM items e
         JOIN watch_states ws ON ws.item_id = e.id AND ws.user_id = ?1
         WHERE e.type = 'episode'
           AND (e.parent_id = i.id OR e.parent_id IN (SELECT s.id FROM items s WHERE s.parent_id = i.id))) AS episodes_last_played_at
FROM items i
LEFT JOIN item_metadata m ON m.item_id = i.id
LEFT JOIN watch_states w ON w.item_id = i.id AND w.user_id = ?1
"#;

// Movies stopped part-way through, and per show either the latest-played episode (if stopped
// part-way, or left unfinished) or the next unplayed one after it (specials aside); latest
// first. ?2 is the limit (-1: all).
const CONTINUE_WATCHING: &str = r#"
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
"#;

/// An `ItemPage`.
fn item_page(items: Vec<Value>, total: i64, page: Page) -> Value {
    json!({"items": items, "total": total, "limit": page.limit, "offset": page.offset})
}

pub async fn continue_watching(db: &Pool, user_id: i64, page: Page) -> sqlx::Result<Value> {
    // The query has no offset of its own, and what follows the page only counts it.
    let all: Vec<(i64,)> = sqlx::query_as(CONTINUE_WATCHING)
        .bind(user_id)
        .bind(-1)
        .fetch_all(db)
        .await?;
    let ids: Vec<i64> = all
        .iter()
        .skip(page.offset as usize)
        .take(page.limit as usize)
        .map(|(id,)| *id)
        .collect();
    let mut items = Vec::with_capacity(ids.len());
    if !ids.is_empty() {
        // Numbered like ?1: sqlx counts bare `?`s apart from numbered ones.
        let placeholders = (2..ids.len() + 2)
            .map(|n| format!("?{n}"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!("{SELECT} WHERE i.id IN ({placeholders})");
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(user_id);
        for id in &ids {
            q = q.bind(id);
        }
        let rows = q.fetch_all(db).await?;
        for id in &ids {
            if let Some(row) = rows.iter().find(|r| r.get::<i64, _>("id") == *id) {
                items.push(item_json(row));
            }
        }
    }
    Ok(item_page(items, all.len() as i64, page))
}

pub async fn watch_history(db: &Pool, user_id: i64, page: Page) -> sqlx::Result<Value> {
    let filter = "JOIN watch_states h ON h.item_id = i.id AND h.user_id = ?1 \
                  WHERE i.type IN ('movie', 'episode') AND h.last_played_at IS NOT NULL";
    let sql =
        format!("{SELECT} {filter} ORDER BY h.last_played_at DESC, i.id ASC LIMIT ?2 OFFSET ?3");
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(user_id)
        .bind(page.limit)
        .bind(page.offset)
        .fetch_all(db)
        .await?;
    let count_sql = format!("SELECT count(*) FROM items i {filter}");
    let (total,): (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(count_sql))
        .bind(user_id)
        .fetch_one(db)
        .await?;
    Ok(item_page(rows.iter().map(item_json).collect(), total, page))
}

fn rating_json(rating: &Value) -> Value {
    // Phoenix.Naming.camelize(:lower): rotten_tomatoes is rottenTomatoes.
    let source = rating.get("source").and_then(Value::as_str).map(|s| {
        let mut out = String::new();
        let mut upper = false;
        for c in s.chars() {
            if c == '_' {
                upper = true;
            } else if upper {
                out.extend(c.to_uppercase());
                upper = false;
            } else {
                out.push(c);
            }
        }
        out
    });
    let value = rating.get("value").and_then(Value::as_f64);
    json!({
        "source": source,
        "value": value,
        "votes": rating.get("votes").cloned().unwrap_or(Value::Null),
    })
}

const IMAGE_KINDS: &[&str] = &["backdrop", "banner", "logo", "poster", "thumb"];

/// One `Item` (ItemJSON.data/1) from a row of [`SELECT`].
fn item_json(row: &SqliteRow) -> Value {
    let item_type: String = row.get("type");
    let has_metadata = row.get::<Option<i64>, _>("m_item_id").is_some();
    let m_str = |col: &str| -> Option<String> { row.get::<Option<String>, _>(col) };
    let own = |col: &str| -> Option<String> { row.get::<Option<String>, _>(col) };
    let air_date: Option<chrono::NaiveDate> = row.get("m_air_date");

    let mut title: String = row.get("title");
    let mut year: Option<i64> = row.get("year");
    let mut imdb_id = own("imdb_id");
    let mut tmdb_id = own("tmdb_id");
    let mut tvdb_id = own("tvdb_id");
    let mut genres: Vec<String> = vec![];
    let mut ratings: Vec<Value> = vec![];
    let mut images: Vec<&str> = vec![];
    if has_metadata {
        if let Some(t) = m_str("m_title") {
            title = t;
        }
        year = year.or_else(|| air_date.map(|d| i64::from(chrono::Datelike::year(&d))));
        imdb_id = imdb_id.or_else(|| m_str("m_imdb_id"));
        tmdb_id = tmdb_id.or_else(|| m_str("m_tmdb_id"));
        tvdb_id = tvdb_id.or_else(|| m_str("m_tvdb_id"));
        genres = row
            .get::<Option<Json<Vec<String>>>, _>("m_genres")
            .map(|j| j.0)
            .unwrap_or_default();
        ratings = row
            .get::<Option<Json<Vec<Value>>>, _>("m_ratings")
            .map(|j| j.0.iter().map(rating_json).collect())
            .unwrap_or_default();
        let kinds = row
            .get::<Option<Json<Value>>, _>("m_images")
            .map(|j| j.0)
            .unwrap_or(Value::Null);
        if let Value::Object(map) = kinds {
            images = IMAGE_KINDS
                .iter()
                .copied()
                .filter(|k| map.contains_key(*k))
                .collect();
        }
    }

    let episode_count: Option<i64> = row.get("episode_count");
    let watch = if item_type == "show" || item_type == "season" {
        let episodes = episode_count.unwrap_or(0);
        let played: i64 = row.get("episodes_played");
        json!({
            "positionMs": 0,
            "played": episodes > 0 && played == episodes,
            "playCount": row.get::<i64, _>("episodes_play_count"),
            "lastPlayedAt": row.get::<Option<Ts>, _>("episodes_last_played_at"),
            "unplayedCount": episodes - played,
        })
    } else {
        json!({
            "positionMs": row.get::<i64, _>("position_ms"),
            "played": row.get::<bool, _>("played"),
            "playCount": row.get::<i64, _>("play_count"),
            "lastPlayedAt": row.get::<Option<Ts>, _>("last_played_at"),
            "unplayedCount": null,
        })
    };

    json!({
        "id": row.get::<i64, _>("id"),
        "libraryId": row.get::<i64, _>("library_id"),
        "parentId": row.get::<Option<i64>, _>("parent_id"),
        "type": item_type,
        "title": title,
        "sortTitle": row.get::<String, _>("sort_title"),
        "year": year,
        "seasonNumber": row.get::<Option<i64>, _>("season_number"),
        "episodeNumber": row.get::<Option<i64>, _>("episode_number"),
        "imdbId": imdb_id,
        "tmdbId": tmdb_id,
        "tvdbId": tvdb_id,
        "addedAt": row.get::<Ts, _>("added_at"),
        "updatedAt": row.get::<Ts, _>("updated_at"),
        "contentUpdatedAt": row.get::<Option<Ts>, _>("content_updated_at"),
        "childCount": row.get::<i64, _>("child_count"),
        "episodeCount": episode_count,
        "durationMs": row.get::<Option<i64>, _>("duration_ms"),
        "images": images,
        "overview": m_str("m_overview"),
        "genres": genres,
        "rating": row.get::<Option<f64>, _>("m_rating"),
        "airDate": air_date.map(|d| d.to_string()),
        "network": m_str("m_network"),
        "contentRating": m_str("m_content_rating"),
        "originalTitle": m_str("m_original_title"),
        "status": m_str("m_status"),
        "trailerUrl": m_str("m_trailer_url"),
        "ratings": ratings,
        "watch": watch,
    })
}
