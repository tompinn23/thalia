//! Port of lib/thalia/metadata/arr.ex: what Sonarr and Radarr have in common: the v3 API with an
//! `X-Api-Key` header, one request listing everything they manage, and those items matched to
//! ours by id, folder name, or title and year. Folders match by name only, since the mount point
//! usually differs: Sonarr's `/tv/Firefly` is our `E:/TV/Firefly`.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use chrono::NaiveDate;
use regex::Regex;
use serde_json::Value;

use crate::metadata::http;

const ID_TYPES: [&str; 3] = ["tvdb", "imdb", "tmdb"];

static NON_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").unwrap());

/// A Sonarr's or Radarr's URL (with any URL base, e.g. `/sonarr`) and API key.
#[derive(Clone, Debug)]
pub struct Config {
    pub url: String,
    pub key: String,
}

impl Config {
    /// From a provider's settings; a missing URL or key is an error as a failed request would be.
    pub fn of(config: &crate::metadata::provider::Config) -> Result<Config, String> {
        match (&config.url, &config.key) {
            (Some(url), Some(key)) => Ok(Config {
                url: url.clone(),
                key: key.clone(),
            }),
            _ => Err("the provider has no URL or API key".into()),
        }
    }
}

/// Items by match key: `tvdb:78874`, `folder:firefly`, `title:firefly:2002`, `title:firefly:`.
pub type Index<T> = HashMap<String, T>;

/// The decoded JSON at `path` under `/api/v3`. Transient failures are retried with warnings.
/// `params` are the query, shown in errors as an Elixir keyword list.
pub async fn get(config: &Config, path: &str, params: &[(&str, String)]) -> Result<Value, String> {
    let url = format!("{}/api/v3{path}", config.url.trim_end_matches('/'));
    let shown = inspect_params(params);

    match http::get(&url, &[("x-api-key", config.key.as_str())], params).await {
        Ok(response) => {
            let status = response.status().as_u16();
            let text = response.text().await.unwrap_or_default();
            match status {
                200 => serde_json::from_str(&text)
                    .map_err(|e| format!("GET {url} {shown}: not JSON: {e}")),
                401 | 403 => Err(format!(
                    "GET {url} {shown}: HTTP {status}, check the API key: {}",
                    inspect_body(&text)
                )),
                _ => Err(format!(
                    "GET {url} {shown}: HTTP {status}: {}",
                    inspect_body(&text)
                )),
            }
        }
        Err(e) => Err(format!("GET {url} {shown}: {e}")),
    }
}

/// `[seriesId: 1, includeImages: true]`: how Elixir shows a keyword list.
fn inspect_params(params: &[(&str, String)]) -> String {
    let inner: Vec<String> = params.iter().map(|(k, v)| format!("{k}: {v}")).collect();
    format!("[{}]", inner.join(", "))
}

fn inspect_body(text: &str) -> String {
    match serde_json::from_str::<Value>(text) {
        Ok(json) => json.to_string(),
        Err(_) => format!("{text:?}"),
    }
}

/// `items` (Sonarr series or Radarr movies, as JSON) as `entry` gives them, by match key.
pub fn index<T: Clone>(items: &[Value], entry: impl Fn(&Value) -> Option<T>) -> Index<T> {
    let mut index = HashMap::new();
    for item in items {
        let Some(value) = entry(item) else { continue };
        for key in keys(item) {
            index.entry(key).or_insert_with(|| value.clone());
        }
    }
    index
}

/// What `find` needs to know about one of our shows or movies.
pub struct Ours<'a> {
    pub ids: &'a BTreeMap<String, String>,
    pub dir: Option<&'a str>,
    pub title: &'a str,
    pub year: Option<i64>,
}

/// The best match for one of our shows or movies: a shared id, then its folder's name, then
/// title (and year).
pub fn find<'a, T>(index: &'a Index<T>, ours: &Ours) -> Option<&'a T> {
    let mut keys: Vec<String> = ID_TYPES
        .iter()
        .filter_map(|t| ours.ids.get(*t).map(|id| format!("{t}:{id}")))
        .collect();
    if let Some(dir) = ours.dir {
        keys.push(format!(
            "folder:{}",
            folder_name(dir).unwrap_or_default().to_lowercase()
        ));
    }
    if let Some(title) = normalize(ours.title) {
        keys.push(format!(
            "title:{title}:{}",
            ours.year.map(|y| y.to_string()).unwrap_or_default()
        ));
    }
    keys.iter().find_map(|k| index.get(k))
}

fn keys(item: &Value) -> Vec<String> {
    let mut keys: Vec<String> = ids(item)
        .into_iter()
        .map(|(kind, id)| format!("{kind}:{id}"))
        .collect();

    if let Some(name) = item["path"].as_str().and_then(folder_name) {
        keys.push(format!("folder:{}", name.to_lowercase()));
    }

    if let Some(title) = item["title"].as_str().and_then(normalize) {
        let year = match item["year"].as_i64() {
            None | Some(0) => String::new(),
            Some(y) => y.to_string(),
        };
        keys.push(format!("title:{title}:{year}"));
        keys.push(format!("title:{title}:"));
    }
    keys
}

/// Its `tvdbId`/`imdbId`/`tmdbId`; 0 or empty means unknown.
pub fn ids(item: &Value) -> BTreeMap<String, String> {
    ID_TYPES
        .iter()
        .filter_map(|t| id(&item[format!("{t}Id")]).map(|id| (t.to_string(), id)))
        .collect()
}

fn id(value: &Value) -> Option<String> {
    match value {
        Value::Number(n) => match n.as_i64() {
            Some(0) | None => None,
            Some(i) => Some(i.to_string()),
        },
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// Artwork by our kind. Uses each image's `remoteUrl` (the public CDN), never the local
/// `/MediaCover` url, which would need the API key.
pub fn images(images: &Value) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    for image in images.as_array().into_iter().flatten() {
        let (Some(kind), Some(url)) = (image["coverType"].as_str(), image["remoteUrl"].as_str())
        else {
            continue;
        };
        let our_kind = match kind.to_lowercase().as_str() {
            "poster" => "poster",
            "fanart" => "backdrop",
            "banner" => "banner",
            "clearlogo" => "logo",
            "screenshot" => "thumb",
            _ => continue,
        };
        if url.starts_with("http") {
            found
                .entry(our_kind.to_string())
                .or_insert_with(|| url.to_string());
        }
    }
    found
}

/// `{"votes": 1200, "value": 8.4}` as 8.4; None when nobody voted.
pub fn rating(ratings: &Value) -> Option<f64> {
    let value = ratings["value"].as_f64()?;
    if value > 0.0 && ratings["votes"].as_i64() != Some(0) {
        Some(value)
    } else {
        None
    }
}

/// `2005-03-26T00:00:00Z` or `2005-03-26` as a date.
pub fn date(text: &Value) -> Option<NaiveDate> {
    let head: String = text.as_str()?.chars().take(10).collect();
    NaiveDate::parse_from_str(&head, "%Y-%m-%d").ok()
}

/// The trimmed string at `key`; None when missing or blank.
pub fn text(map: &Value, key: &str) -> Option<String> {
    let trimmed = map[key].as_str()?.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// A list of genre names, blanks dropped.
pub fn names(names: &Value) -> Vec<String> {
    names
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| n.as_str())
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .collect()
}

/// The last segment of a path written by another machine, with either separator.
fn folder_name(path: &str) -> Option<&str> {
    path.split(['/', '\\']).rfind(|s| !s.is_empty())
}

fn normalize(title: &str) -> Option<String> {
    let lowered = title.to_lowercase().replace('&', "and");
    let normalized = NON_WORD.replace_all(&lowered, "").into_owned();
    (!normalized.is_empty()).then_some(normalized)
}

#[cfg(test)]
mod tests {
    //! test/thalia/metadata/arr_test.exs
    use super::*;
    use serde_json::json;

    fn series() -> Vec<Value> {
        vec![
            json!({"title": "Firefly", "year": 2002, "path": "/tv/Firefly (2002)/",
                   "tvdbId": 78874, "imdbId": "tt0303461"}),
            json!({"title": "Ghosts (US)", "year": 2021, "path": "D:\\TV\\Ghosts (US) (2021)",
                   "tvdbId": 0}),
            json!({"title": "Law & Order", "year": 0, "path": "/tv/Law and Order", "imdbId": ""}),
        ]
    }

    fn index_of() -> Index<String> {
        index(&series(), |s| s["title"].as_str().map(str::to_string))
    }

    fn ours<'a>(
        ids: &'a BTreeMap<String, String>,
        dir: Option<&'a str>,
        title: &'a str,
        year: Option<i64>,
    ) -> Ours<'a> {
        Ours {
            ids,
            dir,
            title,
            year,
        }
    }

    fn ids_of(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn matches_by_id_first_then_folder_name_then_title_and_year() {
        let index = index_of();
        let none = ids_of(&[]);
        let imdb = ids_of(&[("imdb", "tt0303461")]);
        assert_eq!(
            find(&index, &ours(&imdb, None, "Ghosts (US)", None)).map(String::as_str),
            Some("Firefly")
        );
        assert_eq!(
            find(
                &index,
                &ours(&none, Some("E:/TV/ghosts (us) (2021)"), "nope", None)
            )
            .map(String::as_str),
            Some("Ghosts (US)")
        );
        assert_eq!(
            find(&index, &ours(&none, None, "FIREFLY!", Some(2002))).map(String::as_str),
            Some("Firefly")
        );
        assert_eq!(
            find(&index, &ours(&none, None, "Law and Order", None)).map(String::as_str),
            Some("Law & Order")
        );
    }

    #[test]
    fn an_unknown_id_folder_or_year_doesnt_match() {
        let index = index_of();
        let none = ids_of(&[]);
        let zero = ids_of(&[("tvdb", "0")]);
        assert_eq!(find(&index, &ours(&zero, None, "nope", None)), None);
        assert_eq!(
            find(&index, &ours(&none, None, "Firefly", Some(2003))),
            None
        );
        assert_eq!(
            find(&index, &ours(&none, Some("E:/TV/Serenity"), "nope", None)),
            None
        );
    }

    #[test]
    fn ratings_dates_and_artwork() {
        assert_eq!(rating(&json!({"value": 8.4, "votes": 1200})), Some(8.4));
        assert_eq!(rating(&json!({"value": 8.4, "votes": 0})), None);
        assert_eq!(rating(&json!({"value": 0})), None);
        assert_eq!(rating(&Value::Null), None);
        assert_eq!(
            date(&json!("2005-03-26T00:00:00Z")),
            NaiveDate::from_ymd_opt(2005, 3, 26)
        );
        let found = images(&json!([
            {"coverType": "poster", "remoteUrl": "https://cdn/p.jpg", "url": "/MediaCover/1/poster.jpg"},
            {"coverType": "fanart", "remoteUrl": "https://cdn/f.jpg"},
            {"coverType": "poster", "remoteUrl": "https://cdn/p2.jpg"},
            {"coverType": "clearlogo", "remoteUrl": "/local"},
        ]));
        assert_eq!(found["poster"], "https://cdn/p.jpg");
        assert_eq!(found["backdrop"], "https://cdn/f.jpg");
        assert!(!found.contains_key("logo"));
    }
}
