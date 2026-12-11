//! The `scans` rows: queueing a scan and reading scans back.
//!
//! The scanner keeps a scan's row up to date as it goes and tells subscribers with
//! [`Scanner::broadcast_scan`]: events topic `"scans"`, event `"scan"`, the API's `Scan` as
//! payload (what `/api/v1/scans/events` streams).

use serde_json::{Value, json};
use tokio::sync::broadcast;

use super::Scanner;
use crate::db::TsUsec;
use crate::db::models::Scan;
use crate::error::ApiError;
use crate::events::Event;
use crate::libraries::LibraryError;

pub const SCANS_TOPIC: &str = "scans";
const RECENT_SCANS: i64 = 20;

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("not found")]
    NotFound,
    #[error("library {library_id} is already being scanned (scan {scan_id})")]
    AlreadyScanning { library_id: i64, scan_id: i64 },
    #[error(transparent)]
    Db(#[from] sqlx::Error),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

impl From<LibraryError> for ScanError {
    fn from(e: LibraryError) -> Self {
        match e {
            LibraryError::NotFound => ScanError::NotFound,
            LibraryError::Db(e) => ScanError::Db(e),
            LibraryError::Other(e) => ScanError::Other(e),
            other => ScanError::Other(other.into()),
        }
    }
}

impl From<ScanError> for ApiError {
    fn from(e: ScanError) -> Self {
        match e {
            ScanError::NotFound => ApiError::not_found(),
            ScanError::AlreadyScanning {
                library_id,
                scan_id,
            } => ApiError::already_scanning(library_id, scan_id),
            ScanError::Db(e) => e.into(),
            ScanError::Other(e) => e.into(),
        }
    }
}

/// The API's `Scan`; the payload of scan events too.
pub fn scan_json(scan: &Scan) -> Value {
    json!({
        "id": scan.id,
        "libraryId": scan.library_id,
        "status": scan.status,
        "queuedAt": scan.queued_at,
        "startedAt": scan.started_at,
        "finishedAt": scan.finished_at,
        "filesFound": scan.files_found,
        "filesAdded": scan.files_added,
        "filesUpdated": scan.files_updated,
        "filesUnchanged": scan.files_unchanged,
        "filesRemoved": scan.files_removed,
        "filesFailed": scan.files_failed,
        "keyframesTotal": scan.keyframes_total,
        "keyframesDone": scan.keyframes_done,
        "error": scan.error,
    })
}

impl Scanner {
    /// Tells subscribers a scan changed. Called whenever a scan's row changes.
    pub fn broadcast_scan(&self, scan: &Scan) {
        self.events.publish(SCANS_TOPIC, "scan", scan_json(scan));
    }

    /// The server's events, for following scans (see [`SCANS_TOPIC`]).
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// Queues a scan; a library scans once at a time, so one queued or running is an error.
    pub async fn start_scan(&self, library_id: i64) -> Result<Scan, ScanError> {
        let library = self.libraries.fetch_library(library_id).await?;
        match self.queue_scan(library.id).await? {
            Ok(scan) => Ok(scan),
            Err(active) => Err(ScanError::AlreadyScanning {
                library_id: library.id,
                scan_id: active.id,
            }),
        }
    }

    /// The `scans` row for a new scan, unless one is queued or running already (that one is the
    /// error); a new one is announced and handed to the worker.
    pub async fn queue_scan(
        &self,
        library_id: i64,
    ) -> sqlx::Result<std::result::Result<Scan, Scan>> {
        // One statement, so two requests at once can't both queue one.
        let scan: Option<Scan> = sqlx::query_as(
            "INSERT INTO scans (library_id, status, queued_at) \
             SELECT ?1, 'queued', ?2 \
             WHERE NOT EXISTS (SELECT 1 FROM scans WHERE library_id = ?1 AND status IN ('queued', 'running')) \
             RETURNING *",
        )
        .bind(library_id)
        .bind(TsUsec::now())
        .fetch_optional(&self.db)
        .await?;
        match scan {
            Some(scan) => {
                self.broadcast_scan(&scan);
                self.enqueue(&scan);
                Ok(Ok(scan))
            }
            None => {
                let active: Scan = sqlx::query_as(
                    "SELECT * FROM scans WHERE library_id = ? AND status IN ('queued', 'running') \
                     ORDER BY queued_at DESC, id DESC LIMIT 1",
                )
                .bind(library_id)
                .fetch_one(&self.db)
                .await?;
                Ok(Err(active))
            }
        }
    }

    /// The library's newest scans (at most 20), newest first.
    pub async fn list_scans(&self, library_id: i64) -> Result<Vec<Scan>, ScanError> {
        let library = self.libraries.fetch_library(library_id).await?;
        let scans = sqlx::query_as(
            "SELECT * FROM scans WHERE library_id = ? ORDER BY queued_at DESC, id DESC LIMIT ?",
        )
        .bind(library.id)
        .bind(RECENT_SCANS)
        .fetch_all(&self.db)
        .await?;
        Ok(scans)
    }

    /// Every scan queued or running now, oldest first.
    pub async fn list_active_scans(&self) -> sqlx::Result<Vec<Scan>> {
        sqlx::query_as(
            "SELECT * FROM scans WHERE status IN ('queued', 'running') ORDER BY queued_at, id",
        )
        .fetch_all(&self.db)
        .await
    }

    pub async fn get_scan(&self, scan_id: i64) -> sqlx::Result<Option<Scan>> {
        sqlx::query_as("SELECT * FROM scans WHERE id = ?")
            .bind(scan_id)
            .fetch_optional(&self.db)
            .await
    }
}
