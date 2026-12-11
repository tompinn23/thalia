//! test/thalia/segments/detector_test.exs: segment detection end to end, with files made by
//! ffmpeg, "scanned" (probed), looked through, and served by the API. Needs an ffmpeg with
//! chromaprint.

use std::sync::Arc;

use axum::http::{Method, StatusCode};

use super::*;
use crate::testing;
use crate::trickplay::tests::{ffmpeg_ok, scanned};
use crate::web::api::items::openapi_check::assert_schema;

fn quiet() -> Progress {
    Arc::new(|_, _, _, _| {})
}

#[tokio::test]
async fn a_movies_credits_from_its_chapter_titles_served_by_the_api() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    let chapters = t.dir.path().join("chapters.txt");
    std::fs::write(
        &chapters,
        ";FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=40000
title=The Nostromo
[CHAPTER]
TIMEBASE=1/1000
START=40000
END=60000
title=End Credits
",
    )
    .unwrap();
    let (library, _) = scanned(
        &t,
        "movies",
        &["Alien (1979)/Alien (1979).mkv"],
        |_, target| {
            ffmpeg_ok(&[
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=64x36:r=1:d=60",
                "-i",
                chapters.to_str().unwrap(),
                "-map",
                "0:v",
                "-map_chapters",
                "1",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                target.to_str().unwrap(),
            ]);
        },
    )
    .await;
    let file = crate::trickplay::tests::first_file(&t.state).await;
    assert_eq!(file.chapters.len(), 2);
    assert_eq!(file.chapters[1].title.as_deref(), Some("End Credits"));
    assert_eq!(file.chapters[1].start_ms, 40_000);

    let done = analyse(&t.state, library.id, quiet()).await.unwrap();
    assert_eq!((done.files, done.segments), (1, 1));
    // Looked through: nothing to do the second time
    let again = analyse(&t.state, library.id, quiet()).await.unwrap();
    assert_eq!(again.files, 0);
    let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM segment_analysis")
        .fetch_one(t.state.db())
        .await
        .unwrap();
    assert_eq!(count, 1);

    let res = testing::request(
        &t.state,
        Method::GET,
        &format!("/api/v1/files/{}/segments", file.id),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::OK);
    let body = res.json();
    let segments = body.as_array().unwrap();
    assert_eq!(segments.len(), 1);
    assert_eq!(segments[0]["type"], "credits");
    assert_eq!(segments[0]["startMs"], 40_000);
    assert_eq!(segments[0]["endMs"], 60_000);
    assert_schema(&segments[0], "Segment");

    // A file that changed is looked through again, and loses what was found before.
    sqlx::query("UPDATE media_files SET size_bytes = size_bytes + 1")
        .execute(t.state.db())
        .await
        .unwrap();
    assert_eq!(
        analyse(&t.state, library.id, quiet()).await.unwrap().files,
        1
    );
}

#[tokio::test]
async fn a_manual_segment_is_never_replaced() {
    let t = testing::app().await;
    let chapters = t.dir.path().join("chapters.txt");
    std::fs::write(
        &chapters,
        ";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=40000\ntitle=Film\n\
         [CHAPTER]\nTIMEBASE=1/1000\nSTART=40000\nEND=60000\ntitle=End Credits\n",
    )
    .unwrap();
    let (library, _) = scanned(
        &t,
        "movies",
        &["Alien (1979)/Alien (1979).mkv"],
        |_, target| {
            ffmpeg_ok(&[
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=64x36:r=1:d=60",
                "-i",
                chapters.to_str().unwrap(),
                "-map",
                "0:v",
                "-map_chapters",
                "1",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                target.to_str().unwrap(),
            ]);
        },
    )
    .await;
    let file = crate::trickplay::tests::first_file(&t.state).await;
    sqlx::query(
        "INSERT INTO media_segments (file_id, type, start_ms, end_ms, source, confidence, created_at) \
         VALUES (?, 'credits', 41000, 59000, 'manual', 1, '2024-01-01T00:00:00Z')",
    )
    .bind(file.id)
    .execute(t.state.db())
    .await
    .unwrap();
    let done = analyse(&t.state, library.id, quiet()).await.unwrap();
    assert_eq!((done.files, done.segments), (1, 0));
    let (start, source): (i64, String) =
        sqlx::query_as("SELECT start_ms, source FROM media_segments WHERE file_id = ?")
            .bind(file.id)
            .fetch_one(t.state.db())
            .await
            .unwrap();
    assert_eq!((start, source.as_str()), (41_000, "manual"));
}

#[tokio::test]
async fn episodes_shared_intro_from_their_audio() {
    let t = testing::app().await;
    let paths = [
        "Show/Season 01/Show - S01E01 - One.mkv",
        "Show/Season 01/Show - S01E02 - Two.mkv",
        "Show/Season 01/Show - S01E03 - Three.mkv",
    ];
    // Each 150 s: the same 30 s of noise, then a tone of its own.
    let (library, _) = scanned(&t, "shows", &paths, |n, target| {
        let n = n + 1;
        let audio = format!(
            "anoisesrc=d=30:seed=7:c=pink:a=0.5[a];\
             aevalsrc='0.4*sin(2*PI*({}+80*sin(2*PI*t/{}))*t)':d=120:s=44100[b];\
             [a][b]concat=n=2:v=0:a=1[out]",
            200 + 100 * n,
            3 + n
        );
        ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=64x36:r=1:d=150",
            "-filter_complex",
            &audio,
            "-map",
            "0:v",
            "-map",
            "[out]",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-c:a",
            "aac",
            "-shortest",
            target.to_str().unwrap(),
        ]);
    })
    .await;

    let done = analyse(&t.state, library.id, quiet()).await.unwrap();
    assert_eq!((done.files, done.seasons), (3, 1));
    let intros: Vec<(i64, i64, String, f64)> = sqlx::query_as(
        "SELECT start_ms, end_ms, source, CAST(confidence AS REAL) FROM media_segments \
         WHERE type = 'intro'",
    )
    .fetch_all(t.state.db())
    .await
    .unwrap();
    assert_eq!(intros.len(), 3);
    for (start, end, source, confidence) in intros {
        assert_eq!(source, "fingerprint");
        assert_eq!(confidence, 0.8);
        assert!(start < 5_000, "intro starts at {start} ms");
        assert!((27_000..=34_000).contains(&end), "intro ends at {end} ms");
    }
}

#[test]
fn consensus_needs_comparisons_that_agree_and_a_plausible_place() {
    // Two comparisons agree, a third doesn't.
    let found = consensus(
        Region::Intro,
        &[(1_000, 31_000), (1_500, 31_500), (60_000, 90_000)],
        Some(1_500_000),
    )
    .unwrap();
    assert_eq!((found.start_ms, found.end_ms), (1_500, 31_500));
    assert_eq!(found.confidence, 0.8);
    assert_eq!(found.source, "fingerprint");
    // One: less sure; none: nothing.
    assert_eq!(
        consensus(Region::Intro, &[(0, 20_000)], None)
            .unwrap()
            .confidence,
        0.65
    );
    assert!(consensus(Region::Intro, &[], None).is_none());
    // Too short, or too late for an intro
    assert!(consensus(Region::Intro, &[(0, 10_000)], None).is_none());
    assert!(consensus(Region::Intro, &[(9 * 60_000, 9 * 60_000 + 30_000)], None).is_none());
    // Credits in the first half of the file are nothing; those near the end run to it
    assert!(consensus(Region::Credits, &[(100_000, 160_000)], Some(1_000_000)).is_none());
    let credits = consensus(Region::Credits, &[(900_000, 970_000)], Some(1_000_000)).unwrap();
    assert_eq!(
        (credits.start_ms, credits.end_ms, credits.confidence),
        (900_000, 1_000_000, 0.65)
    );
}
