//! Checking naming templates (Thalia.Media.LibraryNaming's changeset over
//! Thalia.Scanner.NamingTemplate): each must compile and capture what its folder or file names.

use crate::media::LibraryNaming;
use crate::scanner::naming_template::{Field, compile};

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
            Ok(template) if !template.captures(required) => errors.push((
                field.to_string(),
                vec![format!("missing {} from template", required.group_name())],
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
