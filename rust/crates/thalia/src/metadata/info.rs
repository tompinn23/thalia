//! Port of lib/thalia/metadata/{info,person,rating}.ex: what one provider knows about an item.
//! May be incomplete.
//!
//! * `content_rating`: the certification, e.g. "PG-13" or "TV-MA"
//! * `original_title`: the title in its original language
//! * `status`: a show's: "continuing", "ended" or "upcoming"
//! * `trailer_url`: a YouTube link
//! * `ratings`: every site's score; `rating` is the one shown
//! * `people`: cast and crew
//!
//! [`Person`] and [`Rating`] are `media::Person` / `media::Rating`: the structs stored in
//! `item_metadata.people` / `.ratings` with the keys Ecto wrote.

use std::collections::BTreeMap;

use chrono::NaiveDate;

pub use crate::media::{Person, Rating};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub title: Option<String>,
    pub overview: Option<String>,
    pub genres: Vec<String>,
    pub rating: Option<f64>,
    pub air_date: Option<NaiveDate>,
    pub network: Option<String>,
    pub content_rating: Option<String>,
    pub original_title: Option<String>,
    pub status: Option<String>,
    pub trailer_url: Option<String>,
    pub ratings: Vec<Rating>,
    pub people: Vec<Person>,
    /// "imdb", "tmdb", "tvdb", and a movie's "collection" and "collection-name".
    pub ids: BTreeMap<String, String>,
    /// kind ("poster", "backdrop", "banner", "logo", "thumb") to a file path or URL.
    pub images: BTreeMap<String, String>,
}

fn blank(text: &Option<String>) -> bool {
    text.as_deref().is_none_or(|t| t.trim().is_empty())
}

fn text(mine: Option<String>, theirs: Option<String>) -> Option<String> {
    if blank(&mine) { theirs } else { mine }
}

impl Info {
    /// This, with every empty field taken from `other`: earlier providers win.
    pub fn fill(self, other: Info) -> Info {
        let mut ids = other.ids;
        ids.extend(self.ids);
        let mut images = other.images;
        images.extend(self.images);
        Info {
            title: text(self.title, other.title),
            overview: text(self.overview, other.overview),
            genres: if self.genres.is_empty() {
                other.genres
            } else {
                self.genres
            },
            rating: self.rating.or(other.rating),
            air_date: self.air_date.or(other.air_date),
            network: text(self.network, other.network),
            content_rating: text(self.content_rating, other.content_rating),
            original_title: text(self.original_title, other.original_title),
            status: self.status.or(other.status),
            trailer_url: text(self.trailer_url, other.trailer_url),
            ratings: if self.ratings.is_empty() {
                other.ratings
            } else {
                self.ratings
            },
            people: if self.people.is_empty() {
                other.people
            } else {
                self.people
            },
            ids,
            images,
        }
    }

    /// True when no field holds anything: the provider knew nothing.
    pub fn is_empty(&self) -> bool {
        [
            &self.title,
            &self.overview,
            &self.network,
            &self.content_rating,
            &self.original_title,
            &self.trailer_url,
        ]
        .into_iter()
        .all(blank)
            && self.genres.is_empty()
            && self.rating.is_none()
            && self.air_date.is_none()
            && self.status.is_none()
            && self.ratings.is_empty()
            && self.people.is_empty()
            && self.ids.is_empty()
            && self.images.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earlier_providers_win_and_later_ones_fill_the_gaps() {
        let first = Info {
            title: Some("Firefly".into()),
            overview: Some("  ".into()),
            ids: BTreeMap::from([("tvdb".to_string(), "1".to_string())]),
            ..Default::default()
        };
        let second = Info {
            title: Some("Other".into()),
            overview: Some("Space western.".into()),
            ids: BTreeMap::from([
                ("tvdb".to_string(), "2".to_string()),
                ("imdb".to_string(), "tt1".to_string()),
            ]),
            ..Default::default()
        };
        let merged = first.fill(second);
        assert_eq!(merged.title.as_deref(), Some("Firefly"));
        assert_eq!(merged.overview.as_deref(), Some("Space western."));
        assert_eq!(merged.ids["tvdb"], "1");
        assert_eq!(merged.ids["imdb"], "tt1");
        assert!(Info::default().is_empty());
        assert!(!merged.is_empty());
    }
}
