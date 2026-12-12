//! `/me`: the caller's account, playback preferences, continue watching and history, devices,
//! password, and signing out everywhere.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::ApiResult;
use crate::media::Media;
use crate::media_tokens::MediaTokens;
use crate::preferences::{Playback, PlaybackChanges, Preferences};
use crate::scope::role_scopes;
use crate::state::AppState;
use crate::users::{self, Users};
use crate::validation::FieldErrors;
use crate::web::api::users::devices_json;
use crate::web::auth::Auth;
use crate::web::extract;
use crate::web::params::PageQuery;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/me", get(show))
        .route("/me/preferences", get(preferences).put(save_preferences))
        .route("/me/continue", get(continue_watching))
        .route("/me/history", get(history))
        .route("/me/watchlist", get(watchlist))
        .route("/me/devices", get(devices))
        .route("/me/devices/{deviceId}", delete(revoke_device))
        .route("/me/password", post(password))
        .route("/me/sign-out", post(sign_out))
}

/// The API's `Me`. `scopes` are what the token grants; a browser session may do whatever the
/// role allows, so it gets the role's. The image token (for every item's artwork) only comes
/// with `library:read`.
async fn show(State(media_tokens): State<MediaTokens>, Auth(scope): Auth) -> Json<Value> {
    let scopes: Vec<String> = match &scope.scopes {
        Some(s) => s.clone(),
        None => role_scopes(&scope.user)
            .iter()
            .map(|s| s.to_string())
            .collect(),
    };
    let (token, expires_at) = if scopes.iter().any(|s| s == "library:read") {
        let (t, at) = media_tokens.issue_images(scope.user.id);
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

// ---- playback preferences ----

fn preferences_json(p: &Playback) -> Json<Value> {
    Json(json!({
        "audioLanguages": p.audio_languages,
        "subtitleLanguages": p.subtitle_languages,
        "subtitleMode": p.subtitle_mode,
    }))
}

async fn preferences(
    State(preferences): State<Preferences>,
    Auth(scope): Auth,
) -> ApiResult<Json<Value>> {
    scope.require("playback")?;
    Ok(preferences_json(&preferences.get_playback(&scope).await?))
}

/// The API's `PlaybackPreferences`. The whole of them is saved: what's left out (or null) goes
/// back to its default, no languages and subtitles off.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavePreferences {
    audio_languages: Option<Vec<String>>,
    subtitle_languages: Option<Vec<String>>,
    subtitle_mode: Option<String>,
}

async fn save_preferences(
    State(preferences): State<Preferences>,
    Auth(scope): Auth,
    extract::Json(req): extract::Json<SavePreferences>,
) -> ApiResult<Json<Value>> {
    scope.require("playback")?;
    let changes = PlaybackChanges {
        audio_languages: Some(req.audio_languages.unwrap_or_default()),
        subtitle_languages: Some(req.subtitle_languages.unwrap_or_default()),
        subtitle_mode: Some(req.subtitle_mode.unwrap_or_else(|| "off".into())),
    };
    let saved = preferences.save_playback(&scope, changes).await?;
    Ok(preferences_json(&saved))
}

// ---- continue watching and history (library:read) ----

async fn continue_watching(
    State(media): State<Media>,
    Auth(scope): Auth,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    scope.require("library:read")?;
    let page = q.page()?;
    let page = media.continue_watching(&scope, page).await?;
    Ok(Json(crate::web::api::items::page_json(&page)))
}

async fn history(
    State(media): State<Media>,
    Auth(scope): Auth,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    scope.require("library:read")?;
    let page = q.page()?;
    let page = media.watch_history(&scope, page).await?;
    Ok(Json(crate::web::api::items::page_json(&page)))
}

async fn watchlist(
    State(media): State<Media>,
    Auth(scope): Auth,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<Value>> {
    scope.require("library:read")?;
    let page = q.page()?;
    let page = media.watchlist(&scope, page).await?;
    Ok(Json(crate::web::api::items::page_json(&page)))
}

// ---- devices, password, sign-out ----

async fn devices(State(users): State<Users>, Auth(scope): Auth) -> ApiResult<Json<Value>> {
    scope.require_first_party()?;
    Ok(devices_json(&users.list_devices(scope.user_id()).await?))
}

async fn revoke_device(
    State(users): State<Users>,
    Auth(scope): Auth,
    Path(device_id): Path<String>,
) -> ApiResult<Response> {
    scope.require_first_party()?;
    users.sign_out_device(&scope, &device_id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangePassword {
    current_password: Option<String>,
    new_password: String,
}

impl ChangePassword {
    fn validate(&self) -> Result<(), FieldErrors> {
        let mut errors = FieldErrors::new();
        users::check_password(&mut errors, "newPassword", &self.new_password);
        errors.into_result()
    }
}

/// Needs the current password (403 when wrong), and signs out everywhere.
async fn password(
    State(users): State<Users>,
    Auth(scope): Auth,
    extract::Json(req): extract::Json<ChangePassword>,
) -> ApiResult<Response> {
    scope.require_first_party()?;
    req.validate()?;
    users
        .change_own_password(&scope, req.current_password.as_deref(), &req.new_password)
        .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn sign_out(State(users): State<Users>, Auth(scope): Auth) -> ApiResult<Response> {
    scope.require_first_party()?;
    users.sign_out_everywhere(&scope, scope.user_id()).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[cfg(test)]
mod tests;
