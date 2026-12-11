//! Port of lib/thalia/tasks.ex (what the background queues are doing).
//!
//! What the server is doing in the background: scans, scheduled scans, metadata refreshes,
//! trickplay thumbnails, and intro/credit detection. The overview is the API's `Tasks` schema.

use serde::Serialize;

use crate::db::models::Scan;
use crate::db::TsUsec;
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
        timers: crate::scanner::timer::timers(state)
            .await?
            .iter()
            .map(|t| Timer {
                library_id: t.library_id,
                next_scan_at: t.next_scan_at_iso8601(),
            })
            .collect(),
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

#[cfg(test)]
mod tests;
