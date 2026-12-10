//! Each user's playback preferences (Thalia.Preferences, Thalia.Preferences.Playback; the API's
//! `PlaybackPreferences`): which audio and subtitle languages they want, and when subtitles show.
//!
//!   * `audio_languages`, `subtitle_languages` - most wanted first, at most 8, ISO 639 codes. The
//!     API accepts two letters (en) or three (eng) and saves three (ISO 639-2/B, as files tag
//!     their streams): `en` is saved as `eng`.
//!   * `subtitle_mode`:
//!     * `"off"` (the default) - never
//!     * `"forced"` - only forced tracks (foreign speech, signs) in the audio's language
//!     * `"foreign"` - a full track when the audio isn't in one of your languages, else as forced
//!     * `"always"` - a full track in the first subtitle language that has one
//!
//! Stored in `user_preferences`.
//!
//! OWNER: wave-1 media-core agent.

pub mod languages;

use std::sync::LazyLock;

use regex::Regex;
use sqlx::types::Json;

use crate::db::models::UserPreferences;
use crate::error::{ApiError, ApiResult};
use crate::scope::Scope;
use crate::state::AppState;

/// The subtitle modes, labelled for people.
pub const SUBTITLE_MODES: &[(&str, &str)] = &[
    ("Never", "off"),
    ("Only for foreign-language parts", "forced"),
    ("When I'm not hearing one of my languages", "foreign"),
    ("Always", "always"),
];

/// Common languages, as saved: ISO 639-2/B.
pub const LANGUAGES: &[&str] = &[
    "eng", "jpn", "fre", "ger", "spa", "ita", "por", "kor", "chi", "rus", "dut", "swe", "nor",
    "dan", "fin", "pol", "tur", "ara", "heb", "hin",
];

const MAX_LANGUAGES: usize = 8;
const MODES: &[&str] = &["off", "forced", "foreign", "always"];

/// A user's playback preferences.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Playback {
    pub audio_languages: Vec<String>,
    pub subtitle_languages: Vec<String>,
    pub subtitle_mode: String,
}

impl Default for Playback {
    fn default() -> Self {
        Playback {
            audio_languages: vec![],
            subtitle_languages: vec![],
            subtitle_mode: "off".into(),
        }
    }
}

/// What to save: each field None keeps what's stored.
#[derive(Clone, Debug, Default)]
pub struct PlaybackChanges {
    pub audio_languages: Option<Vec<String>>,
    pub subtitle_languages: Option<Vec<String>>,
    pub subtitle_mode: Option<String>,
}

async fn stored(state: &AppState, user_id: i64) -> sqlx::Result<Option<UserPreferences>> {
    sqlx::query_as("SELECT * FROM user_preferences WHERE user_id = ?")
        .bind(user_id)
        .fetch_optional(state.db())
        .await
}

/// The user's preferences; the defaults (no languages, subtitles off) until they save some.
pub async fn get_playback(state: &AppState, scope: &Scope) -> ApiResult<Playback> {
    Ok(match stored(state, scope.user_id()).await? {
        Some(p) => Playback {
            audio_languages: p.audio_languages.0,
            subtitle_languages: p.subtitle_languages.0,
            subtitle_mode: p.subtitle_mode,
        },
        None => Playback::default(),
    })
}

static THREE_LETTERS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]{3}$").unwrap());

/// en and eng are eng; a code that isn't a language is kept as typed, for the error to name.
fn three_letters(code: &str) -> String {
    let code = code.trim().to_lowercase();
    languages::code(&code).map(String::from).unwrap_or(code)
}

/// Lowercased three-letter codes, duplicates dropped; at most 8.
fn check_languages(
    field: &str,
    codes: Vec<String>,
    errors: &mut Vec<(String, Vec<String>)>,
) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for code in codes.iter().map(|c| three_letters(c)) {
        if !out.contains(&code) {
            out.push(code);
        }
    }
    let mut messages = vec![];
    if out.len() > MAX_LANGUAGES {
        messages.push(format!("should have at most {MAX_LANGUAGES} item(s)"));
    }
    let bad: Vec<&str> = out
        .iter()
        .filter(|c| !THREE_LETTERS.is_match(c))
        .map(String::as_str)
        .collect();
    if !bad.is_empty() {
        messages.push(format!(
            "{}: use language codes, like en or eng",
            bad.join(", ")
        ));
    }
    if !messages.is_empty() {
        errors.push((field.to_string(), messages));
    }
    out
}

/// Replaces the user's preferences with `changes`; 400 with the errors by field when they
/// aren't valid.
pub async fn save_playback(
    state: &AppState,
    scope: &Scope,
    changes: PlaybackChanges,
) -> ApiResult<Playback> {
    let current = get_playback(state, scope).await?;
    let mut errors = vec![];
    let subtitle_mode = changes
        .subtitle_mode
        .unwrap_or(current.subtitle_mode)
        .trim()
        .to_string();
    if subtitle_mode.is_empty() {
        errors.push((
            "subtitle_mode".to_string(),
            vec!["can't be blank".to_string()],
        ));
    } else if !MODES.contains(&subtitle_mode.as_str()) {
        errors.push(("subtitle_mode".to_string(), vec!["is invalid".to_string()]));
    }
    let audio_languages = match changes.audio_languages {
        Some(codes) => check_languages("audio_languages", codes, &mut errors),
        None => current.audio_languages,
    };
    let subtitle_languages = match changes.subtitle_languages {
        Some(codes) => check_languages("subtitle_languages", codes, &mut errors),
        None => current.subtitle_languages,
    };
    if !errors.is_empty() {
        return Err(ApiError::invalid(errors));
    }
    sqlx::query(
        "INSERT INTO user_preferences (user_id, audio_languages, subtitle_languages, subtitle_mode) \
         VALUES (?, ?, ?, ?) \
         ON CONFLICT (user_id) DO UPDATE SET audio_languages = excluded.audio_languages, \
         subtitle_languages = excluded.subtitle_languages, subtitle_mode = excluded.subtitle_mode",
    )
    .bind(scope.user_id())
    .bind(Json(&audio_languages))
    .bind(Json(&subtitle_languages))
    .bind(&subtitle_mode)
    .execute(state.db())
    .await?;
    Ok(Playback {
        audio_languages,
        subtitle_languages,
        subtitle_mode,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    #[tokio::test]
    async fn languages_are_saved_as_three_letters() {
        let t = testing::app().await;
        let scope = Scope::for_user(testing::user(&t.state, "u", "user").await);
        assert_eq!(
            get_playback(&t.state, &scope).await.unwrap(),
            Playback::default()
        );
        let saved = save_playback(
            &t.state,
            &scope,
            PlaybackChanges {
                audio_languages: Some(vec!["ja".into(), "en".into(), "eng".into()]),
                subtitle_languages: Some(vec!["en".into()]),
                subtitle_mode: Some("foreign".into()),
            },
        )
        .await
        .unwrap();
        assert_eq!(saved.audio_languages, ["jpn", "eng"]);
        assert_eq!(get_playback(&t.state, &scope).await.unwrap(), saved);

        let err = save_playback(
            &t.state,
            &scope,
            PlaybackChanges {
                audio_languages: Some(vec!["klingon".into()]),
                subtitle_mode: Some("sometimes".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
        assert_eq!(
            err.details["subtitle_mode"],
            serde_json::json!(["is invalid"])
        );
        assert_eq!(
            err.details["audio_languages"],
            serde_json::json!(["klingon: use language codes, like en or eng"])
        );
    }
}
