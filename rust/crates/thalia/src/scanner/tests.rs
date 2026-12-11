//! Scans end to end: test/thalia/scanner_test.exs's scan runs and the DB scan test of
//! test/thalia/scanner/sidecars_test.exs. Scans run in the app-wide scanner, so tests wait for
//! the `"scans"` events, as the Elixir tests wait for `{:scan, ...}` messages.

use std::path::Path;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::broadcast::Receiver;

use crate::db::models::Scan;
use crate::events::Event;
use crate::libraries::{self, NewLibrary, SCANS_TOPIC};
use crate::scope::Scope;
use crate::state::AppState;
use crate::testing;

pub const MEDIA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../test/fixtures/media");

/// A library with one root (created if needed), through the same context function as the API's.
pub async fn library(
    state: &AppState,
    root: &Path,
    name: &str,
    library_type: &str,
    interval: Option<i64>,
) -> i64 {
    std::fs::create_dir_all(root).unwrap();
    let admin = testing::user(state, &format!("admin-{name}"), "admin").await;
    let library = libraries::create_library(
        state,
        &Scope::for_user(admin),
        NewLibrary {
            name: Some(name.to_string()),
            library_type: Some(library_type.to_string()),
            roots: vec![root.to_string_lossy().into_owned()],
            naming: None,
            scan_interval_minutes: interval,
            auto_trickplay: false,
        },
    )
    .await
    .unwrap();
    library.id
}

/// The next `"scan"` event of the library whose status is one of `statuses`; panics after 60 s.
pub async fn wait_for_status(
    events: &mut Receiver<Event>,
    library_id: i64,
    statuses: &[&str],
) -> Value {
    let wait = async {
        loop {
            let event = events.recv().await.expect("the event stream ended");
            if event.topic != SCANS_TOPIC || event.name != "scan" {
                continue;
            }
            let status = event.payload["status"].as_str().unwrap_or_default();
            if event.payload["libraryId"] == library_id && statuses.contains(&status) {
                return event.payload;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(60), wait)
        .await
        .unwrap_or_else(|_| panic!("no scan of library {library_id} reached {statuses:?}"))
}

/// Waits for the library's scan to complete; a failed one is a test failure with its error.
pub async fn wait_for_completed(events: &mut Receiver<Event>, library_id: i64) -> Value {
    let scan = wait_for_status(events, library_id, &["completed", "failed", "cancelled"]).await;
    assert_eq!(scan["status"], "completed", "scan ended: {scan}");
    scan
}

async fn scan(state: &AppState, library_id: i64, events: &mut Receiver<Event>) -> Value {
    let admin = testing::user(
        state,
        &format!("scanner-{library_id}-{}", rand_suffix()),
        "admin",
    )
    .await;
    libraries::start_scan(state, &Scope::for_user(admin), library_id)
        .await
        .unwrap();
    wait_for_completed(events, library_id).await
}

fn rand_suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

fn sample() -> std::path::PathBuf {
    Path::new(MEDIA).join("sample.mkv")
}

#[tokio::test]
async fn a_scan_keeps_subtitle_files_in_line_with_the_files_beside_the_videos() {
    let t = testing::app().await;
    let dir = t.dir.path().join("movies");
    let video = dir.join("Amélie (2001)/Amélie (2001).mkv");
    std::fs::create_dir_all(video.parent().unwrap()).unwrap();
    std::fs::copy(sample(), &video).unwrap();
    let english = video.with_extension("en.srt");
    let french = video.with_extension("fr.forced.srt");
    std::fs::write(&english, "1\n00:00:01,000 --> 00:00:02,000\nHello\n").unwrap();
    std::fs::write(&french, "1\n00:00:01,000 --> 00:00:02,000\nBonjour\n").unwrap();

    let mut events = t.state.events.subscribe();
    let id = library(&t.state, &dir, "Movies", "movies", None).await;

    scan(&t.state, id, &mut events).await;
    let rows: Vec<(String, bool)> =
        sqlx::query_as("SELECT language, forced FROM subtitle_files ORDER BY language")
            .fetch_all(t.state.db())
            .await
            .unwrap();
    assert_eq!(
        rows,
        vec![("eng".to_string(), false), ("fre".to_string(), true)]
    );

    std::fs::remove_file(&french).unwrap();
    scan(&t.state, id, &mut events).await;
    let paths: Vec<String> = sqlx::query_scalar("SELECT path FROM subtitle_files")
        .fetch_all(t.state.db())
        .await
        .unwrap();
    assert_eq!(paths, vec![english.to_string_lossy().into_owned()]);
}

#[tokio::test]
async fn a_scan_probes_the_videos_organizes_them_into_items_and_counts_what_it_did() {
    let t = testing::app().await;
    let dir = t.dir.path().join("movies");
    let good = dir.join("Serenity (2005)/Serenity (2005).mkv");
    std::fs::create_dir_all(good.parent().unwrap()).unwrap();
    std::fs::copy(sample(), &good).unwrap();
    std::fs::copy(
        Path::new(MEDIA).join("not-media.mkv"),
        dir.join("broken.mkv"),
    )
    .unwrap();
    std::fs::write(dir.join("notes.txt"), "not a video").unwrap();

    let mut events = t.state.events.subscribe();
    let id = library(&t.state, &dir, "Movies", "movies", None).await;

    let first = scan(&t.state, id, &mut events).await;
    assert_eq!(first["filesFound"], 2);
    assert_eq!(first["filesAdded"], 1);
    assert_eq!(first["filesFailed"], 1);
    assert_eq!(first["filesRemoved"], 0);
    assert!(first["startedAt"].is_string());
    assert!(first["finishedAt"].is_string());

    let items: Vec<(String, String, Option<i64>)> =
        sqlx::query_as("SELECT type, title, year FROM items ORDER BY id")
            .fetch_all(t.state.db())
            .await
            .unwrap();
    assert_eq!(
        items,
        vec![("movie".to_string(), "Serenity".to_string(), Some(2005))]
    );
    let linked: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM item_files")
        .fetch_one(t.state.db())
        .await
        .unwrap();
    assert_eq!(linked, 1);

    // Nothing changed: the files are left alone, the unreadable one too (its failure is saved).
    let second = scan(&t.state, id, &mut events).await;
    assert_eq!(second["filesUnchanged"], 2);
    assert_eq!(second["filesAdded"], 0);
    assert_eq!(second["filesFailed"], 0);

    // A file that is gone is removed, with its item.
    std::fs::remove_file(&good).unwrap();
    let third = scan(&t.state, id, &mut events).await;
    assert_eq!(third["filesRemoved"], 1);
    let items: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM items")
        .fetch_one(t.state.db())
        .await
        .unwrap();
    assert_eq!(items, 0);
}

#[tokio::test]
async fn a_scan_of_a_missing_folder_fails_with_the_reason() {
    let t = testing::app().await;
    let dir = t.dir.path().join("movies");
    let mut events = t.state.events.subscribe();
    let id = library(&t.state, &dir, "Movies", "movies", None).await;
    std::fs::remove_dir_all(&dir).unwrap();

    let admin = testing::user(&t.state, "admin", "admin").await;
    libraries::start_scan(&t.state, &Scope::for_user(admin), id)
        .await
        .unwrap();
    let scan = wait_for_status(&mut events, id, &["completed", "failed"]).await;
    assert_eq!(scan["status"], "failed");
    assert!(
        scan["error"]
            .as_str()
            .unwrap()
            .contains("no such file or directory"),
        "{scan}"
    );
}

#[tokio::test]
async fn cancelling_a_queued_scan_drops_it() {
    let t = testing::app().await;
    let mut events = t.state.events.subscribe();
    let first_dir = t.dir.path().join("first");
    let second_dir = t.dir.path().join("second");
    std::fs::create_dir_all(&first_dir).unwrap();
    std::fs::copy(sample(), first_dir.join("A (2000).mkv")).unwrap();
    let first = library(&t.state, &first_dir, "First", "movies", None).await;
    let second = library(&t.state, &second_dir, "Second", "movies", None).await;

    // The second waits for the first: one scan at a time.
    let first_scan = libraries::queue_scan(&t.state, first)
        .await
        .unwrap()
        .unwrap();
    let second_scan = libraries::queue_scan(&t.state, second)
        .await
        .unwrap()
        .unwrap();
    for _ in 0..200 {
        if t.state
            .services
            .scanner
            .live()
            .iter()
            .any(|(id, _)| *id == second_scan.id)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    crate::scanner::cancel_scan(&t.state, second).await.unwrap();
    let cancelled = wait_for_status(&mut events, second, &["cancelled", "completed"]).await;
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["error"], "Cancelled");

    wait_for_completed(&mut events, first).await;
    let status: String = sqlx::query_scalar("SELECT status FROM scans WHERE id = ?")
        .bind(first_scan.id)
        .fetch_one(t.state.db())
        .await
        .unwrap();
    assert_eq!(status, "completed");
}

#[tokio::test]
async fn scans_a_stop_left_behind_are_failed_when_the_server_starts() {
    let t = testing::app().await;
    let dir = t.dir.path().join("movies");
    let id = library(&t.state, &dir, "Movies", "movies", None).await;
    for status in ["queued", "running", "completed"] {
        sqlx::query("INSERT INTO scans (library_id, status, queued_at) VALUES (?, ?, ?)")
            .bind(id)
            .bind(status)
            .bind(crate::db::TsUsec::now())
            .execute(t.state.db())
            .await
            .unwrap();
    }

    crate::scanner::start(&t.state).await.unwrap();

    let scans: Vec<Scan> = sqlx::query_as("SELECT * FROM scans ORDER BY id")
        .fetch_all(t.state.db())
        .await
        .unwrap();
    let ended: Vec<(&str, Option<&str>)> = scans
        .iter()
        .map(|s| (s.status.as_str(), s.error.as_deref()))
        .collect();
    assert_eq!(
        ended,
        vec![
            ("failed", Some("Server stopped during scanning")),
            ("failed", Some("Server stopped during scanning")),
            ("completed", None),
        ]
    );
}
