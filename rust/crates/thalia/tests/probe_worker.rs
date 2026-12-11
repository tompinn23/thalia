//! The probe pool with real `thalia probe-worker` subprocesses (test/thalia/probe/worker_test.exs).
//! An integration test, so the `thalia` binary is built and its path known.

use std::path::{Path, PathBuf};

use thalia::probe::{ProbePool, StreamType};

fn hlg() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../test/fixtures/media/hlg.mkv")
}

fn pool(size: usize) -> ProbePool {
    ProbePool::with_program(env!("CARGO_BIN_EXE_thalia"), ["probe-worker"], size)
}

#[tokio::test]
async fn probes_in_a_separate_process() {
    let result = pool(2).probe(&hlg()).await.unwrap();
    assert_eq!(result.streams.len(), 1);
    assert_eq!(result.streams[0].stream_type, StreamType::Video);
    assert_eq!(result.streams[0].codec.as_deref(), Some("hevc"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn probes_run_in_parallel_and_share_the_pool() {
    let pool = std::sync::Arc::new(pool(2));
    let tasks: Vec<_> = (0..6)
        .map(|_| {
            let pool = pool.clone();
            tokio::spawn(async move { pool.probe(&hlg()).await })
        })
        .collect();
    for task in tasks {
        let result = task.await.unwrap().unwrap();
        assert_eq!(result.streams[0].codec.as_deref(), Some("hevc"));
    }
}

#[tokio::test]
async fn errors_and_keyframes_come_back_through_the_pipe() {
    let pool = pool(1);
    let missing = hlg().with_file_name("missing.mkv");
    let e = pool.probe(&missing).await.unwrap_err();
    assert_eq!(e.reason(), "open_failed");
    assert_eq!(e.to_string(), "open_failed: No such file or directory");

    // The same worker answers the next request.
    let k = pool.keyframes(&hlg(), 0).await.unwrap();
    assert_eq!(k.keyframes_ms.first(), Some(&0));
}
