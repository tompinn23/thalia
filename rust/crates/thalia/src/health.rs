//! Library health: things in a library that need an admin's attention, worked
//! out when asked (nothing is stored). Titles are a library's movies and shows; files are its
//! media files.
//!
//! * `Unmatched` - titles with no IMDb, TMDB or TVDB id, theirs or their metadata's
//! * `MissingFiles` - files the database lists that aren't on disk (each one is checked)
//! * `NoArtwork` - titles without a poster
//! * `Duplicates` - titles of a kind sharing an id, or a title and year when they have none
//! * `ProbeFailed` - files FFmpeg couldn't read, with its error
//! * `TrickplayFailed` - files ffmpeg made no thumbnails of, as they are now
//!

use std::collections::{BTreeMap, HashMap};

use futures::StreamExt;

use crate::db::Pool;

/// A kind of problem. The API spells them with hyphens (`missing-files`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    Unmatched,
    MissingFiles,
    NoArtwork,
    Duplicates,
    ProbeFailed,
    TrickplayFailed,
}

impl Category {
    pub const ALL: [Category; 6] = [
        Category::Unmatched,
        Category::MissingFiles,
        Category::NoArtwork,
        Category::Duplicates,
        Category::ProbeFailed,
        Category::TrickplayFailed,
    ];

    /// The category's name in the API (`missing_files`).
    pub fn id(self) -> &'static str {
        match self {
            Category::Unmatched => "unmatched",
            Category::MissingFiles => "missing_files",
            Category::NoArtwork => "no_artwork",
            Category::Duplicates => "duplicates",
            Category::ProbeFailed => "probe_failed",
            Category::TrickplayFailed => "trickplay_failed",
        }
    }

    /// The API's spelling (`missing-files`).
    pub fn api_id(self) -> String {
        self.id().replace('_', "-")
    }

    /// Either spelling.
    pub fn parse(s: &str) -> Option<Category> {
        Self::ALL
            .into_iter()
            .find(|c| c.id() == s || c.api_id() == s)
    }

    pub fn label(self) -> &'static str {
        match self {
            Category::Unmatched => "Unmatched",
            Category::MissingFiles => "Missing files",
            Category::NoArtwork => "No artwork",
            Category::Duplicates => "Duplicates",
            Category::ProbeFailed => "Unreadable",
            Category::TrickplayFailed => "Trickplay failed",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Category::Unmatched => "No provider ID",
            Category::MissingFiles => "Not on disk",
            Category::NoArtwork => "No poster",
            Category::Duplicates => "Same title twice",
            Category::ProbeFailed => "Failed probing",
            Category::TrickplayFailed => "No thumbnails",
        }
    }
}

/// The kinds of problem, in the order the page shows them.
pub fn categories() -> &'static [Category] {
    &Category::ALL
}

/// The API's `HealthSummary`: a library with how many problems it has of each kind.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Summary {
    pub library_id: i64,
    pub name: String,
    pub counts: BTreeMap<Category, usize>,
}

/// The API's `HealthProblem`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Problem {
    /// The title it concerns, to open it.
    pub item_id: Option<i64>,
    /// movie, show, season, episode.
    pub item_type: Option<String>,
    /// The file it concerns.
    pub file_id: Option<i64>,
    pub title: String,
    /// A year, or for files the file name.
    pub subtitle: Option<String>,
    /// For files.
    pub path: Option<String>,
    /// Why it's listed.
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ProblemPage {
    pub items: Vec<Problem>,
    pub total: usize,
    pub limit: usize,
    pub offset: usize,
}

/// The libraries' problems. Cheap to clone.
#[derive(Clone)]
pub struct Health {
    db: Pool,
}

impl Health {
    pub fn new(db: Pool) -> Self {
        Health { db }
    }

    /// Every library, by name, with how many problems it has of each kind.
    pub async fn summaries(&self) -> sqlx::Result<Vec<Summary>> {
        let libraries: Vec<(i64, String)> =
            sqlx::query_as("SELECT id, name FROM libraries ORDER BY name")
                .fetch_all(&self.db)
                .await?;
        let mut out = vec![];
        for (id, name) in libraries {
            let mut counts = BTreeMap::new();
            for c in Category::ALL {
                counts.insert(c, self.problems(id, c).await?.len());
            }
            out.push(Summary {
                library_id: id,
                name,
                counts,
            });
        }
        Ok(out)
    }

    /// A page of one library's problems in one category.
    pub async fn list_problems(
        &self,
        library_id: i64,
        category: Category,
        limit: usize,
        offset: usize,
    ) -> sqlx::Result<ProblemPage> {
        let all = self.problems(library_id, category).await?;
        Ok(ProblemPage {
            total: all.len(),
            items: all.into_iter().skip(offset).take(limit).collect(),
            limit,
            offset,
        })
    }
}

// The library's movies and shows, with their metadata (`md`, which may be missing).
const TITLES: &str = "FROM items i LEFT JOIN item_metadata md ON md.item_id = i.id \
    WHERE i.library_id = ?1 AND i.parent_id IS NULL AND i.type IN ('movie', 'show')";
const TITLES_ORDER: &str = " ORDER BY i.sort_title, i.id";

#[derive(sqlx::FromRow)]
struct TitleRow {
    id: i64,
    #[sqlx(rename = "type")]
    item_type: String,
    title: String,
    year: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct DuplicateRow {
    id: i64,
    #[sqlx(rename = "type")]
    item_type: String,
    title: String,
    year: Option<i64>,
    tmdb: Option<String>,
    imdb: Option<String>,
    tvdb: Option<String>,
}

impl Health {
    async fn problems(&self, library_id: i64, category: Category) -> sqlx::Result<Vec<Problem>> {
        let db = &self.db;
        match category {
        Category::Unmatched => {
            self.title_problems(
                library_id,
                "AND coalesce(md.tmdb_id, i.tmdb_id, md.imdb_id, i.imdb_id, md.tvdb_id, i.tvdb_id) IS NULL",
            )
            .await
        }
        Category::NoArtwork => {
            self.title_problems(
                library_id,
                "AND (md.item_id IS NULL OR json_extract(md.images, '$.poster') IS NULL)",
            )
            .await
        }
        Category::Duplicates => {
            let sql = format!(
                "SELECT i.id, i.type, coalesce(md.title, i.title) AS title, i.year, \
                 coalesce(md.tmdb_id, i.tmdb_id) AS tmdb, coalesce(md.imdb_id, i.imdb_id) AS imdb, \
                 coalesce(md.tvdb_id, i.tvdb_id) AS tvdb {TITLES}{TITLES_ORDER}"
            );
            let rows: Vec<DuplicateRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
                .bind(library_id)
                .fetch_all(db)
                .await?;
            let mut groups: HashMap<(String, String), Vec<DuplicateRow>> = HashMap::new();
            for row in rows {
                groups
                    .entry((row.item_type.clone(), same(&row)))
                    .or_default()
                    .push(row);
            }
            let mut groups: Vec<_> = groups.into_iter().filter(|(_, r)| r.len() > 1).collect();
            // Enum.sort_by is stable over a map's order; ties between kinds are by kind here.
            groups.sort_by(|((ta, a), _), ((tb, b), _)| a.cmp(b).then(ta.cmp(tb)));
            Ok(groups
                .into_iter()
                .flat_map(|((_, same), mut rows)| {
                    rows.sort_by_key(|r| r.id);
                    rows.into_iter()
                        .map(|r| {
                            title_problem(
                                TitleRow {
                                    id: r.id,
                                    item_type: r.item_type,
                                    title: r.title,
                                    year: r.year,
                                },
                                Some(same.clone()),
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .collect())
        }
        Category::ProbeFailed => {
            let files: Vec<(i64, String, String)> = sqlx::query_as(
                "SELECT id, path, probe_error FROM media_files \
                 WHERE library_id = ? AND probe_error IS NOT NULL ORDER BY path",
            )
            .bind(library_id)
            .fetch_all(db)
            .await?;
            self.file_problems(files).await
        }
        Category::TrickplayFailed => {
            // A failure counts while the file is as it was when ffmpeg failed on it.
            let files: Vec<(i64, String, String)> = sqlx::query_as(
                "SELECT f.id, f.path, t.message FROM media_files f \
                 JOIN trickplay_failures t \
                   ON t.file_id = f.id AND t.size_bytes = f.size_bytes AND t.mtime = f.mtime \
                 WHERE f.library_id = ? ORDER BY f.path",
            )
            .bind(library_id)
            .fetch_all(db)
            .await?;
            self.file_problems(files).await
        }
        Category::MissingFiles => {
            let files: Vec<(i64, String)> =
                sqlx::query_as("SELECT id, path FROM media_files WHERE library_id = ? ORDER BY path")
                    .bind(library_id)
                    .fetch_all(db)
                    .await?;
            // A stat each, on what may be a slow network share: several at once.
            let missing: Vec<(i64, String, String)> = futures::stream::iter(files)
                .map(|(id, path)| async move {
                    let exists = tokio::fs::try_exists(&path).await.unwrap_or(false);
                    (!exists).then(|| (id, path, "Not on disk".to_string()))
                })
                .buffered(16)
                .filter_map(|x| async move { x })
                .collect()
                .await;
            self.file_problems(missing).await
        }
    }
    }

    async fn title_problems(&self, library_id: i64, filter: &str) -> sqlx::Result<Vec<Problem>> {
        let sql = format!(
            "SELECT i.id, i.type, coalesce(md.title, i.title) AS title, i.year {TITLES} {filter}{TITLES_ORDER}"
        );
        let rows: Vec<TitleRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(library_id)
            .fetch_all(&self.db)
            .await?;
        Ok(rows.into_iter().map(|r| title_problem(r, None)).collect())
    }
}

fn title_problem(row: TitleRow, detail: Option<String>) -> Problem {
    Problem {
        item_id: Some(row.id),
        item_type: Some(row.item_type),
        file_id: None,
        title: row.title,
        subtitle: row.year.map(|y| y.to_string()),
        path: None,
        detail,
    }
}

/// What two titles have in common when they're the same: an id, else their title and year.
fn same(row: &DuplicateRow) -> String {
    if let Some(id) = &row.tmdb {
        return format!("tmdb {id}");
    }
    if let Some(id) = &row.imdb {
        return format!("imdb {id}");
    }
    if let Some(id) = &row.tvdb {
        return format!("tvdb {id}");
    }
    let year = row.year.map(|y| y.to_string()).unwrap_or_default();
    format!("{} {year}", row.title.trim().to_lowercase())
        .trim()
        .to_string()
}

/// Files as problems, named after the title they belong to (the first, by id), else their own
/// name.
impl Health {
    async fn file_problems(&self, files: Vec<(i64, String, String)>) -> sqlx::Result<Vec<Problem>> {
        let titles = self
            .file_titles(files.iter().map(|f| f.0).collect())
            .await?;
        Ok(files
            .into_iter()
            .map(|(id, path, detail)| {
                let name = basename(&path);
                match titles.get(&id) {
                    None => Problem {
                        item_id: None,
                        item_type: None,
                        file_id: Some(id),
                        title: name,
                        subtitle: None,
                        path: Some(path),
                        detail: Some(detail),
                    },
                    Some(item) => Problem {
                        item_id: Some(item.id),
                        item_type: Some(item.item_type.clone()),
                        file_id: Some(id),
                        title: item.title.clone(),
                        subtitle: Some(name),
                        path: Some(path),
                        detail: Some(detail),
                    },
                }
            })
            .collect())
    }

    async fn file_titles(&self, file_ids: Vec<i64>) -> sqlx::Result<HashMap<i64, TitleRow>> {
        if file_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let ids = file_ids
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT l.file_id, i.id, i.type, coalesce(md.title, i.title) AS title, i.year \
         FROM item_files l JOIN items i ON i.id = l.item_id \
         LEFT JOIN item_metadata md ON md.item_id = i.id \
         WHERE l.file_id IN ({ids}) ORDER BY l.file_id, i.id"
        );
        let rows: Vec<(i64, i64, String, String, Option<i64>)> =
            sqlx::query_as(sqlx::AssertSqlSafe(sql))
                .fetch_all(&self.db)
                .await?;
        let mut out = HashMap::new();
        for (file_id, id, item_type, title, year) in rows {
            // The first item each file belongs to.
            out.entry(file_id).or_insert(TitleRow {
                id,
                item_type,
                title,
                year,
            });
        }
        Ok(out)
    }
}

/// After the last `/`; only `/` separates, whatever platform wrote the path.
fn basename(path: &str) -> String {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Ts;
    use crate::state::AppState;
    use crate::testing;
    use crate::testing::fixtures::{item_id, library_fixture};

    async fn titles(state: &AppState, library_id: i64, c: Category) -> Vec<String> {
        state
            .health
            .list_problems(library_id, c, 100, 0)
            .await
            .unwrap()
            .items
            .into_iter()
            .map(|p| p.title)
            .collect()
    }

    #[tokio::test]
    async fn a_librarys_problems_by_kind() {
        let t = testing::app().await;
        let state = &t.state;
        // The fixture's files are in the database only: none is on disk.
        let library = library_fixture(
            state,
            "movies",
            "E:/Movies",
            &[
                "Alien (1979)/Alien (1979).mkv",
                "Aliens (1986)/Aliens (1986).mkv",
                "Heat (1995)/Heat (1995).mkv",
            ],
            1_000,
        )
        .await;
        let alien = item_id(state, "movie", "Alien").await;
        let aliens = item_id(state, "movie", "Aliens").await;
        let heat = item_id(state, "movie", "Heat").await;

        // Alien is matched and has a poster; Aliens' metadata says it's the same film.
        for (id, images) in [
            (alien, r#"{"poster":"https://example.test/alien.jpg"}"#),
            (aliens, "{}"),
        ] {
            sqlx::query(
                "INSERT INTO item_metadata (item_id, tmdb_id, images, fetched_at) VALUES (?, '348', ?, ?)",
            )
            .bind(id)
            .bind(images)
            .bind(Ts::now())
            .execute(state.db())
            .await
            .unwrap();
        }
        let (heat_file, size, mtime): (i64, i64, String) = sqlx::query_as(
            "SELECT id, size_bytes, mtime FROM media_files WHERE path = 'E:/Movies/Heat (1995)/Heat (1995).mkv'",
        )
        .fetch_one(state.db())
        .await
        .unwrap();
        sqlx::query("UPDATE media_files SET probe_error = 'Invalid data found' WHERE id = ?")
            .bind(heat_file)
            .execute(state.db())
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO trickplay_failures (file_id, size_bytes, mtime, message, failed_at) \
             VALUES (?, ?, ?, 'ffmpeg gave up', ?)",
        )
        .bind(heat_file)
        .bind(size)
        .bind(&mtime)
        .bind(Ts::now())
        .execute(state.db())
        .await
        .unwrap();

        let lib = library.id;
        assert_eq!(titles(state, lib, Category::Unmatched).await, ["Heat"]);
        assert_eq!(
            titles(state, lib, Category::NoArtwork).await,
            ["Aliens", "Heat"]
        );
        let dups = state
            .health
            .list_problems(lib, Category::Duplicates, 100, 0)
            .await
            .unwrap()
            .items;
        assert_eq!(dups.len(), 2);
        assert_eq!(dups[0].detail.as_deref(), Some("tmdb 348"));
        assert_eq!(
            [dups[0].item_id, dups[1].item_id],
            [Some(alien), Some(aliens)]
        );
        let probe = state
            .health
            .list_problems(lib, Category::ProbeFailed, 100, 0)
            .await
            .unwrap()
            .items;
        assert_eq!(probe.len(), 1);
        assert_eq!(probe[0].item_id, Some(heat));
        assert_eq!(probe[0].subtitle.as_deref(), Some("Heat (1995).mkv"));
        assert_eq!(probe[0].detail.as_deref(), Some("Invalid data found"));
        assert_eq!(
            titles(state, lib, Category::TrickplayFailed).await,
            ["Heat"]
        );
        assert_eq!(titles(state, lib, Category::MissingFiles).await.len(), 3);

        // The file changed since ffmpeg failed on it: the failure no longer counts.
        sqlx::query("UPDATE media_files SET size_bytes = 2 WHERE id = ?")
            .bind(heat_file)
            .execute(state.db())
            .await
            .unwrap();
        assert!(
            titles(state, lib, Category::TrickplayFailed)
                .await
                .is_empty()
        );

        let sums = state.health.summaries().await.unwrap();
        assert_eq!(sums.len(), 1);
        assert_eq!(sums[0].library_id, lib);
        let counts: Vec<(Category, usize)> = sums[0].counts.clone().into_iter().collect();
        assert_eq!(
            counts,
            [
                (Category::Unmatched, 1),
                (Category::MissingFiles, 3),
                (Category::NoArtwork, 2),
                (Category::Duplicates, 2),
                (Category::ProbeFailed, 1),
                (Category::TrickplayFailed, 0),
            ]
        );

        let page = state
            .health
            .list_problems(lib, Category::MissingFiles, 1, 1)
            .await
            .unwrap();
        assert_eq!(
            (page.total, page.limit, page.offset, page.items.len()),
            (3, 1, 1, 1)
        );
    }
}
