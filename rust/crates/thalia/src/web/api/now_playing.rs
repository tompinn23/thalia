//! `GET /now-playing` (`getNowPlaying`, admins): who is playing what
//! ([`crate::server::ServerInfo::now_playing`]), as the spec's `NowPlaying`.
//!

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value, json};

use crate::error::ApiResult;
use crate::server::{Playing, ServerInfo};
use crate::state::AppState;
use crate::web::api::items::item_json;
use crate::web::auth::Auth;

pub fn routes() -> Router<AppState> {
    Router::new().route("/now-playing", get(index))
}

async fn index(State(server_info): State<ServerInfo>, auth: Auth) -> ApiResult<Json<Value>> {
    auth.require_admin()?;
    let playing = server_info.now_playing(&auth).await?;
    Ok(Json(
        json!({ "items": playing.iter().map(playing_json).collect::<Vec<_>>() }),
    ))
}

fn datetime(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

fn playing_json(p: &Playing) -> Value {
    json!({
        "id": p.id,
        "userId": p.user_id,
        "username": p.username,
        "item": item_json(&p.item),
        "showTitle": p.show_title,
        "fileId": p.file_id,
        "device": p.device,
        "method": p.method.to_uppercase(),
        "reasons": p.reasons,
        "session": p.session,
        "state": p.state,
        "startedAt": datetime(p.started_at),
        "lastSeenAt": datetime(p.last_seen_at),
        "positionMs": p.position_ms,
        "video": p.video,
        "audio": p.audio,
        "subtitle": p.subtitle.as_ref().map(|s| s.to_uppercase()),
    })
}
