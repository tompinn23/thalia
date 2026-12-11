//! Port of lib/thalia/metadata/radarr.ex: a Radarr: what it already fetched for the movies it
//! manages. [`load`] lists every movie once per refresh; each matched movie then asks for its
//! cast and crew. A movie of a franchise also gets its TMDB collection's id and name in `ids`,
//! under `"collection"` and `"collection-name"`.

use std::collections::{BTreeMap, HashSet};

use serde_json::Value;

use crate::metadata::arr::{self, Index, Ours};
use crate::metadata::info::{Info, Person, Rating};
use crate::metadata::provider::{self, MovieRef};

/// First of cinema, combined (Radarr 5), digital and physical release
const RELEASE_FIELDS: [&str; 4] = [
    "inCinemas",
    "releaseDate",
    "digitalRelease",
    "physicalRelease",
];

/// Radarr's key and our source name, in the fixed order ratings are listed (by source name).
const RATING_SOURCES: [(&str, &str); 5] = [
    ("imdb", "imdb"),
    ("metacritic", "metacritic"),
    ("rottenTomatoes", "rotten_tomatoes"),
    ("tmdb", "tmdb"),
    ("trakt", "trakt"),
];

#[derive(Clone)]
struct Movie {
    id: i64,
    info: Info,
}

pub struct Loaded {
    config: arr::Config,
    index: Index<Movie>,
}

pub async fn load(config: provider::Config) -> Result<Loaded, String> {
    let config = arr::Config::of(&config)?;
    let all = arr::get(&config, "/movie", &[]).await?;
    let all = all.as_array().cloned().unwrap_or_default();
    Ok(Loaded {
        index: arr::index(&all, movie),
        config,
    })
}

impl Loaded {
    pub async fn movie(&self, ours: &MovieRef) -> Result<Info, String> {
        let key = Ours {
            ids: &ours.ids,
            dir: ours.dir.as_deref(),
            title: &ours.title,
            year: ours.year,
        };
        let Some(found) = arr::find(&self.index, &key) else {
            return Ok(Info::default());
        };
        let credits = arr::get(
            &self.config,
            "/credit",
            &[("movieId", found.id.to_string())],
        )
        .await?;
        let mut info = found.info.clone();
        info.people = people(&credits);
        Ok(info)
    }
}

fn movie(movie: &Value) -> Option<Movie> {
    let id = movie["id"].as_i64()?;
    let ratings = if movie["ratings"].is_object() {
        movie["ratings"].clone()
    } else {
        Value::Object(Default::default())
    };
    let mut ids = arr::ids(movie);
    ids.extend(collection(&movie["collection"]));
    Some(Movie {
        id,
        info: Info {
            title: arr::text(movie, "title"),
            overview: arr::text(movie, "overview"),
            genres: arr::names(&movie["genres"]),
            rating: rating(&ratings),
            air_date: RELEASE_FIELDS.iter().find_map(|f| arr::date(&movie[*f])),
            network: arr::text(movie, "studio"),
            content_rating: arr::text(movie, "certification"),
            original_title: arr::text(movie, "originalTitle"),
            trailer_url: arr::text(movie, "youTubeTrailerId")
                .map(|id| format!("https://www.youtube.com/watch?v={id}")),
            ratings: ratings_of(&ratings),
            ids,
            images: arr::images(&movie["images"]),
            ..Default::default()
        },
    })
}

fn collection(collection: &Value) -> BTreeMap<String, String> {
    if !collection.is_object() {
        return BTreeMap::new();
    }
    let name = arr::text(collection, "title").or_else(|| arr::text(collection, "name"));
    match (arr::ids(collection).get("tmdb"), name) {
        (Some(id), Some(name)) => BTreeMap::from([
            ("collection".to_string(), id.clone()),
            ("collection-name".to_string(), name),
        ]),
        _ => BTreeMap::new(),
    }
}

/// Radarr 4+: {"tmdb": {"value": 7.8, "votes": ..}, "imdb": {..}}; Radarr 3: {"value": ..}
fn rating(ratings: &Value) -> Option<f64> {
    arr::rating(&ratings["tmdb"])
        .or_else(|| arr::rating(&ratings["imdb"]))
        .or_else(|| arr::rating(ratings))
}

/// Every named site that scored it, in a fixed order. Metacritic and Rotten Tomatoes always say 0
/// votes: their scores are critics', not counted votes.
fn ratings_of(ratings: &Value) -> Vec<Rating> {
    RATING_SOURCES
        .iter()
        .filter_map(|(key, source)| {
            let value = ratings[*key]["value"].as_f64()?;
            if value <= 0.0 {
                return None;
            }
            let votes = ratings[*key]["votes"].as_i64().filter(|v| *v != 0);
            Some(Rating {
                source: source.to_string(),
                value,
                votes,
            })
        })
        .collect()
}

/// Radarr's GET /credit: the cast in billing order, then the crew we keep, as listed
fn people(credits: &Value) -> Vec<Person> {
    let credits: Vec<&Value> = credits.as_array().into_iter().flatten().collect();
    let (mut cast, crew): (Vec<&Value>, Vec<&Value>) =
        credits.into_iter().partition(|c| c["type"] == "cast");
    cast.sort_by_key(|c| c["order"].as_i64().unwrap_or(i64::MAX));

    let actors = cast
        .into_iter()
        .map(|c| person(c, "actor", arr::text(c, "character")));
    let kept = crew.into_iter().filter_map(|c| {
        let kind = crew_kind(c)?;
        Some(person(c, kind, arr::text(c, "job")))
    });

    let mut seen = HashSet::new();
    actors
        .chain(kept)
        .filter(|p| !p.name.is_empty())
        .filter(|p| seen.insert((p.name.clone(), p.kind.clone(), p.role.clone())))
        .collect()
}

fn crew_kind(credit: &Value) -> Option<&'static str> {
    if credit["department"] == "Writing" {
        return Some("writer");
    }
    match credit["job"].as_str()? {
        "Director" => Some("director"),
        "Producer" | "Executive Producer" => Some("producer"),
        "Original Music Composer" => Some("composer"),
        _ => None,
    }
}

/// Its public URL, as `arr::images` picks item artwork
fn headshot(images: &Value) -> Option<String> {
    images.as_array()?.iter().find_map(|i| {
        let url = i["remoteUrl"].as_str()?;
        (i["coverType"] == "headshot" && url.starts_with("http")).then(|| url.to_string())
    })
}

/// A person with no name is dropped by the caller; its name is then empty.
fn person(credit: &Value, kind: &str, role: Option<String>) -> Person {
    Person {
        name: arr::text(credit, "personName").unwrap_or_default(),
        kind: kind.to_string(),
        role,
        image: headshot(&credit["images"]),
        tmdb_id: arr::ids(&serde_json::json!({"tmdbId": credit["personTmdbId"]}))
            .get("tmdb")
            .cloned(),
    }
}
