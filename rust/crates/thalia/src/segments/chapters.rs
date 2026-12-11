//! Port of lib/thalia/segments/chapters.ex.
//!
//! Segments from chapter titles: a chapter called "Intro", "Opening", "Credits", "Previously on"
//! and the like, of a plausible length and in a plausible place. Intros and recaps only count in
//! episodes; credits in movies too.

use std::sync::LazyLock;

use regex::Regex;

use crate::media::Chapter;

const EXACT: f64 = 0.9;
const CONTAINS: f64 = 0.6;

const INTRO: &[&str] = &[
    "intro",
    "opening",
    "op",
    "title",
    "title sequence",
    "main title",
    "opening credits",
    "opening titles",
];
const CREDITS: &[&str] = &[
    "credits",
    "ending",
    "ed",
    "outro",
    "end credits",
    "closing credits",
    "end titles",
    "closing titles",
];
const RECAP: &[&str] = &["recap", "previously", "previously on"];

const MIN_MS: i64 = 5_000;
const MAX_INTRO_MS: i64 = 4 * 60_000;
const MAX_RECAP_MS: i64 = 4 * 60_000;

/// What kind of segment a skip button is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Intro,
    Credits,
    Recap,
}

impl Kind {
    /// As stored and as the API names it.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Intro => "intro",
            Kind::Credits => "credits",
            Kind::Recap => "recap",
        }
    }
}

/// A segment found, as `Detector` saves it.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub kind: Kind,
    pub start_ms: i64,
    pub end_ms: i64,
    /// "chapter" or "fingerprint".
    pub source: &'static str,
    pub confidence: f64,
}

/// The recap, intro and credits the chapters name, the first of each kind, in that order.
pub fn classify(chapters: &[Chapter], episode: bool, duration_ms: Option<i64>) -> Vec<Found> {
    let duration = duration_ms.unwrap_or(0);
    let mut found: Vec<Found> = vec![];

    for chapter in chapters {
        let title = normalise(chapter.title.as_deref());
        let length = chapter.end_ms - chapter.start_ms;
        let position = if duration > 0 {
            chapter.start_ms as f64 / duration as f64
        } else {
            0.0
        };
        if title.is_empty() || length < MIN_MS {
            continue;
        }
        let intro = episode && length <= MAX_INTRO_MS && position < 0.6;
        let recap = episode && length <= MAX_RECAP_MS && position < 0.3;
        let recap_confidence = if RECAP.contains(&title.as_str()) {
            EXACT
        } else {
            0.0
        };
        put_new(
            &mut found,
            Kind::Intro,
            intro,
            intro_confidence(&title),
            chapter,
            duration,
        );
        put_new(
            &mut found,
            Kind::Recap,
            recap,
            recap_confidence,
            chapter,
            duration,
        );
        put_new(
            &mut found,
            Kind::Credits,
            position >= 0.5,
            credits_confidence(&title),
            chapter,
            duration,
        );
    }

    [Kind::Recap, Kind::Intro, Kind::Credits]
        .into_iter()
        .filter_map(|kind| found.iter().find(|f| f.kind == kind).cloned())
        .collect()
}

/// The chapter as the kind's segment, unless there's one already, it's out of place, or its
/// title doesn't name the kind (confidence 0).
fn put_new(
    found: &mut Vec<Found>,
    kind: Kind,
    in_place: bool,
    confidence: f64,
    chapter: &Chapter,
    duration: i64,
) {
    if in_place && confidence > 0.0 && !found.iter().any(|f| f.kind == kind) {
        let stop = if duration > 0 {
            chapter.end_ms.min(duration)
        } else {
            chapter.end_ms
        };
        found.push(Found {
            kind,
            start_ms: chapter.start_ms,
            end_ms: stop,
            source: "chapter",
            confidence,
        });
    }
}

fn intro_confidence(title: &str) -> f64 {
    if INTRO.contains(&title) {
        EXACT
    } else if title.ends_with(" opening credits") {
        CONTAINS
    } else {
        0.0
    }
}

fn credits_confidence(title: &str) -> f64 {
    if CREDITS.contains(&title) {
        EXACT
    } else if title.ends_with(" end credits") || title.ends_with(" closing credits") {
        CONTAINS
    } else {
        0.0
    }
}

/// "Opening Credits!" -> "opening credits"
fn normalise(title: Option<&str>) -> String {
    static NON_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").unwrap());
    match title {
        None => String::new(),
        Some(title) => NON_WORD
            .replace_all(&title.to_lowercase(), " ")
            .trim()
            .to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapter(start_ms: i64, end_ms: i64, title: &str) -> Chapter {
        Chapter {
            start_ms,
            end_ms,
            title: Some(title.into()),
        }
    }

    #[test]
    fn names_an_episodes_recap_intro_and_credits() {
        let chapters = [
            chapter(0, 60_000, "Previously on"),
            chapter(60_000, 150_000, "Opening Credits!"),
            chapter(150_000, 1_300_000, "Part 1"),
            chapter(1_300_000, 1_400_000, "End Credits"),
        ];
        let found = classify(&chapters, true, Some(1_400_000));
        let kinds: Vec<_> = found
            .iter()
            .map(|f| (f.kind, f.start_ms, f.confidence))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (Kind::Recap, 0, 0.9),
                (Kind::Intro, 60_000, 0.9),
                (Kind::Credits, 1_300_000, 0.9),
            ]
        );
    }

    #[test]
    fn a_movie_has_only_credits() {
        let chapters = [
            chapter(0, 40_000, "Intro"),
            chapter(40_000, 60_000, "The Alien end credits"),
        ];
        let found = classify(&chapters, false, Some(60_000));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, Kind::Credits);
        assert_eq!(found[0].confidence, 0.6);
    }

    #[test]
    fn too_short_or_out_of_place_chapters_are_left_out() {
        let chapters = [
            chapter(0, 2_000, "Intro"),
            chapter(1_000_000, 1_090_000, "Intro"),
        ];
        assert!(classify(&chapters, true, Some(1_100_000)).is_empty());
    }
}
