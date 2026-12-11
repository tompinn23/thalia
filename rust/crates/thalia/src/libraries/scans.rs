//! Scans and trickplay queueing. They belong to the scanner and trickplay services, and take
//! the whole state until those exist; [`super::Libraries`] doesn't depend on them.
//!
//! The scanner keeps a scan's row up to date as it goes and tells subscribers with
//! [`broadcast_scan`].

use serde_json::{Value, json};

use super::{LibraryError, Result};
use crate::db::models::Scan;
use crate::db::{Pool, TsUsec};
use crate::state::AppState;

pub const SCANS_TOPIC: &str = "scans";
const RECENT_SCANS: i64 = 20;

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

/// Tells subscribers a scan changed. Call this from the scanner whenever a scan's row changes.
pub fn broadcast_scan(state: &AppState, scan: &Scan) {
    state.events.publish(SCANS_TOPIC, "scan", scan_json(scan));
}

async fn recent_scans(db: &Pool, library_id: i64) -> sqlx::Result<Vec<Scan>> {
    sqlx::query_as(
        "SELECT * FROM scans WHERE library_id = ? ORDER BY queued_at DESC, id DESC LIMIT ?",
    )
    .bind(library_id)
    .bind(RECENT_SCANS)
    .fetch_all(db)
    .await
}

/// Queues a scan; a library scans once at a time, so one queued or running is an error.
pub async fn start_scan(state: &AppState, library_id: i64) -> Result<Scan> {
    let library = state.libraries.fetch_library(library_id).await?;
    match queue_scan(state, library.id).await? {
        Ok(scan) => Ok(scan),
        Err(active) => Err(LibraryError::AlreadyScanning {
            library_id: library.id,
            scan_id: active.id,
        }),
    }
}

/// The `scans` row for a new scan, unless one is queued or running already (that one is the
/// error); a new one is announced and handed to the scanner.
pub async fn queue_scan(
    state: &AppState,
    library_id: i64,
) -> sqlx::Result<std::result::Result<Scan, Scan>> {
    let db = state.db();
    // One statement, so two requests at once can't both queue one.
    let scan: Option<Scan> = sqlx::query_as(
        "INSERT INTO scans (library_id, status, queued_at) \
         SELECT ?1, 'queued', ?2 \
         WHERE NOT EXISTS (SELECT 1 FROM scans WHERE library_id = ?1 AND status IN ('queued', 'running')) \
         RETURNING *",
    )
    .bind(library_id)
    .bind(TsUsec::now())
    .fetch_optional(db)
    .await?;
    match scan {
        Some(scan) => {
            broadcast_scan(state, &scan);
            crate::scanner::enqueue(state, scan.id);
            Ok(Ok(scan))
        }
        None => {
            let active: Scan = sqlx::query_as(
                "SELECT * FROM scans WHERE library_id = ? AND status IN ('queued', 'running') \
                 ORDER BY queued_at DESC, id DESC LIMIT 1",
            )
            .bind(library_id)
            .fetch_one(db)
            .await?;
            Ok(Err(active))
        }
    }
}

/// The library's newest scans (at most 20), newest first.
pub async fn list_scans(state: &AppState, library_id: i64) -> Result<Vec<Scan>> {
    let library = state.libraries.fetch_library(library_id).await?;
    Ok(recent_scans(state.db(), library.id).await?)
}

/// Every scan queued or running now, oldest first.
pub async fn list_active_scans(state: &AppState) -> sqlx::Result<Vec<Scan>> {
    sqlx::query_as(
        "SELECT * FROM scans WHERE status IN ('queued', 'running') ORDER BY queued_at, id",
    )
    .fetch_all(state.db())
    .await
}

pub async fn get_scan(state: &AppState, scan_id: i64) -> sqlx::Result<Option<Scan>> {
    sqlx::query_as("SELECT * FROM scans WHERE id = ?")
        .bind(scan_id)
        .fetch_optional(state.db())
        .await
}

/// Queues trickplay (seek-bar thumbnails) for the library's files that have none, retrying those
/// that failed. Returns how many files were queued (0 when all are made or queued).
pub async fn queue_trickplay(state: &AppState, library_id: i64) -> Result<usize> {
    let library = state.libraries.fetch_library(library_id).await?;
    if !state.settings().trickplay_enabled {
        return Err(LibraryError::TrickplayDisabled);
    }
    Ok(crate::trickplay::enqueue_library(state, library.id).await?)
}
