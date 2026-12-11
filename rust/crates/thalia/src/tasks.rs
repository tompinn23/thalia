//! Port of lib/thalia/tasks.ex (what the background queues are doing).
//! OWNER: wave-2 background-jobs agent.
//!
//! What the server is doing in the background: scans, scheduled scans, metadata refreshes,
//! trickplay thumbnails, and intro/credit detection. The overview is the API's `Tasks` schema.

use serde::Serialize;
use sqlx::FromRow;

use crate::db::models::Scan;
use crate::db::{Pool, Ts, TsUsec};
use crate::scope::Scope;
use crate::segments::{Failure, SegmentStatus};
use crate::state::AppState;
use crate::trickplay::TrickplayStatus;

/// A library's next timed scan (Thalia.Scanner.Timer.timer).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Timer {
    pub library_id: i64,
    /// ISO 8601, with microseconds when it counts from a scan's queue time (as the Elixir
    /// `DateTime` would print), without when it counts from the library's creation.
    pub next_scan_at: String,
}

/// The admins' metadata refreshes, running and failed.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataStatus {
    pub running: Vec<MetadataRunning>,
    pub failed: Vec<Failure>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataRunning {
    pub library_id: i64,
    pub started_at: TsUsec,
    pub done: i64,
    pub total: i64,
}

#[derive(Clone, Debug)]
pub struct Overview {
    /// Queued and running, oldest first.
    pub scans: Vec<Scan>,
    /// Soonest first.
    pub timers: Vec<Timer>,
    pub metadata: MetadataStatus,
    pub trickplay: TrickplayStatus,
    pub segments: SegmentStatus,
}

pub async fn overview(state: &AppState, scope: &Scope) -> anyhow::Result<Overview> {
    Ok(Overview {
        scans: crate::libraries::list_active_scans(state, scope)
            .await
            .map_err(|e| anyhow::anyhow!("{}", e.title))?,
        timers: timers(state.db()).await?,
        metadata: metadata_status(state),
        trickplay: state.services.trickplay.status(state).await?,
        segments: state.services.segments.status(state).await,
    })
}

/// Drops every file waiting for trickplay. Returns how many were dropped.
pub fn clear_trickplay_queue(state: &AppState, _scope: &Scope) -> usize {
    state.services.trickplay.clear()
}

/// The metadata refresher's status (Thalia.Metadata.Refresher.status/0).
fn metadata_status(state: &AppState) -> MetadataStatus {
    let status = state.services.metadata_refresher.status();
    MetadataStatus {
        running: status
            .running
            .into_iter()
            .map(|r| MetadataRunning {
                library_id: r.library_id,
                started_at: r.started_at,
                done: r.done as i64,
                total: r.total as i64,
            })
            .collect(),
        failed: status
            .failed
            .into_iter()
            .map(|f| Failure {
                library_id: f.library_id,
                message: f.message,
                at: f.at,
            })
            .collect(),
    }
}

#[derive(FromRow)]
struct TimerRow {
    id: i64,
    scan_interval_minutes: i64,
    inserted_at: Ts,
    last_queued_at: Option<String>,
}

/// Every library's next timed scan, soonest first: one interval after its latest scan was
/// queued, or after the library was added if it never was
/// (Thalia.Scanner.Timer.timers/0; a private copy, the scanner owns the timer itself).
async fn timers(db: &Pool) -> sqlx::Result<Vec<Timer>> {
    let rows: Vec<TimerRow> = sqlx::query_as(
        "SELECT l.id AS id, l.scan_interval_minutes AS scan_interval_minutes, \
         l.inserted_at AS inserted_at, CAST(MAX(s.queued_at) AS TEXT) AS last_queued_at \
         FROM libraries l LEFT JOIN scans s ON s.library_id = l.id \
         WHERE l.scan_interval_minutes IS NOT NULL \
         GROUP BY l.id, l.scan_interval_minutes, l.inserted_at",
    )
    .fetch_all(db)
    .await?;
    let mut timers: Vec<(chrono::DateTime<chrono::Utc>, Timer)> = vec![];
    for row in rows {
        let interval = chrono::Duration::minutes(row.scan_interval_minutes);
        let queued: Option<TsUsec> = row
            .last_queued_at
            .as_deref()
            .and_then(|s| serde_json::from_value(serde_json::Value::String(s.into())).ok());
        let (at, text) = match queued {
            Some(q) => {
                let at = q.0 + interval;
                (at, TsUsec::from(at).to_iso8601())
            }
            None => {
                let at = row.inserted_at.0 + interval;
                (at, Ts::from(at).to_iso8601())
            }
        };
        timers.push((
            at,
            Timer {
                library_id: row.id,
                next_scan_at: text,
            },
        ));
    }
    timers.sort_by_key(|(at, _)| *at);
    Ok(timers.into_iter().map(|(_, t)| t).collect())
}

#[cfg(test)]
mod tests;
