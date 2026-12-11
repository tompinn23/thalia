//! Managing libraries (Thalia.Libraries, admin): adding, renaming and deleting them, their
//! folders, scans, timed scans, trickplay and naming templates. See `media::Library` and the
//! `scans` rows (`db::models::Scan`).
//!
//! ## Scans
//!
//! [`start_scan`] queues a scan the way Thalia.Scanner did: a `scans` row, `queued`, unless one
//! is queued or running for the library already, then hands it to the scanner
//! (`scanner::enqueue`). The scanner keeps the row up to date as it goes and tells subscribers
//! with [`broadcast_scan`]: `state.events` topic `"scans"`, event `"scan"`, the API's `Scan` as
//! payload (what `/api/v1/scans/events` streams).
//!
//! OWNER: wave-1 media-core agent.

pub mod naming;

use std::path::{Component, Path};

use serde_json::{Map, Value, json};

use crate::db::models::{self, Scan};
use crate::db::{Pool, Ts, TsUsec};
use crate::error::{ApiError, ApiResult};
use crate::media::{self, Library, LibraryNaming};
use crate::scope::Scope;
use crate::state::AppState;

pub const SCANS_TOPIC: &str = "scans";
const RECENT_SCANS: i64 = 20;

/// The API's `Scan` (ScanJSON.data/1): the payload of scan events too.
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

/// A library with its recent scans, for an admin page.
#[derive(Clone, Debug)]
pub struct AdminLibrary {
    pub library: Library,
    pub scans: Vec<Scan>,
}

/// Every library, by name, with its newest scans first (at most 20).
pub async fn list_admin_libraries(state: &AppState, scope: &Scope) -> ApiResult<Vec<AdminLibrary>> {
    let mut libraries = media::list_libraries(state, scope).await?;
    libraries.sort_by(|a, b| a.name.cmp(&b.name));
    let mut out = vec![];
    for library in libraries {
        let scans = recent_scans(state.db(), library.id).await?;
        out.push(AdminLibrary { library, scans });
    }
    Ok(out)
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

async fn fetch_library(db: &Pool, library_id: i64) -> ApiResult<Library> {
    media::load_library(db, library_id)
        .await?
        .ok_or_else(ApiError::not_found)
}

// ---- validation, as the Ecto changesets did it ----

/// Errors by field, nested for roots and naming as Ecto's `traverse_errors` nests them.
#[derive(Default)]
struct Errors {
    fields: Map<String, Value>,
    /// Folders overlapping another library's, which the API answers with 409.
    overlaps: Vec<String>,
}

impl Errors {
    fn add(&mut self, field: &str, message: impl Into<String>) {
        let entry = self
            .fields
            .entry(field.to_string())
            .or_insert_with(|| Value::Array(vec![]));
        if let Value::Array(list) = entry {
            list.push(Value::String(message.into()));
        }
    }

    fn overlap(&mut self, field: &str, message: String) {
        self.add(field, message.clone());
        self.overlaps.push(message);
    }

    /// 409 with the overlaps when there are any (they're added last first, as Ecto lists them),
    /// else 400 with the errors; Ok when there are none.
    fn result(self) -> ApiResult<()> {
        if !self.overlaps.is_empty() {
            let mut overlaps = self.overlaps;
            overlaps.reverse();
            return Err(ApiError::conflict(overlaps.join("; ")));
        }
        if self.fields.is_empty() {
            Ok(())
        } else {
            Err(ApiError::bad_request("Invalid request").with_details(self.fields))
        }
    }
}

fn validate_interval(errors: &mut Errors, minutes: Option<i64>) {
    match minutes {
        Some(n) if n < 5 => errors.add(
            "scan_interval_minutes",
            "must be greater than or equal to 5",
        ),
        Some(n) if n > 525_600 => errors.add(
            "scan_interval_minutes",
            "must be less than or equal to 525600",
        ),
        _ => {}
    }
}

fn validate_naming(errors: &mut Errors, naming: Option<LibraryNaming>) -> Option<LibraryNaming> {
    let naming = naming?;
    match naming::validate(naming) {
        Ok(n) => Some(n),
        Err(fields) => {
            let nested: Map<String, Value> =
                fields.into_iter().map(|(k, v)| (k, json!(v))).collect();
            errors.fields.insert("naming".into(), Value::Object(nested));
            None
        }
    }
}

/// A folder path as stored: expanded (Path.expand/1), and why it can't be used, if it can't.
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

// ---- libraries ----

/// What a new library is made from (the API's `CreateLibrary`, already typed).
#[derive(Clone, Debug, Default)]
pub struct NewLibrary {
    pub name: Option<String>,
    /// "movies" or "shows".
    pub library_type: Option<String>,
    /// Absolute paths that don't overlap another library's.
    pub roots: Vec<String>,
    pub naming: Option<LibraryNaming>,
    /// 5..525600, or None.
    pub scan_interval_minutes: Option<i64>,
    pub auto_trickplay: bool,
}

/// Adds a library. A folder overlapping one a library already reads is 409; other invalid
/// input 400.
pub async fn create_library(
    state: &AppState,
    _scope: &Scope,
    attrs: NewLibrary,
) -> ApiResult<Library> {
    let db = state.db();
    let mut errors = Errors::default();
    let name = attrs.name.filter(|n| !n.trim().is_empty());
    if name.is_none() {
        errors.add("name", "can't be blank");
    }
    match attrs.library_type.as_deref() {
        None | Some("") => errors.add("type", "can't be blank"),
        Some("movies" | "shows") => {}
        Some(_) => errors.add("type", "is invalid"),
    }
    validate_interval(&mut errors, attrs.scan_interval_minutes);
    let naming = validate_naming(&mut errors, attrs.naming);

    let mut paths = vec![];
    if attrs.roots.is_empty() {
        errors.add("roots", "can't be blank");
    } else {
        let mut nested = vec![];
        let mut any = false;
        for root in &attrs.roots {
            if root.trim().is_empty() {
                any = true;
                nested.push(json!({"path": ["can't be blank"]}));
                continue;
            }
            let (expanded, error) = check_root(root);
            match error {
                Some(e) => {
                    any = true;
                    nested.push(json!({ "path": [e] }));
                }
                None => nested.push(json!({})),
            }
            paths.push(expanded);
        }
        if any {
            errors.fields.insert("roots".into(), Value::Array(nested));
        }
    }

    let existing = existing_roots(db).await?;
    for (i, path) in paths.iter().enumerate() {
        for other in existing.iter().chain(paths[..i].iter()) {
            if overlap(path, other) {
                errors.overlap("roots", format!("{path} overlaps {other}"));
            }
        }
    }
    errors.result()?;

    let now = Ts::now();
    let mut tx = db.begin().await?;
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO libraries (name, type, naming, scan_interval_minutes, auto_trickplay, inserted_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(name)
    .bind(attrs.library_type)
    .bind(naming.map(sqlx::types::Json))
    .bind(attrs.scan_interval_minutes)
    .bind(attrs.auto_trickplay)
    .bind(now)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    for path in &paths {
        sqlx::query("INSERT INTO library_roots (library_id, path, inserted_at) VALUES (?, ?, ?)")
            .bind(id)
            .bind(path)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(unique_path)?;
    }
    tx.commit().await?;
    fetch_library(db, id).await
}

/// `unique_constraint(:path)`: a folder another library has.
fn unique_path(e: sqlx::Error) -> ApiError {
    match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            ApiError::invalid_field("path", "has already been taken")
        }
        _ => e.into(),
    }
}

/// Renames a library.
pub async fn rename_library(
    state: &AppState,
    _scope: &Scope,
    library_id: i64,
    name: Option<String>,
) -> ApiResult<Library> {
    let db = state.db();
    let library = fetch_library(db, library_id).await?;
    let Some(name) = name.filter(|n| !n.trim().is_empty()) else {
        return Err(ApiError::invalid_field("name", "can't be blank"));
    };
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
///
/// Thalia stopped the library's scan, metadata refresh and segment detection first; those
/// queues are other modules' (scanner, metadata, segments), which find the library gone.
pub async fn delete_library(
    state: &AppState,
    _scope: &Scope,
    library_id: i64,
) -> ApiResult<Library> {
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
pub async fn add_root(
    state: &AppState,
    _scope: &Scope,
    library_id: i64,
    path: &str,
) -> ApiResult<Library> {
    let db = state.db();
    let library = fetch_library(db, library_id).await?;
    let mut errors = Errors::default();
    let expanded = if path.trim().is_empty() {
        errors.add("path", "can't be blank");
        None
    } else {
        let (expanded, error) = check_root(path);
        if let Some(e) = error {
            errors.add("path", e);
        }
        for other in existing_roots(db).await? {
            if overlap(&expanded, &other) {
                errors.overlap("path", format!("{expanded} overlaps {other}"));
            }
        }
        Some(expanded)
    };
    errors.result()?;
    sqlx::query("INSERT INTO library_roots (library_id, path, inserted_at) VALUES (?, ?, ?)")
        .bind(library.id)
        .bind(expanded)
        .bind(Ts::now())
        .execute(db)
        .await
        .map_err(unique_path)?;
    rescan(state, library.id).await
}

/// Removes a folder; its files leave the library at the next scan, which this starts. A library
/// keeps at least one folder (`last_root`).
pub async fn remove_root(
    state: &AppState,
    _scope: &Scope,
    library_id: i64,
    root_id: i64,
) -> ApiResult<Library> {
    let db = state.db();
    let library = fetch_library(db, library_id).await?;
    let root = library
        .roots
        .iter()
        .find(|r| r.id == root_id)
        .ok_or_else(ApiError::not_found)?;
    if library.roots.len() == 1 {
        return Err(ApiError::last_root());
    }
    sqlx::query("DELETE FROM library_roots WHERE id = ?")
        .bind(root.id)
        .execute(db)
        .await?;
    rescan(state, library.id).await
}

/// Scans a library whose folders changed, and returns it with its folders now. A scan already
/// queued or running is fine: the folders are saved either way.
async fn rescan(state: &AppState, library_id: i64) -> ApiResult<Library> {
    let _queued_or_running = queue_scan(state, library_id).await?;
    fetch_library(state.db(), library_id).await
}

/// Timed scans and automatic trickplay (the API's `LibrarySettings`), replaced as a whole.
/// `auto_trickplay` None is "can't be blank".
pub async fn update_automation(
    state: &AppState,
    _scope: &Scope,
    library_id: i64,
    scan_interval_minutes: Option<i64>,
    auto_trickplay: Option<bool>,
) -> ApiResult<Library> {
    let db = state.db();
    let library = fetch_library(db, library_id).await?;
    let mut errors = Errors::default();
    if auto_trickplay.is_none() {
        errors.add("auto_trickplay", "can't be blank");
    }
    validate_interval(&mut errors, scan_interval_minutes);
    errors.result()?;
    let auto_trickplay = auto_trickplay.unwrap_or(false);
    if (scan_interval_minutes, auto_trickplay)
        != (library.scan_interval_minutes, library.auto_trickplay)
    {
        sqlx::query(
            "UPDATE libraries SET scan_interval_minutes = ?, auto_trickplay = ?, updated_at = ? WHERE id = ?",
        )
        .bind(scan_interval_minutes)
        .bind(auto_trickplay)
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
    _scope: &Scope,
    library_id: i64,
    naming: Option<LibraryNaming>,
) -> ApiResult<Library> {
    let db = state.db();
    let library = fetch_library(db, library_id).await?;
    let mut errors = Errors::default();
    let naming = validate_naming(&mut errors, naming);
    errors.result()?;
    if naming != library.naming {
        sqlx::query("UPDATE libraries SET naming = ?, updated_at = ? WHERE id = ?")
            .bind(naming.map(sqlx::types::Json))
            .bind(Ts::now())
            .bind(library.id)
            .execute(db)
            .await?;
    }
    fetch_library(db, library_id).await
}

// ---- scans ----

/// Queues a scan: `already_scanning` (409, with the scan's id) when one is queued or running.
pub async fn start_scan(state: &AppState, _scope: &Scope, library_id: i64) -> ApiResult<Scan> {
    let library = fetch_library(state.db(), library_id).await?;
    match queue_scan(state, library.id).await? {
        Ok(scan) => Ok(scan),
        Err(active) => Err(ApiError::already_scanning(library.id, active.id)),
    }
}

/// The `scans` row for a new scan, unless one is queued or running already (that one is the
/// error); a new one is announced and handed to the scanner.
pub async fn queue_scan(state: &AppState, library_id: i64) -> sqlx::Result<Result<Scan, Scan>> {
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
pub async fn list_scans(state: &AppState, _scope: &Scope, library_id: i64) -> ApiResult<Vec<Scan>> {
    let library = fetch_library(state.db(), library_id).await?;
    Ok(recent_scans(state.db(), library.id).await?)
}

/// Every scan queued or running now, oldest first.
pub async fn list_active_scans(state: &AppState, _scope: &Scope) -> ApiResult<Vec<Scan>> {
    Ok(sqlx::query_as(
        "SELECT * FROM scans WHERE status IN ('queued', 'running') ORDER BY queued_at, id",
    )
    .fetch_all(state.db())
    .await?)
}

/// One scan, or None.
pub async fn get_scan(state: &AppState, _scope: &Scope, scan_id: i64) -> ApiResult<Option<Scan>> {
    Ok(sqlx::query_as("SELECT * FROM scans WHERE id = ?")
        .bind(scan_id)
        .fetch_optional(state.db())
        .await?)
}

/// Queues trickplay (seek-bar thumbnails) for the library's files that have none, retrying those
/// that failed. Returns how many files were queued (0 when all are made or queued);
/// `trickplay_disabled` when it's turned off.
pub async fn queue_trickplay(
    state: &AppState,
    _scope: &Scope,
    library_id: i64,
) -> ApiResult<usize> {
    let library = fetch_library(state.db(), library_id).await?;
    if !state.settings().trickplay_enabled {
        return Err(ApiError::trickplay_disabled());
    }
    Ok(crate::trickplay::enqueue_library(state, library.id).await?)
}

/// A library row's naming as the API has it, for callers holding a bare row.
pub fn naming_of(row: &models::Library) -> Option<LibraryNaming> {
    row.naming
        .as_ref()
        .and_then(|j| serde_json::from_value(j.0.clone()).ok())
}

#[cfg(test)]
mod tests;
