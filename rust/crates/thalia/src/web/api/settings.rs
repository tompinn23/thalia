//! Server settings, for admins ([`crate::server::ServerSettings`]):
//!
//! * `GET /settings` (`listSettings`): every setting, in every group
//! * `PUT /settings/{key}` (`setSetting`): `{"value": "..."}`, or null for the default. 404 for
//!   a setting thalia doesn't have, 409 for one locked by the config, 400 for a value out of
//!   range

use axum::Router;
use axum::extract::{Path, State};
use axum::routing::{get, put};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::ApiResult;
use crate::server::{ServerSettings, Setting};
use crate::state::AppState;
use crate::web::auth::Auth;
use crate::web::extract::Json;

const GROUPS: [&str; 4] = ["server", "playback", "thumbnails", "security"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/settings", get(index))
        .route("/settings/{key}", put(update))
}

async fn index(
    State(server_settings): State<ServerSettings>,
    auth: Auth,
) -> ApiResult<Json<Value>> {
    auth.require_admin()?;
    let settings = server_settings.list(&GROUPS).await?;
    Ok(Json(settings.iter().map(setting_json).collect()))
}

/// `value` has to be there: a string, or null for the default.
#[derive(Deserialize)]
struct NewValue {
    #[serde(deserialize_with = "Option::deserialize")]
    value: Option<String>,
}

async fn update(
    State(server_settings): State<ServerSettings>,
    auth: Auth,
    Path(key): Path<String>,
    Json(body): Json<NewValue>,
) -> ApiResult<Json<Value>> {
    auth.require_admin()?;
    let setting = server_settings
        .save_setting(&auth, &key, body.value.as_deref())
        .await?;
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
