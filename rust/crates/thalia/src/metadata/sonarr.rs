//! Port of lib/thalia/metadata/sonarr.ex: a Sonarr: what it already fetched for the shows it
//! manages, numbered exactly as its files are named. [`load`] lists every series once per
//! refresh; each season then asks for its own episodes.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::metadata::arr::{self, Index, Ours};
use crate::metadata::info::Info;
use crate::metadata::provider::{self, SeasonInfo, SeasonRef, ShowRef};

/// A series as indexed by [`load`]: Sonarr's id for it, and what it knows.
#[derive(Clone)]
struct Series {
    id: i64,
    info: Info,
    season_images: BTreeMap<i64, BTreeMap<String, String>>,
}

pub struct Loaded {
    config: arr::Config,
    index: Index<Series>,
}

pub async fn load(config: provider::Config) -> Result<Loaded, String> {
    let config = arr::Config::of(&config)?;
    let all = arr::get(&config, "/series", &[]).await?;
    let all = all.as_array().cloned().unwrap_or_default();
    Ok(Loaded {
        index: arr::index(&all, series),
        config,
    })
}

fn ours(show: &ShowRef) -> Ours<'_> {
    Ours {
        ids: &show.ids,
        dir: show.dir.as_deref(),
        title: &show.title,
        year: show.year,
    }
}

impl Loaded {
    pub fn show(&self, show: &ShowRef) -> Info {
        arr::find(&self.index, &ours(show))
            .map(|s| s.info.clone())
            .unwrap_or_default()
    }

    pub async fn season(&self, show: &ShowRef, season: &SeasonRef) -> Result<SeasonInfo, String> {
        let Some(series) = arr::find(&self.index, &ours(show)) else {
            return Ok(SeasonInfo::default());
        };
        let params = [
            ("seriesId", series.id.to_string()),
            ("seasonNumber", season.number.to_string()),
            ("includeImages", "true".to_string()),
        ];
        let all = arr::get(&self.config, "/episode", &params).await?;

        let mut episodes = BTreeMap::new();
        for e in all.as_array().into_iter().flatten() {
            if let Some(n) = e["episodeNumber"].as_i64() {
                episodes.insert(n, episode(e));
            }
        }
        Ok(SeasonInfo {
            season: Info {
                images: series
                    .season_images
                    .get(&season.number)
                    .cloned()
                    .unwrap_or_default(),
                ..Default::default()
            },
            episodes,
        })
    }
}

fn series(series: &Value) -> Option<Series> {
    let id = series["id"].as_i64()?;
    // Sonarr's series status; "deleted" (gone from TVDB) says nothing about airing
    let status = series["status"]
        .as_str()
        .filter(|s| matches!(*s, "continuing" | "ended" | "upcoming"))
        .map(str::to_string);
    let mut season_images = BTreeMap::new();
    for s in series["seasons"].as_array().into_iter().flatten() {
        if let Some(n) = s["seasonNumber"].as_i64() {
            season_images.insert(n, arr::images(&s["images"]));
        }
    }
    Some(Series {
        id,
        info: Info {
            title: arr::text(series, "title"),
            overview: arr::text(series, "overview"),
            genres: arr::names(&series["genres"]),
            rating: arr::rating(&series["ratings"]),
            air_date: arr::date(&series["firstAired"]),
            network: arr::text(series, "network"),
            content_rating: arr::text(series, "certification"),
            status,
            ids: arr::ids(series),
            images: arr::images(&series["images"]),
            ..Default::default()
        },
        season_images,
    })
}

fn episode(episode: &Value) -> Info {
    Info {
        // "TBA" is Sonarr's placeholder until the episode is named
        title: arr::text(episode, "title").filter(|t| t.to_uppercase() != "TBA"),
        overview: arr::text(episode, "overview"),
        rating: arr::rating(&episode["ratings"]),
        air_date: arr::date(&episode["airDate"]),
        images: arr::images(&episode["images"]),
        ..Default::default()
    }
}
