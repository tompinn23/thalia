//! Small pure functions the pages use to turn data into text and paths:
//! "3 seasons · 24 episodes", "1h 52m", "S2 · E5", "3 days ago".

use chrono::{DateTime, Utc};

use crate::media::{DynamicRange, Item, ItemType, MediaFile, Person, Rating, StreamType};
use crate::oauth::uri::encode_www_form;

/// A positive id from a URL, or None.
pub fn parse_id(param: &str) -> Option<i64> {
    param.parse().ok().filter(|id| *id > 0)
}

pub fn search_path(query: &str) -> String {
    format!("/search?q={}", encode_www_form(query))
}

/// Where a card leads: the movie or show page, or the player for an episode.
pub fn item_path(item: &Item) -> Option<String> {
    match item.item_type {
        ItemType::Movie => Some(format!("/movies/{}", item.id)),
        ItemType::Show => Some(format!("/shows/{}", item.id)),
        ItemType::Season => item
            .parent_id
            .map(|show| format!("/shows/{show}?season={}", item.id)),
        ItemType::Episode => Some(format!("/watch/{}", item.id)),
    }
}

/// What a card's play button plays: the item itself, or a show's next episode.
pub fn play_path(item: &Item) -> Option<String> {
    match item.item_type {
        ItemType::Movie | ItemType::Episode => Some(format!("/watch/{}", item.id)),
        ItemType::Show => Some(format!("/play/{}", item.id)),
        ItemType::Season => None,
    }
}

/// Artwork scaled to fit `width`; None when the item has none of that kind.
pub fn image_url(item: &Item, kind: &str, width: u32) -> Option<String> {
    item.has_image(kind)
        .then(|| format!("/media/items/{}/images/{kind}?width={width}", item.id))
}

/// The headshot of the person at `index` in an item's people, if they have one.
pub fn person_image_url(item: &Item, person: &Person, index: usize, width: u32) -> Option<String> {
    person.image.as_ref().map(|_| {
        format!(
            "/media/items/{}/people/{index}/image?width={width}",
            item.id
        )
    })
}

/// A site and its score: `("IMDb", "7.9")`, `("Rotten Tomatoes", "83%")`.
pub fn rating_label(rating: &Rating) -> (&str, String) {
    let value = rating.value;
    match rating.source.as_str() {
        "rotten_tomatoes" => ("Rotten Tomatoes", format!("{}%", value.round())),
        "metacritic" => ("Metacritic", format!("{}", value.round())),
        "imdb" => ("IMDb", format!("{value:.1}")),
        "tmdb" => ("TMDB", format!("{value:.1}")),
        "trakt" => ("Trakt", format!("{value:.1}")),
        other => (other, format!("{value:.1}")),
    }
}

pub fn capitalize(word: &str) -> String {
    let mut characters = word.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}

/// A Windows drive letter in capitals ("e:/TV" to "E:/TV"); other paths as they are.
pub fn display_path(path: &str) -> String {
    let mut characters = path.chars();
    match (characters.next(), characters.next()) {
        (Some(drive), Some(':')) if drive.is_ascii_lowercase() => {
            format!("{}{}", drive.to_ascii_uppercase(), &path[1..])
        }
        _ => path.to_string(),
    }
}

/// "2019 · 1h 52m" for a movie, "3 seasons · 24 episodes" for a show.
pub fn item_subtitle(item: &Item) -> String {
    let year = item.year.map(|year| year.to_string());
    let parts = match item.item_type {
        ItemType::Show => [
            (item.child_count > 0).then(|| pluralize(item.child_count, "season")),
            item.episode_count
                .filter(|count| *count > 0)
                .map(|count| pluralize(count, "episode")),
        ],
        ItemType::Movie => [year, item.duration_ms.map(format_duration)],
        ItemType::Season | ItemType::Episode => [year, None],
    };
    join(parts.into_iter().flatten())
}

/// The non-empty parts with " · " between them.
pub fn join(parts: impl IntoIterator<Item = String>) -> String {
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// "1h 52m", "45m".
pub fn format_duration(ms: i64) -> String {
    let minutes = (ms as f64 / 60_000.0).round() as i64;
    match minutes / 60 {
        0 => format!("{minutes}m"),
        hours => format!("{hours}h {}m", minutes % 60),
    }
}

/// 0.0..1.0 through a movie or episode, or None when not part-way.
pub fn progress(item: &Item) -> Option<f64> {
    let position = item.watch.as_ref()?.position_ms;
    let duration = item.duration_ms?;
    (position > 0 && duration > 0).then(|| (position as f64 / duration as f64).min(1.0))
}

pub fn played(item: &Item) -> bool {
    item.watch.as_ref().is_some_and(|watch| watch.played)
}

/// "42m left" for something part-way through.
pub fn time_left(item: &Item) -> Option<String> {
    progress(item)?;
    let left = item.duration_ms? - item.watch.as_ref()?.position_ms;
    Some(format!("{} left", format_duration(left)))
}

/// "S2 · E5", "Special 3", or "" when the numbers are unknown.
pub fn episode_label(item: &Item) -> String {
    match (item.season_number, item.episode_number) {
        (_, None) => String::new(),
        (Some(0), Some(episode)) => format!("Special {episode}"),
        (None, Some(episode)) => format!("E{episode}"),
        (Some(season), Some(episode)) => format!("S{season} · E{episode}"),
    }
}

/// "Season 2", or "Specials" for season 0.
pub fn season_label(season: &Item) -> String {
    match season.season_number {
        Some(0) => "Specials".to_string(),
        Some(number) => format!("Season {number}"),
        None => season.title.clone(),
    }
}

/// Up to two initials for an item without artwork: "The Long Goodbye" is "LG".
pub fn initials(title: &str) -> String {
    let words: Vec<&str> = title.split_whitespace().collect();
    let article = words.len() > 1
        && ["the", "a", "an"]
            .iter()
            .any(|article| words[0].eq_ignore_ascii_case(article));
    words
        .iter()
        .skip(usize::from(article))
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect()
}

/// "1 title", "3 titles".
pub fn pluralize(count: i64, word: &str) -> String {
    match count {
        1 => format!("1 {word}"),
        _ => format!("{count} {word}s"),
    }
}

/// "just now", "5 minutes ago", "in 2 hours".
pub fn ago(at: DateTime<Utc>) -> String {
    let seconds = (Utc::now() - at).num_seconds();
    let amount = seconds.abs();
    let text = match amount {
        0..45 => return "just now".to_string(),
        45..3600 => pluralize((amount / 60).max(1), "minute"),
        3600..86_400 => pluralize(amount / 3600, "hour"),
        86_400..2_592_000 => pluralize(amount / 86_400, "day"),
        2_592_000..31_536_000 => pluralize(amount / 2_592_000, "month"),
        _ => pluralize(amount / 31_536_000, "year"),
    };
    if seconds < 0 {
        format!("in {text}")
    } else {
        format!("{text} ago")
    }
}

/// Decimal units, as a file manager writes them: "23.9 GB", "850 MB".
pub fn file_size(bytes: i64) -> String {
    let bytes = bytes as f64;
    if bytes >= 1e9 {
        format!("{:.1} GB", bytes / 1e9)
    } else if bytes >= 1e6 {
        format!("{} MB", (bytes / 1e6).round())
    } else {
        format!("{} KB", (bytes / 1e3).round().max(1.0))
    }
}

/// The few facts about a file worth a badge: resolution, video codec, HDR, audio layout and
/// size.
pub fn file_badges(file: &MediaFile) -> Vec<String> {
    let video = file
        .streams
        .iter()
        .find(|s| s.stream_type == StreamType::Video && !s.attached_pic);
    let mut audios = file
        .streams
        .iter()
        .filter(|s| s.stream_type == StreamType::Audio);
    let first = audios.clone().next();
    let audio = audios.find(|s| s.default).or(first);

    let resolution = video.and_then(|v| v.height).map(|height| match height {
        2000.. => "4K",
        1000.. => "1080p",
        700.. => "720p",
        _ => "SD",
    });
    let range = video
        .and_then(|v| v.dynamic_range)
        .and_then(|range| match range {
            DynamicRange::Sdr => None,
            DynamicRange::Hdr10 => Some("HDR10"),
            DynamicRange::Hlg => Some("HLG"),
            _ => Some("Dolby Vision"),
        });
    [
        resolution.map(str::to_string),
        video
            .and_then(|v| v.codec.as_ref())
            .map(|c| c.to_uppercase()),
        range.map(str::to_string),
        audio.and_then(|a| a.channel_layout.clone()),
        Some(file_size(file.size_bytes)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The choices for a library's timed scans: label and minutes ("" for none).
pub const SCAN_INTERVALS: [(&str, &str); 6] = [
    ("Only when I ask", ""),
    ("Every 15 minutes", "15"),
    ("Every hour", "60"),
    ("Every 6 hours", "360"),
    ("Every day", "1440"),
    ("Every week", "10080"),
];

/// "every 6 hours", "every 90 minutes", "every day".
pub fn interval_label(minutes: i64) -> String {
    let (size, unit) = match minutes {
        m if m % 10_080 == 0 => (10_080, "week"),
        m if m % 1440 == 0 => (1440, "day"),
        m if m % 60 == 0 => (60, "hour"),
        _ => (1, "minute"),
    };
    match minutes / size {
        1 => format!("every {unit}"),
        count => format!("every {count} {unit}s"),
    }
}
