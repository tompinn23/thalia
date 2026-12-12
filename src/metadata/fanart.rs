//! Fanart.tv: artwork only, and no layer of the provider chain. After the chain has answered
//! for a movie, show or season, it is asked (by the TMDB, IMDb or TVDB ids the chain found) for
//! the images still missing, and for larger copies of the low-resolution ones: an image of the
//! same kind that is wider, whether the one it replaces came from a file beside the media or
//! from a provider. Episodes get nothing.
//!
//! For each kind, the image picked is English first, then one without text, then any other
//! language; the most liked among them.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::db::Ts;
use crate::db::models::MetadataProvider;
use crate::metadata::http;
use crate::metadata::{Metadata, ProviderError, clean};
use crate::validation::FieldErrors;

/// Its `metadata_providers.kind`; there is at most one such row.
pub const KIND: &str = "fanart";
pub const NAME: &str = "fanart.tv";

const BASE_URL: &str = "https://webservice.fanart.tv/v3.2";
/// The Matrix: always there, so a 200 for it proves the key works
const TEST_MOVIE: &str = "603";

/// What artwork is wanted for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    Movie,
    Show,
    /// A show's season by number, found in the show's answer.
    Season(i64),
}

/// One of our image kinds: fanart.tv's fields for it, best first, and the width it makes them
/// at. A narrower image is low resolution.
struct Slot {
    kind: &'static str,
    fields: &'static [&'static str],
    full_width: u32,
}

const fn slot(kind: &'static str, fields: &'static [&'static str], full_width: u32) -> Slot {
    Slot {
        kind,
        fields,
        full_width,
    }
}

const MOVIE: &[Slot] = &[
    slot("logo", &["hdmovielogo", "movielogo"], 800),
    slot("poster", &["movieposter"], 1000),
    slot("backdrop", &["moviebackground"], 1920),
    slot("banner", &["moviebanner"], 1000),
    slot("thumb", &["moviethumb"], 1000),
];
const SHOW: &[Slot] = &[
    slot("logo", &["hdtvlogo", "clearlogo"], 800),
    slot("poster", &["tvposter"], 1000),
    slot("backdrop", &["showbackground"], 1920),
    slot("banner", &["tvbanner"], 1000),
    slot("thumb", &["tvthumb"], 500),
];
const SEASON: &[Slot] = &[
    slot("poster", &["seasonposter"], 1000),
    slot("banner", &["seasonbanner"], 1000),
    slot("thumb", &["seasonthumb"], 500),
];

impl Subject {
    fn slots(self) -> &'static [Slot] {
        match self {
            Subject::Movie => MOVIE,
            Subject::Show => SHOW,
            Subject::Season(_) => SEASON,
        }
    }
}

/// The fanart.tv API, with a key that worked.
pub struct Fanart {
    base: String,
    key: String,
}

impl Fanart {
    /// An error when fanart.tv can't be reached or rejects the key.
    pub async fn load(config: &MetadataProvider) -> Result<Fanart, String> {
        let fanart = Fanart {
            // A URL is only ever set by tests, pointing at a mock.
            base: config
                .url
                .as_deref()
                .map(|u| u.trim_end_matches('/').to_string())
                .unwrap_or_else(|| BASE_URL.to_string()),
            key: config.api_key.clone().unwrap_or_default(),
        };
        fanart.get("movies", TEST_MOVIE).await?;
        Ok(fanart)
    }

    /// What fanart.tv has for a movie; None without a TMDB or IMDb id, or when it has nothing.
    pub async fn movie(&self, ids: &BTreeMap<String, String>) -> Result<Option<Value>, String> {
        match ids.get("tmdb").or_else(|| ids.get("imdb")) {
            None => Ok(None),
            Some(id) => self.get("movies", id).await,
        }
    }

    /// What fanart.tv has for a show and its seasons; None without a TVDB id.
    pub async fn show(&self, ids: &BTreeMap<String, String>) -> Result<Option<Value>, String> {
        match ids.get("tvdb") {
            None => Ok(None),
            Some(id) => self.get("tv", id).await,
        }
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

impl Metadata {
    /// fanart.tv's settings; None when it hasn't been given a key.
    pub async fn fanart(&self) -> sqlx::Result<Option<MetadataProvider>> {
        sqlx::query_as("SELECT * FROM metadata_providers WHERE kind = ?")
            .bind(KIND)
            .fetch_optional(&self.db)
            .await
    }

    /// Sets fanart.tv's API key; the first one also switches it on.
    pub async fn save_fanart_key(&self, api_key: &str) -> Result<(), ProviderError> {
        let Some(api_key) = clean(Some(api_key)) else {
            return Err(FieldErrors::one("api_key", "can't be blank").into());
        };
        let now = Ts::now();
        sqlx::query(
            "INSERT INTO metadata_providers (kind, name, api_key, position, enabled, \
             inserted_at, updated_at) VALUES (?, ?, ?, 0, 1, ?, ?) \
             ON CONFLICT(kind) WHERE kind = 'fanart' \
             DO UPDATE SET api_key = excluded.api_key, updated_at = excluded.updated_at",
        )
        .bind(KIND)
        .bind(NAME)
        .bind(api_key)
        .bind(now)
        .bind(now)
        .execute(&self.db)
        .await?;
        Ok(())
    }

    pub async fn set_fanart_enabled(&self, enabled: bool) -> sqlx::Result<()> {
        sqlx::query("UPDATE metadata_providers SET enabled = ?, updated_at = ? WHERE kind = ?")
            .bind(enabled)
            .bind(Ts::now())
            .bind(KIND)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    pub async fn remove_fanart(&self) -> sqlx::Result<()> {
        sqlx::query("DELETE FROM metadata_providers WHERE kind = ?")
            .bind(KIND)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// What fanart.tv's answer `found` changes about `images`: the kinds to set, and why any
    /// low-resolution image couldn't be compared (it is kept).
    pub async fn artwork_from(
        &self,
        found: &Value,
        subject: Subject,
        images: &BTreeMap<String, String>,
    ) -> (BTreeMap<String, String>, Vec<String>) {
        let mut changes = BTreeMap::new();
        let mut errors = Vec::new();
        for slot in subject.slots() {
            let candidates = candidates(found, subject, slot.fields);
            let pick = match images.get(slot.kind) {
                None => Ok(candidates.into_iter().next()),
                Some(current) if candidates.is_empty() || candidates.contains(current) => Ok(None),
                Some(current) => self.larger(current, slot.full_width, candidates).await,
            };
            match pick {
                Ok(Some(url)) => {
                    changes.insert(slot.kind.to_string(), url);
                }
                Ok(None) => {}
                Err(reason) => errors.push(reason),
            }
        }
        (changes, errors)
    }

    /// The first candidate wider than `current`, when `current` is narrower than `full_width`.
    async fn larger(
        &self,
        current: &str,
        full_width: u32,
        candidates: Vec<String>,
    ) -> Result<Option<String>, String> {
        let width = self.image_width(current).await?;
        if width >= full_width {
            return Ok(None);
        }
        for url in candidates {
            if self.image_width(&url).await? > width {
                return Ok(Some(url));
            }
        }
        Ok(None)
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

/// The best image of each of the fields.
fn candidates(found: &Value, subject: Subject, fields: &[&str]) -> Vec<String> {
    fields
        .iter()
        .filter_map(|field| best(&found[*field], subject))
        .collect()
}

fn best(images: &Value, subject: Subject) -> Option<String> {
    let of_subject = |image: &Value| match subject {
        Subject::Season(number) => image["season"].as_str() == Some(number.to_string().as_str()),
        Subject::Movie | Subject::Show => true,
    };
    let mut usable: Vec<&Value> = images
        .as_array()?
        .iter()
        .filter(|i| i["url"].as_str().is_some_and(|u| u.starts_with("http")) && of_subject(i))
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
