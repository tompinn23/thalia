//! Port of lib/thalia/subtitles/complexity.ex.
//!
//! How much an ASS script asks of whatever draws it, from its events' override tags, how many
//! there are a minute and how many are on screen at once. Pure.
//!
//! * `Typeset`: drawings, transforms, movement, clips or karaoke, or very dense or crowded:
//!   signs and songs, which a player converting to WebVTT can't show
//! * `Styled`: some positioning, fades, colours or rotation, at normal density
//! * `Plain`: dialogue only

use std::sync::LazyLock;

use regex::Regex;

pub use crate::media::Complexity;

const TYPESET_EVENTS_PER_MINUTE: i64 = 150;
const TYPESET_AT_ONCE: i64 = 12;

static TYPESET_TAGS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"\\p[1-9]",
        r"\\t\(",
        r"\\move\(",
        r"\\i?clip\(",
        r"\\(?:k[fo]?|K)\d",
    ]
    .iter()
    .map(|r| Regex::new(r).unwrap())
    .collect()
});
static STYLED_TAGS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"\\(?:pos|org)\(|\\an?\d",
        r"\\fade?\(",
        r"\\[1-4]?c&|\\[1-4]a&|\\alpha&",
        r"\\fr[xyz]?-?\d",
    ]
    .iter()
    .map(|r| Regex::new(r).unwrap())
    .collect()
});

/// The level of an ASS script; one without events is `Plain`.
pub fn classify(script: &str) -> Complexity {
    let events = events(script);
    if events.is_empty() {
        return Complexity::Plain;
    }
    static OVERRIDES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([^}]*)\}").unwrap());
    let blocks: Vec<&str> = events
        .iter()
        .flat_map(|(_, _, text)| {
            OVERRIDES
                .captures_iter(text)
                .map(|c| c.get(1).unwrap().as_str())
        })
        .collect();
    let first = events.iter().map(|e| e.0).min().unwrap();
    let last = events.iter().map(|e| e.1).max().unwrap();
    let per_minute =
        (events.len() as f64 / ((last - first) as f64 / 60_000.0).max(1.0)).round() as i64;

    if any_tag(&blocks, &TYPESET_TAGS)
        || per_minute >= TYPESET_EVENTS_PER_MINUTE
        || at_once(&events) >= TYPESET_AT_ONCE
    {
        Complexity::Typeset
    } else if any_tag(&blocks, &STYLED_TAGS) {
        Complexity::Styled
    } else {
        Complexity::Plain
    }
}

/// The [Events] section's Dialogue lines as (start_ms, end_ms, text), laid out by its Format
/// line; lines without valid times are skipped.
fn events(script: &str) -> Vec<(i64, i64, String)> {
    static LINE_END: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\r\n|[\n\r\x0B\x0C\x{85}\x{2028}\x{2029}]").unwrap());
    let mut format: Option<Vec<String>> = None;
    let mut in_events = false;
    let mut acc = vec![];
    for line in LINE_END.split(script).map(str::trim) {
        if line.starts_with('[') {
            format = None;
            in_events = line.to_lowercase() == "[events]";
        } else if !in_events {
            continue;
        } else if prefixed(line, "format:") {
            format = Some(
                line.chars()
                    .skip(7)
                    .collect::<String>()
                    .split(',')
                    .map(|f| f.trim().to_lowercase())
                    .collect(),
            );
        } else if prefixed(line, "dialogue:")
            && let Some(format) = &format
        {
            let rest: String = line.chars().skip(9).collect();
            if let Some(event) = dialogue(format, &rest) {
                acc.push(event);
            }
        }
    }
    acc
}

fn prefixed(line: &str, prefix: &str) -> bool {
    line.chars()
        .take(prefix.chars().count())
        .collect::<String>()
        .to_lowercase()
        == prefix
}

fn dialogue(format: &[String], rest: &str) -> Option<(i64, i64, String)> {
    let fields: Vec<&str> = rest.splitn(format.len(), ',').collect();
    if fields.len() != format.len() {
        return None;
    }
    let value = |name: &str| {
        format
            .iter()
            .position(|f| f == name)
            .map(|i| fields[i].trim())
    };
    let start = time(value("start")?)?;
    let stop = time(value("end")?)?;
    (stop >= start).then(|| (start, stop, value("text").unwrap_or("").to_string()))
}

/// H:MM:SS.cc in ms.
fn time(value: &str) -> Option<i64> {
    static TIME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(\d+):(\d{1,2}):(\d{1,2})[.:](\d{1,3})$").unwrap());
    let c = TIME.captures(value)?;
    let n = |i: usize| c[i].parse::<i64>().ok();
    let fraction = format!("{:0<3}", &c[4]).parse::<i64>().ok()?;
    Some(((n(1)? * 60 + n(2)?) * 60 + n(3)?) * 1000 + fraction)
}

fn any_tag(blocks: &[&str], tags: &[Regex]) -> bool {
    blocks.iter().any(|b| tags.iter().any(|t| t.is_match(b)))
}

/// The most events on screen at the same moment; one ending as another starts isn't with it.
fn at_once(events: &[(i64, i64, String)]) -> i64 {
    let mut points: Vec<(i64, i64)> = events
        .iter()
        .flat_map(|(start, stop, _)| [(*start, 1), (*stop, -1)])
        .collect();
    points.sort();
    let (mut now, mut most) = (0, 0);
    for (_, step) in points {
        now += step;
        most = most.max(now);
    }
    most
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(events: &[&str]) -> String {
        format!(
            "[Script Info]\nTitle: t\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, \
             MarginR, MarginV, Effect, Text\n{}\n",
            events.join("\n")
        )
    }

    #[test]
    fn plain_dialogue() {
        let s = script(&["Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Hello, there"]);
        assert_eq!(classify(&s), Complexity::Plain);
        assert_eq!(classify("[Script Info]\nTitle: x"), Complexity::Plain);
    }

    #[test]
    fn styled_and_typeset_tags() {
        let styled = script(&["Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\an8}Top"]);
        assert_eq!(classify(&styled), Complexity::Styled);
        let typeset =
            script(&["Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\move(1,2,3,4)}Sign"]);
        assert_eq!(classify(&typeset), Complexity::Typeset);
    }

    #[test]
    fn crowded_screens_are_typeset() {
        let events: Vec<String> = (0..12)
            .map(|_| "Dialogue: 0,0:00:01.00,0:00:30.00,Default,,0,0,0,,x".to_string())
            .collect();
        let refs: Vec<&str> = events.iter().map(String::as_str).collect();
        assert_eq!(classify(&script(&refs)), Complexity::Typeset);
    }
}
