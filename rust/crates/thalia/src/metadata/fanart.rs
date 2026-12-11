//! Port of lib/thalia/metadata/fanart.ex: fanart.tv: artwork only, chiefly the logos Radarr never
//! has. A movie is looked up by the TMDB or IMDb id, a show by the TVDB id, which local NFOs,
//! Sonarr or Radarr found first, so put it after them in the chain. Seasons and episodes get
//! nothing.
//!
//! For each kind, the image picked is English first, then one without text, then any other
//! language; the most liked among them.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::metadata::http;
use crate::metadata::info::Info;
use crate::metadata::provider::{self, MovieRef, ShowRef};

const BASE_URL: &str = "https://webservice.fanart.tv/v3.2";
/// The Matrix: always there, so a 200 for it proves the key works
const TEST_MOVIE: &str = "603";

/// Our kinds, by fanart.tv's fields, best first
const MOVIE_FIELDS: [(&str, &[&str]); 5] = [
    ("logo", &["hdmovielogo", "movielogo"]),
    ("poster", &["movieposter"]),
    ("backdrop", &["moviebackground"]),
    ("banner", &["moviebanner"]),
    ("thumb", &["moviethumb"]),
];
const SHOW_FIELDS: [(&str, &[&str]); 5] = [
    ("logo", &["hdtvlogo", "clearlogo"]),
    ("poster", &["tvposter"]),
    ("backdrop", &["showbackground"]),
    ("banner", &["tvbanner"]),
    ("thumb", &["tvthumb"]),
];

pub struct Loaded {
    base: String,
    key: String,
}

pub async fn load(config: provider::Config) -> Result<Loaded, String> {
    let loaded = Loaded {
        // A URL is only ever set by tests, pointing at a mock.
        base: config
            .url
            .map(|u| u.trim_end_matches('/').to_string())
            .unwrap_or_else(|| BASE_URL.to_string()),
        key: config.key.unwrap_or_default(),
    };
    loaded.get("movies", TEST_MOVIE).await?;
    Ok(loaded)
}

impl Loaded {
    pub async fn show(&self, show: &ShowRef) -> Result<Info, String> {
        match show.ids.get("tvdb") {
            None => Ok(Info::default()),
            Some(id) => self.info("tv", id, &SHOW_FIELDS).await,
        }
    }

    pub async fn movie(&self, movie: &MovieRef) -> Result<Info, String> {
        match movie.ids.get("tmdb").or_else(|| movie.ids.get("imdb")) {
            None => Ok(Info::default()),
            Some(id) => self.info("movies", id, &MOVIE_FIELDS).await,
        }
    }

    async fn info(
        &self,
        kind: &str,
        id: &str,
        fields: &[(&str, &[&str]); 5],
    ) -> Result<Info, String> {
        Ok(match self.get(kind, id).await? {
            None => Info::default(),
            Some(found) => Info {
                images: images(&found, fields),
                ..Default::default()
            },
        })
    }

    /// The decoded JSON for one movie or show; None when fanart.tv has none. Transient failures
    /// are retried, with warnings. The key is left out of error messages.
    async fn get(&self, kind: &str, id: &str) -> Result<Option<Value>, String> {
        let url = format!("{}/{kind}/{}", self.base, urlencode(id));
        let query = [("api_key", self.key.clone())];
        match http::get(&url, &[], &query).await {
            Ok(response) => {
                let status = response.status().as_u16();
                let text = response.text().await.unwrap_or_default();
                match status {
                    200 => match serde_json::from_str::<Value>(&text) {
                        Ok(body) if body.is_object() => Ok(Some(body)),
                        _ => Err(format!("GET {url}: HTTP 200: {}", slice(&text))),
                    },
                    404 => Ok(None),
                    401 | 403 => Err(format!(
                        "GET {url}: HTTP {status}, check the API key: {text}"
                    )),
                    _ => Err(format!("GET {url}: HTTP {status}: {}", slice(&text))),
                }
            }
            Err(e) => Err(format!("GET {url}: {}", e.without_url())),
        }
    }
}

fn slice(text: &str) -> String {
    text.chars().take(200).collect()
}

fn urlencode(id: &str) -> String {
    id.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn images(found: &Value, fields: &[(&str, &[&str]); 5]) -> BTreeMap<String, String> {
    fields
        .iter()
        .filter_map(|(kind, names)| {
            names
                .iter()
                .find_map(|n| best(&found[*n]))
                .map(|url| (kind.to_string(), url))
        })
        .collect()
}

fn best(images: &Value) -> Option<String> {
    let mut usable: Vec<&Value> = images
        .as_array()?
        .iter()
        .filter(|i| i["url"].as_str().is_some_and(|u| u.starts_with("http")))
        .collect();
    usable.sort_by_key(|i| (language_rank(&i["lang"]), -likes(&i["likes"])));
    usable
        .first()
        .and_then(|i| i["url"].as_str())
        .map(str::to_string)
}

/// "00" or blank: no text in the image
fn language_rank(lang: &Value) -> u8 {
    match lang.as_str() {
        Some("en") => 0,
        None | Some("") | Some("00") => 1,
        Some(_) => 2,
    }
}

fn likes(likes: &Value) -> i64 {
    match likes {
        Value::Number(n) => n.as_i64().unwrap_or(0),
        Value::String(s) => s.parse().unwrap_or(0),
        _ => 0,
    }
}
