//! What the server is doing in the background: scans, scheduled scans, metadata refreshes,
//! trickplay thumbnails, and intro/credit detection. The overview is the API's `Tasks` schema.

use serde::Serialize;

use crate::db::TsUsec;
use crate::db::models::Scan;
use crate::metadata::Metadata;
use crate::scanner::Scanner;
use crate::segments::{Failure, SegmentStatus, Segments};
use crate::trickplay::{Trickplay, TrickplayStatus};

/// A library's next timed scan.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Timer {
    pub library_id: i64,
    /// ISO 8601, with microseconds when it counts from a scan's queue time, without when it
    /// counts from the library's creation.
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

/// Gathers what the scanner, metadata, trickplay and segment services are doing. Cheap to
/// clone.
#[derive(Clone)]
pub struct Tasks {
    scanner: Scanner,
    metadata: Metadata,
    trickplay: Trickplay,
    segments: Segments,
}

impl Tasks {
    pub fn new(
        scanner: Scanner,
        metadata: Metadata,
        trickplay: Trickplay,
        segments: Segments,
    ) -> Self {
        Tasks {
            scanner,
            metadata,
            trickplay,
            segments,
        }
    }

    pub async fn overview(&self) -> anyhow::Result<Overview> {
        Ok(Overview {
            scans: self.scanner.list_active_scans().await?,
            timers: self
                .scanner
                .timers()
                .await?
                .iter()
                .map(|t| Timer {
                    library_id: t.library_id,
                    next_scan_at: t.next_scan_at_iso8601(),
                })
                .collect(),
            metadata: self.metadata_status(),
            trickplay: self.trickplay.status().await?,
            segments: self.segments.status().await,
        })
    }

    /// Drops every file waiting for trickplay. Returns how many were dropped.
    pub fn clear_trickplay_queue(&self) -> usize {
        self.trickplay.clear()
    }

    /// The metadata refresher's status.
    fn metadata_status(&self) -> MetadataStatus {
        let status = self.metadata.refresh_status();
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
}

#[cfg(test)]
mod tests;
