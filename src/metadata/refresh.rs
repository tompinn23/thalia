//! Fills `item_metadata` for a library by asking the
//! enabled providers, in chain order, about each show (with its seasons and episodes) and each
//! movie, then fanart.tv for missing and low-resolution artwork ([`crate::metadata::fanart`]).
//! [`refresh`] runs after every scan; [`refresh_all`] is an admin's "refresh metadata" (see
//! [`crate::metadata::refresher`]).
//!
//! * Items refreshed within 30 days by the same providers are skipped; adding, removing,
//!   reordering or switching one makes everything stale, and so does one that was down at the last
//!   refresh coming back.
//! * A provider whose `load` fails (down, wrong key) is skipped for the whole refresh; one that
//!   fails for an item is skipped for that item.
//! * An item's saved metadata is only replaced when at least one provider answered.
//!
//! Our folders are worked out from the files, since items don't store one:
//! `root/Show (2005)/Season 01/x.mkv` gives the show folder `root/Show (2005)` and the season
//! folder `root/Show (2005)/Season 01`; a movie's folder is its file's, unless that is a library
//! root (then `movie.nfo` there isn't this movie's).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use chrono::{Duration, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::types::Json;

use crate::db::Pool;
use crate::db::Ts;
use crate::db::models::MetadataProvider;
use crate::metadata::Metadata;
use crate::metadata::fanart::{self, Fanart, Subject};
use crate::metadata::info::Info;
use crate::metadata::provider::{self, Kind, Loaded, MovieRef, SeasonRef, ShowRef};

const MAX_AGE_DAYS: i64 = 30;
/// Failures kept per provider for the result; the rest are only counted in the log.
const FAILURES_KEPT: usize = 3;

/// What a refresh did (`Refresh.result()`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RefreshResult {
    pub shows: usize,
    pub seasons: usize,
    pub episodes: usize,
    pub movies: usize,
    pub fresh: usize,
    pub failures: Vec<String>,
}

/// One provider for this refresh: what `asked` records, its label and what it loaded.
struct Link {
    key: String,
    name: String,
    loaded: Loaded,
}

/// What the chain knew about one item so far.
struct Merged {
    info: Info,
    sources: Vec<String>,
    answered: bool,
}

impl Merged {
    fn new() -> Merged {
        Merged {
            info: Info::default(),
            sources: Vec::new(),
            answered: false,
        }
    }

    fn add(&mut self, name: &str, info: Info) {
        if info.is_empty() {
            self.answered = true;
        } else {
            let mine = std::mem::take(&mut self.info);
            self.info = mine.fill(info);
            self.sources.push(name.to_string());
            self.answered = true;
        }
    }
}

#[derive(Clone, Debug, sqlx::FromRow)]
struct RawRow {
    id: i64,
    parent_id: Option<i64>,
    #[sqlx(rename = "type")]
    item_type: String,
    title: String,
    year: Option<i64>,
    season_number: Option<i64>,
    episode_number: Option<i64>,
    imdb: Option<String>,
    tmdb: Option<String>,
    tvdb: Option<String>,
    fetched_at: Option<Ts>,
    asked: Option<Json<Vec<String>>>,
    added_at: Ts,
}

#[derive(Clone, Debug)]
struct Row {
    id: i64,
    parent_id: Option<i64>,
    item_type: String,
    title: String,
    year: Option<i64>,
    season_number: Option<i64>,
    episode_number: Option<i64>,
    ids: BTreeMap<String, String>,
    fetched_at: Option<Ts>,
    asked: Option<Vec<String>>,
    added_at: Ts,
}

type Failures = Vec<(String, String)>;
type Files = HashMap<i64, Vec<String>>;
type Children = HashMap<Option<i64>, Vec<Row>>;

impl Metadata {
    /// Refreshes the library's stale shows and movies.
    pub async fn refresh(&self, library_id: i64) -> anyhow::Result<RefreshResult> {
        self.run_refresh(library_id, false, |_, _| {}).await
    }

    /// Refreshes every show and movie of the library, however fresh. `progress` is called with how
    /// many of them are done and how many there are: once before the first, then after each.
    pub async fn refresh_all(
        &self,
        library_id: i64,
        progress: impl FnMut(usize, usize),
    ) -> anyhow::Result<RefreshResult> {
        self.run_refresh(library_id, true, progress).await
    }

    async fn run_refresh(
        &self,
        library_id: i64,
        all: bool,
        mut progress: impl FnMut(usize, usize),
    ) -> anyhow::Result<RefreshResult> {
        let library = self
            .media
            .load_library(library_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("library {library_id} not found"))?;
        let (chain, load_failures) = load_chain(enabled_providers(&self.db).await?).await;
        let mut failures: Failures = load_failures;
        let fanart = load_fanart(self.fanart().await?, &mut failures).await;
        // Only the providers that loaded: one that was down makes its items stale again later.
        let asked: Vec<String> = chain
            .iter()
            .map(|l| l.key.clone())
            .chain(fanart.iter().map(|(key, _)| key.clone()))
            .collect();
        let fanart = fanart.map(|(_, client)| client);

        let rows = rows(&self.db, library_id).await?;
        let mut children: Children = HashMap::new();
        for row in rows {
            children.entry(row.parent_id).or_default().push(row);
        }
        let files = files(&self.db, library_id).await?;
        let roots: Vec<String> = library.roots.iter().map(|r| r.path.clone()).collect();
        let stale_before = Ts::from(Utc::now() - Duration::days(MAX_AGE_DAYS));

        let top = children.get(&None).cloned().unwrap_or_default();
        let (stale, fresh): (Vec<Row>, Vec<Row>) = top.into_iter().partition(|row| {
            all || is_stale(row, &asked, &stale_before) || has_new(row, &children)
        });

        let total = stale.len();
        progress(0, total);

        let mut result = RefreshResult::default();
        for (index, row) in stale.iter().enumerate() {
            match row.item_type.as_str() {
                "show" => {
                    let mut results =
                        show_tree(&chain, row, &children, &files, &roots, &mut failures).await;
                    let seasons = children
                        .get(&Some(row.id))
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    if let Some(fanart) = &fanart {
                        results = self
                            .show_artwork(fanart, row, seasons, results, &mut failures)
                            .await;
                    }
                    save(&self.db, results, &asked).await?;
                    result.shows += 1;
                    result.seasons += seasons.len();
                    result.episodes += seasons
                        .iter()
                        .map(|s| children.get(&Some(s.id)).map_or(0, Vec::len))
                        .sum::<usize>();
                }
                "movie" => {
                    let item_files = files.get(&row.id).cloned().unwrap_or_default();
                    let mut results = movie(&chain, row, item_files, &roots, &mut failures).await;
                    if let Some(fanart) = &fanart {
                        results = self
                            .movie_artwork(fanart, row, results, &mut failures)
                            .await;
                    }
                    save(&self.db, results, &asked).await?;
                    result.movies += 1;
                }
                _ => {}
            }
            progress(index + 1, total);
        }

        result.fresh = fresh.len();
        result.failures = kept_failures(&failures);

        tracing::info!(
            "Metadata for library {:?} via {:?}: {} shows ({} seasons, {} episodes), {} movies \
         refreshed, {} still fresh, {} provider errors",
            library.name,
            chain.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
            result.shows,
            result.seasons,
            result.episodes,
            result.movies,
            result.fresh,
            failures.len()
        );
        Ok(result)
    }

    /// Adds fanart.tv's artwork for a show and its seasons to what the chain answered.
    async fn show_artwork(
        &self,
        fanart: &Fanart,
        show: &Row,
        seasons: &[Row],
        mut results: HashMap<i64, Merged>,
        failures: &mut Failures,
    ) -> HashMap<i64, Merged> {
        let Some(merged) = results.get(&show.id).filter(|m| m.answered) else {
            return results;
        };
        match fanart.show(&known_ids(show, &merged.info)).await {
            Err(reason) => failed(failures, fanart::NAME, reason),
            Ok(None) => {}
            Ok(Some(found)) => {
                let seasons = seasons
                    .iter()
                    .map(|s| (s.id, Subject::Season(s.season_number.unwrap_or(0))));
                for (id, subject) in std::iter::once((show.id, Subject::Show)).chain(seasons) {
                    if let Some(merged) = results.remove(&id) {
                        let merged = self.add_artwork(merged, &found, subject, failures).await;
                        results.insert(id, merged);
                    }
                }
            }
        }
        results
    }

    /// Adds fanart.tv's artwork for a movie to what the chain answered.
    async fn movie_artwork(
        &self,
        fanart: &Fanart,
        movie: &Row,
        mut results: HashMap<i64, Merged>,
        failures: &mut Failures,
    ) -> HashMap<i64, Merged> {
        let Some(merged) = results.remove(&movie.id) else {
            return results;
        };
        let merged = match fanart.movie(&known_ids(movie, &merged.info)).await {
            Err(reason) => {
                failed(failures, fanart::NAME, reason);
                merged
            }
            Ok(None) => merged,
            Ok(Some(found)) => {
                self.add_artwork(merged, &found, Subject::Movie, failures)
                    .await
            }
        };
        results.insert(movie.id, merged);
        results
    }

    /// Only an item the chain answered for is saved, so only its artwork is worth looking at.
    async fn add_artwork(
        &self,
        mut merged: Merged,
        found: &Value,
        subject: Subject,
        failures: &mut Failures,
    ) -> Merged {
        if !merged.answered {
            return merged;
        }
        let (images, errors) = self.artwork_from(found, subject, &merged.info.images).await;
        for reason in errors {
            failed(failures, fanart::NAME, reason);
        }
        if !images.is_empty() {
            merged.info.images.extend(images);
            merged.sources.push(fanart::NAME.to_string());
        }
        merged
    }
}

/// The ids already on the item, filled in with the chain's.
fn known_ids(row: &Row, info: &Info) -> BTreeMap<String, String> {
    let mut ids = info.ids.clone();
    ids.extend(row.ids.clone());
    ids
}

/// fanart.tv and what `asked` records for it, when it is switched on and answers.
async fn load_fanart(
    config: Option<MetadataProvider>,
    failures: &mut Failures,
) -> Option<(String, Fanart)> {
    let config = config.filter(|c| c.enabled)?;
    match Fanart::load(&config).await {
        Ok(client) => Some((format!("{}:{}", config.kind, config.id), client)),
        Err(reason) => {
            failed(failures, fanart::NAME, reason);
            None
        }
    }
}

async fn enabled_providers(db: &Pool) -> sqlx::Result<Vec<MetadataProvider>> {
    sqlx::query_as(
        "SELECT * FROM metadata_providers WHERE enabled = 1 AND kind != 'fanart' \
         ORDER BY position, id",
    )
    .fetch_all(db)
    .await
}

/// Each provider's load; one that fails is left out of the chain.
async fn load_chain(providers: Vec<MetadataProvider>) -> (Vec<Link>, Failures) {
    let mut chain = Vec::new();
    let mut failures = Vec::new();
    for p in providers {
        let Some(kind) = Kind::parse(&p.kind) else {
            continue;
        };
        match provider::load(kind, provider::Config::of(&p)).await {
            Ok(loaded) => chain.push(Link {
                key: format!("{}:{}", p.kind, p.id),
                name: p.name.clone(),
                loaded,
            }),
            Err(reason) => {
                tracing::warn!("Metadata: not using {} for this refresh: {reason}", p.name);
                failures.push((p.name.clone(), reason));
            }
        }
    }
    (chain, failures)
}

fn is_stale(row: &Row, asked: &[String], stale_before: &Ts) -> bool {
    match &row.fetched_at {
        None => true,
        Some(fetched) => row.asked.as_deref().unwrap_or(&[]) != asked || fetched < stale_before,
    }
}

/// Whether a season or episode was added since the item was fetched, and has no metadata yet.
fn has_new(row: &Row, children: &Children) -> bool {
    let Some(fetched) = &row.fetched_at else {
        return false;
    };
    let mut below: Vec<&Row> = children.get(&Some(row.id)).into_iter().flatten().collect();
    while let Some(child) = below.pop() {
        if child.fetched_at.is_none() && child.added_at >= *fetched {
            return true;
        }
        below.extend(children.get(&Some(child.id)).into_iter().flatten());
    }
    false
}

fn failed(failures: &mut Failures, name: &str, reason: String) {
    tracing::warn!("Metadata: {name}: {reason}");
    failures.push((name.to_string(), reason));
}

fn kept_failures(failures: &Failures) -> Vec<String> {
    let mut by_name: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (name, reason) in failures {
        by_name.entry(name).or_default().push(reason);
    }
    by_name
        .into_iter()
        .flat_map(|(name, reasons)| {
            reasons
                .into_iter()
                .take(FAILURES_KEPT)
                .map(move |r| format!("{name}: {r}"))
        })
        .collect()
}

// --- shows ---------------------------------------------------------------------------

async fn show_tree(
    chain: &[Link],
    row: &Row,
    children: &Children,
    files: &Files,
    roots: &[String],
    failures: &mut Failures,
) -> HashMap<i64, Merged> {
    let none: Vec<Row> = Vec::new();
    let seasons = children.get(&Some(row.id)).unwrap_or(&none);
    let episodes_of = |season: &Row| children.get(&Some(season.id)).unwrap_or(&none);

    let show_dir = seasons.iter().find_map(|season| {
        episodes_of(season).iter().find_map(|episode| {
            files
                .get(&episode.id)?
                .iter()
                .find_map(|f| top_folder(roots, f))
        })
    });

    let mut show = ShowRef {
        item_id: row.id,
        title: row.title.clone(),
        year: row.year,
        ids: row.ids.clone(),
        dir: show_dir,
    };

    // Ids an earlier provider found help later ones match: ours win over theirs.
    let mut merged = Merged::new();
    for link in chain {
        match link.loaded.show(&show).await {
            Ok(info) => {
                merged.add(&link.name, info);
                let mut ids = merged.info.ids.clone();
                ids.extend(show.ids.clone());
                show.ids = ids;
            }
            Err(reason) => failed(failures, &link.name, reason),
        }
    }

    let mut results = HashMap::from([(row.id, merged)]);
    for season in seasons {
        let season_results =
            season_tree(chain, &show, season, episodes_of(season), files, failures).await;
        results.extend(season_results);
    }
    results
}

async fn season_tree(
    chain: &[Link],
    show: &ShowRef,
    season: &Row,
    episodes: &[Row],
    files: &Files,
    failures: &mut Failures,
) -> HashMap<i64, Merged> {
    let number_of = |e: &Row| e.episode_number.unwrap_or(0);
    let episode_files: BTreeMap<i64, Vec<String>> = episodes
        .iter()
        .map(|e| (number_of(e), files.get(&e.id).cloned().unwrap_or_default()))
        .collect();

    // The episodes' own folder, unless they sit loose in the show folder
    let season_dir = episodes.iter().find_map(|episode| {
        let file = files.get(&episode.id)?.first()?;
        let dir = dirname(file);
        (show.dir.is_some() && Some(&dir) != show.dir.as_ref()).then_some(dir)
    });

    let season_ref = SeasonRef {
        item_id: season.id,
        number: season.season_number.unwrap_or(0),
        dir: season_dir,
        episode_files,
    };

    let mut season_merged = Merged::new();
    let mut episodes_merged: BTreeMap<i64, Merged> = episodes
        .iter()
        .map(|e| (number_of(e), Merged::new()))
        .collect();

    for link in chain {
        match link.loaded.season(show, &season_ref).await {
            Ok(mut answer) => {
                for (number, merged) in episodes_merged.iter_mut() {
                    merged.add(
                        &link.name,
                        answer.episodes.remove(number).unwrap_or_default(),
                    );
                }
                season_merged.add(&link.name, answer.season);
            }
            Err(reason) => failed(failures, &link.name, reason),
        }
    }

    let mut results = HashMap::new();
    for episode in episodes {
        if let Some(merged) = episodes_merged.remove(&number_of(episode)) {
            results.insert(episode.id, merged);
        }
    }
    results.insert(season.id, season_merged);
    results
}

// --- movies --------------------------------------------------------------------------

async fn movie(
    chain: &[Link],
    row: &Row,
    files: Vec<String>,
    roots: &[String],
    failures: &mut Failures,
) -> HashMap<i64, Merged> {
    let dir = files.first().and_then(|file| {
        let dir = dirname(file);
        (!is_root(roots, &dir)).then_some(dir)
    });

    let mut movie = MovieRef {
        item_id: row.id,
        title: row.title.clone(),
        year: row.year,
        ids: row.ids.clone(),
        dir,
        files,
    };

    let mut merged = Merged::new();
    for link in chain {
        match link.loaded.movie(&movie).await {
            Ok(info) => {
                merged.add(&link.name, info);
                let mut ids = merged.info.ids.clone();
                ids.extend(movie.ids.clone());
                movie.ids = ids;
            }
            Err(reason) => failed(failures, &link.name, reason),
        }
    }
    HashMap::from([(row.id, merged)])
}

// --- storage -------------------------------------------------------------------------

const UPSERT: &str = "INSERT INTO item_metadata (item_id, title, overview, genres, rating, \
    air_date, network, imdb_id, tmdb_id, tvdb_id, collection_id, collection_name, \
    content_rating, original_title, status, trailer_url, ratings, people, images, sources, \
    asked, fetched_at) \
    VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
    ON CONFLICT(item_id) DO UPDATE SET title = excluded.title, overview = excluded.overview, \
    genres = excluded.genres, rating = excluded.rating, air_date = excluded.air_date, \
    network = excluded.network, imdb_id = excluded.imdb_id, tmdb_id = excluded.tmdb_id, \
    tvdb_id = excluded.tvdb_id, collection_id = excluded.collection_id, \
    collection_name = excluded.collection_name, content_rating = excluded.content_rating, \
    original_title = excluded.original_title, status = excluded.status, \
    trailer_url = excluded.trailer_url, ratings = excluded.ratings, people = excluded.people, \
    images = excluded.images, sources = excluded.sources, asked = excluded.asked, \
    fetched_at = excluded.fetched_at";

/// Writes every item some provider answered for; keeps what nobody could answer.
async fn save(db: &Pool, results: HashMap<i64, Merged>, asked: &[String]) -> sqlx::Result<()> {
    let now = Ts::now();
    let mut tx = db.begin().await?;
    for (item_id, merged) in results {
        if !merged.answered {
            continue;
        }
        let info = merged.info;
        sqlx::query(UPSERT)
            .bind(item_id)
            .bind(&info.title)
            .bind(&info.overview)
            .bind(Json(&info.genres))
            .bind(info.rating)
            .bind(info.air_date)
            .bind(&info.network)
            .bind(info.ids.get("imdb"))
            .bind(info.ids.get("tmdb"))
            .bind(info.ids.get("tvdb"))
            .bind(info.ids.get("collection"))
            .bind(info.ids.get("collection-name"))
            .bind(&info.content_rating)
            .bind(&info.original_title)
            .bind(&info.status)
            .bind(&info.trailer_url)
            .bind(Json(&info.ratings))
            .bind(Json(&info.people))
            .bind(Json(&info.images))
            .bind(Json(&merged.sources))
            .bind(Json(asked))
            .bind(now)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

async fn rows(db: &Pool, library_id: i64) -> sqlx::Result<Vec<Row>> {
    let raw: Vec<RawRow> = sqlx::query_as(
        "SELECT i.id, i.parent_id, i.type, i.title, i.year, i.season_number, i.episode_number, \
         COALESCE(i.imdb_id, m.imdb_id) AS imdb, COALESCE(i.tmdb_id, m.tmdb_id) AS tmdb, \
         COALESCE(i.tvdb_id, m.tvdb_id) AS tvdb, m.fetched_at, m.asked, i.added_at \
         FROM items i LEFT JOIN item_metadata m ON m.item_id = i.id \
         WHERE i.library_id = ? ORDER BY i.sort_title, i.season_number, i.episode_number",
    )
    .bind(library_id)
    .fetch_all(db)
    .await?;

    Ok(raw
        .into_iter()
        .map(|r| {
            let mut ids = BTreeMap::new();
            for (kind, id) in [("imdb", r.imdb), ("tmdb", r.tmdb), ("tvdb", r.tvdb)] {
                if let Some(id) = id {
                    ids.insert(kind.to_string(), id);
                }
            }
            Row {
                id: r.id,
                parent_id: r.parent_id,
                item_type: r.item_type,
                title: r.title,
                year: r.year,
                season_number: r.season_number,
                episode_number: r.episode_number,
                ids,
                fetched_at: r.fetched_at,
                asked: r.asked.map(|a| a.0),
                added_at: r.added_at,
            }
        })
        .collect())
}

/// Each item's file paths, sorted
async fn files(db: &Pool, library_id: i64) -> sqlx::Result<Files> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT l.item_id, f.path FROM item_files l \
         JOIN media_files f ON f.id = l.file_id \
         JOIN items i ON i.id = l.item_id \
         WHERE i.library_id = ? ORDER BY f.path",
    )
    .bind(library_id)
    .fetch_all(db)
    .await?;
    let mut files: Files = HashMap::new();
    for (item_id, path) in rows {
        files.entry(item_id).or_default().push(path);
    }
    Ok(files)
}

// --- paths ---------------------------------------------------------------------------

fn dirname(file: &str) -> String {
    match Path::new(file).parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_string_lossy().into_owned(),
        _ => ".".to_string(),
    }
}

/// root/Show (2005)/Season 01/x.mkv -> root/Show (2005); None for files directly in a root
fn top_folder(roots: &[String], file: &str) -> Option<String> {
    let root = roots
        .iter()
        .filter(|r| Path::new(file).strip_prefix(r).is_ok())
        .max_by_key(|r| r.chars().count())?;
    let relative = Path::new(file).strip_prefix(root).ok()?;
    let mut parts = relative.components();
    let folder = parts.next()?;
    parts.next()?;
    Some(Path::new(root).join(folder).to_string_lossy().into_owned())
}

fn is_root(roots: &[String], dir: &str) -> bool {
    roots.iter().any(|r| Path::new(dir) == Path::new(r))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots() -> Vec<String> {
        vec!["/media/tv".to_string(), "/media/tv/special".to_string()]
    }

    fn folder(root: &str, name: &str) -> String {
        Path::new(root).join(name).to_string_lossy().into_owned()
    }

    #[test]
    fn the_show_folder_is_the_first_folder_under_the_deepest_root() {
        assert_eq!(
            top_folder(&roots(), "/media/tv/Show (2005)/Season 01/x.mkv"),
            Some(folder("/media/tv", "Show (2005)"))
        );
        assert_eq!(
            top_folder(&roots(), "/media/tv/special/Other/x.mkv"),
            Some(folder("/media/tv/special", "Other"))
        );
        assert_eq!(top_folder(&roots(), "/media/tv/x.mkv"), None);
        assert_eq!(top_folder(&roots(), "/elsewhere/Show/x.mkv"), None);
    }

    #[test]
    fn a_movie_in_a_root_has_no_folder_of_its_own() {
        assert!(is_root(&roots(), "/media/tv/"));
        assert!(!is_root(&roots(), "/media/tv/Movie (1999)"));
    }

    #[test]
    fn failures_are_kept_three_per_provider() {
        let failures: Failures = (1..=5)
            .map(|i| ("Sonarr".to_string(), format!("down {i}")))
            .chain([("Radarr".to_string(), "bad key".to_string())])
            .collect();
        assert_eq!(
            kept_failures(&failures),
            vec![
                "Radarr: bad key",
                "Sonarr: down 1",
                "Sonarr: down 2",
                "Sonarr: down 3"
            ]
        );
    }

    #[test]
    fn a_show_has_something_new_when_an_episode_arrived_after_it_was_fetched() {
        let at = |seconds: i64| Ts::from(Utc::now() + Duration::seconds(seconds));
        let row = |id, parent_id, fetched_at, added_at| Row {
            id,
            parent_id,
            item_type: String::new(),
            title: String::new(),
            year: None,
            season_number: None,
            episode_number: None,
            ids: BTreeMap::new(),
            fetched_at,
            asked: None,
            added_at,
        };
        let show = row(1, None, Some(at(0)), at(-60));
        let season = row(2, Some(1), Some(at(0)), at(-60));
        let children = |episode: Row| -> Children {
            HashMap::from([(Some(1), vec![season.clone()]), (Some(2), vec![episode])])
        };
        assert!(has_new(&show, &children(row(3, Some(2), None, at(60)))));
        // One no provider had anything for doesn't keep the show stale.
        assert!(!has_new(&show, &children(row(3, Some(2), None, at(-60)))));
    }
}
