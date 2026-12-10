//! Checking naming templates (Thalia.Media.LibraryNaming's changeset over
//! Thalia.Scanner.NamingTemplate): each must compile and capture what its folder or file names.
//!
//! Only the compile step's errors and the fields a template captures are needed here; reading
//! names with a template is the scanner's (scanner::naming_template, wave 2), which compiles the
//! same syntax.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::media::LibraryNaming;

/// What a template captures.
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
    fn name(self) -> &'static str {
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

/// The fields `template` captures, or why it doesn't compile.
pub fn compile(template: &str) -> Result<HashSet<Field>, String> {
    let mut fields = HashSet::new();
    let mut rest = template;
    let mut position = 0usize;
    while !rest.is_empty() {
        if let Some(after_brace) = rest.strip_prefix('{') {
            if let Some(c) = ID_IDIOM.captures(rest) {
                let whole = c.get(0).unwrap().as_str().len();
                add(&mut fields, &c[2]);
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
            add(&mut fields, &c[2]);
            let size = close + 2;
            rest = &rest[size..];
            position += size;
        } else {
            let text = rest.find('{').unwrap_or(rest.len());
            rest = &rest[text..];
            position += text;
        }
    }
    Ok(fields)
}

fn add(fields: &mut HashSet<Field>, name: &str) {
    let key: String = name
        .to_lowercase()
        .chars()
        .filter(|c| !matches!(c, ' ' | '.' | '_'))
        .collect();
    fields.extend(token_fields(&key));
}

/// Blank templates are None (Ecto casts "" and whitespace to nil).
fn blank_to_none(value: Option<String>) -> Option<String> {
    value.filter(|v| !v.trim().is_empty())
}

/// Validates the templates; the cleaned naming, or the errors by field (Elixir field names).
pub fn validate(naming: LibraryNaming) -> Result<LibraryNaming, Vec<(String, Vec<String>)>> {
    let naming = LibraryNaming {
        show_folder: blank_to_none(naming.show_folder),
        season_folder: blank_to_none(naming.season_folder),
        episode: blank_to_none(naming.episode),
        movie_folder: blank_to_none(naming.movie_folder),
        movie_file: blank_to_none(naming.movie_file),
    };
    let checks = [
        ("show_folder", &naming.show_folder, Field::Title),
        ("season_folder", &naming.season_folder, Field::Season),
        ("episode", &naming.episode, Field::Episode),
        ("movie_folder", &naming.movie_folder, Field::Title),
        ("movie_file", &naming.movie_file, Field::Title),
    ];
    let mut errors = vec![];
    for (field, value, required) in checks {
        let Some(value) = value else { continue };
        match compile(value) {
            Err(reason) => errors.push((field.to_string(), vec![reason])),
            Ok(fields) if !fields.contains(&required) => errors.push((
                field.to_string(),
                vec![format!("missing {} from template", required.name())],
            )),
            Ok(_) => {}
        }
    }
    if errors.is_empty() {
        Ok(naming)
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naming(f: impl FnOnce(&mut LibraryNaming)) -> LibraryNaming {
        let mut n = LibraryNaming::default();
        f(&mut n);
        n
    }

    fn error_fields(n: LibraryNaming) -> Vec<String> {
        validate(n)
            .unwrap_err()
            .into_iter()
            .map(|(f, _)| f)
            .collect()
    }

    #[test]
    fn accepts_templates_with_their_required_tokens() {
        assert!(
            validate(LibraryNaming {
                show_folder: Some("{Series TitleYear} {imdb-{ImdbId}}".into()),
                season_folder: Some("Season {season:00}".into()),
                episode: Some(
                    "{Series TitleYear} - S{season:00}E{episode:00} - {Episode CleanTitle}".into()
                ),
                movie_folder: Some("{Movie CleanTitle} ({Release Year})".into()),
                movie_file: Some("{Movie CleanTitle} ({Release Year}) {[Quality Full]}".into()),
            })
            .is_ok()
        );
    }

    #[test]
    fn rejects_templates_missing_their_required_token() {
        assert_eq!(
            error_fields(naming(
                |n| n.episode = Some("{Series Title} - {Episode Title}".into())
            )),
            ["episode"]
        );
        assert_eq!(
            error_fields(naming(|n| n.show_folder = Some("Season {season}".into()))),
            ["show_folder"]
        );
    }

    #[test]
    fn rejects_templates_that_do_not_compile() {
        assert_eq!(
            error_fields(naming(|n| n.movie_file = Some("{Movie Title".into()))),
            ["movie_file"]
        );
    }
}
