//! Port of lib/thalia/scanner/organize.ex: builds a library's item tree (show/season/episode or
//! movie) from its media files' paths.
//!
//! Names are read with the library's naming templates first and the built-in
//! [`names`] patterns as a fallback. Files in extras folders and samples are skipped;
//! anything that cannot be placed is counted, with examples, in the plan.

use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

use crate::media::{self, ItemType};
use crate::scanner::item_sync::{self, Counts};
use crate::scanner::names::{self, Name};
use crate::scanner::naming_template::{self, NamingTemplate};
use crate::scanner::sort_titles;
use crate::state::AppState;

const MAX_EXAMPLES: usize = 50;

/// An item to create or keep, identified by `key` until it has a database id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemNode {
    pub key: String,
    pub parent_key: Option<String>,
    pub item_type: ItemType,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i64>,
    pub season_number: Option<i64>,
    pub episode_number: Option<i64>,
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<String>,
    pub tvdb_id: Option<String>,
}

impl ItemNode {
    fn blank(key: String, item_type: ItemType, title: String, sort_title: String) -> Self {
        ItemNode {
            key,
            parent_key: None,
            item_type,
            title,
            sort_title,
            year: None,
            season_number: None,
            episode_number: None,
            imdb_id: None,
            tmdb_id: None,
            tvdb_id: None,
        }
    }
}

/// A media file to place: its id and absolute path.
#[derive(Clone, Debug)]
pub struct PlanFile {
    pub id: i64,
    pub path: String,
}

/// What planning needs from a library.
#[derive(Clone, Debug)]
pub struct PlanLibrary {
    /// "movies" or "shows".
    pub library_type: String,
    pub roots: Vec<String>,
}

/// The library's compiled naming templates; None where it has none.
#[derive(Clone, Debug, Default)]
pub struct Templates {
    pub show_folder: Option<NamingTemplate>,
    pub season_folder: Option<NamingTemplate>,
    pub episode: Option<NamingTemplate>,
    pub movie_folder: Option<NamingTemplate>,
    pub movie_file: Option<NamingTemplate>,
}

/// The items for a library by key, the file-to-item links, and counts: files read by a
/// template or by the built-in patterns, extras/samples skipped, files that couldn't be
/// placed, and up to 50 of those as "path (reason)".
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub nodes: HashMap<String, ItemNode>,
    /// `(file_id, item key)`.
    pub links: Vec<(i64, String)>,
    pub by_template: usize,
    pub by_fallback: usize,
    pub skipped: usize,
    pub unmatched: usize,
    pub examples: Vec<String>,
}

/// What an episode file's name says; `show` is None when it doesn't name the show.
struct Episode {
    season: i64,
    episodes: Vec<i64>,
    title: Option<String>,
    show: Option<Name>,
    templated: bool,
}

enum Planned {
    Placed(Vec<ItemNode>, Vec<(i64, String)>, bool),
    Unmatched(String),
}

/// Organizes a library's probed files into its item tree and saves it (see
/// [`item_sync`]). Logs a summary and returns what changed.
pub async fn organize(state: &AppState, library_id: i64) -> anyhow::Result<Counts> {
    let started = Instant::now();
    let library = media::load_library(state.db(), library_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("library {library_id} not found"))?;

    let files: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, path FROM media_files WHERE library_id = ? AND probe_error IS NULL ORDER BY path",
    )
    .bind(library_id)
    .fetch_all(state.db())
    .await?;
    let files: Vec<PlanFile> = files
        .into_iter()
        .map(|(id, path)| PlanFile { id, path })
        .collect();

    let naming = library.naming.clone().unwrap_or_default();
    let compile = |source: &Option<String>| -> anyhow::Result<Option<NamingTemplate>> {
        match source {
            None => Ok(None),
            Some(s) => Ok(Some(
                naming_template::compile(s).map_err(anyhow::Error::msg)?,
            )),
        }
    };
    let templates = Templates {
        show_folder: compile(&naming.show_folder)?,
        season_folder: compile(&naming.season_folder)?,
        episode: compile(&naming.episode)?,
        movie_folder: compile(&naming.movie_folder)?,
        movie_file: compile(&naming.movie_file)?,
    };

    let plan_library = PlanLibrary {
        library_type: library.library_type.clone(),
        roots: library.roots.iter().map(|r| r.path.clone()).collect(),
    };
    let plan = plan(&plan_library, &files, &templates);
    let counts = item_sync::sync(state, library.id, &plan).await?;

    tracing::info!(
        "Organized {} in {} ms: {} created, {} updated, {} removed, {} links added, {} removed; \
         {} by template, {} by fallback, {} skipped, {} unmatched{}",
        library.name,
        started.elapsed().as_millis(),
        counts.created,
        counts.updated,
        counts.removed,
        counts.links_added,
        counts.links_removed,
        plan.by_template,
        plan.by_fallback,
        plan.skipped,
        plan.unmatched,
        plan.examples
            .iter()
            .map(|e| format!("\n  {e}"))
            .collect::<String>()
    );

    Ok(counts)
}

/// Plans the item tree for `files` of `library`. Pure: nothing is read or written.
pub fn plan(library: &PlanLibrary, files: &[PlanFile], templates: &Templates) -> Plan {
    let mut plan = Plan::default();
    for file in files {
        plan_file(&mut plan, file, library, templates);
    }
    plan
}

/// Elixir's `Path.split/1`: a leading separator is its own part, empty parts are dropped.
fn split_path(path: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let separators: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };
    if path.starts_with(separators) {
        parts.push("/".to_string());
    }
    parts.extend(
        path.split(separators)
            .filter(|p| !p.is_empty())
            .map(str::to_string),
    );
    parts
}

/// The path's parts below its library root (the longest root containing it), or None.
fn relative_parts(roots: &[String], path: &str) -> Option<Vec<String>> {
    let parts = split_path(path);
    roots
        .iter()
        .map(|r| split_path(r))
        .filter(|root| parts.starts_with(root))
        .map(|root| parts[root.len()..].to_vec())
        .min_by_key(|rest| rest.len())
}

/// A file name without its last extension (`Path.rootname/1`).
fn rootname(file_name: &str) -> &str {
    match file_name.rfind('.') {
        Some(i) if i > 0 => &file_name[..i],
        _ => file_name,
    }
}

fn plan_file(plan: &mut Plan, file: &PlanFile, library: &PlanLibrary, templates: &Templates) {
    let Some(mut parts) = relative_parts(&library.roots, &file.path).filter(|p| !p.is_empty())
    else {
        add_unmatched(plan, format!("{} (outside the library root)", file.path));
        return;
    };
    let file_name = parts.pop().unwrap();
    let dirs = parts;
    let base = rootname(&file_name).to_string();

    if dirs.iter().any(|d| names::extras_dir(d)) || names::sample(&base) {
        plan.skipped += 1;
        return;
    }

    let planned = if library.library_type == "movies" {
        plan_movie(file.id, &dirs, &base, templates)
    } else {
        plan_episode(file.id, &dirs, &base, templates)
    };

    match planned {
        Planned::Placed(nodes, links, templated) => {
            if templated {
                plan.by_template += 1;
            } else {
                plan.by_fallback += 1;
            }
            for node in nodes {
                put_node(&mut plan.nodes, node);
            }
            plan.links.extend(links);
        }
        Planned::Unmatched(reason) => {
            let mut shown = dirs.clone();
            shown.push(file_name);
            add_unmatched(plan, format!("{} ({reason})", shown.join("/")));
        }
    }
}

/// Adds a node unless its key is taken; a real episode title replaces an "Episode N"
/// placeholder from an earlier multi-episode file.
fn put_node(nodes: &mut HashMap<String, ItemNode>, node: ItemNode) {
    match nodes.get(&node.key) {
        None => {
            nodes.insert(node.key.clone(), node);
        }
        Some(existing)
            if existing.item_type == ItemType::Episode
                && existing.title.starts_with("Episode ") =>
        {
            if !node.title.starts_with("Episode ") {
                nodes.insert(node.key.clone(), node);
            }
        }
        Some(_) => {}
    }
}

/// Counts an unmatched file, keeping its text as an example while there are few.
fn add_unmatched(plan: &mut Plan, text: String) {
    if plan.examples.len() < MAX_EXAMPLES {
        plan.examples.push(text);
    }
    plan.unmatched += 1;
}

/// A movie file: named by its folder when that has a year or ids ("Alien (1979)"), else by the
/// file ("Sci-Fi/Alien (1979).mkv"); ids from both are kept.
fn plan_movie(file_id: i64, dirs: &[String], base: &str, templates: &Templates) -> Planned {
    let (file_name, file_templated) = read_name(templates.movie_file.as_ref(), base);
    let (folder_name, folder_templated) = match dirs.last() {
        None => (None, false),
        Some(folder) => {
            let (n, t) = read_name(templates.movie_folder.as_ref(), folder);
            (Some(n), t)
        }
    };

    let (name, templated) = match &folder_name {
        Some(f) if f.year.is_some() || !f.ids.is_empty() => {
            (merge_ids(f.clone(), Some(&file_name)), folder_templated)
        }
        None => (merge_ids(file_name.clone(), None), file_templated),
        Some(_) if file_name.year.is_some() => (
            merge_ids(file_name.clone(), folder_name.as_ref()),
            file_templated,
        ),
        Some(f) => (merge_ids(f.clone(), Some(&file_name)), folder_templated),
    };

    if name.name.trim().is_empty() {
        return Planned::Unmatched("no movie title".into());
    }

    let key = key(ItemType::Movie, &name);
    let mut node = ItemNode::blank(
        key.clone(),
        ItemType::Movie,
        name.name.clone(),
        sort_titles::of(&name.name),
    );
    node.year = name.year;
    node.imdb_id = name.ids.get("imdb").cloned();
    node.tmdb_id = name.ids.get("tmdb").cloned();
    node.tvdb_id = name.ids.get("tvdb").cloned();
    Planned::Placed(vec![node], vec![(file_id, key)], templated)
}

/// An episode file: the show from the top folder (else the file name), the season from the file
/// name (else its season folder); one episode node and link per episode number.
fn plan_episode(file_id: i64, dirs: &[String], base: &str, templates: &Templates) -> Planned {
    let (show, folder_season) = match dirs {
        [] => (None, None),
        [show_folder] => (
            Some(read_name(templates.show_folder.as_ref(), show_folder).0),
            None,
        ),
        [show_folder, .., last] => (
            Some(read_name(templates.show_folder.as_ref(), show_folder).0),
            read_season(templates.season_folder.as_ref(), last),
        ),
    };

    let episode = match read_episode(templates.episode.as_ref(), base, folder_season) {
        Ok(e) => e,
        Err(reason) => return Planned::Unmatched(reason),
    };
    let show = match show.or_else(|| episode.show.clone()) {
        Some(s) if !s.name.trim().is_empty() => s,
        _ => return Planned::Unmatched("no show name".into()),
    };

    let season = episode.season;
    let show_key = key(ItemType::Show, &show);
    let season_key = format!("{show_key}/season:{season}");

    let mut show_node = ItemNode::blank(
        show_key.clone(),
        ItemType::Show,
        show.name.clone(),
        sort_titles::of(&show.name),
    );
    show_node.year = show.year;
    show_node.imdb_id = show.ids.get("imdb").cloned();
    show_node.tmdb_id = show.ids.get("tmdb").cloned();
    show_node.tvdb_id = show.ids.get("tvdb").cloned();

    let mut season_node = ItemNode::blank(
        season_key.clone(),
        ItemType::Season,
        if season == 0 {
            "Specials".to_string()
        } else {
            format!("Season {season}")
        },
        sort_titles::number(season),
    );
    season_node.parent_key = Some(show_key.clone());
    season_node.season_number = Some(season);

    let mut nodes = vec![show_node, season_node];
    let mut links = Vec::new();
    for &n in &episode.episodes {
        let title = match (&episode.title, episode.episodes.len()) {
            (Some(t), 1) => t.clone(),
            _ => format!("Episode {n}"),
        };
        let mut node = ItemNode::blank(
            episode_key(&show_key, season, n),
            ItemType::Episode,
            title,
            sort_titles::number(n),
        );
        node.parent_key = Some(season_key.clone());
        node.season_number = Some(season);
        node.episode_number = Some(n);
        links.push((file_id, node.key.clone()));
        nodes.push(node);
    }

    Planned::Placed(nodes, links, episode.templated)
}

/// An item's stable identity: an external id when the name has one (so renaming the folder
/// keeps the item), otherwise title and year. `"show:imdb:tt0436992"`, `"movie:alien:1979"`.
pub fn key(item_type: ItemType, name: &Name) -> String {
    for id in ["imdb", "tvdb", "tmdb"] {
        if let Some(value) = name.ids.get(id) {
            return format!("{}:{id}:{value}", item_type.as_str()).to_lowercase();
        }
    }
    format!(
        "{}:{}:{}",
        item_type.as_str(),
        sort_titles::key_of(&name.name),
        name.year.map(|y| y.to_string()).unwrap_or_default()
    )
}

/// Episode numbers, season and title from a file name: the template when it matches and a
/// season is known (from it or the folder), else the built-in patterns.
fn read_episode(
    template: Option<&NamingTemplate>,
    base: &str,
    folder_season: Option<i64>,
) -> Result<Episode, String> {
    if let Some(template) = template
        && let Some(m) = template.match_name(base)
        && let (Some(season), Some(episodes)) = (m.season.or(folder_season), m.episodes.clone())
    {
        return Ok(Episode {
            season,
            episodes,
            title: m.episode_title,
            show: m.title.map(|name| Name {
                name,
                year: m.year,
                ids: m.ids,
            }),
            templated: true,
        });
    }
    match names::parse_episode(base) {
        None => Err("no episode number".into()),
        Some(r) => Ok(Episode {
            season: r.season,
            episodes: r.episodes,
            title: r.title,
            show: Some(names::parse_name(&r.before)),
            templated: false,
        }),
    }
}

/// A name read with the template, else the built-in patterns; true when the template read it.
fn read_name(template: Option<&NamingTemplate>, text: &str) -> (Name, bool) {
    if let Some(m) = template.and_then(|t| t.match_name(text)) {
        return (
            Name {
                name: m.title.unwrap_or_default(),
                year: m.year,
                ids: m.ids,
            },
            true,
        );
    }
    (names::parse_name(text), false)
}

/// A season folder's number, with the template else the built-in patterns; None if neither.
fn read_season(template: Option<&NamingTemplate>, folder: &str) -> Option<i64> {
    template
        .and_then(|t| t.match_name(folder))
        .and_then(|m| m.season)
        .or_else(|| names::parse_season_folder(folder))
}

/// The chosen name with any ids it lacks taken from the other name.
fn merge_ids(mut chosen: Name, other: Option<&Name>) -> Name {
    if let Some(other) = other {
        let mut ids: BTreeMap<String, String> = other.ids.clone();
        ids.extend(chosen.ids.clone());
        chosen.ids = ids;
    }
    chosen
}

fn episode_key(show_key: &str, season: i64, n: i64) -> String {
    format!("{show_key}/episode:{season}:{n}")
}

#[cfg(test)]
mod tests {
    //! test/thalia/scanner/organize_test.exs
    use super::*;

    fn files(paths: &[&str]) -> Vec<PlanFile> {
        paths
            .iter()
            .enumerate()
            .map(|(i, p)| PlanFile {
                id: i as i64 + 1,
                path: p.to_string(),
            })
            .collect()
    }

    fn compile(source: &str) -> NamingTemplate {
        naming_template::compile(source).unwrap()
    }

    fn titles(plan: &Plan) -> BTreeMap<String, String> {
        plan.nodes
            .iter()
            .map(|(k, n)| (k.clone(), n.title.clone()))
            .collect()
    }

    fn movies() -> PlanLibrary {
        PlanLibrary {
            library_type: "movies".into(),
            roots: vec!["E:/Movies".into(), "E:/Movies/Kids".into()],
        }
    }

    fn shows() -> PlanLibrary {
        PlanLibrary {
            library_type: "shows".into(),
            roots: vec!["E:/TV".into()],
        }
    }

    fn sorted_links(plan: &Plan) -> Vec<(i64, String)> {
        let mut links = plan.links.clone();
        links.sort();
        links
    }

    #[test]
    fn places_movies_by_folder_or_file_name_and_skips_extras_samples_and_strays() {
        let templates = Templates {
            movie_folder: Some(compile(
                "{Movie CleanTitle} ({Release Year}) {tmdb-{TmdbId}}",
            )),
            ..Default::default()
        };
        let plan = plan(
            &movies(),
            &files(&[
                "E:/Movies/Alien (1979) {tmdb-348}/Alien.mkv",
                "E:/Movies/Alien (1979) {tmdb-348}/Alien.Directors.Cut.mkv",
                "E:/Movies/Alien (1979) {tmdb-348}/Extras/Making of.mkv",
                "E:/Movies/Sci-Fi/Blade Runner (1982).mkv",
                "E:/Movies/Kids/Up (2009)/Up-sample.mkv",
                "E:/Movies/Kids/Up (2009)/Up.mkv",
                "E:/Movies/(2001)/(2001).mkv",
                "D:/Elsewhere/x.mkv",
            ]),
            &templates,
        );

        assert_eq!(
            titles(&plan),
            BTreeMap::from([
                ("movie:tmdb:348".to_string(), "Alien".to_string()),
                (
                    "movie:bladerunner:1982".to_string(),
                    "Blade Runner".to_string()
                ),
                ("movie:up:2009".to_string(), "Up".to_string()),
            ])
        );
        assert_eq!(
            sorted_links(&plan),
            vec![
                (1, "movie:tmdb:348".to_string()),
                (2, "movie:tmdb:348".to_string()),
                (4, "movie:bladerunner:1982".to_string()),
                (6, "movie:up:2009".to_string()),
            ]
        );
        assert_eq!(
            (
                plan.by_template,
                plan.by_fallback,
                plan.skipped,
                plan.unmatched
            ),
            (2, 2, 2, 2)
        );
        assert_eq!(plan.examples.len(), 2);
    }

    #[test]
    fn merges_ids_from_the_folder_and_the_file() {
        let plan = plan(
            &movies(),
            &files(&["E:/Movies/Alien (1979) {tmdb-348}/Alien {imdb-tt0078748}.mkv"]),
            &Templates::default(),
        );
        let node = &plan.nodes["movie:imdb:tt0078748"];
        assert_eq!(node.imdb_id.as_deref(), Some("tt0078748"));
        assert_eq!(node.tmdb_id.as_deref(), Some("348"));
        assert_eq!(node.year, Some(1979));
    }

    #[test]
    fn builds_the_show_season_and_episode_tree() {
        let templates = Templates {
            episode: Some(compile(
                "{Series TitleYear} - S{season:00}E{episode:00} - {Episode CleanTitle} [{Quality Full}]",
            )),
            ..Default::default()
        };
        let plan = plan(
            &shows(),
            &files(&[
                "E:/TV/Peacemaker (2022) {imdb-tt13146488}/Season 01/Peacemaker (2022) - S01E04 - The Choad Less Traveled [Bluray-1080p].mkv",
                "E:/TV/Firefly/Specials/Firefly.S00E01.Serenity.Pilot.720p.mkv",
            ]),
            &templates,
        );

        let show = "show:imdb:tt13146488";
        let s = &plan.nodes[show];
        assert_eq!(s.item_type, ItemType::Show);
        assert_eq!(s.title, "Peacemaker");
        assert_eq!(s.year, Some(2022));
        assert_eq!(s.parent_key, None);

        let season = &plan.nodes["show:imdb:tt13146488/season:1"];
        assert_eq!(season.item_type, ItemType::Season);
        assert_eq!(season.parent_key.as_deref(), Some(show));

        let ep = &plan.nodes["show:imdb:tt13146488/episode:1:4"];
        assert_eq!(ep.item_type, ItemType::Episode);
        assert_eq!(ep.title, "The Choad Less Traveled");
        assert_eq!(
            ep.parent_key.as_deref(),
            Some("show:imdb:tt13146488/season:1")
        );
        assert_eq!((ep.season_number, ep.episode_number), (Some(1), Some(4)));

        let specials = &plan.nodes["show:firefly:/season:0"];
        assert_eq!(specials.title, "Specials");
        assert_eq!(specials.season_number, Some(0));

        assert_eq!((plan.by_template, plan.by_fallback), (1, 1));
    }

    #[test]
    fn a_real_episode_title_replaces_a_placeholder_but_not_the_other_way_round() {
        let plan = plan(
            &shows(),
            &files(&[
                "E:/TV/Firefly/Season 01/Firefly - S01E01-E02 - Serenity.mkv",
                "E:/TV/Firefly/Season 01/Firefly - S01E01 - Serenity Part 1.mkv",
                "E:/TV/Firefly/Season 01/Firefly - S01E03 - The Train Job.mkv",
                "E:/TV/Firefly/Season 01/Firefly - S01E03.mkv",
                "E:/TV/Firefly/Extras/Gag Reel.mkv",
                "E:/TV/Firefly/notes.mkv",
            ]),
            &Templates::default(),
        );

        assert_eq!(
            titles(&plan),
            BTreeMap::from([
                ("show:firefly:".to_string(), "Firefly".to_string()),
                ("show:firefly:/season:1".to_string(), "Season 1".to_string()),
                (
                    "show:firefly:/episode:1:1".to_string(),
                    "Serenity Part 1".to_string()
                ),
                (
                    "show:firefly:/episode:1:2".to_string(),
                    "Episode 2".to_string()
                ),
                (
                    "show:firefly:/episode:1:3".to_string(),
                    "The Train Job".to_string()
                ),
            ])
        );
        assert_eq!(
            sorted_links(&plan),
            vec![
                (1, "show:firefly:/episode:1:1".to_string()),
                (1, "show:firefly:/episode:1:2".to_string()),
                (2, "show:firefly:/episode:1:1".to_string()),
                (3, "show:firefly:/episode:1:3".to_string()),
                (4, "show:firefly:/episode:1:3".to_string()),
            ]
        );
        assert_eq!((plan.skipped, plan.unmatched), (1, 1));
    }

    #[test]
    fn rejects_files_without_a_show_name_or_episode_number() {
        let plan = plan(
            &shows(),
            &files(&[
                "E:/TV/(2005)/Season 01/S01E01.mkv",
                "E:/TV/Firefly/Serenity.mkv",
            ]),
            &Templates::default(),
        );
        assert!(plan.nodes.is_empty());
        assert_eq!(plan.unmatched, 2);
    }

    #[test]
    fn keeps_at_most_50_unmatched_examples() {
        let paths: Vec<String> = (1..=60).map(|n| format!("D:/Elsewhere/{n}.mkv")).collect();
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let plan = plan(
            &PlanLibrary {
                library_type: "movies".into(),
                roots: vec!["E:/Movies".into()],
            },
            &files(&paths),
            &Templates::default(),
        );
        assert_eq!(plan.unmatched, 60);
        assert_eq!(plan.examples.len(), 50);
    }

    #[test]
    fn keys_by_external_id_when_there_is_one_else_by_title_and_year() {
        let name = |n: &str, year: Option<i64>, ids: &[(&str, &str)]| Name {
            name: n.into(),
            year,
            ids: ids
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        };
        assert_eq!(
            key(
                ItemType::Show,
                &name(
                    "Doctor Who",
                    Some(2005),
                    &[("tvdb", "78804"), ("imdb", "TT0436992")]
                )
            ),
            "show:imdb:tt0436992"
        );
        assert_eq!(
            key(
                ItemType::Movie,
                &name("The Amélie Show (US)", Some(2001), &[])
            ),
            "movie:theamelieshowus:2001"
        );
        assert_eq!(
            key(ItemType::Show, &name("Firefly", None, &[])),
            "show:firefly:"
        );
    }
}
