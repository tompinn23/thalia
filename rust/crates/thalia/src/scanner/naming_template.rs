//! Port of lib/thalia/scanner/naming_template.ex: a Sonarr/Radarr naming template compiled into
//! a regex, so files named by those tools can be read back exactly.
//!
//! Syntax, as in Sonarr/Radarr:
//!
//! * `{Token Name}` or `{Token Name:00}`: a token, optionally with a format.
//! * `{[MediaInfo VideoCodec]}`, `{-Release Group}`: characters before/after the name inside
//!   the braces are a prefix/suffix that is left out together with an empty value.
//! * `{imdb-{ImdbId}}`, `[imdbid-{ImdbId}]`: the id idioms; outer braces are literal.
//!
//! Titles, years, ids, season, episode and episode title are captured. Tokens that only describe
//! the release (quality, media info, release group, edition, custom formats, ...) match anything
//! and are optional. Whitespace in the template matches any amount of whitespace.

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use fancy_regex::Regex as Fancy;
use regex::Regex;

use super::names;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Title,
    Year,
    Imdb,
    Tmdb,
    Tvdb,
    Season,
    Episode,
    EpisodeTitle,
}

impl Field {
    pub fn group_name(self) -> &'static str {
        match self {
            Field::Title => "title",
            Field::Year => "year",
            Field::Imdb => "imdb",
            Field::Tmdb => "tmdb",
            Field::Tvdb => "tvdb",
            Field::Season => "season",
            Field::Episode => "episode",
            Field::EpisodeTitle => "episode_title",
        }
    }

    fn pattern(self) -> &'static str {
        match self {
            Field::Title => ".+?",
            Field::Year => "[0-9]{4}",
            Field::Imdb => "tt[0-9]+",
            Field::Tmdb | Field::Tvdb => "[0-9]+",
            Field::Season | Field::Episode => "[0-9]{1,4}",
            Field::EpisodeTitle => ".*?",
        }
    }

    fn required(self) -> bool {
        matches!(self, Field::Title | Field::Season | Field::Episode)
    }
}

/// A compiled template.
#[derive(Clone, Debug)]
pub struct NamingTemplate {
    pub source: String,
    regex: Fancy,
    fields: HashSet<Field>,
}

/// What a name matched by the template contains; fields the template lacks are None.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub title: Option<String>,
    pub year: Option<i64>,
    pub ids: BTreeMap<String, String>,
    pub season: Option<i64>,
    pub episodes: Option<Vec<i64>>,
    pub episode_title: Option<String>,
}

/// Token names (lower case, no spaces/dots/underscores) and what they capture.
fn token_fields(key: &str) -> &'static [Field] {
    use Field::*;
    match key {
        "seriestitle"
        | "seriestitlethe"
        | "seriescleantitle"
        | "seriescleantitlethe"
        | "seriestitlewithoutyear"
        | "seriescleantitlewithoutyear"
        | "movietitle"
        | "movietitlethe"
        | "moviecleantitle"
        | "moviecleantitlethe"
        | "movieoriginaltitle" => &[Title],
        "seriestitleyear" | "seriescleantitleyear" | "movietitleyear" | "moviecleantitleyear" => {
            &[Title, Year]
        }
        "year" | "seriesyear" | "releaseyear" | "movieyear" => &[Year],
        "imdbid" => &[Imdb],
        "tmdbid" => &[Tmdb],
        "tvdbid" => &[Tvdb],
        "season" => &[Season],
        "episode" => &[Episode],
        "episodetitle" | "episodecleantitle" => &[EpisodeTitle],
        _ => &[],
    }
}

/// {imdb-{ImdbId}} / {tmdb-{TmdbId}} / {tvdb-{TvdbId}}: literal braces around a token.
static ID_IDIOM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\{([A-Za-z]+-)\{([A-Za-z]+)\}\}").unwrap());
/// Inside a token's braces: prefix, name, optional :format, suffix.
static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([^A-Za-z]*)([A-Za-z][A-Za-z0-9 ._]*?)(?::([^}]*))?([^A-Za-z0-9:]*)$").unwrap()
});

/// Further episodes of a multi-episode file: -E03, E03, -03 (see `names::episodes`).
const MORE_EPISODES: &str = r"(?<epmore>(?:\s*-?\s*E[0-9]{1,4}|-[0-9]{1,4}(?![0-9p]))*)";

pub fn compile(template: &str) -> Result<NamingTemplate, String> {
    let mut body = String::new();
    let mut fields = HashSet::new();
    let mut rest = template;
    let mut position = 0usize;

    while !rest.is_empty() {
        if let Some(after_brace) = rest.strip_prefix('{') {
            if let Some(c) = ID_IDIOM.captures(rest) {
                let whole = c.get(0).unwrap().as_str().len();
                let (token, _required) = token("", &c[2], "", &mut fields);
                body.push_str(&literal(&format!("{{{}", &c[1])));
                body.push_str(&token);
                body.push_str(&literal("}"));
                rest = &rest[whole..];
                position += whole;
                continue;
            }
            let Some(close) = after_brace.find('}') else {
                return Err(format!(
                    "unclosed '{{' at position {position} in '{template}'"
                ));
            };
            let inner = &after_brace[..close];
            let Some(c) = TOKEN.captures(inner) else {
                return Err(format!("cannot read token '{{{inner}}}' in '{template}'"));
            };
            let (token, required) = token(&c[1], &c[2], &c[4], &mut fields);
            if required {
                body.push_str(&token);
            } else {
                body.push_str(&format!("(?:{token})?"));
            }
            let size = close + 2;
            rest = &rest[size..];
            position += size;
        } else {
            let text = &rest[..rest.find('{').unwrap_or(rest.len())];
            body.push_str(&literal(text));
            rest = &rest[text.len()..];
            position += text.len();
        }
    }

    match Fancy::new(&format!("(?i)^{body}$")) {
        Ok(regex) => Ok(NamingTemplate {
            source: template.to_string(),
            regex,
            fields,
        }),
        Err(e) => Err(format!("cannot compile '{template}': {e}")),
    }
}

impl NamingTemplate {
    pub fn captures(&self, field: Field) -> bool {
        self.fields.contains(&field)
    }

    /// Reads `name` with the template; None when it does not match.
    pub fn match_name(&self, name: &str) -> Option<Match> {
        let caps = self.regex.captures(name.trim()).ok().flatten()?;
        let group = |field: Field| -> Option<String> {
            if !self.captures(field) {
                return None;
            }
            caps.name(field.group_name())
                .map(|m| m.as_str().to_string())
                .filter(|v| !v.is_empty())
        };

        let episodes = match group(Field::Episode) {
            None => None,
            Some(first) => {
                let more = caps.name("epmore").map(|m| m.as_str()).unwrap_or("");
                // Not a real range: let the fallback parser have it.
                Some(names::episodes(first.parse().ok()?, more)?)
            }
        };

        let mut ids = BTreeMap::new();
        for (field, id) in [
            (Field::Imdb, "imdb"),
            (Field::Tmdb, "tmdb"),
            (Field::Tvdb, "tvdb"),
        ] {
            if let Some(v) = group(field) {
                ids.insert(id.to_string(), v);
            }
        }

        Some(Match {
            title: group(Field::Title).map(|t| t.trim().to_string()),
            year: group(Field::Year).and_then(|y| y.parse().ok()),
            ids,
            season: group(Field::Season).and_then(|s| s.parse().ok()),
            episodes,
            episode_title: group(Field::EpisodeTitle)
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty()),
        })
    }
}

/// The regex for one token and whether it must be present; adds the fields captured.
fn token(prefix: &str, name: &str, suffix: &str, fields: &mut HashSet<Field>) -> (String, bool) {
    let key: String = name
        .to_lowercase()
        .chars()
        .filter(|c| !matches!(c, ' ' | '.' | '_'))
        .collect();

    let (body, required) = match token_fields(&key) {
        [Field::Title, Field::Year] => {
            let title = capture(fields, Field::Title);
            let year = capture(fields, Field::Year);
            (format!(r"{title}\s*\(?{year}\)?"), true)
        }
        // Release info: quality, media info, release group, edition, ...
        [] => (".*?".to_string(), false),
        [field] => {
            let mut body = capture(fields, *field);
            if *field == Field::Episode {
                body.push_str(MORE_EPISODES);
            }
            (body, field.required())
        }
        _ => unreachable!(),
    };

    (
        format!("{}{}{}", literal(prefix), body, literal(suffix)),
        required,
    )
}

/// A named group the first time a field appears; a plain group for repeats (duplicate names
/// are refused).
fn capture(fields: &mut HashSet<Field>, field: Field) -> String {
    if fields.insert(field) {
        format!("(?<{}>{})", field.group_name(), field.pattern())
    } else {
        format!("(?:{})", field.pattern())
    }
}

/// Template text: whitespace runs match any whitespace, everything else literally.
fn literal(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        let space = c.is_whitespace();
        let mut end = start + c.len_utf8();
        while let Some(&(i, n)) = chars.peek() {
            if n.is_whitespace() != space {
                break;
            }
            end = i + n.len_utf8();
            chars.next();
        }
        if space {
            out.push_str(r"\s*");
        } else {
            out.push_str(&fancy_regex::escape(&text[start..end]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    //! test/thalia/scanner/naming_template_test.exs
    use super::*;

    /// Sonarr's standard episode format with media info, as used on a real library.
    const SONARR_EPISODE: &str = "{Series TitleYear} - S{season:00}E{episode:00} - {Episode CleanTitle} [{Quality Full}]{[MediaInfo AudioCodec}{ MediaInfo AudioChannels]}{[MediaInfo VideoCodec]}{-Release Group}";

    fn compile_ok(source: &str) -> NamingTemplate {
        compile(source).unwrap()
    }

    #[test]
    fn reads_sonarr_episode_names() {
        let m = compile_ok(SONARR_EPISODE)
            .match_name("Peacemaker (2022) - S01E04 - The Choad Less Traveled [Bluray-1080p][DTS-HD MA 5.1][x264]")
            .unwrap();
        assert_eq!(
            m,
            Match {
                title: Some("Peacemaker".into()),
                year: Some(2022),
                ids: BTreeMap::new(),
                season: Some(1),
                episodes: Some(vec![4]),
                episode_title: Some("The Choad Less Traveled".into()),
            }
        );
    }

    #[test]
    fn reads_multi_episode_ranges() {
        let m = compile_ok(SONARR_EPISODE)
            .match_name("Adventure Time (2010) - S03E05-E06 - Too Young and The Monster [WEBDL-720p][AAC 2.0][h264]")
            .unwrap();
        assert_eq!(m.episodes, Some(vec![5, 6]));
        assert_eq!(
            m.episode_title.as_deref(),
            Some("Too Young and The Monster")
        );
    }

    #[test]
    fn keeps_dots_and_parens_in_titles() {
        let t = compile_ok(SONARR_EPISODE);
        assert_eq!(
            t.match_name("Archer (2009) - S01E08 - L.O.D.R.S.V.P [WEBDL-1080p][AAC 2.0][x264]")
                .unwrap()
                .episode_title
                .as_deref(),
            Some("L.O.D.R.S.V.P")
        );
        assert_eq!(
            t.match_name("Ghosts (US) (2021) - S05E21-E22 - Up the Creek and Across the Pond [HDTV-720p][AAC 2.0][x264]")
                .unwrap()
                .title
                .as_deref(),
            Some("Ghosts (US)")
        );
    }

    #[test]
    fn reads_id_idioms() {
        let plex = compile_ok("{Series TitleYear} {imdb-{ImdbId}}")
            .match_name("Doctor Who (2005) {imdb-tt0436992}")
            .unwrap();
        assert_eq!(plex.title.as_deref(), Some("Doctor Who"));
        assert_eq!(plex.year, Some(2005));
        assert_eq!(
            plex.ids,
            BTreeMap::from([("imdb".to_string(), "tt0436992".to_string())])
        );

        let jellyfin = compile_ok("{Movie CleanTitle} ({Release Year}) [tmdbid-{TmdbId}]")
            .match_name("Alien (1979) [tmdbid-348]")
            .unwrap();
        assert_eq!(jellyfin.title.as_deref(), Some("Alien"));
        assert_eq!(jellyfin.year, Some(1979));
        assert_eq!(
            jellyfin.ids,
            BTreeMap::from([("tmdb".to_string(), "348".to_string())])
        );
    }

    #[test]
    fn reads_season_folders() {
        let t = compile_ok("Season {season:00}");
        assert_eq!(t.match_name("Season 03").unwrap().season, Some(3));
        assert_eq!(t.match_name("Season 3").unwrap().season, Some(3));
        assert_eq!(t.match_name("Specials"), None);
    }

    #[test]
    fn optional_tokens_may_be_missing() {
        let t = compile_ok(
            "{Movie Title} ({Release Year}) {Edition Tags} {[Quality Full]}{-Release Group}",
        );
        assert_eq!(
            t.match_name("Blade Runner (1982) Final Cut [Bluray-2160p]-GRP")
                .unwrap()
                .title
                .as_deref(),
            Some("Blade Runner")
        );
        assert_eq!(
            t.match_name("Blade Runner (1982)")
                .unwrap()
                .title
                .as_deref(),
            Some("Blade Runner")
        );
    }

    #[test]
    fn does_not_match_other_naming_schemes() {
        assert_eq!(
            compile_ok(SONARR_EPISODE).match_name("s03x08-Human Nature (1)-Bluray-1080p.x264.DTS"),
            None
        );
    }

    #[test]
    fn rejects_broken_templates() {
        assert!(compile("{Series Title").is_err());
    }
}
