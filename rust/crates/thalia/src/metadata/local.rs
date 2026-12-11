//! Port of lib/thalia/metadata/local.ex: the local layer: Kodi .nfo files, as
//! Sonarr/Radarr/Kodi/Jellyfin write them:
//!
//! ```text
//! Show (2005)/tvshow.nfo                       <tvshow>
//! Show (2005)/Season 01/season.nfo             <season>
//! Show (2005)/Season 01/<episode file>.nfo     <episodedetails> (several for multi-episode files)
//! Movie (1979)/<movie file>.nfo or movie.nfo   <movie>
//! ```
//!
//! Also reads "URL" NFOs that only contain an IMDb or TMDB link. A missing NFO means nothing is
//! known; one that exists but is too big, unreadable, or neither XML nor a link is an error.
//!
//! Artwork is the image files beside them, by the names Kodi, Sonarr, Radarr, Jellyfin and Plex
//! use; `Info.images` holds their absolute paths:
//!
//! ```text
//! Show (2005)/poster.jpg  fanart.jpg  banner.jpg  logo.png  landscape.jpg
//! Show (2005)/season01-poster.jpg  season-specials-poster.jpg  season01-fanart.jpg
//! Show (2005)/Season 01/poster.jpg                    (season poster inside its folder)
//! Show (2005)/Season 01/<episode file>-thumb.jpg
//! Movie (1979)/poster.jpg  fanart.jpg ...  or  <movie file>-poster.jpg  <movie file>.jpg
//! ```
//!
//! Names are compared case-insensitively; for one name, the first extension wins in the order
//! jpg, jpeg, png, webp. A movie in a library root only gets the images named after its file,
//! since the root's `poster.jpg` isn't its own.
//!
//! Everything here reads the disk synchronously: callers run it off the async threads.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::LazyLock;

use chrono::NaiveDate;
use regex::Regex;

use crate::metadata::info::Info;
use crate::metadata::nfo::{self, Element};
use crate::metadata::provider::{MovieRef, SeasonInfo, SeasonRef, ShowRef};

const MAX_NFO_BYTES: u64 = 1_048_576;
const ID_TYPES: [&str; 3] = ["imdb", "tmdb", "tvdb"];

static IMDB_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(tt[0-9]{5,})\b").unwrap());
static TMDB_URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"themoviedb\.org/(?:movie|tv)/([0-9]+)").unwrap());

const IMAGE_EXTENSIONS: [&str; 4] = [".jpg", ".jpeg", ".png", ".webp"];

/// The names of each kind of artwork in a show's or movie's own folder, best first.
const FOLDER_NAMES: [(&str, &[&str]); 5] = [
    (
        "poster",
        &["poster", "folder", "cover", "show", "movie", "default"],
    ),
    ("backdrop", &["fanart", "backdrop", "background", "art"]),
    ("banner", &["banner"]),
    ("logo", &["logo", "clearlogo"]),
    ("thumb", &["landscape", "thumb"]),
];

type Images = HashMap<String, String>;
type Names = Vec<(String, Vec<String>)>;

fn folder_names(only: Option<&[&str]>) -> Names {
    FOLDER_NAMES
        .iter()
        .filter(|(kind, _)| only.is_none_or(|k| k.contains(kind)))
        .map(|(kind, names)| {
            (
                kind.to_string(),
                names.iter().map(|n| n.to_string()).collect(),
            )
        })
        .collect()
}

pub fn show(show: &ShowRef) -> Result<Info, String> {
    let Some(dir) = &show.dir else {
        return Ok(Info::default());
    };
    let roots = read(&Path::new(dir).join("tvshow.nfo"), "tvshow")?;
    let images = images(Some(dir))?;
    let mut info = first_info(&roots);
    info.images = found(&images, &folder_names(None));
    Ok(info)
}

pub fn season(show: &ShowRef, season_ref: &SeasonRef) -> Result<SeasonInfo, String> {
    let mut dirs: Vec<String> = Vec::new();
    for file in season_ref.episode_files.values().flatten() {
        let dir = dirname(file);
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }

    let mut season = season_info(season_ref)?;
    let show_images = images(show.dir.as_deref())?;
    let season_images = images(season_ref.dir.as_deref())?;
    let mut by_dir: HashMap<String, Images> = HashMap::new();
    for dir in &dirs {
        by_dir.insert(dir.clone(), images(Some(dir))?);
    }
    let episodes = episodes(season_ref, &by_dir)?;

    season.images = season_art(&show_images, &season_images, season_ref.number);
    Ok(SeasonInfo { season, episodes })
}

/// season01-poster.jpg and the like in the show's folder, then the season folder's own
/// poster.jpg, fanart.jpg and banner.jpg.
fn season_art(
    show_images: &Images,
    season_images: &Images,
    number: i64,
) -> BTreeMap<String, String> {
    let n = if number == 0 {
        "-specials".to_string()
    } else {
        format!("{number:02}")
    };
    let named: Names = vec![
        (
            "poster".into(),
            vec![format!("season{n}-poster"), format!("season{n}")],
        ),
        ("backdrop".into(), vec![format!("season{n}-fanart")]),
        ("banner".into(), vec![format!("season{n}-banner")]),
        (
            "thumb".into(),
            vec![format!("season{n}-landscape"), format!("season{n}-thumb")],
        ),
    ];
    let own = folder_names(Some(&["poster", "backdrop", "banner"]));
    let mut art = found(season_images, &own);
    art.extend(found(show_images, &named));
    art
}

pub fn movie(movie: &MovieRef) -> Result<Info, String> {
    let mut info = movie_nfo(movie)?;
    info.images = movie_art(movie)?;
    Ok(info)
}

/// <file>-poster.jpg, <file>.jpg, <file>-fanart.jpg and the like beside its first file, then the
/// folder's poster.jpg, fanart.jpg ... when the folder is the movie's own.
fn movie_art(movie: &MovieRef) -> Result<BTreeMap<String, String>, String> {
    let Some(file) = movie.files.first() else {
        return Ok(BTreeMap::new());
    };
    let base = basename_root(file);

    let names: Names = FOLDER_NAMES
        .iter()
        .map(|(kind, folder_names)| {
            let mut names = vec![format!("{base}-{kind}")];
            if *kind == "poster" {
                names.push(base.clone());
            }
            if *kind == "backdrop" {
                names.push(format!("{base}-fanart"));
            }
            if movie.dir.is_some() {
                names.extend(folder_names.iter().map(|n| n.to_string()));
            }
            (kind.to_string(), names)
        })
        .collect();

    let images = images(Some(&dirname(file)))?;
    Ok(found(&images, &names))
}

fn movie_nfo(movie: &MovieRef) -> Result<Info, String> {
    let mut nfos: Vec<String> = movie.files.iter().map(|f| sibling_nfo(f)).collect();
    if let Some(dir) = &movie.dir {
        nfos.push(
            Path::new(dir)
                .join("movie.nfo")
                .to_string_lossy()
                .into_owned(),
        );
    }

    // The first NFO that has a <movie>: a file's own, then the folder's.
    for nfo in nfos {
        let roots = read(Path::new(&nfo), "movie")?;
        if !roots.is_empty() {
            return Ok(first_info(&roots));
        }
    }
    Ok(Info::default())
}

fn season_info(season_ref: &SeasonRef) -> Result<Info, String> {
    match &season_ref.dir {
        None => Ok(Info::default()),
        Some(dir) => {
            let roots = read(&Path::new(dir).join("season.nfo"), "season")?;
            Ok(first_info(&roots))
        }
    }
}

fn episodes(
    season_ref: &SeasonRef,
    images_by_dir: &HashMap<String, Images>,
) -> Result<BTreeMap<i64, Info>, String> {
    // The first episode each file covers: an NFO that doesn't say which episode it describes
    // describes that one, not every episode of a multi-episode file.
    let mut first_episode: HashMap<&str, i64> = HashMap::new();
    for (number, files) in &season_ref.episode_files {
        for file in files {
            first_episode
                .entry(file)
                .and_modify(|n| *n = (*n).min(*number))
                .or_insert(*number);
        }
    }

    let mut found = BTreeMap::new();
    for (number, files) in &season_ref.episode_files {
        let thumb = episode_thumb(files, images_by_dir);
        let info = episode_info(*number, files, &first_episode)?;
        match (info, thumb) {
            (None, None) => {}
            (None, Some(thumb)) => {
                let mut info = Info::default();
                info.images.insert("thumb".into(), thumb);
                found.insert(*number, info);
            }
            (Some(info), None) => {
                found.insert(*number, info);
            }
            (Some(mut info), Some(thumb)) => {
                info.images = BTreeMap::from([("thumb".to_string(), thumb)]);
                found.insert(*number, info);
            }
        }
    }
    Ok(found)
}

/// <file>-thumb.jpg or <file>.jpg beside one of the episode's files.
fn episode_thumb(files: &[String], images_by_dir: &HashMap<String, Images>) -> Option<String> {
    files.iter().find_map(|file| {
        let base = basename_root(file);
        let images = images_by_dir.get(&dirname(file))?;
        first(images, &[format!("{base}-thumb"), base])
    })
}

/// The first <episodedetails> in the episode's files' NFOs that describes episode `number`.
fn episode_info(
    number: i64,
    files: &[String],
    first_episode: &HashMap<&str, i64>,
) -> Result<Option<Info>, String> {
    for file in files {
        let roots = read(Path::new(&sibling_nfo(file)), "episodedetails")?;
        let own_first = first_episode.get(file.as_str()).copied();
        if let Some(root) = roots.iter().find(|r| describes(r, number, own_first)) {
            return Ok(Some(info(root)));
        }
    }
    Ok(None)
}

/// A multi-episode file's NFO has one <episodedetails> per episode: match by number.
fn describes(root: &Element, number: i64, first_episode: Option<i64>) -> bool {
    match integer(child_value(root, "episode")) {
        None => Some(number) == first_episode,
        Some(episode) => episode == number,
    }
}

fn first_info(roots: &[Element]) -> Info {
    roots.first().map(info).unwrap_or_default()
}

fn info(root: &Element) -> Info {
    Info {
        title: child_value(root, "title").map(str::to_string),
        overview: child_value(root, "plot")
            .or_else(|| child_value(root, "outline"))
            .map(str::to_string),
        genres: child_values(root, "genre"),
        rating: rating(root),
        air_date: air_date(root),
        network: child_value(root, "studio").map(str::to_string),
        ids: ids(root),
        ..Default::default()
    }
}

/// <uniqueid type="imdb">, then <imdbid>/<tmdbid>/<tvdbid>, then a legacy <id>tt...</id>.
fn ids(root: &Element) -> BTreeMap<String, String> {
    let mut unique = BTreeMap::new();
    for uid in children(root, "uniqueid") {
        let kind = uid
            .attrs
            .get("type")
            .map(|t| t.to_lowercase())
            .unwrap_or_default();
        if ID_TYPES.contains(&kind.as_str()) && !uid.text.is_empty() {
            unique.entry(kind).or_insert_with(|| uid.text.clone());
        }
    }

    let mut ids = BTreeMap::new();
    if let Some(id) = child_value(root, "id")
        && id.starts_with("tt")
    {
        ids.insert("imdb".to_string(), id.to_string());
    }
    for kind in ID_TYPES {
        if let Some(id) = child_value(root, &format!("{kind}id")) {
            ids.insert(kind.to_string(), id.to_string());
        }
    }
    ids.extend(unique);
    ids
}

/// <premiered>, <aired> or <releasedate> (a date, maybe followed by a time), else <year>.
fn air_date(root: &Element) -> Option<NaiveDate> {
    match child_value(root, "premiered")
        .or_else(|| child_value(root, "aired"))
        .or_else(|| child_value(root, "releasedate"))
    {
        None => match integer(child_value(root, "year")) {
            Some(year) if (1000..=9999).contains(&year) => {
                NaiveDate::from_ymd_opt(year as i32, 1, 1)
            }
            _ => None,
        },
        Some(date) => {
            let head: String = date.chars().take(10).collect();
            NaiveDate::parse_from_str(&head, "%Y-%m-%d").ok()
        }
    }
}

/// <ratings><rating default="true"><value> (Kodi 17+), else a plain <rating>.
fn rating(root: &Element) -> Option<f64> {
    children(root, "ratings")
        .into_iter()
        .find_map(default_rating)
        .or_else(|| {
            children(root, "rating")
                .into_iter()
                .find(|r| children(r, "value").is_empty())
                .and_then(|plain| decimal(Some(&plain.text)))
        })
}

fn default_rating(ratings: &Element) -> Option<f64> {
    let all = children(ratings, "rating");
    let pick = all
        .iter()
        .find(|r| r.attrs.get("default").map(String::as_str) == Some("true"))
        .or(all.first())?;
    decimal(child_value(pick, "value"))
}

fn integer(text: Option<&str>) -> Option<i64> {
    text?.parse().ok()
}

/// `Float.parse/1` that must consume the whole text.
fn decimal(text: Option<&str>) -> Option<f64> {
    let text = text?;
    let digits = text.trim_start_matches(['+', '-']);
    if !digits.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    text.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// The root elements named `root` in the NFO at `path`.
fn read(path: &Path, root: &str) -> Result<Vec<Element>, String> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("{}: {}", path.display(), reason(&e))),
    };
    if meta.len() > MAX_NFO_BYTES {
        return Err(format!(
            "{}: {} bytes, over the {MAX_NFO_BYTES} byte limit for an NFO",
            path.display(),
            meta.len()
        ));
    }
    match std::fs::read(path) {
        Ok(bytes) => roots(path, &String::from_utf8_lossy(&bytes), root),
        Err(e) => Err(format!("{}: {}", path.display(), reason(&e))),
    }
}

fn roots(path: &Path, text: &str, root: &str) -> Result<Vec<Element>, String> {
    let parsed = nfo::parse(text).map(|elements| {
        elements
            .into_iter()
            .filter(|e| e.name == root)
            .collect::<Vec<_>>()
    });
    let link = url_root(text, root);

    match (parsed, link) {
        (Ok(found), _) if !found.is_empty() => Ok(found),
        (_, Some(link)) => Ok(vec![link]),
        (Err(reason), None) => Err(format!(
            "{}: {reason}, and no IMDb/TMDB link",
            path.display()
        )),
        (Ok(_), None) => Ok(vec![]),
    }
}

/// A "URL" NFO: just an IMDb or TMDB link, as an element holding <imdbid>/<tmdbid>.
fn url_root(text: &str, root: &str) -> Option<Element> {
    let mut ids = Vec::new();
    for (name, pattern) in [("imdbid", &*IMDB_ID), ("tmdbid", &*TMDB_URL)] {
        if let Some(c) = pattern.captures(text) {
            ids.push(Element {
                name: name.into(),
                attrs: BTreeMap::new(),
                text: c[1].to_string(),
                children: vec![],
            });
        }
    }
    (!ids.is_empty()).then(|| Element {
        name: root.into(),
        children: ids,
        ..Default::default()
    })
}

fn sibling_nfo(file: &str) -> String {
    let path = Path::new(file);
    path.with_extension("nfo").to_string_lossy().into_owned()
}

fn dirname(file: &str) -> String {
    Path::new(file)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A file's name without its directory and last extension.
fn basename_root(file: &str) -> String {
    Path::new(file)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn reason(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "no such file or directory".into(),
        std::io::ErrorKind::PermissionDenied => "permission denied".into(),
        _ => e.to_string().to_lowercase(),
    }
}

/// The images in `dir`: lower-case name without extension => path.
fn images(dir: Option<&str>) -> Result<Images, String> {
    let Some(dir) = dir else {
        return Ok(HashMap::new());
    };
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(e) => return Err(format!("{dir}: {}", reason(&e))),
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| image_rank(n).is_some())
        .collect();
    names.sort();
    names.sort_by_key(|n| image_rank(n));

    let mut images = HashMap::new();
    for name in names {
        let stem = Path::new(&name)
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        images
            .entry(stem)
            .or_insert_with(|| Path::new(dir).join(&name).to_string_lossy().into_owned());
    }
    Ok(images)
}

fn image_rank(name: &str) -> Option<usize> {
    let ext = Path::new(name)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))?;
    IMAGE_EXTENSIONS.iter().position(|e| *e == ext)
}

/// kind => path for each `(kind, names)` with an image by one of its names.
fn found(images: &Images, names_by_kind: &Names) -> BTreeMap<String, String> {
    names_by_kind
        .iter()
        .filter_map(|(kind, names)| first(images, names).map(|path| (kind.clone(), path)))
        .collect()
}

/// The first of `names` there is an image of.
fn first(images: &Images, names: &[String]) -> Option<String> {
    names
        .iter()
        .find_map(|n| images.get(&n.to_lowercase()).cloned())
}

fn children<'a>(root: &'a Element, name: &str) -> Vec<&'a Element> {
    root.children.iter().filter(|c| c.name == name).collect()
}

fn child_values(root: &Element, child: &str) -> Vec<String> {
    children(root, child)
        .into_iter()
        .map(|c| c.text.clone())
        .filter(|t| !t.is_empty())
        .collect()
}

/// The text of the first child named `child`; None when it is empty.
fn child_value<'a>(root: &'a Element, child: &str) -> Option<&'a str> {
    root.children
        .iter()
        .find(|c| c.name == child)
        .map(|c| c.text.as_str())
        .filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    //! test/thalia/metadata/local_test.exs
    use super::*;
    use std::path::PathBuf;

    fn show_ref(dir: Option<&Path>) -> ShowRef {
        ShowRef {
            item_id: 1,
            title: "Firefly".into(),
            year: Some(2002),
            ids: BTreeMap::new(),
            dir: dir.map(|d| d.to_string_lossy().into_owned()),
        }
    }

    fn write(path: &Path, text: &str) -> String {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn s(p: PathBuf) -> String {
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn reads_a_shows_tvshow_nfo() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        write(
            &dir.join("tvshow.nfo"),
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<tvshow>
  <title>Firefly</title>
  <outline>Space western.</outline>
  <genre>Drama</genre><genre></genre><genre>Sci-Fi</genre>
  <ratings>
    <rating name="imdb"><value>9.0</value></rating>
    <rating name="tvdb" default="true"><value>8.6</value></rating>
  </ratings>
  <premiered>2002-09-20</premiered>
  <studio>FOX</studio>
  <uniqueid type="tvdb" default="true">78874</uniqueid>
  <imdbid>tt0303461</imdbid>
  <thumb>https://thetvdb.com/?tab=series&id=78874</thumb>
</tvshow>
"#,
        );

        assert_eq!(
            show(&show_ref(Some(dir))).unwrap(),
            Info {
                title: Some("Firefly".into()),
                overview: Some("Space western.".into()),
                genres: vec!["Drama".into(), "Sci-Fi".into()],
                rating: Some(8.6),
                air_date: NaiveDate::from_ymd_opt(2002, 9, 20),
                network: Some("FOX".into()),
                ids: BTreeMap::from([
                    ("tvdb".to_string(), "78874".to_string()),
                    ("imdb".to_string(), "tt0303461".to_string())
                ]),
                ..Default::default()
            }
        );
    }

    #[test]
    fn knows_nothing_without_an_nfo_and_fails_on_a_broken_one() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert_eq!(show(&show_ref(Some(dir))).unwrap(), Info::default());
        assert_eq!(show(&show_ref(None)).unwrap(), Info::default());

        write(&dir.join("tvshow.nfo"), "<tvshow><title>Firefly</tvshow>");
        let message = show(&show_ref(Some(dir))).unwrap_err();
        assert!(message.contains("tvshow.nfo"), "{message}");
    }

    #[test]
    fn matches_a_multi_episode_nfo_to_episodes_by_number() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let season_dir = dir.join("Season 01");
        let double = s(season_dir.join("Firefly - S01E01-E02.mkv"));
        let single = s(season_dir.join("Firefly - S01E03.mkv"));

        write(
            &season_dir.join("season.nfo"),
            "<season><title>Season 1</title></season>",
        );
        write(
            &season_dir.join("Firefly - S01E01-E02.nfo"),
            "<episodedetails><title>Serenity</title><episode>1</episode><aired>2002-12-20</aired></episodedetails>\n\
             <episodedetails><title>Serenity, part 2</title><episode>2</episode><rating>8.9</rating></episodedetails>",
        );
        // No <episode>: it describes the first episode its file covers
        write(
            &season_dir.join("Firefly - S01E03.nfo"),
            "<episodedetails><title>Bushwhacked</title></episodedetails>",
        );

        let season_ref = SeasonRef {
            item_id: 2,
            number: 1,
            dir: Some(s(season_dir.clone())),
            episode_files: BTreeMap::from([
                (1, vec![double.clone()]),
                (2, vec![double]),
                (3, vec![single]),
                (4, vec![]),
            ]),
        };

        let answer = season(&show_ref(Some(dir)), &season_ref).unwrap();
        assert_eq!(answer.season.title.as_deref(), Some("Season 1"));
        assert_eq!(
            answer.episodes.keys().copied().collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert_eq!(answer.episodes[&1].title.as_deref(), Some("Serenity"));
        assert_eq!(
            answer.episodes[&1].air_date,
            NaiveDate::from_ymd_opt(2002, 12, 20)
        );
        assert_eq!(
            answer.episodes[&2].title.as_deref(),
            Some("Serenity, part 2")
        );
        assert_eq!(answer.episodes[&2].rating, Some(8.9));
        assert_eq!(answer.episodes[&3].title.as_deref(), Some("Bushwhacked"));
    }

    #[test]
    fn finds_a_shows_seasons_and_episodes_artwork_by_its_name() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let season_dir = dir.join("Season 01");
        let episode = s(season_dir.join("Firefly - S01E01.mkv"));
        let image = |name: &str| write(&dir.join(name), "image");

        // The first extension wins, in the order jpg, jpeg, png, webp; names ignore case
        let poster = image("Poster.jpg");
        image("poster.png");
        let fanart = image("fanart.jpeg");
        let logo = image("clearlogo.png");
        let season_poster = image("season01-poster.jpg");
        let season_fanart = image("Season 01/fanart.jpg");
        let specials = image("season-specials-poster.jpg");
        let thumb = image("Season 01/Firefly - S01E01-thumb.jpg");

        let info = show(&show_ref(Some(dir))).unwrap();
        assert_eq!(
            info.images,
            BTreeMap::from([
                ("poster".to_string(), poster),
                ("backdrop".to_string(), fanart),
                ("logo".to_string(), logo),
            ])
        );

        let season_ref = SeasonRef {
            item_id: 2,
            number: 1,
            dir: Some(s(season_dir)),
            episode_files: BTreeMap::from([(1, vec![episode])]),
        };
        let answer = season(&show_ref(Some(dir)), &season_ref).unwrap();
        // season01-poster.jpg in the show's folder before the season folder's own
        assert_eq!(
            answer.season.images,
            BTreeMap::from([
                ("poster".to_string(), season_poster),
                ("backdrop".to_string(), season_fanart),
            ])
        );
        assert_eq!(answer.episodes[&1].images["thumb"], thumb);

        let season_ref = SeasonRef {
            item_id: 3,
            number: 0,
            dir: None,
            episode_files: BTreeMap::new(),
        };
        let answer = season(&show_ref(Some(dir)), &season_ref).unwrap();
        assert_eq!(answer.season.images["poster"], specials);
    }

    #[test]
    fn a_movies_artwork_named_after_its_file_and_its_own_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let file = write(&dir.join("Alien (1979)/Alien (1979).mkv"), "");
        let named = write(&dir.join("Alien (1979)/Alien (1979)-poster.jpg"), "image");
        let fanart = write(&dir.join("Alien (1979)/fanart.jpg"), "image");

        let movie_ref = MovieRef {
            item_id: 3,
            title: "Alien".into(),
            year: Some(1979),
            ids: BTreeMap::new(),
            dir: Some(dirname(&file)),
            files: vec![file],
        };
        let info = movie(&movie_ref).unwrap();
        assert_eq!(info.images["poster"], named);
        assert_eq!(info.images["backdrop"], fanart);

        // In a library root, the folder's fanart.jpg isn't this movie's
        let in_root = MovieRef {
            dir: None,
            ..movie_ref
        };
        let info = movie(&in_root).unwrap();
        assert_eq!(info.images, BTreeMap::from([("poster".to_string(), named)]));
    }

    #[test]
    fn reads_a_movies_own_nfo_before_the_folders_and_url_nfos() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let file = s(dir.join("Alien (1979).mkv"));
        let movie_ref = MovieRef {
            item_id: 3,
            title: "Alien".into(),
            year: Some(1979),
            ids: BTreeMap::new(),
            dir: Some(s(dir.to_path_buf())),
            files: vec![file],
        };

        write(
            &dir.join("movie.nfo"),
            "https://www.themoviedb.org/movie/348-alien",
        );
        let info = movie(&movie_ref).unwrap();
        assert_eq!(
            info.ids,
            BTreeMap::from([("tmdb".to_string(), "348".to_string())])
        );

        write(
            &dir.join("Alien (1979).nfo"),
            "<movie><title>Alien</title><year>1979</year><id>tt0078748</id></movie>",
        );
        let info = movie(&movie_ref).unwrap();
        assert_eq!(info.title.as_deref(), Some("Alien"));
        assert_eq!(info.air_date, NaiveDate::from_ymd_opt(1979, 1, 1));
        assert_eq!(
            info.ids,
            BTreeMap::from([("imdb".to_string(), "tt0078748".to_string())])
        );
    }
}
