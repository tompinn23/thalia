//! Test helpers for playback and transcode tests: a movie library holding a real media file,
//! probed the way a scan leaves it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::db::Ts;
use crate::state::AppState;
use crate::testing::fixtures;

pub const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../test/fixtures/media");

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
    let probe = state.probe.probe(&path).await.unwrap();
    let meta = std::fs::metadata(&path).unwrap();
    let modified = chrono::DateTime::<chrono::Utc>::from(meta.modified().unwrap());
    let mtime = chrono::DateTime::from_timestamp(modified.timestamp(), 0).unwrap();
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
    .fetch_one(&state.db)
    .await
    .unwrap();
    let item_id = fixtures::item_id(state, "movie", title).await;
    Movie {
        item_id,
        file_id,
        path,
    }
}

/// Makes a test file with the system ffmpeg (quiet, overwriting): `args` split on whitespace,
/// so no path in them may contain a space.
pub fn ffmpeg(args: &str) {
    crate::trickplay::tests::ffmpeg_ok(&args.split_whitespace().collect::<Vec<_>>());
}

/// A `secs`-long, 1 fps, 64x36 black H.264 video at `path`; `extra` holds more ffmpeg arguments
/// (further inputs, `-map`s, `-c:a`...) split on whitespace and placed before the output options.
pub fn black_video(path: &Path, secs: u32, extra: &str) {
    let head = format!(
        "-f lavfi -i color=c=black:s=64x36:r=1:d={secs} {extra} -c:v libx264 -preset ultrafast"
    );
    let mut args: Vec<&str> = head.split_whitespace().collect();
    args.push(path.to_str().unwrap());
    crate::trickplay::tests::ffmpeg_ok(&args);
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
    state
        .ffmpeg
        .run(args, Duration::from_secs(60), (), |_, a| a)
        .await
        .unwrap();
}
