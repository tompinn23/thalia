//! Managing libraries (admin): adding, renaming and deleting them, their folders, scans, timed
//! scans, trickplay and naming templates. See `media::Library` and the `scans` rows
//! (`db::models::Scan`).
//!
//! ## Scans
//!
//! [`start_scan`] queues a `scans` row, `queued`, unless one is queued or running for the library
//! already, then hands it to the scanner (`scanner::enqueue`). The scanner keeps the row up to
//! date as it goes and tells subscribers with [`broadcast_scan`]: `state.events` topic
//! `"scans"`, event `"scan"`, the API's `Scan` as payload (what `/api/v1/scans/events`
//! streams).

pub mod naming;

use std::path::{Component, Path};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::db::models::Scan;
use crate::db::{Pool, Ts, TsUsec};
use crate::error::ApiError;
use crate::media::{self, Library, LibraryNaming};
use crate::state::AppState;
use crate::validation::FieldErrors;

pub const SCANS_TOPIC: &str = "scans";
const RECENT_SCANS: i64 = 20;

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("not found")]
    NotFound,
    #[error("invalid: {0}")]
    Invalid(FieldErrors),
    /// Folders inside (or around) one another library already reads: 409.
    #[error("folders overlap: {}", .0.join("; "))]
    Overlap(Vec<String>),
    #[error("a library keeps at least one folder")]
    LastRoot,
    #[error("trickplay is turned off")]
    TrickplayDisabled,
    #[error("library {library_id} is already being scanned (scan {scan_id})")]
    AlreadyScanning { library_id: i64, scan_id: i64 },
    #[error(transparent)]
    Db(#[from] sqlx::Error),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

impl From<FieldErrors> for LibraryError {
    fn from(e: FieldErrors) -> Self {
        LibraryError::Invalid(e)
    }
}

impl From<LibraryError> for ApiError {
    fn from(e: LibraryError) -> Self {
        match e {
            LibraryError::NotFound => ApiError::not_found(),
            LibraryError::Invalid(fields) => fields.into(),
            LibraryError::Overlap(overlaps) => ApiError::conflict(overlaps.join("; ")),
            LibraryError::LastRoot => ApiError::last_root(),
            LibraryError::TrickplayDisabled => ApiError::trickplay_disabled(),
            LibraryError::AlreadyScanning {
                library_id,
                scan_id,
            } => ApiError::already_scanning(library_id, scan_id),
            LibraryError::Db(e) => e.into(),
            LibraryError::Other(e) => e.into(),
        }
    }
}

type Result<T, E = LibraryError> = std::result::Result<T, E>;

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

async fn fetch_library(db: &Pool, library_id: i64) -> Result<Library> {
    media::load_library(db, library_id)
        .await?
        .ok_or(LibraryError::NotFound)
}

/// A folder path as stored (expanded), and why it can't be used, if it can't.
fn check_root(path: &str) -> (String, Option<String>) {
    let expanded = media::expand(path).to_string_lossy().into_owned();
    let error = match std::fs::read_dir(&expanded) {
        Ok(_) => None,
        Err(e) => Some(match e.kind() {
            std::io::ErrorKind::NotFound => "doesn't exist".to_string(),
            std::io::ErrorKind::NotADirectory => "isn't a folder".to_string(),
            std::io::ErrorKind::PermissionDenied => "can't be read by the server".to_string(),
            _ => format!("can't be opened ({e})"),
        }),
    };
    (expanded, error)
}

fn split(path: &str) -> Vec<String> {
    Path::new(path)
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect()
}

/// Whether one folder is inside the other (or they're the same).
fn overlap(a: &str, b: &str) -> bool {
    let (a, b) = (split(a), split(b));
    a.starts_with(&b) || b.starts_with(&a)
}

async fn existing_roots(db: &Pool) -> sqlx::Result<Vec<String>> {
    let rows: Vec<(String,)> = sqlx::query_as("SELECT path FROM library_roots")
        .fetch_all(db)
        .await?;
    Ok(rows.into_iter().map(|(p,)| p).collect())
}

/// A folder that can be used: it exists, can be read, and overlaps none of `taken`. Returns the
/// stored (expanded) path.
fn check_new_root(
    field: &str,
    path: &str,
    taken: &[String],
    errors: &mut FieldErrors,
    overlaps: &mut Vec<String>,
) -> Option<String> {
    if path.trim().is_empty() {
        errors.add(field, "can't be blank");
        return None;
    }
    let (expanded, error) = check_root(path);
    if let Some(e) = error {
        errors.add(field, format!("{expanded} {e}"));
        return None;
    }
    for other in taken {
        if overlap(&expanded, other) {
            overlaps.push(format!("{expanded} overlaps {other}"));
        }
    }
    Some(expanded)
}

fn validate_interval(errors: &mut FieldErrors, minutes: Option<i64>) {
    if let Some(n) = minutes {
        errors.check(
            (5..=525_600).contains(&n),
            "scan_interval_minutes",
            "must be between 5 and 525600",
        );
    }
}

// ---- libraries ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LibraryType {
    Movies,
    Shows,
}

impl LibraryType {
    pub fn as_str(self) -> &'static str {
        match self {
            LibraryType::Movies => "movies",
            LibraryType::Shows => "shows",
        }
    }
}

/// The API's `CreateLibrary`.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewLibrary {
    pub name: String,
    #[serde(rename = "type")]
    pub library_type: LibraryType,
    pub roots: Vec<String>,
    #[serde(default)]
    pub naming: Option<LibraryNaming>,
    #[serde(default)]
    pub scan_interval_minutes: Option<i64>,
    #[serde(default)]
    pub auto_trickplay: bool,
}

/// The API's `LibrarySettings`, replaced as a whole.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySettings {
    #[serde(default)]
    pub scan_interval_minutes: Option<i64>,
    #[serde(default)]
    pub auto_trickplay: bool,
}

/// Adds a library. A folder overlapping one a library already reads is 409; other invalid
/// input 400.
pub async fn create_library(state: &AppState, attrs: NewLibrary) -> Result<Library> {
    let db = state.db();
    let mut errors = FieldErrors::new();
    errors.check(!attrs.name.trim().is_empty(), "name", "can't be blank");
    validate_interval(&mut errors, attrs.scan_interval_minutes);
    let naming = match attrs.naming.map(naming::clean).transpose() {
        Ok(n) => n,
        Err(e) => {
            for (field, messages) in e.iter() {
                for m in messages {
                    errors.add(format!("naming.{field}"), m);
                }
            }
            None
        }
    };
    errors.check(!attrs.roots.is_empty(), "roots", "can't be blank");

    let taken = existing_roots(db).await?;
    let mut overlaps = vec![];
    let mut paths: Vec<String> = vec![];
    for root in &attrs.roots {
        let others: Vec<String> = taken.iter().chain(&paths).cloned().collect();
        if let Some(path) = check_new_root("roots", root, &others, &mut errors, &mut overlaps) {
            paths.push(path);
        }
    }
    errors.into_result()?;
    if !overlaps.is_empty() {
        return Err(LibraryError::Overlap(overlaps));
    }

    let now = Ts::now();
    let mut tx = db.begin().await?;
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO libraries (name, type, naming, scan_interval_minutes, auto_trickplay, inserted_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&attrs.name)
    .bind(attrs.library_type.as_str())
    .bind(naming.map(sqlx::types::Json))
    .bind(attrs.scan_interval_minutes)
    .bind(attrs.auto_trickplay)
    .bind(now)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    for path in &paths {
        insert_root(&mut tx, id, path).await?;
    }
    tx.commit().await?;
    fetch_library(db, id).await
}

async fn insert_root(
    conn: &mut sqlx::SqliteConnection,
    library_id: i64,
    path: &str,
) -> Result<()> {
    sqlx::query("INSERT INTO library_roots (library_id, path, inserted_at) VALUES (?, ?, ?)")
        .bind(library_id)
        .bind(path)
        .bind(Ts::now())
        .execute(conn)
        .await
        .map_err(|e| match &e {
            // Another library has the folder already.
            sqlx::Error::Database(d) if d.is_unique_violation() => {
                LibraryError::from(FieldErrors::one("path", "has already been taken"))
            }
            _ => e.into(),
        })?;
    Ok(())
}

pub async fn rename_library(state: &AppState, library_id: i64, name: &str) -> Result<Library> {
    let db = state.db();
    let library = fetch_library(db, library_id).await?;
    if name.trim().is_empty() {
        return Err(FieldErrors::one("name", "can't be blank").into());
    }
    if name != library.name {
        sqlx::query("UPDATE libraries SET name = ?, updated_at = ? WHERE id = ?")
            .bind(name)
            .bind(Ts::now())
            .bind(library.id)
            .execute(db)
            .await?;
    }
    fetch_library(db, library_id).await
}

/// Deletes a library and everything the server knows about it: its files, titles, scans,
/// metadata, and users' progress on and list entries for its titles. The files on disk are left
/// alone. Every table under libraries deletes on cascade.
pub async fn delete_library(state: &AppState, library_id: i64) -> Result<Library> {
    let db = state.db();
    let library = fetch_library(db, library_id).await?;
    // Stop the library's scan, metadata refresh and intro detection first, so they don't
    // write into a library that is going away.
    crate::scanner::cancel_scan(state, library.id).await?;
    state.services.metadata_refresher.cancel(library.id);
    crate::segments::cancel(state, library.id);
    sqlx::query("DELETE FROM libraries WHERE id = ?")
        .bind(library.id)
        .execute(db)
        .await?;
    Ok(library)
}

/// Adds a folder that doesn't overlap another library's, and starts a scan to read it. A scan
/// already queued or running doesn't see it: the next one does.
pub async fn add_root(state: &AppState, library_id: i64, path: &str) -> Result<Library> {
    let db = state.db();
    let library = fetch_library(db, library_id).await?;
    let mut errors = FieldErrors::new();
    let mut overlaps = vec![];
    let taken = existing_roots(db).await?;
    let expanded = check_new_root("path", path, &taken, &mut errors, &mut overlaps);
    errors.into_result()?;
    if !overlaps.is_empty() {
        return Err(LibraryError::Overlap(overlaps));
    }
    if let Some(expanded) = expanded {
        insert_root(&mut *db.acquire().await?, library.id, &expanded).await?;
    }
    rescan(state, library.id).await
}

/// Removes a folder; its files leave the library at the next scan, which this starts. A library
/// keeps at least one folder.
pub async fn remove_root(state: &AppState, library_id: i64, root_id: i64) -> Result<Library> {
    let db = state.db();
    let library = fetch_library(db, library_id).await?;
    let root = library
        .roots
        .iter()
        .find(|r| r.id == root_id)
        .ok_or(LibraryError::NotFound)?;
    if library.roots.len() == 1 {
        return Err(LibraryError::LastRoot);
    }
    sqlx::query("DELETE FROM library_roots WHERE id = ?")
        .bind(root.id)
        .execute(db)
        .await?;
    rescan(state, library.id).await
}

/// Scans a library whose folders changed, and returns it with its folders now. A scan already
/// queued or running is fine: the folders are saved either way.
async fn rescan(state: &AppState, library_id: i64) -> Result<Library> {
    let _queued_or_running = queue_scan(state, library_id).await?;
    fetch_library(state.db(), library_id).await
}

pub async fn update_automation(
    state: &AppState,
    library_id: i64,
    settings: LibrarySettings,
) -> Result<Library> {
    let db = state.db();
    let library = fetch_library(db, library_id).await?;
    let mut errors = FieldErrors::new();
    validate_interval(&mut errors, settings.scan_interval_minutes);
    errors.into_result()?;
    if (settings.scan_interval_minutes, settings.auto_trickplay)
        != (library.scan_interval_minutes, library.auto_trickplay)
    {
        sqlx::query(
            "UPDATE libraries SET scan_interval_minutes = ?, auto_trickplay = ?, updated_at = ? WHERE id = ?",
        )
        .bind(settings.scan_interval_minutes)
        .bind(settings.auto_trickplay)
        .bind(Ts::now())
        .bind(library.id)
        .execute(db)
        .await?;
    }
    fetch_library(db, library_id).await
}

/// Replaces the naming templates (None for none). Each must compile and capture what its folder
/// or file names. The next scan uses them.
pub async fn update_naming(
    state: &AppState,
    library_id: i64,
    naming: LibraryNaming,
) -> Result<Library> {
    let db = state.db();
    let library = fetch_library(db, library_id).await?;
    let naming = naming::clean(naming)?;
    if Some(&naming) != library.naming.as_ref() {
        sqlx::query("UPDATE libraries SET naming = ?, updated_at = ? WHERE id = ?")
            .bind(sqlx::types::Json(naming))
            .bind(Ts::now())
            .bind(library.id)
            .execute(db)
            .await?;
    }
    fetch_library(db, library_id).await
}

// ---- scans ----

/// Queues a scan; a library scans once at a time, so one queued or running is an error.
pub async fn start_scan(state: &AppState, library_id: i64) -> Result<Scan> {
    let library = fetch_library(state.db(), library_id).await?;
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
    let library = fetch_library(state.db(), library_id).await?;
    Ok(recent_scans(state.db(), library.id).await?)
}

/// Every scan queued or running now, oldest first.
pub async fn list_active_scans(state: &AppState) -> sqlx::Result<Vec<Scan>> {
    sqlx::query_as("SELECT * FROM scans WHERE status IN ('queued', 'running') ORDER BY queued_at, id")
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
    let library = fetch_library(state.db(), library_id).await?;
    if !state.settings().trickplay_enabled {
        return Err(LibraryError::TrickplayDisabled);
    }
    Ok(crate::trickplay::enqueue_library(state, library.id).await?)
}

#[cfg(test)]
mod tests;
