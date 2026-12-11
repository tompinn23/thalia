//! session_controller_test.exs: remux and transcode end to end, a movie, a device that can't
//! play it as stored, the playback decision starting an HLS session, then its playlists and
//! every segment fetched as a player would, and the session closed. Runs the system ffmpeg.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::db::models::User;
use crate::state::AppState;
use crate::testing::{TestApp, app, user};
use crate::transcode::test_media::{self, FIXTURES, Movie, header, send};

struct Setup {
    app: TestApp,
    admin: User,
    movie: Movie,
}

// The 14 s clip (keyframe every 2 s) as a movie, its keyframes read.
async fn clip() -> Setup {
    let app = app().await;
    let admin = user(&app.state, "admin", "admin").await;
    let source = app.dir.path().join("clip.mkv");
    test_media::clip(&app.state, &source).await;
    let root = app.dir.path().join("media");
    let movie = test_media::movie(&app.state, &root, "Clip", &source).await;
    Setup { app, admin, movie }
}

fn streaming() -> Value {
    json!({"protocol": "hls", "segments": ["fmp4"], "codecs": ["h264", "aac"]})
}

async fn start(state: &AppState, admin: &User, item_id: i64, device: Value) -> Value {
    start_with(state, admin, item_id, json!({"device": device})).await
}

async fn start_with(state: &AppState, admin: &User, item_id: i64, body: Value) -> Value {
    let r = send(
        state,
        Method::POST,
        &format!("/api/v1/items/{item_id}/playback"),
        Some(admin),
        &[],
        Some(body),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.json());
    r.json()
}

fn without_query(url: &str) -> &str {
    url.split('?').next().unwrap()
}

// Fetches the master and media playlists and every segment, as a player would (signed in);
// returns the master playlist and the segment names.
async fn play(state: &AppState, who: &User, url: &str) -> (String, Vec<String>) {
    let get =
        |path: String| async move { send(state, Method::GET, &path, Some(who), &[], None).await };
    let url = without_query(url);
    let r = get(url.to_string()).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(header(&r, "content-type"), "application/vnd.apple.mpegurl");
    assert_eq!(header(&r, "cache-control"), "no-cache");
    let master = String::from_utf8(r.body.to_vec()).unwrap();
    assert!(master.contains("#EXT-X-STREAM-INF:"), "{master}");
    let base = url.rsplit_once('/').unwrap().0.to_string();
    let r = get(format!("{base}/index.m3u8")).await;
    assert_eq!(r.status, StatusCode::OK);
    let media = String::from_utf8(r.body.to_vec()).unwrap();
    assert!(media.contains("#EXT-X-ENDLIST"), "{media}");
    let init = get(format!("{base}/init.mp4")).await;
    assert_eq!(init.status, StatusCode::OK, "{:?}", init.body);
    assert_eq!(header(&init, "content-type"), "video/mp4");
    assert!(!init.body.is_empty());
    let segments: Vec<String> = media
        .lines()
        .filter(|l| l.ends_with(".m4s"))
        .map(String::from)
        .collect();

    // The last one first: a seek, which starts a run there.
    for name in segments.iter().rev() {
        let r = get(format!("{base}/{name}")).await;
        assert_eq!(r.status, StatusCode::OK, "{name}: {:?}", r.body);
        assert!(!r.body.is_empty(), "{name}");
        assert_eq!(header(&r, "cache-control"), "private, max-age=3600");
        assert_eq!(header(&r, "content-length"), r.body.len().to_string());
    }
    (master, segments)
}

#[tokio::test]
async fn the_sample_remuxes_into_a_playlist_and_a_segment() {
    let app = app().await;
    let state = &app.state;
    let admin = user(state, "admin", "admin").await;
    let source = std::path::Path::new(FIXTURES).join("sample.mkv");
    let movie = test_media::movie(state, &app.dir.path().join("media"), "Sample", &source).await;
    let device =
        json!({"name": "test", "codecs": {"h264": {}, "aac": {}}, "streaming": streaming()});

    let body = start(state, &admin, movie.item_id, device).await;
    assert_eq!(body["method"], "REMUX", "{body}");
    let (master, segments) = play(state, &admin, body["url"].as_str().unwrap()).await;
    assert!(master.contains("RESOLUTION=320x180"), "{master}");
    assert_eq!(segments, vec!["0.m4s"]);
}

#[tokio::test]
async fn a_remux_copies_the_streams_into_segments_cut_at_the_keyframes() {
    let Setup { app, admin, movie } = clip().await;
    let state = &app.state;
    let device =
        json!({"name": "test", "codecs": {"h264": {}, "aac": {}}, "streaming": streaming()});

    let body = start(state, &admin, movie.item_id, device).await;
    assert_eq!(body["method"], "REMUX", "{body}");
    let session = body["session"].as_str().unwrap().to_string();
    let url = body["url"].as_str().unwrap().to_string();

    let (master, segments) = play(state, &admin, &url).await;
    assert!(master.contains("RESOLUTION=640x360"), "{master}");
    // Keyframes every 2 s, which is the shortest segment a remux's playlist offers.
    assert_eq!(segments.len(), 7);

    let (keyframes, source): (String, String) =
        sqlx::query_as("SELECT keyframes_ms, source FROM file_keyframes")
            .fetch_one(state.db())
            .await
            .unwrap();
    assert_eq!(keyframes, "[0,2000,4000,6000,8000,10000,12000]");
    assert_eq!(source, "index");

    let dir = crate::transcode::transcodes_dir(state).join(&session);
    assert!(dir.is_dir());
    let r = send(
        state,
        Method::DELETE,
        &format!("/api/v1/sessions/{session}"),
        Some(&admin),
        &[],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert!(!dir.exists());
    let r = send(
        state,
        Method::GET,
        without_query(&url),
        Some(&admin),
        &[],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = send(
        state,
        Method::DELETE,
        &format!("/api/v1/sessions/{session}"),
        Some(&admin),
        &[],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_remux_whose_index_left_out_a_keyframe_reads_the_packets_and_plays_on() {
    let Setup { app, admin, movie } = clip().await;
    let state = &app.state;
    let device =
        json!({"name": "test", "codecs": {"h264": {}, "aac": {}}, "streaming": streaming()});
    // The keyframes as the scan stored them, from an index without the keyframe at 4 s.
    let size = std::fs::metadata(&movie.path).unwrap().len() as i64;
    let (mtime,): (String,) = sqlx::query_as("SELECT mtime FROM media_files WHERE id = ?")
        .bind(movie.file_id)
        .fetch_one(state.db())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO file_keyframes (file_id, stream_index, size_bytes, mtime, keyframes_ms, \
         source) VALUES (?, 0, ?, ?, '[0,2000,6000,8000,10000,12000]', 'index')",
    )
    .bind(movie.file_id)
    .bind(size)
    .bind(&mtime)
    .execute(state.db())
    .await
    .unwrap();

    let body = start(state, &admin, movie.item_id, device).await;
    assert_eq!(body["method"], "REMUX");
    // Every segment of the playlist the player was given is served, the one from 2 s to 6 s
    // included, though the session now cuts at 4 s as well.
    let (_master, segments) = play(state, &admin, body["url"].as_str().unwrap()).await;
    assert_eq!(segments.len(), 6);

    let (keyframes, source): (String, String) =
        sqlx::query_as("SELECT keyframes_ms, source FROM file_keyframes")
            .fetch_one(state.db())
            .await
            .unwrap();
    assert_eq!(keyframes, "[0,2000,4000,6000,8000,10000,12000]");
    assert_eq!(source, "packets");
}

#[tokio::test]
async fn a_transcode_encodes_to_what_the_device_takes_on_a_6_s_grid() {
    let Setup { app, admin, movie } = clip().await;
    let state = &app.state;
    let device = json!({
        "name": "small",
        "codecs": {"h264": {"maxWidth": 320}, "aac": {}},
        "streaming": streaming()
    });

    let body = start(state, &admin, movie.item_id, device).await;
    assert_eq!(body["method"], "TRANSCODE", "{body}");
    let reason = body["reasons"][0].as_str().unwrap();
    assert!(reason.contains("width 640 is over 320"), "{reason}");
    let url = body["url"].as_str().unwrap();

    let (master, segments) = play(state, &admin, url).await;
    // High profile at level 1.2: 320x180 at 24 fps.
    assert!(
        master.contains("CODECS=\"avc1.64000c,mp4a.40.2\""),
        "{master}"
    );
    assert!(master.contains("RESOLUTION=320x180"), "{master}");
    assert_eq!(segments, vec!["0.m4s", "1.m4s", "2.m4s"]);

    // A segment that isn't one, or of the other kind: 404.
    let base = without_query(url).rsplit_once('/').unwrap().0.to_string();
    for name in ["99.m4s", "0.ts", "x.m4s"] {
        let r = send(
            state,
            Method::GET,
            &format!("{base}/{name}"),
            Some(&admin),
            &[],
            None,
        )
        .await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{name}");
    }

    // Someone else's session doesn't exist for them (without the owner's media token).
    let other = user(state, "other", "user").await;
    let r = send(
        state,
        Method::GET,
        without_query(url),
        Some(&other),
        &[],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_player_handed_only_the_url_follows_its_media_token_through_the_playlists() {
    let Setup { app, admin, movie } = clip().await;
    let state = &app.state;
    let device = json!({"name": "tv", "codecs": {"h264": {}, "aac": {}}, "streaming": streaming()});
    let body = start(state, &admin, movie.item_id, device).await;
    let url = body["url"].as_str().unwrap();
    assert!(url.contains("?t=v1."), "{url}");

    // No user: only what the URLs carry.
    let get = |path: String| async move { send(state, Method::GET, &path, None, &[], None).await };
    let base = without_query(url).rsplit_once('/').unwrap().0.to_string();
    let uris = |playlist: &str| -> Vec<String> {
        playlist
            .lines()
            .filter(|l| !l.starts_with('#') && l.contains("?t="))
            .map(String::from)
            .collect()
    };

    let master = get(url.to_string()).await;
    assert_eq!(master.status, StatusCode::OK);
    let [media_uri] = &uris(std::str::from_utf8(&master.body).unwrap())[..] else {
        panic!("one media playlist");
    };
    let media = get(format!("{base}/{media_uri}")).await;
    assert_eq!(media.status, StatusCode::OK);
    let media = String::from_utf8(media.body.to_vec()).unwrap();
    let init_uri = media
        .split("#EXT-X-MAP:URI=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    assert!(init_uri.contains("?t="), "{init_uri}");
    let init = get(format!("{base}/{init_uri}")).await;
    assert_eq!(init.status, StatusCode::OK);
    let segments = uris(&media);
    assert_eq!(segments.len(), 7);
    for uri in &segments {
        let r = get(format!("{base}/{uri}")).await;
        assert_eq!(r.status, StatusCode::OK, "{uri}");
        assert!(!r.body.is_empty());
    }

    // The token opens this session's files only.
    let token = url.split("?t=").nth(1).unwrap();
    let r = get(format!("/api/v1/libraries/1/items?t={token}")).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = get(format!("/api/v1/files/{}/stream?t={token}", movie.file_id)).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}
