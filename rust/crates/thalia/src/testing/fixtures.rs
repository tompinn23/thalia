//! Test libraries with items (test/support/fixtures/media_fixtures.ex), built straight into the
//! tables the way a scan leaves them: a media file row per path, and the movies, shows, seasons
//! and episodes the scanner would organize them into. Paths are named the usual way:
//! `Show/Season 01/Show - S01E02 - Title.mkv`, `Show/Specials/Show - S00E01 - Title.mkv`,
//! `Title (Year)/Title (Year).mkv`.

use std::collections::HashMap;

use regex::Regex;

use crate::media::sort_titles;
use crate::db::Ts;
use crate::db::models;
use crate::state::AppState;

/// A library of `library_type` ("movies"/"shows") rooted at `root`, holding a file for each of
/// `paths` (relative to the root). Files play for `duration_ms`. Named "<type> <root>".
pub async fn library_fixture(
    state: &AppState,
    library_type: &str,
    root: &str,
    paths: &[&str],
    duration_ms: i64,
) -> models::Library {
    let db = state.db();
    let now = Ts::now();
    let library: models::Library = sqlx::query_as(
        "INSERT INTO libraries (name, type, auto_trickplay, inserted_at, updated_at) \
         VALUES (?, ?, 0, ?, ?) RETURNING *",
    )
    .bind(format!("{library_type} {root}"))
    .bind(library_type)
    .bind(now)
    .bind(now)
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO library_roots (library_id, path, inserted_at) VALUES (?, ?, ?)")
        .bind(library.id)
        .bind(root)
        .bind(now)
        .execute(db)
        .await
        .unwrap();

    let episode = Regex::new(r"^(.+?) - S(\d+)E(\d+) - (.+)\.\w+$").unwrap();
    let movie = Regex::new(r"^(.+?) \((\d{4})\)$").unwrap();
    let mut shows: HashMap<String, i64> = HashMap::new();
    let mut seasons: HashMap<(i64, i64), i64> = HashMap::new();

    for path in paths {
        let file_id = file(state, library.id, &format!("{root}/{path}"), duration_ms).await;
        let parts: Vec<&str> = path.split('/').collect();
        let name = parts.last().unwrap();
        let item_id = if let Some(c) = episode.captures(name) {
            let show_name = parts[0].to_string();
            let sn: i64 = c[2].parse().unwrap();
            let en: i64 = c[3].parse().unwrap();
            let show_key = format!("show:{}", sort_titles::of(&show_name).replace(' ', ""));
            let show_id = match shows.get(&show_name) {
                Some(id) => *id,
                None => {
                    let id = item(
                        state,
                        library.id,
                        None,
                        &show_key,
                        "show",
                        &show_name,
                        &sort_titles::of(&show_name),
                        (None, None),
                    )
                    .await;
                    shows.insert(show_name.clone(), id);
                    id
                }
            };
            let season_id = match seasons.get(&(show_id, sn)) {
                Some(id) => *id,
                None => {
                    let title = if sn == 0 {
                        "Specials".to_string()
                    } else {
                        format!("Season {sn}")
                    };
                    let id = item(
                        state,
                        library.id,
                        Some(show_id),
                        &format!("{show_key}/season:{sn}"),
                        "season",
                        &title,
                        &sort_titles::number(sn),
                        (Some(sn), None),
                    )
                    .await;
                    seasons.insert((show_id, sn), id);
                    id
                }
            };
            item(
                state,
                library.id,
                Some(season_id),
                &format!("{show_key}/season:{sn}/episode:{en}"),
                "episode",
                &c[4],
                &sort_titles::number(en),
                (Some(sn), Some(en)),
            )
            .await
        } else {
            let folder = parts[0];
            let (title, year) = match movie.captures(folder) {
                Some(c) => (c[1].to_string(), Some(c[2].parse::<i64>().unwrap())),
                None => (folder.to_string(), None),
            };
            let id = item(
                state,
                library.id,
                None,
                &format!("movie:{}", sort_titles::of(&title).replace(' ', "")),
                "movie",
                &title,
                &sort_titles::of(&title),
                (None, None),
            )
            .await;
            if let Some(y) = year {
                sqlx::query("UPDATE items SET year = ? WHERE id = ?")
                    .bind(y)
                    .bind(id)
                    .execute(db)
                    .await
                    .unwrap();
            }
            id
        };
        sqlx::query("INSERT INTO item_files (item_id, file_id) VALUES (?, ?)")
            .bind(item_id)
            .bind(file_id)
            .execute(db)
            .await
            .unwrap();
    }
    library
}

/// A probed media file row (no streams).
pub async fn file(state: &AppState, library_id: i64, path: &str, duration_ms: i64) -> i64 {
    let now = Ts::now();
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO media_files (library_id, path, size_bytes, mtime, duration_ms, probed_at, \
         streams, chapters, added_at, updated_at) VALUES (?, ?, 1, ?, ?, ?, '[]', '[]', ?, ?) RETURNING id",
    )
    .bind(library_id)
    .bind(path)
    .bind(now)
    .bind(duration_ms)
    .bind(now)
    .bind(now)
    .bind(now)
    .fetch_one(state.db())
    .await
    .unwrap();
    id
}

#[allow(clippy::too_many_arguments)]
async fn item(
    state: &AppState,
    library_id: i64,
    parent_id: Option<i64>,
    key: &str,
    item_type: &str,
    title: &str,
    sort_title: &str,
    (season, episode): (Option<i64>, Option<i64>),
) -> i64 {
    let now = Ts::now();
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO items (library_id, parent_id, key, type, title, sort_title, season_number, \
         episode_number, content_updated_at, added_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(library_id)
    .bind(parent_id)
    .bind(key)
    .bind(item_type)
    .bind(title)
    .bind(sort_title)
    .bind(season)
    .bind(episode)
    .bind(now)
    .bind(now)
    .bind(now)
    .fetch_one(state.db())
    .await
    .unwrap();
    id
}

/// An item's id by type and title (`Repo.get_by!(Item, type: .., title: ..)`).
pub async fn item_id(state: &AppState, item_type: &str, title: &str) -> i64 {
    let (id,): (i64,) = sqlx::query_as("SELECT id FROM items WHERE type = ? AND title = ?")
        .bind(item_type)
        .bind(title)
        .fetch_one(state.db())
        .await
        .unwrap();
    id
}
