//! Small pure functions that turn media data into text and paths (ThaliaWeb.MediaHelpers):
//! "3 seasons · 24 episodes", "1h 52m", "S2 · E5", "3 days ago" ... The LiveView pages that used
//! them aren't ported; these stay for anything that shows media to people (logs, pages).

use std::sync::LazyLock;

use chrono::{DateTime, Utc};
use regex::Regex;

use super::types::{Item, ItemType, MediaFile, StreamType};

/// A positive integer id from a URL param, or None: `parse_id("12")` is 12.
pub fn parse_id(param: Option<&str>) -> Option<i64> {
    let param = param?;
    if param.starts_with('+') || param.starts_with('-') {
        return None;
    }
    param.parse::<i64>().ok().filter(|n| *n > 0)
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

/// Artwork URL, to be scaled by the server to fit `width`; None when the item has none of that
/// kind.
pub fn image_url(item: Option<&Item>, kind: &str, width: u32) -> Option<String> {
    let item = item?;
    item.has_image(kind)
        .then(|| format!("/media/items/{}/images/{kind}?width={width}", item.id))
}

/// "2019 · 1h 52m" for a movie, "3 seasons · 24 episodes" for a show.
pub fn item_subtitle(item: &Item) -> String {
    let parts: Vec<Option<String>> = match item.item_type {
        ItemType::Show => vec![
            (item.child_count > 0).then(|| pluralize(item.child_count, "season")),
            (item.episode_count.unwrap_or(0) > 0)
                .then(|| pluralize(item.episode_count.unwrap_or(0), "episode")),
        ],
        ItemType::Movie => vec![
            item.year.map(|y| y.to_string()),
            item.duration_ms.map(format_duration),
        ],
        _ => vec![item.year.map(|y| y.to_string())],
    };
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// "1h 52m", "45m".
pub fn format_duration(ms: i64) -> String {
    let minutes = (ms as f64 / 60_000.0).round() as i64;
    let hours = minutes / 60;
    if hours > 0 {
        format!("{hours}h {}m", minutes % 60)
    } else {
        format!("{minutes}m")
    }
}

/// 0.0..1.0 through a movie or episode, or None when not part-way.
pub fn progress(item: &Item) -> Option<f64> {
    let pos = item.watch.as_ref()?.position_ms;
    let dur = item.duration_ms?;
    (pos > 0 && dur > 0).then(|| (pos as f64 / dur as f64).min(1.0))
}

/// "42m left" for something part-way through, else None.
pub fn time_left(item: &Item) -> Option<String> {
    progress(item)?;
    let pos = item.watch.as_ref()?.position_ms;
    Some(format!("{} left", format_duration(item.duration_ms? - pos)))
}

/// "S2 · E5", "Special 3", or "" when the numbers are unknown.
pub fn episode_label(item: &Item) -> String {
    match (item.season_number, item.episode_number) {
        (_, None) => String::new(),
        (Some(0), Some(e)) => format!("Special {e}"),
        (None, Some(e)) => format!("E{e}"),
        (Some(s), Some(e)) => format!("S{s} · E{e}"),
    }
}

/// "Season 2", or "Specials" for season 0.
pub fn season_label(item: &Item) -> String {
    match item.season_number {
        Some(0) => "Specials".into(),
        None => item.title.clone(),
        Some(n) => format!("Season {n}"),
    }
}

static ARTICLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(the|a|an)\s+").unwrap());

/// Up to two initials for an item without artwork: "The Long Goodbye" -> "LG".
pub fn initials(title: &str) -> String {
    ARTICLE
        .replace(title, "")
        .split_whitespace()
        .take(2)
        .filter_map(|w| w.chars().next())
        .flat_map(char::to_uppercase)
        .collect()
}

/// "1 title", "3 titles".
pub fn pluralize(n: i64, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// "just now", "5 minutes ago", "in 2 hours", "3 days ago"; "–" for never.
pub fn ago(at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> String {
    let Some(at) = at else { return "–".into() };
    let seconds = (now - at).num_seconds();
    let (amount, future) = (seconds.abs(), seconds < 0);
    let text = if amount < 45 {
        None
    } else if amount < 3600 {
        Some(pluralize((amount / 60).max(1), "minute"))
    } else if amount < 86_400 {
        Some(pluralize(amount / 3600, "hour"))
    } else if amount < 30 * 86_400 {
        Some(pluralize(amount / 86_400, "day"))
    } else if amount < 365 * 86_400 {
        Some(pluralize(amount / (30 * 86_400), "month"))
    } else {
        Some(pluralize(amount / (365 * 86_400), "year"))
    };
    match text {
        None => "just now".into(),
        Some(t) if future => format!("in {t}"),
        Some(t) => format!("{t} ago"),
    }
}

/// Decimal units, as a file manager writes them: "23.9 GB", "850 MB".
pub fn file_size(bytes: i64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1e9)
    } else if bytes >= 1_000_000 {
        format!("{} MB", (bytes as f64 / 1e6).round() as i64)
    } else {
        format!("{} KB", ((bytes as f64 / 1000.0).round() as i64).max(1))
    }
}

/// The few facts about a file worth a badge: resolution, video codec, HDR, audio layout and
/// size. `["1080p", "HEVC", "HDR10", "5.1", "23.9 GB"]`.
pub fn file_badges(file: &MediaFile) -> Vec<String> {
    let video = file
        .streams
        .iter()
        .find(|s| s.stream_type == StreamType::Video && !s.attached_pic);
    let audios: Vec<_> = file
        .streams
        .iter()
        .filter(|s| s.stream_type == StreamType::Audio)
        .collect();
    let audio = audios
        .iter()
        .find(|s| s.default)
        .or(audios.first())
        .copied();
    let mut badges = vec![];
    if let Some(v) = video {
        if let Some(h) = v.height {
            badges.push(
                match h {
                    h if h >= 2000 => "4K",
                    h if h >= 1000 => "1080p",
                    h if h >= 700 => "720p",
                    _ => "SD",
                }
                .to_string(),
            );
        }
        if let Some(codec) = &v.codec {
            badges.push(codec.to_uppercase());
        }
        // SDR gets no badge.
        if let Some(dr) = v.dynamic_range {
            use super::types::DynamicRange::*;
            match dr {
                Sdr => {}
                Hdr10 => badges.push("HDR10".into()),
                Hlg => badges.push("HLG".into()),
                _ => badges.push("Dolby Vision".into()),
            }
        }
    }
    if let Some(layout) = audio.and_then(|a| a.channel_layout.clone()) {
        badges.push(layout);
    }
    badges.push(file_size(file.size_bytes));
    badges
}

/// "every 6 hours", "every 90 minutes", "every day".
pub fn interval_label(minutes: i64) -> String {
    if minutes % 10_080 == 0 {
        if minutes == 10_080 {
            "every week".into()
        } else {
            format!("every {} weeks", minutes / 10_080)
        }
    } else if minutes % 1440 == 0 {
        if minutes == 1440 {
            "every day".into()
        } else {
            format!("every {} days", minutes / 1440)
        }
    } else if minutes % 60 == 0 {
        if minutes == 60 {
            "every hour".into()
        } else {
            format!("every {} hours", minutes / 60)
        }
    } else {
        format!("every {minutes} minutes")
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::super::types::{DynamicRange, MediaStream, WatchState};
    use super::*;
    use crate::db::Ts;

    fn item(item_type: ItemType, id: i64) -> Item {
        let now = Ts::now();
        Item::from_row(&crate::db::models::Item {
            id,
            library_id: 1,
            parent_id: None,
            key: String::new(),
            item_type: item_type.as_str().into(),
            title: String::new(),
            sort_title: String::new(),
            year: None,
            season_number: None,
            episode_number: None,
            imdb_id: None,
            tmdb_id: None,
            tvdb_id: None,
            content_updated_at: None,
            added_at: now,
            updated_at: now,
        })
    }

    #[test]
    fn paths() {
        assert_eq!(
            item_path(&item(ItemType::Movie, 1)).as_deref(),
            Some("/movies/1")
        );
        assert_eq!(
            item_path(&item(ItemType::Show, 2)).as_deref(),
            Some("/shows/2")
        );
        let mut season = item(ItemType::Season, 3);
        season.parent_id = Some(2);
        assert_eq!(item_path(&season).as_deref(), Some("/shows/2?season=3"));
        assert_eq!(
            item_path(&item(ItemType::Episode, 4)).as_deref(),
            Some("/watch/4")
        );
        assert_eq!(
            play_path(&item(ItemType::Show, 2)).as_deref(),
            Some("/play/2")
        );
        assert_eq!(play_path(&item(ItemType::Season, 3)), None);

        let mut poster = item(ItemType::Movie, 5);
        poster.images = vec!["poster".into()];
        assert_eq!(
            image_url(Some(&poster), "poster", 160).as_deref(),
            Some("/media/items/5/images/poster?width=160")
        );
        assert_eq!(image_url(Some(&poster), "backdrop", 1920), None);

        assert_eq!(parse_id(Some("12")), Some(12));
        assert_eq!(parse_id(Some("0")), None);
        assert_eq!(parse_id(Some("12abc")), None);
        assert_eq!(parse_id(None), None);
    }

    #[test]
    fn text() {
        let mut movie = item(ItemType::Movie, 1);
        movie.year = Some(2019);
        movie.duration_ms = Some(112 * 60_000);
        assert_eq!(item_subtitle(&movie), "2019 · 1h 52m");
        let mut show = item(ItemType::Show, 2);
        show.child_count = 3;
        show.episode_count = Some(24);
        assert_eq!(item_subtitle(&show), "3 seasons · 24 episodes");
        show.child_count = 1;
        show.episode_count = Some(1);
        assert_eq!(item_subtitle(&show), "1 season · 1 episode");

        assert_eq!(format_duration(45 * 60_000), "45m");
        assert_eq!(format_duration(125 * 60_000), "2h 5m");

        let mut partway = item(ItemType::Movie, 1);
        partway.duration_ms = Some(100_000);
        partway.watch = Some(WatchState {
            position_ms: 25_000,
            ..Default::default()
        });
        assert_eq!(progress(&partway), Some(0.25));
        partway.watch = Some(WatchState::default());
        assert_eq!(progress(&partway), None);
        assert_eq!(progress(&item(ItemType::Movie, 1)), None);
        partway.duration_ms = Some(60 * 60_000);
        partway.watch = Some(WatchState {
            position_ms: 60_000,
            ..Default::default()
        });
        assert_eq!(time_left(&partway).as_deref(), Some("59m left"));

        let mut ep = item(ItemType::Episode, 1);
        ep.season_number = Some(2);
        ep.episode_number = Some(5);
        assert_eq!(episode_label(&ep), "S2 · E5");
        ep.season_number = Some(0);
        ep.episode_number = Some(3);
        assert_eq!(episode_label(&ep), "Special 3");
        assert_eq!(episode_label(&item(ItemType::Episode, 1)), "");
        ep.season_number = Some(0);
        assert_eq!(season_label(&ep), "Specials");
        ep.season_number = Some(4);
        assert_eq!(season_label(&ep), "Season 4");

        assert_eq!(initials("The Long Goodbye"), "LG");
        assert_eq!(initials("alien"), "A");

        let now = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
        let at = |h, m, s| Some(Utc.with_ymd_and_hms(2026, 11, 22, h, m, s).unwrap());
        assert_eq!(ago(None, now), "–");
        assert_eq!(ago(at(11, 59, 50), now), "just now");
        assert_eq!(ago(at(11, 55, 0), now), "5 minutes ago");
        assert_eq!(
            ago(
                Some(Utc.with_ymd_and_hms(2026, 11, 19, 12, 0, 0).unwrap()),
                now
            ),
            "3 days ago"
        );
        assert_eq!(ago(at(14, 0, 0), now), "in 2 hours");

        assert_eq!(interval_label(60), "every hour");
        assert_eq!(interval_label(360), "every 6 hours");
        assert_eq!(interval_label(90), "every 90 minutes");
        assert_eq!(interval_label(10_080), "every week");
    }

    #[test]
    fn file_badges_sum_up_a_file() {
        let now = Ts::now();
        let file = MediaFile {
            id: 1,
            library_id: 1,
            path: String::new(),
            size_bytes: 23_900_000_000,
            mtime: now,
            container: None,
            duration_ms: None,
            bit_rate: None,
            probe_error: None,
            probe_version: None,
            probed_at: None,
            added_at: now,
            updated_at: now,
            streams: vec![
                MediaStream {
                    stream_index: 0,
                    stream_type: StreamType::Video,
                    codec: Some("hevc".into()),
                    height: Some(2160),
                    dynamic_range: Some(DynamicRange::Hdr10),
                    ..Default::default()
                },
                MediaStream {
                    stream_index: 1,
                    stream_type: StreamType::Audio,
                    channel_layout: Some("5.1".into()),
                    default: true,
                    ..Default::default()
                },
            ],
            chapters: vec![],
        };
        assert_eq!(
            file_badges(&file),
            vec!["4K", "HEVC", "HDR10", "5.1", "23.9 GB"]
        );
    }
}
