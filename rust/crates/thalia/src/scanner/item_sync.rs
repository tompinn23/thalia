//! Port of lib/thalia/scanner/item_sync.ex: writes an `organize::Plan` to a library's `items`
//! and `item_files`, so the database ends up holding exactly the plan.
//!
//! Items are matched to stored rows by `key`: new keys are inserted, changed items are updated,
//! unchanged ones aren't written (their `updated_at` stays), and stored items whose key is no
//! longer planned are deleted, their children and links with them. Links are diffed the same
//! way. It all happens in one transaction, so a failure leaves the library as it was.
//!
//! Last, every item's `added_at` and `content_updated_at` are set from the files linked to it or
//! anything below it: when the first was added, and when the newest was written (a modification
//! time in the future counts as when the scan saw it).

use std::collections::{HashMap, HashSet};

use crate::db::Ts;
use crate::db::models::Item;
use crate::media::ItemType;
use crate::scanner::organize::{ItemNode, Plan};
use crate::state::AppState;

/// What a sync changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub created: usize,
    pub updated: usize,
    pub removed: usize,
    pub links_added: usize,
    pub links_removed: usize,
}

/// Parents are saved before their children, which need the parent's id.
fn depth(t: ItemType) -> u8 {
    match t {
        ItemType::Show | ItemType::Movie => 0,
        ItemType::Season => 1,
        ItemType::Episode => 2,
    }
}

const ROLL_UP_FILE_TIMES: &str = "
WITH RECURSIVE sub(top_id, id) AS (
  SELECT id, id FROM items WHERE library_id = ?1
  UNION ALL
  SELECT sub.top_id, c.id FROM items c JOIN sub ON c.parent_id = sub.id
),
times AS (
  SELECT sub.top_id, min(f.added_at) AS added, max(min(f.mtime, f.updated_at)) AS updated
  FROM sub
  JOIN item_files l ON l.item_id = sub.id
  JOIN media_files f ON f.id = l.file_id
  GROUP BY sub.top_id
)
UPDATE items SET added_at = times.added, content_updated_at = times.updated
FROM times
WHERE items.id = times.top_id
  AND (items.added_at IS NOT times.added OR items.content_updated_at IS NOT times.updated)
";

/// Makes the library's items and links match `plan`. Errors, and rolls everything back, if a
/// write fails.
pub async fn sync(state: &AppState, library_id: i64, plan: &Plan) -> anyhow::Result<Counts> {
    let mut tx = state.db().begin().await?;

    let stored: Vec<Item> = sqlx::query_as("SELECT * FROM items WHERE library_id = ?")
        .bind(library_id)
        .fetch_all(&mut *tx)
        .await?;
    let existing: HashMap<String, Item> =
        stored.into_iter().map(|i| (i.key.clone(), i)).collect();

    let mut nodes: Vec<&ItemNode> = plan.nodes.values().collect();
    nodes.sort_by(|a, b| {
        (depth(a.item_type), &a.key).cmp(&(depth(b.item_type), &b.key))
    });

    let mut counts = Counts::default();
    let mut ids: HashMap<String, i64> = HashMap::new();
    for node in nodes {
        let parent_id = match &node.parent_key {
            None => None,
            Some(key) => Some(
                *ids.get(key)
                    .ok_or_else(|| anyhow::anyhow!("parent {key} not saved"))?,
            ),
        };
        let id = match existing.get(&node.key) {
            None => {
                // The file-time roll-up replaces this at the end of the sync.
                let now = Ts::now();
                let (id,): (i64,) = sqlx::query_as(
                    "INSERT INTO items (library_id, parent_id, key, type, title, sort_title, year, \
                     season_number, episode_number, imdb_id, tmdb_id, tvdb_id, content_updated_at, \
                     added_at, updated_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
                )
                .bind(library_id)
                .bind(parent_id)
                .bind(&node.key)
                .bind(node.item_type.as_str())
                .bind(&node.title)
                .bind(&node.sort_title)
                .bind(node.year)
                .bind(node.season_number)
                .bind(node.episode_number)
                .bind(&node.imdb_id)
                .bind(&node.tmdb_id)
                .bind(&node.tvdb_id)
                .bind(now)
                .bind(now)
                .bind(now)
                .fetch_one(&mut *tx)
                .await?;
                counts.created += 1;
                id
            }
            Some(item) => {
                let unchanged = item.parent_id == parent_id
                    && item.item_type == node.item_type.as_str()
                    && item.title == node.title
                    && item.sort_title == node.sort_title
                    && item.year == node.year
                    && item.season_number == node.season_number
                    && item.episode_number == node.episode_number
                    && item.imdb_id == node.imdb_id
                    && item.tmdb_id == node.tmdb_id
                    && item.tvdb_id == node.tvdb_id;
                if !unchanged {
                    sqlx::query(
                        "UPDATE items SET parent_id = ?, type = ?, title = ?, sort_title = ?, \
                         year = ?, season_number = ?, episode_number = ?, imdb_id = ?, tmdb_id = ?, \
                         tvdb_id = ?, updated_at = ? WHERE id = ?",
                    )
                    .bind(parent_id)
                    .bind(node.item_type.as_str())
                    .bind(&node.title)
                    .bind(&node.sort_title)
                    .bind(node.year)
                    .bind(node.season_number)
                    .bind(node.episode_number)
                    .bind(&node.imdb_id)
                    .bind(&node.tmdb_id)
                    .bind(&node.tvdb_id)
                    .bind(Ts::now())
                    .bind(item.id)
                    .execute(&mut *tx)
                    .await?;
                    counts.updated += 1;
                }
                item.id
            }
        };
        ids.insert(node.key.clone(), id);
    }

    let mut wanted: HashSet<(i64, i64)> = HashSet::new();
    for (file_id, key) in &plan.links {
        let item_id = ids
            .get(key)
            .ok_or_else(|| anyhow::anyhow!("no item for link {key}"))?;
        wanted.insert((*item_id, *file_id));
    }
    let stored_links: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT l.item_id, l.file_id FROM item_files l JOIN items i ON i.id = l.item_id \
         WHERE i.library_id = ?",
    )
    .bind(library_id)
    .fetch_all(&mut *tx)
    .await?;
    let stored_links: HashSet<(i64, i64)> = stored_links.into_iter().collect();

    let mut added: Vec<_> = wanted.difference(&stored_links).copied().collect();
    let mut removed: Vec<_> = stored_links.difference(&wanted).copied().collect();
    added.sort();
    removed.sort();
    for (item_id, file_id) in &added {
        sqlx::query("INSERT INTO item_files (item_id, file_id) VALUES (?, ?)")
            .bind(item_id)
            .bind(file_id)
            .execute(&mut *tx)
            .await?;
    }
    for (item_id, file_id) in &removed {
        sqlx::query("DELETE FROM item_files WHERE item_id = ? AND file_id = ?")
            .bind(item_id)
            .bind(file_id)
            .execute(&mut *tx)
            .await?;
    }
    counts.links_added = added.len();
    counts.links_removed = removed.len();

    let gone: Vec<i64> = existing
        .iter()
        .filter(|(key, _)| !plan.nodes.contains_key(*key))
        .map(|(_, item)| item.id)
        .collect();
    for id in &gone {
        sqlx::query("DELETE FROM items WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    counts.removed = gone.len();

    sqlx::query(ROLL_UP_FILE_TIMES)
        .bind(library_id)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok(counts)
}
