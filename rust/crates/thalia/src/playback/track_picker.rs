//! Chooses a file's audio and subtitle tracks for a user who hasn't picked any, from their
//! preferences (Thalia.Playback.TrackPicker). Languages match whatever way they're written
//! (`en`, `eng`, `fre`, `fra`), via `preferences::languages`.

use crate::media::{MediaStream, StreamType};
use crate::preferences::Playback as Prefs;
use crate::preferences::languages;

use super::decider::text_subtitle;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Off,
    Forced,
    Always,
}

/// The audio track in the most wanted language the file has; None when none matches (the
/// caller then plays the file's default).
pub fn audio<'a>(streams: &'a [MediaStream], prefs: &Prefs) -> Option<&'a MediaStream> {
    in_first_language(
        &of_type(streams, StreamType::Audio),
        &prefs.audio_languages,
        preferred,
    )
}

/// The subtitle track the user's `subtitle_mode` asks for, given the audio that will play (None
/// when there's none); None for no subtitle.
pub fn subtitle<'a>(
    streams: &'a [MediaStream],
    audio: Option<&MediaStream>,
    prefs: &Prefs,
) -> Option<&'a MediaStream> {
    let subtitles = of_type(streams, StreamType::Subtitle);
    if subtitles.is_empty() {
        return None;
    }
    match mode(&prefs.subtitle_mode, audio, prefs) {
        Mode::Off => None,
        Mode::Forced => forced(&subtitles, audio, prefs),
        Mode::Always => full(&subtitles, prefs),
    }
}

/// The file's default track among `tracks`, else the first; None for none.
pub fn default_or_first<'a>(tracks: &[&'a MediaStream]) -> Option<&'a MediaStream> {
    tracks
        .iter()
        .find(|t| t.default)
        .or_else(|| tracks.first())
        .copied()
}

// "foreign" is a full track when the audio isn't in one of the user's languages, else forced.
fn mode(mode: &str, audio: Option<&MediaStream>, prefs: &Prefs) -> Mode {
    match mode {
        "forced" => Mode::Forced,
        "always" => Mode::Always,
        "foreign" => {
            if understands(audio, prefs) {
                Mode::Forced
            } else {
                Mode::Always
            }
        }
        _ => Mode::Off,
    }
}

// The audio is in a language the user listed, or its language isn't known.
fn understands(audio: Option<&MediaStream>, prefs: &Prefs) -> bool {
    let Some(audio) = audio else { return true };
    known_language(audio.language.as_deref()).is_none()
        || prefs
            .audio_languages
            .iter()
            .chain(&prefs.subtitle_languages)
            .any(|l| same_language(audio.language.as_deref(), Some(l)))
}

// Forced tracks in the audio's language, else in the most wanted subtitle language.
fn forced<'a>(
    subtitles: &[&'a MediaStream],
    audio: Option<&MediaStream>,
    prefs: &Prefs,
) -> Option<&'a MediaStream> {
    let forced: Vec<&MediaStream> = subtitles.iter().copied().filter(|s| s.forced).collect();
    let mut languages: Vec<Option<String>> = vec![];
    if let Some(a) = audio {
        languages.push(a.language.clone());
    }
    languages.extend(prefs.subtitle_languages.iter().cloned().map(Some));
    languages.iter().find_map(|language| {
        let matches: Vec<&MediaStream> = forced
            .iter()
            .copied()
            .filter(|t| same_language(t.language.as_deref(), language.as_deref()))
            .collect();
        if matches.is_empty() {
            None
        } else {
            text_first(&matches)
        }
    })
}

// A complete (not forced) track in the most wanted language that has one.
fn full<'a>(subtitles: &[&'a MediaStream], prefs: &Prefs) -> Option<&'a MediaStream> {
    let complete: Vec<&MediaStream> = subtitles.iter().copied().filter(|s| !s.forced).collect();
    in_first_language(&complete, &prefs.subtitle_languages, text_first)
}

fn in_first_language<'a>(
    tracks: &[&'a MediaStream],
    languages: &[String],
    choose: impl Fn(&[&'a MediaStream]) -> Option<&'a MediaStream>,
) -> Option<&'a MediaStream> {
    languages.iter().find_map(|language| {
        let matches: Vec<&MediaStream> = tracks
            .iter()
            .copied()
            .filter(|t| same_language(t.language.as_deref(), Some(language)))
            .collect();
        if matches.is_empty() {
            None
        } else {
            choose(&matches)
        }
    })
}

// Text before pictures (pictures are burned into the video), then the default, then the first.
fn text_first<'a>(tracks: &[&'a MediaStream]) -> Option<&'a MediaStream> {
    let text: Vec<&MediaStream> = tracks
        .iter()
        .copied()
        .filter(|t| text_subtitle(t.codec.as_deref()))
        .collect();
    if text.is_empty() {
        default_or_first(tracks)
    } else {
        default_or_first(&text)
    }
}

// Not commentary when there is another, then the default, then the first.
fn preferred<'a>(tracks: &[&'a MediaStream]) -> Option<&'a MediaStream> {
    let main: Vec<&MediaStream> = tracks.iter().copied().filter(|t| !commentary(t)).collect();
    if main.is_empty() {
        default_or_first(tracks)
    } else {
        default_or_first(&main)
    }
}

fn commentary(stream: &MediaStream) -> bool {
    match &stream.title {
        None => false,
        Some(title) => {
            let title = title.to_lowercase();
            title.contains("commentary") || title.contains("description")
        }
    }
}

fn same_language(a: Option<&str>, b: Option<&str>) -> bool {
    let code = known_language(a);
    code.is_some() && code == known_language(b)
}

fn known_language(language: Option<&str>) -> Option<&'static str> {
    languages::code(language?)
}

fn of_type(streams: &[MediaStream], kind: StreamType) -> Vec<&MediaStream> {
    streams.iter().filter(|s| s.stream_type == kind).collect()
}
