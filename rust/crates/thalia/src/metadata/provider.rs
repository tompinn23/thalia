//! Port of lib/thalia/metadata/provider.ex: one layer of the metadata chain: local .nfo files, a
//! Sonarr, a Radarr or fanart.tv. Each is asked about one show, season or movie, and answers
//! what it knows: an empty [`Info`] when it knows nothing, `Err(reason)` when it couldn't be asked
//! (the chain moves on, and what was known before is kept).
//!
//! The Elixir behaviour's callbacks are the methods of [`Loaded`], one provider as the chain
//! holds it for a refresh: `load` is [`load`], then `show`, `season` and `movie` per item.

use std::collections::BTreeMap;

use crate::db::models::MetadataProvider;
use crate::metadata::info::Info;
use crate::metadata::{fanart, local, radarr, sonarr};

/// What is known about a show so far, from its folder name or earlier providers.
#[derive(Clone, Debug)]
pub struct ShowRef {
    pub item_id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub ids: BTreeMap<String, String>,
    pub dir: Option<String>,
}

/// A season to look up; `episode_files` maps episode number to its files.
#[derive(Clone, Debug)]
pub struct SeasonRef {
    pub item_id: i64,
    pub number: i64,
    pub dir: Option<String>,
    pub episode_files: BTreeMap<i64, Vec<String>>,
}

/// What a provider knows about a season and, by number, its episodes.
#[derive(Clone, Debug, Default)]
pub struct SeasonInfo {
    pub season: Info,
    pub episodes: BTreeMap<i64, Info>,
}

#[derive(Clone, Debug)]
pub struct MovieRef {
    pub item_id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub ids: BTreeMap<String, String>,
    pub dir: Option<String>,
    pub files: Vec<String>,
}

/// A provider's kind, as `metadata_providers.kind` stores it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Local,
    Sonarr,
    Radarr,
    Fanart,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Local => "local",
            Kind::Sonarr => "sonarr",
            Kind::Radarr => "radarr",
            Kind::Fanart => "fanart",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        match s {
            "local" => Some(Kind::Local),
            "sonarr" => Some(Kind::Sonarr),
            "radarr" => Some(Kind::Radarr),
            "fanart" => Some(Kind::Fanart),
            _ => None,
        }
    }

    /// The provider's own name (`Provider.name/0`).
    pub fn name(self) -> &'static str {
        self.as_str()
    }
}

/// A provider's settings (`Metadata.provider_config/1`): the URL and API key; both None for the
/// local provider, and no URL for fanart.tv (tests may set one to point it at a mock).
#[derive(Clone, Debug, Default)]
pub struct Config {
    pub url: Option<String>,
    pub key: Option<String>,
}

impl Config {
    pub fn of(row: &MetadataProvider) -> Config {
        match Kind::parse(&row.kind) {
            Some(Kind::Local) | None => Config::default(),
            _ => Config {
                url: row.url.clone(),
                key: row.api_key.clone(),
            },
        }
    }
}

/// One provider as loaded for a refresh.
pub enum Loaded {
    Local,
    Sonarr(sonarr::Loaded),
    Radarr(radarr::Loaded),
    Fanart(fanart::Loaded),
}

/// Called once per refresh, before any lookup: the provider with what the lookups need, e.g.
/// everything a Sonarr manages already listed. An error skips the provider for the refresh.
pub async fn load(kind: Kind, config: Config) -> Result<Loaded, String> {
    Ok(match kind {
        Kind::Local => Loaded::Local,
        Kind::Sonarr => Loaded::Sonarr(sonarr::load(config).await?),
        Kind::Radarr => Loaded::Radarr(radarr::load(config).await?),
        Kind::Fanart => Loaded::Fanart(fanart::load(config).await?),
    })
}

impl Loaded {
    pub async fn show(&self, show: &ShowRef) -> Result<Info, String> {
        match self {
            Loaded::Local => {
                let show = show.clone();
                blocking(move || local::show(&show)).await
            }
            Loaded::Sonarr(s) => Ok(s.show(show)),
            Loaded::Radarr(_) => Ok(Info::default()),
            Loaded::Fanart(f) => f.show(show).await,
        }
    }

    pub async fn season(&self, show: &ShowRef, season: &SeasonRef) -> Result<SeasonInfo, String> {
        match self {
            Loaded::Local => {
                let (show, season) = (show.clone(), season.clone());
                blocking(move || local::season(&show, &season)).await
            }
            Loaded::Sonarr(s) => s.season(show, season).await,
            Loaded::Radarr(_) | Loaded::Fanart(_) => Ok(SeasonInfo::default()),
        }
    }

    pub async fn movie(&self, movie: &MovieRef) -> Result<Info, String> {
        match self {
            Loaded::Local => {
                let movie = movie.clone();
                blocking(move || local::movie(&movie)).await
            }
            Loaded::Sonarr(_) => Ok(Info::default()),
            Loaded::Radarr(r) => r.movie(movie).await,
            Loaded::Fanart(f) => f.movie(movie).await,
        }
    }
}

/// Local reads touch the disk (maybe a slow network share): off the async threads.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("the reader crashed: {e}"))?
}
