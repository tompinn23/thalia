//! Test helpers for playback and transcode tests: a movie library holding a real media file,
//! probed the way a scan leaves it (the scanner isn't ported here), and requests with headers.

use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

use crate::db::Ts;
use crate::db::models::User;
use crate::media::fixtures;
use crate::state::AppState;
use crate::testing::TestResponse;

pub const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../test/fixtures/media");

pub struct Movie {
    pub item_id: i64,
    pub file_id: i64,
    pub path: PathBuf,
}

/// A movie library rooted at `root` with `<title> (2020)/<title> (2020).mkv`, a copy of
/// `source` (or `source` written by `make`), probed.
pub async fn movie(state: &AppState, root: &Path, title: &str, source: &Path) -> Movie {
    let relative = format!("{title} (2020)/{title} (2020).mkv");
    let path = root.join(&relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::copy(source, &path).unwrap();
    let root_text = root.to_str().unwrap();
    let library = fixtures::library_fixture(state, "movies", root_text, &[&relative], 0).await;
    let probe = crate::probe::probe(state, &path).await.unwrap();
    let meta = std::fs::metadata(&path).unwrap();
    let mtime =
        chrono::DateTime::from_timestamp(std::os::unix::fs::MetadataExt::mtime(&meta), 0).unwrap();
    let (file_id,): (i64,) = sqlx::query_as(
        "UPDATE media_files SET size_bytes = ?, mtime = ?, container = ?, duration_ms = ?, \
         bit_rate = ?, streams = ?, probe_version = 1, probed_at = ? \
         WHERE library_id = ? RETURNING id",
    )
    .bind(meta.len() as i64)
    .bind(Ts::from(mtime))
    .bind(&probe.container)
    .bind(probe.duration_ms)
    .bind(probe.bit_rate)
    .bind(serde_json::to_string(&probe.streams).unwrap())
    .bind(Ts::now())
    .bind(library.id)
    .fetch_one(state.db())
    .await
    .unwrap();
    let item_id = fixtures::item_id(state, "movie", title).await;
    Movie {
        item_id,
        file_id,
        path,
    }
}

/// 14 s of 640x360 H.264 with a keyframe every 2 s, and stereo AAC, in Matroska, at `path`.
pub async fn clip(state: &AppState, path: &Path) {
    let args = [
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=640x360:rate=24:duration=14",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=14",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-g",
        "48",
        "-keyint_min",
        "48",
        "-sc_threshold",
        "0",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-ac",
        "2",
        path.to_str().unwrap(),
    ];
    crate::ffmpeg::run(state, args, Duration::from_secs(60), (), |_, a| a)
        .await
        .unwrap();
}

/// A request through the whole router as `user` (None: no user header), with `headers`.
pub async fn send(
    state: &AppState,
    method: Method,
    path: &str,
    user: Option<&User>,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> TestResponse {
    let mut req = Request::builder().method(method).uri(path);
    if let Some(u) = user {
        req = req.header(crate::web::auth::TEST_USER_HEADER, u.id.to_string());
    }
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let req = match body {
        Some(b) => req
            .header("content-type", "application/json")
            .body(Body::from(b.to_string())),
        None => req.body(Body::empty()),
    }
    .unwrap();
    let res = crate::web::router(state.clone())
        .oneshot(req)
        .await
        .unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    TestResponse {
        status,
        headers,
        body,
    }
}

pub fn header<'a>(r: &'a TestResponse, name: &str) -> &'a str {
    r.headers
        .get(name)
        .map(|v| v.to_str().unwrap())
        .unwrap_or("")
}
