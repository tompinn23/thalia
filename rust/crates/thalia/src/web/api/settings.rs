//! SettingController and SettingJSON: server settings, for admins ([`crate::server::settings`]):
//!
//! * `GET /settings` (`listSettings`): every setting, in every group
//! * `PUT /settings/{key}` (`setSetting`): `{"value": "..."}`, or null for the default. 404 for
//!   a setting thalia doesn't have, 409 for one locked by the config, 400 for a value out of
//!   range
//!
//! OWNER: wave-1 media-core agent

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::routing::{get, put};
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::server::{self, Setting};
use crate::state::AppState;
use crate::web::api::library_manage::body_params;
use crate::web::auth::Auth;

const GROUPS: [&str; 4] = ["server", "playback", "thumbnails", "security"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/settings", get(index))
        .route("/settings/{key}", put(update))
}

async fn index(State(state): State<AppState>, auth: Auth) -> ApiResult<Json<Value>> {
    auth.require_admin()?;
    let settings = server::list_settings(&state, &auth, &GROUPS).await?;
    Ok(Json(settings.iter().map(setting_json).collect()))
}

async fn update(
    State(state): State<AppState>,
    auth: Auth,
    Path(key): Path<String>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    auth.require_admin()?;
    let p = body_params(&body)?;
    let value = match p.get("value") {
        Some(Value::String(s)) => Some(s.as_str()),
        Some(Value::Null) => None,
        _ => {
            return Err(ApiError::bad_request(
                "value is required: a string, or null for the default",
            ));
        }
    };
    let setting = server::save_setting(&state, &auth, &key, value).await?;
    Ok(Json(setting_json(&setting)))
}

/// The API's `SettingEntry`.
pub fn setting_json(s: &Setting) -> Value {
    json!({
        "key": s.key,
        "group": s.group,
        "label": s.label,
        "help": s.help,
        "type": s.setting_type.as_str(),
        "defaultValue": s.default_value,
        "restart": s.restart,
        "min": s.min,
        "max": s.max,
        "value": s.value,
        "source": s.source,
        "pendingRestart": s.pending_restart,
    })
}

#[cfg(test)]
mod tests;
