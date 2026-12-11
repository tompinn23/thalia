//! What folder and file names say. Patterns use
//! `fancy_regex` (the patterns use lookarounds).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use fancy_regex::Regex;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("bad pattern {pattern}: {e}"))
}

static BRACED_ID: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\{(imdb|tmdb|tvdb)-([^}]+)\}"));
static BRACKETED_ID: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\[(imdb|tmdb|tvdb)id-([^\]]+)\]"));

static TRAILING_YEAR: LazyLock<Regex> = LazyLock::new(|| re(r"^(.*?)[\s_]*\(([0-9]{4})\)\s*$"));

static SEASON_FOLDER: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)^(?:season|series|staffel|saison|temporada)[\s._-]*([0-9]{1,4})$|^s([0-9]{1,4})$")
});
static SPECIALS_FOLDER: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^specials?$"));

static SXXEYY: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?<![a-z0-9])s([0-9]{1,4})[\s._-]*e([0-9]{1,4})((?:[\s._-]*-?[\s._-]*e[0-9]{1,4}|-[0-9]{1,4}(?![0-9p]))*)",
    )
});
static NXNN: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)(?<![a-z0-9])s?([0-9]{1,2})x([0-9]{2,3})((?:[-_]x?[0-9]{2,3}(?![0-9p]))*)(?![0-9p])")
});
static EXTRA_NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(-)?\s*[._ ]*e?([0-9]{1,4})"));

/// Where release info starts in a name: "[Bluray-1080p]", "-WEBRip-1080p", ".720p", ...
/// Words that also occur in titles (WEB, DVD, UHD, PROPER) only count in upper case,
/// so only the first group is case-insensitive.
static QUALITY: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?x)
    \s*\[
    | [\s._-]+
      (?=
        (?:
          (?i:bluray|blu-ray|bdrip|brrip|bdremux|web-?dl|webrip|hdtv|pdtv|sdtv|dvdrip|remux|hdrip
             |[0-9]{3,4}p|x26[45]|h\.?26[45]|hevc|xvid)
          | WEB|DVD|UHD|PROPER|REPACK
        )
        (?![A-Za-z])
      )
  ")
});

/// Scene-style year: the last year-like number, so Blade.Runner.2049.2017 is 2017.
static SCENE_YEAR: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(.+)[\s._(]+((?:19|20)[0-9]{2})(?:[\s._)\]]|$)"));
static SAMPLE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(?:^|[\s._-])sample(?:[\s._-]|$)"));

static LEADING_SEPARATORS: LazyLock<Regex> = LazyLock::new(|| re(r"^[\s._-]+"));
static TRAILING_SEPARATORS: LazyLock<Regex> = LazyLock::new(|| re(r"[\s._-]+$"));
/// Outside scene names a trailing dot belongs to the title ("The Venture Bros.").
static TRAILING_SEPARATORS_KEEP_DOT: LazyLock<Regex> = LazyLock::new(|| re(r"[\s_-]+$"));
static REPEATED_SPACES: LazyLock<Regex> = LazyLock::new(|| re(r"\s{2,}"));

/// Folders holding bonus material rather than episodes or the main feature.
const EXTRAS_DIRS: &[&str] = &[
    "extras",
    "featurettes",
    "behind the scenes",
    "deleted scenes",
    "interviews",
    "scenes",
    "shorts",
    "trailers",
    "other",
    "others",
    "samples",
    "sample",
    "bonus",
    "making of",
];

/// A show or movie name: title, year and external ids ("imdb", "tmdb", "tvdb").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name {
    pub name: String,
    pub year: Option<i64>,
    pub ids: BTreeMap<String, String>,
}

/// What an episode file's name says. `before` is the text ahead of the marker, usually the
/// show; `title` is None when there is none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EpisodeRef {
    pub season: i64,
    pub episodes: Vec<i64>,
    pub title: Option<String>,
    pub before: String,
}

fn find_start(regex: &Regex, text: &str) -> Option<usize> {
    regex.find(text).ok().flatten().map(|m| m.start())
}

fn replace_all(regex: &Regex, text: &str, with: &str) -> String {
    regex.replace_all(text, with).into_owned()
}

pub fn parse_name(name: &str) -> Name {
    let scene = scene(name);

    let mut ids = BTreeMap::new();
    let rest = collect_ids(name, &BRACED_ID, &mut ids);
    let rest = collect_ids(&rest, &BRACKETED_ID, &mut ids);
    let rest = cut_quality(&rest);

    let (rest, year) = match TRAILING_YEAR.captures(&rest).ok().flatten() {
        Some(c) => (
            c.get(1).unwrap().as_str().to_string(),
            c.get(2).unwrap().as_str().parse().ok(),
        ),
        None => match SCENE_YEAR.captures(&rest).ok().flatten() {
            Some(c) => {
                let title = c.get(1).unwrap().as_str();
                if title.trim().is_empty() {
                    (rest.clone(), None)
                } else {
                    (title.to_string(), c.get(2).unwrap().as_str().parse().ok())
                }
            }
            None => (rest.clone(), None),
        },
    };

    Name {
        name: clean(&rest, scene),
        year,
        ids,
    }
}

/// `Season 01` -> 1, `S02` -> 2, `Specials` -> 0, anything else None.
pub fn parse_season_folder(folder: &str) -> Option<i64> {
    let name = folder.trim();
    if SPECIALS_FOLDER.is_match(name).unwrap_or(false) {
        return Some(0);
    }
    let c = SEASON_FOLDER.captures(name).ok().flatten()?;
    c.get(1)
        .or_else(|| c.get(2))
        .and_then(|m| m.as_str().parse().ok())
}

/// Episode numbering in a file name without extension: `S01E02`, `S01E02-E03`, `1x02`, ...
pub fn parse_episode(name: &str) -> Option<EpisodeRef> {
    for regex in [&*SXXEYY, &*NXNN] {
        let Some(c) = regex.captures(name).ok().flatten() else {
            continue;
        };
        let whole = c.get(0).unwrap();
        let season = c.get(1).unwrap();
        let first = c.get(2).unwrap();
        let more = c.get(3).map(|m| m.as_str()).unwrap_or("");
        let Ok(first_num) = first.as_str().parse::<i64>() else {
            continue;
        };

        // "s04x04-404 Not Found": the number belongs to the title, not a range to 404.
        let (episodes, title_start) = match episodes(first_num, more) {
            None => (vec![first_num], first.end()),
            Some(list) => (list, whole.end()),
        };

        let rest = &name[title_start..];
        return Some(EpisodeRef {
            season: season.as_str().parse().unwrap_or(0),
            episodes,
            title: episode_title(rest, scene(name)),
            before: name[..whole.start()].to_string(),
        });
    }
    None
}

pub fn extras_dir(folder: &str) -> bool {
    EXTRAS_DIRS.contains(&folder.trim().to_lowercase().as_str())
}

pub fn sample(file_name: &str) -> bool {
    SAMPLE.is_match(file_name).unwrap_or(false)
}

/// The episodes of a multi-episode marker, from the first number and the text after it.
/// One dashed number is a range (E01-E03, E01-03), anything else a list (E01E02E03). Each
/// must follow the one before by 1 to 50, or they aren't episode numbers and this returns None.
pub fn episodes(first: i64, more: &str) -> Option<Vec<i64>> {
    let extra: Vec<(bool, i64)> = EXTRA_NUMBER
        .captures_iter(more)
        .filter_map(|c| c.ok())
        .filter_map(|c| {
            let number = c.get(2)?.as_str().parse().ok()?;
            Some((c.get(1).is_some_and(|m| !m.as_str().is_empty()), number))
        })
        .collect();

    let mut numbers = vec![first];
    numbers.extend(extra.iter().map(|(_, n)| *n));

    if !increasing(&numbers) {
        return None;
    }
    match extra.as_slice() {
        [(true, last)] => Some((first..=*last).collect()),
        _ => Some(numbers),
    }
}

fn increasing(numbers: &[i64]) -> bool {
    numbers.windows(2).all(|w| w[1] > w[0] && w[1] - w[0] <= 50)
}

/// Text after the episode marker up to the release info; may be nothing ("S01E01.720p...").
fn episode_title(rest: &str, scene: bool) -> Option<String> {
    let rest = match find_start(&QUALITY, rest) {
        Some(start) => &rest[..start],
        None => rest,
    };
    match clean(rest, scene) {
        t if t.is_empty() => None,
        t => Some(t),
    }
}

fn collect_ids(name: &str, regex: &Regex, ids: &mut BTreeMap<String, String>) -> String {
    for c in regex.captures_iter(name).filter_map(|c| c.ok()) {
        let kind = c.get(1).unwrap().as_str().to_lowercase();
        let value = c.get(2).unwrap().as_str().trim().to_string();
        ids.entry(kind).or_insert(value);
    }
    replace_all(regex, name, " ")
}

fn scene(name: &str) -> bool {
    let name = name.trim();
    !name.contains(' ') && (name.contains('.') || name.contains('_'))
}

fn cut_quality(name: &str) -> String {
    match find_start(&QUALITY, name) {
        Some(start) if start > 0 => name[..start].to_string(),
        _ => name.to_string(),
    }
}

fn clean(name: &str, scene: bool) -> String {
    let despaced = despace(name.trim(), scene);
    let s = replace_all(&LEADING_SEPARATORS, &despaced, "");
    let s = replace_all(&REPEATED_SPACES, &s, " ");
    s.trim().to_string()
}

/// Scene names use dots and underscores for spaces, so a trailing dot is a separator.
/// Elsewhere a trailing dot belongs to the title ("The Venture Bros.").
fn despace(name: &str, scene: bool) -> String {
    if scene {
        let spaced = name.replace(['.', '_'], " ");
        replace_all(&TRAILING_SEPARATORS, &spaced, "")
    } else {
        replace_all(&TRAILING_SEPARATORS_KEEP_DOT, name, "")
    }
}

#[cfg(test)]
mod tests {
    //! library.
    use super::*;

    fn name(name: &str, year: Option<i64>, ids: &[(&str, &str)]) -> Name {
        let ids = ids.iter().map(|(k, v)| (k.to_string(), v.to_string()));
        Name {
            name: name.into(),
            year,
            ids: ids.collect(),
        }
    }

    /// (file name, season, episodes, title)
    fn assert_episodes(cases: &[(&str, i64, &[i64], Option<&str>)]) {
        for &(file_name, season, episodes, title) in cases {
            let r = parse_episode(file_name).unwrap_or_else(|| panic!("no episode in {file_name}"));
            assert_eq!(
                (r.season, r.episodes.as_slice(), r.title.as_deref()),
                (season, episodes, title),
                "{file_name}"
            );
        }
    }

    #[test]
    fn parses_show_and_movie_folder_names() {
        let imdb = |id| [("imdb", id)];
        for (folder, parsed) in [
            (
                "Peacemaker (2022) {imdb-tt13146488}",
                name("Peacemaker", Some(2022), &imdb("tt13146488")),
            ),
            (
                "Ghosts (US) (2021) {imdb-tt11379026}",
                name("Ghosts (US)", Some(2021), &imdb("tt11379026")),
            ),
            (
                "The Office (US) (2005)",
                name("The Office (US)", Some(2005), &[]),
            ),
            (
                "Mr. Robot (2015) [tvdbid-289590] [imdbid-tt4158110]",
                name(
                    "Mr. Robot",
                    Some(2015),
                    &[("tvdb", "289590"), ("imdb", "tt4158110")],
                ),
            ),
            ("Firefly", name("Firefly", None, &[])),
            // Dots in a spaced name are part of the title; only whole scene names are de-dotted.
            (
                "The Venture Bros. (2004) {imdb-tt0417373}",
                name("The Venture Bros.", Some(2004), &imdb("tt0417373")),
            ),
            (
                "Alien (1979) {tmdb-348}",
                name("Alien", Some(1979), &[("tmdb", "348")]),
            ),
            (
                "Alien (1979) [Bluray-1080p][DTS 5.1][x264]",
                name("Alien", Some(1979), &[]),
            ),
            (
                "Blade Runner 2049 (2017)",
                name("Blade Runner 2049", Some(2017), &[]),
            ),
            (
                "Blade.Runner.2049.2017.1080p.BluRay.x264-GRP",
                name("Blade Runner 2049", Some(2017), &[]),
            ),
            (
                "2001.A.Space.Odyssey.1968.2160p.UHD.BluRay",
                name("2001 A Space Odyssey", Some(1968), &[]),
            ),
            ("1917 (2019)", name("1917", Some(2019), &[])),
            (
                "Charlotte's Web (1973)",
                name("Charlotte's Web", Some(1973), &[]),
            ),
        ] {
            assert_eq!(parse_name(folder), parsed, "{folder}");
        }
    }

    #[test]
    fn parses_season_folders() {
        for (folder, season) in [
            ("Season 1", Some(1)),
            ("Season 12", Some(12)),
            ("S02", Some(2)),
            ("Specials", Some(0)),
            ("Extras", None),
        ] {
            assert_eq!(parse_season_folder(folder), season, "{folder}");
        }
    }

    #[test]
    fn parses_sonarr_episodes() {
        assert_episodes(&[
            (
                "Peacemaker (2022) - S01E04 - The Choad Less Traveled [Bluray-1080p][DTS-HD MA 5.1][x264]",
                1,
                &[4],
                Some("The Choad Less Traveled"),
            ),
            (
                "Dimension 20 (2018) - S00E03 - Fantasy High LIVE in Brooklyn [WEBDL-1080p][AAC 2.0][x264]",
                0,
                &[3],
                Some("Fantasy High LIVE in Brooklyn"),
            ),
            (
                "Rick and Morty (2013) - S04E08 - The Vat of Acid Episode [WEBDL-1080p][EAC3 2.0][x264]",
                4,
                &[8],
                Some("The Vat of Acid Episode"),
            ),
            ("Show - S01E01 [WEBDL-1080p]", 1, &[1], None),
            // Dots in a spaced name are part of the title.
            (
                "Archer (2009) - S01E08 - L.O.D.R.S.V.P [WEBDL-1080p][AAC 2.0][x264]",
                1,
                &[8],
                Some("L.O.D.R.S.V.P"),
            ),
            (
                "Mr. Robot (2015) - S01E01 - eps1.0_hellofriend.mov [Bluray-1080p][DTS 5.1][x264]",
                1,
                &[1],
                Some("eps1.0_hellofriend.mov"),
            ),
            (
                "The Office (US) (2005) - S07E09 - WUPHF.com [WEBDL-1080p][EAC3 5.1][x264]",
                7,
                &[9],
                Some("WUPHF.com"),
            ),
        ]);
    }

    #[test]
    fn parses_multi_episode_files() {
        assert_episodes(&[
            (
                "Adventure Time (2010) - S03E05-E06 - Too Young and The Monster [WEBDL-720p][AAC 2.0][h264]",
                3,
                &[5, 6],
                Some("Too Young and The Monster"),
            ),
            (
                "Red Dwarf (1988) - S08E01-E03 - Back in the Red [Bluray-1080p][DTS 2.0][x264]",
                8,
                &[1, 2, 3],
                Some("Back in the Red"),
            ),
            (
                "Futurama (1999) - S07E12-E26 - 31st Century Fox...Meanwhile [Bluray-1080p][DTS 5.1][x264]",
                7,
                &(12..=26).collect::<Vec<_>>(),
                Some("31st Century Fox...Meanwhile"),
            ),
            ("Show.S01E01E02.720p.HDTV", 1, &[1, 2], None),
            ("Show S01E01-02-03 [HDTV]", 1, &[1, 2, 3], None),
            ("Show S01E01-03 [HDTV]", 1, &[1, 2, 3], None),
            (
                "Show - S01E03-04 - Two Parter",
                1,
                &[3, 4],
                Some("Two Parter"),
            ),
        ]);
    }

    #[test]
    fn parses_old_style_and_scene_numbering() {
        assert_episodes(&[
            (
                "s03x08-Human Nature (1)-Bluray-1080p.x264.DTS",
                3,
                &[8],
                Some("Human Nature (1)"),
            ),
            (
                "s07x14-2-D Blacktop-Bluray-1080p.x264.DTS",
                7,
                &[14],
                Some("2-D Blacktop"),
            ),
            (
                "s07x16-T. - The Terrestrial-Bluray-1080p.x264.DTS",
                7,
                &[16],
                Some("T. - The Terrestrial"),
            ),
            (
                "s07x15-The Burning Beekeeper-WEBRip-1080p.x264.EAC3",
                7,
                &[15],
                Some("The Burning Beekeeper"),
            ),
            ("Show 2x03", 2, &[3], None),
            // A title starting with a number is not a range to it.
            (
                "s04x04-404 Not Found-Bluray-1080p.AVC.DTS-HD.MA",
                4,
                &[4],
                Some("404 Not Found"),
            ),
            (
                "Mr. Robot (2015) - S04E04-404 Not Found [Bluray-1080p]",
                4,
                &[4],
                Some("404 Not Found"),
            ),
            (
                "The.Office.US.S01E01.Pilot.720p.WEB-DL.DD5.1.H.264-GRP",
                1,
                &[1],
                Some("Pilot"),
            ),
            ("show.name.s05e14.1080p.web.h264-grp", 5, &[14], None),
        ]);
    }

    #[test]
    fn does_not_mistake_resolutions_or_codecs_for_episodes() {
        assert_eq!(
            parse_episode("Some Movie (2010) [Bluray-1920x1080][x264]"),
            None
        );
        assert_eq!(parse_episode("Movie.2010.1080p.x264"), None);
        assert_eq!(parse_episode("Show S01E02-1080p").unwrap().episodes, [2]);
    }

    #[test]
    fn recognises_extras_and_samples() {
        assert!(
            extras_dir("Featurettes") && extras_dir("Behind The Scenes") && !extras_dir("Specials")
        );
        assert!(sample("movie-sample") && sample("Sample") && !sample("Samples of Life (2020)"));
    }

    #[test]
    fn returns_text_before_the_marker() {
        assert_eq!(
            parse_episode("Firefly - S01E02 - The Train Job")
                .unwrap()
                .before,
            "Firefly - "
        );
        assert_eq!(parse_episode("Firefly S01E02").unwrap().title, None);
    }
}
