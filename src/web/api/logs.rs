//! `GET /logs` (`listLogs`, admins): the newest lines of the server's log ([`crate::logs`]),
//! newest first, at `level` or above.

use anyhow::Context;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use chrono::{Local, SecondsFormat, TimeZone, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::Config;
use crate::error::ApiResult;
use crate::logs::{self, Event};
use crate::state::AppState;
use crate::web::auth::Auth;
use crate::web::extract::Query;

const SHOWN: usize = 500;

pub fn routes() -> Router<AppState> {
    Router::new().route("/logs", get(index))
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Level {
    #[default]
    Info,
    Warning,
    Error,
}

impl Level {
    fn as_str(self) -> &'static str {
        match self {
            Level::Info => "info",
            Level::Warning => "warning",
            Level::Error => "error",
        }
    }
}

#[derive(Deserialize)]
struct Filter {
    #[serde(default)]
    level: Level,
}

async fn index(
    State(config): State<Config>,
    auth: Auth,
    Query(filter): Query<Filter>,
) -> ApiResult<Json<Value>> {
    auth.require_admin()?;
    let dir = config.data_dir.join("logs");
    let events =
        tokio::task::spawn_blocking(move || logs::recent(&dir, filter.level.as_str(), SHOWN))
            .await
            .context("reading the log")?;
    let events: anyhow::Result<Vec<Value>> = events.iter().map(event_json).collect();
    Ok(Json(Value::Array(events?)))
}

/// The API's `LogEvent`. The file has the server's local time.
fn event_json(event: &Event) -> anyhow::Result<Value> {
    let at = Local
        .from_local_datetime(&event.at)
        .earliest()
        .with_context(|| format!("the log's time {} doesn't exist here", event.at))?
        .with_timezone(&Utc);
    Ok(json!({
        "at": at.to_rfc3339_opts(SecondsFormat::Millis, true),
        "level": event.level,
        "message": event.message,
    }))
}
