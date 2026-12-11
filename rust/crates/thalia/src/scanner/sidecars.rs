//! Port of lib/thalia/scanner/sidecars.ex: pairs subtitle files with the video they belong to,
//! and reads what their names say. Understood:
//!
//! * `Movie (2001).srt`, `Movie (2001).en.srt`, `Movie (2001).English.forced.srt`,
//!   `Movie (2001).en.sdh.ass`, `Movie (2001).en.hi.srt` (Bazarr),
//!   `Movie (2001).de.default.srt`: the video's name, then language, flags and any title, in any
//!   order.
//! * `Subs/2_English.srt` next to a single video, and `Subs/<video name>/2_English.srt` (how
//!   many releases ship them).
//! * Any subtitle in a folder with only one video, whatever its name.
//!
//! A subtitle that matches more than one video's name goes to the longest
//! (`Movie.Extended.en.srt` is the Extended cut's); one that matches none is ignored.

use std::collections::HashMap;
use std::path::Path;

use crate::db::Ts;
use crate::preferences::languages;

const EXTENSIONS: &[&str] = &[".srt", ".ass", ".ssa", ".vtt"];
const SUBS_DIRS: &[&str] = &["subs", "subtitles", "sub"];
const HEARING_IMPAIRED: &[&str] = &["sdh", "cc", "hi"];

/// A file as the walk found it.
#[derive(Clone, Debug)]
pub struct Found {
    pub path: String,
    pub size: i64,
    pub mtime: Ts,
}

/// A subtitle paired with its video: a `subtitle_files` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subtitle {
    pub file_id: i64,
    pub path: String,
    pub size_bytes: i64,
    pub mtime: Ts,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub default: bool,
    pub forced: bool,
}

struct Video {
    id: i64,
    base: String,
}

/// Whether the file name is a subtitle's.
pub fn subtitle(name: &str) -> bool {
    let ext = extension(name);
    EXTENSIONS.contains(&ext.as_str())
}

/// `.srt` for `a.SRT`: the last extension with its dot, lower-cased; "" for none.
fn extension(name: &str) -> String {
    let file = file_name(name);
    match file.rfind('.') {
        Some(i) if i > 0 => file[i..].to_lowercase(),
        _ => String::new(),
    }
}

fn file_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path)
}

fn dirname(path: &str) -> String {
    Path::new(path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

fn base_name(path: &str) -> String {
    let name = file_name(path);
    match name.rfind('.') {
        Some(i) if i > 0 => name[..i].to_string(),
        _ => name.to_string(),
    }
}

/// The subtitles that belong to one of `videos` (path => media file id).
pub fn match_videos(videos: &HashMap<String, i64>, subtitles: &[Found]) -> Vec<Subtitle> {
    let mut by_dir: HashMap<String, Vec<Video>> = HashMap::new();
    let mut sorted: Vec<_> = videos.iter().collect();
    sorted.sort();
    for (path, id) in sorted {
        by_dir.entry(dirname(path)).or_default().push(Video {
            id: *id,
            base: base_name(path),
        });
    }

    subtitles
        .iter()
        .filter_map(|found| {
            owner(&by_dir, &found.path).map(|(video, tokens)| describe(video.id, found, &tokens))
        })
        .collect()
}

/// The subtitle's video and the name's tokens that describe it.
fn owner<'a>(
    by_dir: &'a HashMap<String, Vec<Video>>,
    path: &str,
) -> Option<(&'a Video, Vec<String>)> {
    let name = base_name(path);
    let dir = dirname(path);
    let here: &[Video] = by_dir.get(&dir).map(Vec::as_slice).unwrap_or(&[]);

    if let Some(named) = longest_prefix(here, &name) {
        let rest: String = name.chars().skip(named.base.chars().count()).collect();
        return Some((named, tokens(&rest)));
    }
    if let [only] = here {
        return Some((only, tokens(&name)));
    }
    subs_folder_owner(by_dir, &dir, &name)
}

/// Movie/Subs/2_English.srt, or Season/Subs/<episode>/2_English.srt
fn subs_folder_owner<'a>(
    by_dir: &'a HashMap<String, Vec<Video>>,
    dir: &str,
    name: &str,
) -> Option<(&'a Video, Vec<String>)> {
    let parent = dirname(dir);
    let dir_name = file_name(dir);

    let video = if subs_dir(dir_name) {
        match by_dir.get(&parent).map(Vec::as_slice) {
            Some([only]) => Some(only),
            _ => None,
        }
    } else if subs_dir(file_name(&parent)) {
        by_dir.get(&dirname(&parent)).and_then(|vs| {
            vs.iter()
                .find(|v| v.base.to_lowercase() == dir_name.to_lowercase())
        })
    } else {
        None
    };

    video.map(|v| (v, tokens(name)))
}

fn subs_dir(name: &str) -> bool {
    SUBS_DIRS.contains(&name.to_lowercase().as_str())
}

/// The video whose name the subtitle's starts with, followed by a dot or nothing; the longest
/// wins.
fn longest_prefix<'a>(videos: &'a [Video], name: &str) -> Option<&'a Video> {
    let lower = name.to_lowercase();
    videos
        .iter()
        .filter(|video| {
            let base = video.base.to_lowercase();
            lower == base || lower.starts_with(&format!("{base}."))
        })
        .max_by_key(|v| v.base.chars().count())
}

/// ".en.forced" -> ["en", "forced"]; "2_English" -> ["2", "English"]
fn tokens(rest: &str) -> Vec<String> {
    rest.split(['.', '_'])
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect()
}

#[derive(Default)]
struct Read {
    language: Option<String>,
    forced: bool,
    default: bool,
    hearing_impaired: bool,
    title: Vec<String>,
}

fn describe(file_id: i64, found: &Found, tokens: &[String]) -> Subtitle {
    let mut read = Read::default();
    for token in tokens {
        read_token(token, &mut read);
    }

    let mut title = read.title.join(" ");
    if read.hearing_impaired {
        title = if title.is_empty() {
            "SDH".to_string()
        } else {
            format!("{title} (SDH)")
        };
    }

    Subtitle {
        file_id,
        path: found.path.clone(),
        size_bytes: found.size,
        mtime: found.mtime,
        codec: codec(&found.path),
        language: read.language,
        title: if title.is_empty() { None } else { Some(title) },
        default: read.default,
        forced: read.forced,
    }
}

fn read_token(token: &str, read: &mut Read) {
    let lower = token.to_lowercase();

    if lower == "forced" || lower == "foreign" {
        read.forced = true;
    } else if lower == "default" {
        read.default = true;
    // "hi" alone is Hindi; after a language, Bazarr's hearing impaired
    } else if HEARING_IMPAIRED.contains(&lower.as_str())
        && (read.language.is_some() || lower != "hi")
    {
        read.hearing_impaired = true;
    } else if read.language.is_none() && languages::code(&lower).is_some() {
        read.language = languages::code(&lower).map(str::to_string);
    // "2_English": the 2 is only an ordinal
    } else if !lower.is_empty() && lower.chars().all(|c| c.is_ascii_digit()) {
    } else {
        read.title.push(token.to_string());
    }
}

/// FFmpeg's codec name for a subtitle file's extension.
fn codec(path: &str) -> String {
    match extension(path).as_str() {
        ".srt" => "subrip".to_string(),
        ".vtt" => "webvtt".to_string(),
        other => other.trim_start_matches('.').to_string(),
    }
}

#[cfg(test)]
mod tests {
    //! test/thalia/scanner/sidecars_test.exs (the scan part is in `scanner::tests`).
    use super::*;

    fn movie() -> HashMap<String, i64> {
        HashMap::from([("/lib/Amélie (2001)/Amélie (2001).mkv".to_string(), 7)])
    }

    fn found(path: &str) -> Found {
        Found {
            path: path.to_string(),
            size: 10,
            mtime: Ts::now(),
        }
    }

    fn only(videos: &HashMap<String, i64>, subtitle: &str) -> Subtitle {
        let matched = match_videos(videos, &[found(&format!("/lib/{subtitle}"))]);
        assert_eq!(matched.len(), 1, "{subtitle}");
        matched.into_iter().next().unwrap()
    }

    #[test]
    fn reads_language_and_flags_from_the_name() {
        let s = only(&movie(), "Amélie (2001)/Amélie (2001).srt");
        assert_eq!(
            (s.file_id, s.codec.as_str(), s.language, s.title),
            (7, "subrip", None, None)
        );

        let s = only(&movie(), "Amélie (2001)/Amélie (2001).fr.forced.ass");
        assert_eq!(s.codec, "ass");
        assert_eq!(s.language.as_deref(), Some("fre"));
        assert!(s.forced && !s.default);

        let s = only(&movie(), "Amélie (2001)/Amélie (2001).German.default.srt");
        assert_eq!(s.language.as_deref(), Some("ger"));
        assert!(s.default);

        assert_eq!(
            only(&movie(), "Amélie (2001)/Amélie (2001).deu.srt")
                .language
                .as_deref(),
            Some("ger")
        );

        let s = only(&movie(), "Amélie (2001)/Amélie (2001).eng.vtt");
        assert_eq!(
            (s.language.as_deref(), s.codec.as_str()),
            (Some("eng"), "webvtt")
        );

        assert_eq!(
            only(&movie(), "Amélie (2001)/Amélie (2001).pt-BR.srt")
                .language
                .as_deref(),
            Some("por")
        );
    }

    #[test]
    fn hearing_impaired_and_titles() {
        let s = only(&movie(), "Amélie (2001)/Amélie (2001).en.sdh.srt");
        assert_eq!(
            (s.language.as_deref(), s.title.as_deref()),
            (Some("eng"), Some("SDH"))
        );

        // Bazarr's: hi after a language
        let s = only(&movie(), "Amélie (2001)/Amélie (2001).en.hi.srt");
        assert_eq!(
            (s.language.as_deref(), s.title.as_deref()),
            (Some("eng"), Some("SDH"))
        );

        // Alone, hi is Hindi
        let s = only(&movie(), "Amélie (2001)/Amélie (2001).hi.srt");
        assert_eq!((s.language.as_deref(), s.title), (Some("hin"), None));

        let s = only(
            &movie(),
            "Amélie (2001)/Amélie (2001).en.Director's Commentary.srt",
        );
        assert_eq!(s.title.as_deref(), Some("Director's Commentary"));
    }

    #[test]
    fn episodes_in_one_folder_get_their_own_and_a_loose_subtitle_among_them_none() {
        let season = HashMap::from([
            ("/lib/Show/Season 01/Show - S01E01.mkv".to_string(), 1),
            ("/lib/Show/Season 01/Show - S01E02.mkv".to_string(), 2),
        ]);
        assert_eq!(
            only(&season, "Show/Season 01/Show - S01E02.en.srt").file_id,
            2
        );
        assert!(match_videos(&season, &[found("/lib/Show/Season 01/English.srt")]).is_empty());
    }

    #[test]
    fn the_longest_matching_name_wins() {
        let cuts = HashMap::from([
            ("/lib/M/Movie.mkv".to_string(), 1),
            ("/lib/M/Movie.Extended.mkv".to_string(), 2),
        ]);
        assert_eq!(only(&cuts, "M/Movie.Extended.en.srt").file_id, 2);
        assert_eq!(only(&cuts, "M/Movie.en.srt").file_id, 1);
    }

    #[test]
    fn subs_folders_where_the_leading_number_is_only_an_ordinal() {
        let s = only(&movie(), "Amélie (2001)/Subs/2_English.srt");
        assert_eq!(
            (s.file_id, s.language.as_deref(), s.title),
            (7, Some("eng"), None)
        );

        let season = HashMap::from([
            ("/lib/S/Season 01/Show.S01E01.mkv".to_string(), 1),
            ("/lib/S/Season 01/Show.S01E02.mkv".to_string(), 2),
        ]);
        let s = only(&season, "S/Season 01/Subs/Show.S01E02/3_French.srt");
        assert_eq!((s.file_id, s.language.as_deref()), (2, Some("fre")));
    }

    #[test]
    fn a_lone_video_takes_any_subtitle_beside_it() {
        let s = only(&movie(), "Amélie (2001)/french.srt");
        assert_eq!((s.file_id, s.language.as_deref()), (7, Some("fre")));
    }
}
