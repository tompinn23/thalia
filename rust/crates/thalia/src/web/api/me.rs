//! MeController: /me, /me/preferences, /me/continue, /me/history, /me/devices, /me/password,
//! /me/sign-out.
//! OWNER: wave-1 auth agent. Continue/history (`me/items.rs`) and the playback preferences
//! (below, with `me/languages.rs`) are private copies of what the media core will own
//! (Thalia.Media, Thalia.Preferences, Thalia.Scanner.Languages): dedupe once those land.

mod items;
mod languages;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde_json::{Map, Value, json};
use sqlx::types::Json as SqlJson;

use crate::accounts::changeset::Errors;
use crate::db::Pool;
use crate::db::models::UserPreferences;
use crate::error::{ApiError, ApiResult};
use crate::media_tokens;
use crate::scope::{Scope, role_scopes};
use crate::state::AppState;
use crate::users;
use crate::web::api::users::device_json;
use crate::web::auth::Auth;
use crate::web::params::PageQuery;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/me", get(show))
        .route("/me/preferences", get(preferences).put(save_preferences))
        .route("/me/continue", get(continue_watching))
        .route("/me/history", get(history))
        .route("/me/devices", get(devices))
        .route("/me/devices/{deviceId}", delete(revoke_device))
        .route("/me/password", post(password))
        .route("/me/sign-out", post(sign_out))
}

/// A JSON request body as Phoenix's params: an object, or nothing (no body). Anything else is
/// a 400, as Plug.Parsers answers malformed JSON.
pub(crate) fn body_params(body: &[u8]) -> ApiResult<Map<String, Value>> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(Map::new());
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Object(map)) => Ok(map),
        // Plug.Parsers puts a non-object under "_json"; no handler here reads that.
        Ok(_) => Ok(Map::new()),
        Err(_) => Err(ApiError::bad_request("Malformed JSON body")),
    }
}

/// The API's `Me`. `scopes` are what the token grants; a browser session may do whatever the
/// role allows, so it gets the role's. The image token (for every item's artwork) only comes
/// with `library:read`.
async fn show(State(state): State<AppState>, Auth(scope): Auth) -> Json<Value> {
    let scopes: Vec<String> = match &scope.scopes {
        Some(s) => s.clone(),
        None => role_scopes(&scope.user)
            .iter()
            .map(|s| s.to_string())
            .collect(),
    };
    let (token, expires_at) = if scopes.iter().any(|s| s == "library:read") {
        let (t, at) = media_tokens::issue_images(&state.config.secret_key_base, scope.user.id);
        (Some(t), Some(at))
    } else {
        (None, None)
    };
    Json(json!({
        "id": scope.user.id,
        "username": scope.user.username,
        "role": scope.user.role,
        "scopes": scopes,
        "imageToken": token,
        "imageTokenExpiresAt": expires_at,
        "libraries": null,
    }))
}

// ---- playback preferences (Thalia.Preferences) ----

const MAX_LANGUAGES: usize = 8;
const MODES: &[&str] = &["off", "forced", "foreign", "always"];

struct Playback {
    audio_languages: Vec<String>,
    subtitle_languages: Vec<String>,
    subtitle_mode: String,
}

fn preferences_json(p: &Playback) -> Json<Value> {
    Json(json!({
        "audioLanguages": p.audio_languages,
        "subtitleLanguages": p.subtitle_languages,
        "subtitleMode": p.subtitle_mode,
    }))
}

/// The user's preferences; the defaults (no languages, subtitles off) until they save some.
async fn get_playback(db: &Pool, scope: &Scope) -> sqlx::Result<Playback> {
    let row =
        sqlx::query_as::<_, UserPreferences>("SELECT * FROM user_preferences WHERE user_id = ?")
            .bind(scope.user.id)
            .fetch_optional(db)
            .await?;
    Ok(match row {
        Some(r) => Playback {
            audio_languages: r.audio_languages.0,
            subtitle_languages: r.subtitle_languages.0,
            subtitle_mode: r.subtitle_mode,
        },
        None => Playback {
            audio_languages: vec![],
            subtitle_languages: vec![],
            subtitle_mode: "off".into(),
        },
    })
}

async fn preferences(State(state): State<AppState>, Auth(scope): Auth) -> ApiResult<Json<Value>> {
    Ok(preferences_json(&get_playback(state.db(), &scope).await?))
}

// Playback.changeset's languages: three-letter codes, lower case, duplicates dropped, at most 8.
fn languages(value: &Value, field: &str, errors: &mut Errors) -> Vec<String> {
    let Some(list) = value.as_array() else {
        errors.add(field, "is invalid");
        return vec![];
    };
    let Some(codes) = list
        .iter()
        .map(|v| v.as_str().map(str::to_string))
        .collect::<Option<Vec<String>>>()
    else {
        errors.add(field, "is invalid");
        return vec![];
    };
    let mut out: Vec<String> = vec![];
    for code in codes {
        // en and eng are eng; a code that isn't a language is kept as typed, for the error.
        let code = code.trim().to_lowercase();
        let code = languages::code(&code).map_or(code, str::to_string);
        if !out.contains(&code) {
            out.push(code);
        }
    }
    if out.len() > MAX_LANGUAGES {
        errors.add(
            field,
            format!("should have at most {MAX_LANGUAGES} item(s)"),
        );
    }
    let bad: Vec<&str> = out
        .iter()
        .filter(|c| !(c.len() == 3 && c.bytes().all(|b| b.is_ascii_lowercase())))
        .map(String::as_str)
        .collect();
    if !bad.is_empty() {
        errors.add(
            field,
            format!("{}: use language codes, like en or eng", bad.join(", ")),
        );
    }
    out
}

async fn save_preferences(
    State(state): State<AppState>,
    Auth(scope): Auth,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let params = body_params(&body)?;
    let field = |name: &str| match params.get(name) {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.clone()),
    };
    let mut errors = Errors::default();
    let audio = languages(
        &field("audioLanguages").unwrap_or(json!([])),
        "audio_languages",
        &mut errors,
    );
    let subtitles = languages(
        &field("subtitleLanguages").unwrap_or(json!([])),
        "subtitle_languages",
        &mut errors,
    );
    let mode = match field("subtitleMode").unwrap_or(json!("off")) {
        Value::String(s) if s.trim().is_empty() => {
            errors.add("subtitle_mode", "can't be blank");
            String::new()
        }
        Value::String(s) if MODES.contains(&s.as_str()) => s,
        Value::String(s) => {
            errors.add("subtitle_mode", "is invalid");
            s
        }
        _ => {
            errors.add("subtitle_mode", "is invalid");
            String::new()
        }
    };
    if !errors.is_empty() {
        return Err(errors.into());
    }
    sqlx::query(
        "INSERT INTO user_preferences (user_id, audio_languages, subtitle_languages, subtitle_mode) \
         VALUES (?, ?, ?, ?) ON CONFLICT (user_id) DO UPDATE SET \
         audio_languages = excluded.audio_languages, subtitle_languages = excluded.subtitle_languages, \
         subtitle_mode = excluded.subtitle_mode",
    )
    .bind(scope.user.id)
    .bind(SqlJson(&audio))
    .bind(SqlJson(&subtitles))
    .bind(&mode)
    .execute(state.db())
    .await?;
    Ok(preferences_json(&Playback {
        audio_languages: audio,
        subtitle_languages: subtitles,
        subtitle_mode: mode,
    }))
}

// ---- continue watching and history (library:read) ----

async fn continue_watching(
    State(state): State<AppState>,
    Auth(scope): Auth,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    scope.require("library:read")?;
    let page = q.page()?;
    Ok(Json(
        items::continue_watching(state.db(), scope.user.id, page).await?,
    ))
}

async fn history(
    State(state): State<AppState>,
    Auth(scope): Auth,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    scope.require("library:read")?;
    let page = q.page()?;
    Ok(Json(
        items::watch_history(state.db(), scope.user.id, page).await?,
    ))
}

// ---- devices, password, sign-out (Thalia.Users) ----

async fn devices(State(state): State<AppState>, Auth(scope): Auth) -> ApiResult<Json<Value>> {
    let devices = users::list_devices(state.db(), &scope, None).await?;
    Ok(Json(Value::Array(
        devices.iter().map(device_json).collect(),
    )))
}

async fn revoke_device(
    State(state): State<AppState>,
    Auth(scope): Auth,
    Path(device_id): Path<String>,
) -> ApiResult<Response> {
    users::sign_out_device(state.db(), &scope, &device_id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Needs the current password (403 when wrong), and signs out everywhere.
async fn password(
    State(state): State<AppState>,
    Auth(scope): Auth,
    body: Bytes,
) -> ApiResult<Response> {
    let params = body_params(&body)?;
    let Some(new) = params.get("newPassword").and_then(Value::as_str) else {
        return Err(ApiError::bad_request("newPassword is required"));
    };
    let current = params.get("currentPassword").and_then(Value::as_str);
    users::change_own_password(state.db(), &scope, current, new).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn sign_out(State(state): State<AppState>, Auth(scope): Auth) -> ApiResult<Response> {
    users::sign_out_everywhere(state.db(), &scope, None).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[cfg(test)]
mod tests;
