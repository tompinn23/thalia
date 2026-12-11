//! test/thalia_web/controllers/api/trickplay_controller_test.exs (and the queue's own behaviour),
//! with helpers the other background-job tests share: real files made with ffmpeg, "scanned" into
//! the tables (probed, as a scan would) so the code under test reads real streams.

use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::http::{Method, StatusCode};
use serde_json::Value;

use super::*;
use crate::db::Ts;
use crate::testing::fixtures::library_fixture;
use crate::testing::{self, TestApp};
use crate::web::api::items::openapi_check::assert_schema;

pub(crate) const FIXTURES: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../../test/fixtures/media");

/// Runs the system ffmpeg to make a test file.
pub(crate) fn ffmpeg_ok(args: &[&str]) {
    let output = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-v", "error", "-y"])
        .args(args)
        .output()
        .expect("ffmpeg runs");
    assert!(
        output.status.success(),
        "ffmpeg {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Probes every media file row and stores what a scan stores: size, mtime, container, duration,
/// streams and chapters.
pub(crate) async fn probe_all(state: &AppState) {
    let pool = crate::probe::ProbePool::in_process(1);
    let rows: Vec<(i64, String)> = sqlx::query_as("SELECT id, path FROM media_files")
        .fetch_all(state.db())
        .await
        .unwrap();
    for (id, path) in rows {
        let meta = std::fs::metadata(&path).unwrap();
        let mtime: chrono::DateTime<chrono::Utc> = meta.modified().unwrap().into();
        let probed = pool.probe(Path::new(&path)).await.unwrap();
        sqlx::query(
            "UPDATE media_files SET size_bytes = ?, mtime = ?, container = ?, duration_ms = ?, \
             bit_rate = ?, streams = ?, chapters = ?, probe_error = NULL WHERE id = ?",
        )
        .bind(meta.len() as i64)
        .bind(Ts::from(mtime))
        .bind(probed.container)
        .bind(probed.duration_ms)
        .bind(probed.bit_rate)
        .bind(sqlx::types::Json(
            probed
                .streams
                .iter()
                .map(|s| serde_json::to_value(s).unwrap())
                .collect::<Vec<_>>(),
        ))
        .bind(sqlx::types::Json(
            probed
                .chapters
                .iter()
                .map(|c| serde_json::to_value(c).unwrap())
                .collect::<Vec<_>>(),
        ))
        .bind(id)
        .execute(state.db())
        .await
        .unwrap();
    }
}

/// A library of `kind` under a fresh folder, holding the files `make` writes at `paths`
/// (relative to it), probed. Returns the library and its root.
pub(crate) async fn scanned(
    t: &TestApp,
    kind: &str,
    paths: &[&str],
    make: impl Fn(usize, &Path),
) -> (crate::db::models::Library, PathBuf) {
    let root = t.dir.path().join("media");
    for (n, path) in paths.iter().enumerate() {
        let target = root.join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        make(n, &target);
    }
    let library = library_fixture(&t.state, kind, root.to_str().unwrap(), paths, 1).await;
    probe_all(&t.state).await;
    (library, root)
}

pub(crate) async fn first_file(state: &AppState) -> MediaFile {
    let (id,): (i64,) = sqlx::query_as("SELECT id FROM media_files ORDER BY id LIMIT 1")
        .fetch_one(state.db())
        .await
        .unwrap();
    crate::media::load_file(state.db(), id)
        .await
        .unwrap()
        .unwrap()
}

/// The size from a JPEG's start-of-frame marker.
fn jpeg_size(bytes: &[u8]) -> (u16, u16) {
    assert_eq!(&bytes[..2], &[0xFF, 0xD8], "not a JPEG");
    let mut rest = &bytes[2..];
    loop {
        assert_eq!(rest[0], 0xFF);
        let marker = rest[1];
        let len = u16::from_be_bytes([rest[2], rest[3]]) as usize;
        if (0xC0..=0xC3).contains(&marker) {
            let h = u16::from_be_bytes([rest[5], rest[6]]);
            let w = u16::from_be_bytes([rest[7], rest[8]]);
            return (w, h);
        }
        rest = &rest[2 + len..];
    }
}

/// Waits for the next trickplay outcome on the events.
async fn outcome(rx: &mut tokio::sync::broadcast::Receiver<crate::events::Event>) -> Value {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let e = rx.recv().await.unwrap();
            if e.topic == TOPIC {
                return e.payload;
            }
        }
    })
    .await
    .expect("a trickplay outcome in time")
}

/// sample.mkv is 2 s long: frames at 0 s and 1 s, in one 3x1 sheet whose last slot is black. Its
/// one I-frame isn't an IDR, which keyframes-only decoding skips.
fn small_sheets(state: &AppState) {
    let mut s = state.settings.write().unwrap();
    s.trickplay_interval_seconds = 1;
    s.trickplay_width = 160;
    s.trickplay_columns = 3;
    s.trickplay_rows = 1;
    s.trickplay_keyframes_only = false;
}

async fn movie_with_sample(t: &TestApp, auto: bool) -> (crate::db::models::Library, MediaFile) {
    let (library, _) = scanned(
        t,
        "movies",
        &["Alien (1979)/Alien (1979).mkv"],
        |_, target| {
            std::fs::copy(format!("{FIXTURES}/sample.mkv"), target).unwrap();
        },
    )
    .await;
    if auto {
        sqlx::query("UPDATE libraries SET auto_trickplay = 1 WHERE id = ?")
            .bind(library.id)
            .execute(t.state.db())
            .await
            .unwrap();
    }
    let file = first_file(&t.state).await;
    (library, file)
}

#[tokio::test]
async fn a_scanned_file_gets_thumbnails_served_by_the_api() {
    let t = testing::app().await;
    small_sheets(&t.state);
    let admin = testing::user(&t.state, "admin", "admin").await;
    let (library, file) = movie_with_sample(&t, true).await;
    let mut rx = t.state.events.subscribe();

    // Scans queue nothing: the window opening does.
    let status = t.state.services.trickplay.status(&t.state).await.unwrap();
    assert_eq!((status.queued, status.running.len()), (0, 0));
    assert_eq!(queue_due(&t.state).await.unwrap(), 1);
    let done = outcome(&mut rx).await;
    assert_eq!(done["fileId"], file.id);
    assert_eq!(done["outcome"], "made", "{done}");

    let path = format!("/api/v1/files/{}/trickplay", file.id);
    let res = testing::request(&t.state, Method::GET, &path, Some(&admin), None).await;
    assert_eq!(res.status, StatusCode::OK);
    let manifest = res.json();
    assert_schema(&manifest, "TrickplayManifest");
    assert_eq!(manifest["width"], 160);
    assert_eq!(manifest["height"], 90);
    assert_eq!(manifest["thumbnailCount"], 2);
    assert_eq!(manifest["intervalMs"], 1000);
    let sheets = manifest["sheets"].as_array().unwrap();
    assert_eq!(sheets.len(), 1);
    let url = sheets[0].as_str().unwrap();
    let res = testing::request(&t.state, Method::GET, url, Some(&admin), None).await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.headers["content-type"], "image/jpeg");
    assert_eq!(res.headers["cache-control"], "private, max-age=86400");
    assert_eq!(jpeg_size(&res.body), (480, 90));
    let res = testing::request(
        &t.state,
        Method::GET,
        &format!("{path}/1.jpg"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    assert_schema(&res.json(), "Error");

    // A player without an Authorization header, with a media token in the URLs.
    let res = testing::request(
        &t.state,
        Method::GET,
        &format!("{path}?mediaTokens=true"),
        Some(&admin),
        None,
    )
    .await;
    let manifest = res.json();
    let url = manifest["sheets"][0].as_str().unwrap();
    assert!(url.contains("?t="), "{url}");
    let res = testing::request(&t.state, Method::GET, url, None, None).await;
    assert_eq!(res.status, StatusCode::OK);

    // Already made: queueing it again queues nothing.
    let scope = crate::scope::Scope::for_user(admin);
    assert_eq!(
        crate::libraries::queue_trickplay(&t.state, &scope, library.id)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn an_admin_queueing_a_library_makes_its_thumbnails_and_forgets_failures() {
    let t = testing::app().await;
    small_sheets(&t.state);
    let (library, file) = movie_with_sample(&t, false).await;
    // A failure left from before: retried by the admin's request.
    failure::record(t.state.db(), &file, "ffmpeg said no")
        .await
        .unwrap();
    assert_eq!(failure::current(t.state.db(), None).await.unwrap().len(), 1);
    let mut rx = t.state.events.subscribe();

    // Not an auto-trickplay library: the nightly queueing leaves it alone, the admin's doesn't.
    assert_eq!(queue_due(&t.state).await.unwrap(), 0);
    assert_eq!(enqueue_library(&t.state, library.id).await.unwrap(), 1);
    // Queued twice: counted once.
    let done = outcome(&mut rx).await;
    assert_eq!(done["outcome"], "made", "{done}");
    assert!(
        failure::current(t.state.db(), None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(ready(&t.state, &file));
    let status = t.state.services.trickplay.status(&t.state).await.unwrap();
    assert_eq!(status.completed, 1);
    assert_eq!((status.batch_done, status.batch_total), (1, 1));
    assert_eq!(enqueue_library(&t.state, library.id).await.unwrap(), 0);
}

#[tokio::test]
async fn a_file_ffmpeg_fails_on_is_remembered_until_it_changes() {
    let t = testing::app().await;
    small_sheets(&t.state);
    let admin = testing::user(&t.state, "admin", "admin").await;
    let (_library, file) = movie_with_sample(&t, true).await;
    // The file's contents go bad after it was probed.
    std::fs::write(&file.path, b"not a video").unwrap();
    let mut rx = t.state.events.subscribe();
    assert_eq!(queue_due(&t.state).await.unwrap(), 1);
    let done = outcome(&mut rx).await;
    assert_eq!(done["outcome"], "failed");

    let failures = failure::current(t.state.db(), None).await.unwrap();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].file_id, file.id);
    // Not queued again at night while the file is as it was
    assert_eq!(queue_due(&t.state).await.unwrap(), 0);

    let res = testing::request(&t.state, Method::GET, "/api/v1/tasks", Some(&admin), None).await;
    assert_eq!(res.status, StatusCode::OK);
    let tasks = res.json();
    assert_schema(&tasks, "Tasks");
    let failed = &tasks["trickplay"]["failed"][0];
    assert_eq!(failed["fileId"], file.id);
    assert_eq!(failed["title"], "Alien");
    assert_eq!(failed["path"], file.path.as_str());

    // The file changes: the failure no longer counts.
    sqlx::query("UPDATE media_files SET size_bytes = size_bytes + 1 WHERE id = ?")
        .bind(file.id)
        .execute(t.state.db())
        .await
        .unwrap();
    assert!(
        failure::current(t.state.db(), None)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(queue_due(&t.state).await.unwrap(), 1);
    let _ = outcome(&mut rx).await;
}

#[tokio::test]
async fn clearing_drops_the_files_waiting_and_not_the_ones_being_made() {
    let t = testing::app().await;
    small_sheets(&t.state);
    t.state.settings.write().unwrap().trickplay_workers = Some(1);
    let (_, _root) = scanned(
        &t,
        "movies",
        &[
            "A (2001)/A (2001).mkv",
            "B (2002)/B (2002).mkv",
            "C (2003)/C (2003).mkv",
        ],
        |_, target| {
            std::fs::copy(format!("{FIXTURES}/sample.mkv"), target).unwrap();
        },
    )
    .await;
    let ids: Vec<(i64,)> = sqlx::query_as("SELECT id FROM media_files ORDER BY id")
        .fetch_all(t.state.db())
        .await
        .unwrap();
    let ids: Vec<i64> = ids.into_iter().map(|r| r.0).collect();
    let mut rx = t.state.events.subscribe();
    assert_eq!(t.state.services.trickplay.queue(&t.state, &ids), 3);
    let status = t.state.services.trickplay.status(&t.state).await.unwrap();
    assert_eq!(
        (status.workers, status.queued, status.running.len()),
        (1, 2, 1)
    );
    assert_eq!(status.next.len(), 2);
    assert_eq!(status.batch_total, 3);
    assert_eq!(t.state.services.trickplay.clear(), 2);
    // Whatever was being made finishes; the rest never starts.
    let _ = outcome(&mut rx).await;
    let status = t.state.services.trickplay.status(&t.state).await.unwrap();
    assert_eq!(
        (status.queued, status.running.len(), status.completed),
        (0, 0, 1)
    );
}

#[tokio::test]
async fn a_file_without_thumbnails_is_a_404() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    let res = testing::request(
        &t.state,
        Method::GET,
        "/api/v1/files/999/trickplay",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    assert_schema(&res.json(), "Error");

    // A real file whose thumbnails aren't made, and a file with no video.
    let (_, file) = movie_with_sample(&t, false).await;
    let path = format!("/api/v1/files/{}/trickplay", file.id);
    let res = testing::request(&t.state, Method::GET, &path, Some(&admin), None).await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    sqlx::query("UPDATE media_files SET streams = '[]' WHERE id = ?")
        .bind(file.id)
        .execute(t.state.db())
        .await
        .unwrap();
    let res = testing::request(&t.state, Method::GET, &path, Some(&admin), None).await;
    assert_eq!(res.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.json()["title"], "the file has no video");
}

#[tokio::test]
async fn trickplay_needs_the_playback_scope() {
    let t = testing::app().await;
    let res = testing::request(
        &t.state,
        Method::GET,
        "/api/v1/files/1/trickplay",
        None,
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::UNAUTHORIZED);
}

#[test]
fn layout_arithmetic() {
    let layout = Layout {
        width: 320,
        height: 180,
        columns: 10,
        rows: 10,
        interval_ms: 10_000,
        thumbnail_count: 101,
    };
    assert_eq!(layout.sheets(), 2);
    assert_eq!(
        Layout {
            thumbnail_count: 100,
            ..layout
        }
        .sheets(),
        1
    );
    let params = sheets::Params {
        width: 320,
        interval_ms: 10_000,
        columns: 10,
        rows: 10,
        keyframes_only: true,
    };
    // Named after the file's size and mtime and the settings
    assert!(
        sheets::dir_of(Path::new("/d"), 1, 2, 3, &params)
            .ends_with("trickplay/f1-2-3-320-10000-10x10")
    );
}
