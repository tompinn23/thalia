//! test/thalia_web/controllers/api/chapter_controller_test.exs: a real file's chapters and their
//! pictures, made with ffmpeg.

use axum::http::{Method, StatusCode};

use crate::chapter_images;
use crate::testing;
use crate::trickplay::tests::{ffmpeg_ok, first_file, scanned};
use crate::web::api::items::openapi_check::assert_schema;

/// Three chapters, the last past the video's end, so it gets no picture.
const METADATA: &str = ";FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=3000
title=Opening
[CHAPTER]
TIMEBASE=1/1000
START=3000
END=6000
[CHAPTER]
TIMEBASE=1/1000
START=60000
END=70000
";

async fn clip(t: &testing::TestApp) -> crate::media::MediaFile {
    let metadata = t.dir.path().join("chapters.txt");
    std::fs::write(&metadata, METADATA).unwrap();
    scanned(
        t,
        "movies",
        &["Clip (2020)/Clip (2020).mkv"],
        |_, target| {
            ffmpeg_ok(&[
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=24:duration=6",
                "-i",
                metadata.to_str().unwrap(),
                "-map",
                "0:v",
                "-map_chapters",
                "1",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                target.to_str().unwrap(),
            ]);
        },
    )
    .await;
    first_file(&t.state).await
}

#[tokio::test]
async fn a_files_chapters_in_order_with_pictures_once_made() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    // The background queue is off here, so the pictures are made below.
    t.state.settings.write().unwrap().chapter_images_enabled = false;
    let file = clip(&t).await;
    let url = format!("/api/v1/files/{}/chapters?mediaTokens=true", file.id);

    let res = testing::request(&t.state, Method::GET, &url, Some(&admin), None).await;
    assert_eq!(res.status, StatusCode::OK);
    let body = res.json();
    assert_schema(&body, "Chapters");
    assert_eq!(body["imageWidth"], 320);
    let chapters = body["chapters"].as_array().unwrap();
    assert_eq!(chapters.len(), 3);
    assert_eq!(chapters[0]["index"], 0);
    assert_eq!(chapters[0]["title"], "Opening");
    assert_eq!(chapters[0]["startMs"], 0);
    assert_eq!(chapters[1]["startMs"], 3000);
    assert_eq!(chapters[1]["endMs"], 6000);
    assert!(chapters.iter().all(|c| c["image"].is_null()));

    chapter_images::generate(&t.state, &file).await.unwrap();

    let res = testing::request(&t.state, Method::GET, &url, Some(&admin), None).await;
    let body = res.json();
    assert_schema(&body, "Chapters");
    let chapters = body["chapters"].as_array().unwrap();
    let first = chapters[0]["image"].as_str().unwrap().to_string();
    let second = chapters[1]["image"].as_str().unwrap().to_string();
    assert!(chapters[2]["image"].is_null());

    // As a player without an Authorization header fetches them.
    for image in [&first, &second] {
        assert!(image.contains("?t="), "{image}");
        let res = testing::request(&t.state, Method::GET, image, None, None).await;
        assert_eq!(res.status, StatusCode::OK, "{image}");
        assert_eq!(res.headers["content-type"], "image/jpeg");
        assert!(!res.body.is_empty());
    }
    let missing = first.replace("0.jpg", "2.jpg");
    let res = testing::request(&t.state, Method::GET, &missing, None, None).await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);

    let res = testing::request(
        &t.state,
        Method::GET,
        "/api/v1/files/0/chapters",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    assert_schema(&res.json(), "Error");
}

#[tokio::test]
async fn the_first_request_queues_the_pictures() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    let file = clip(&t).await;
    let url = format!("/api/v1/files/{}/chapters", file.id);
    let res = testing::request(&t.state, Method::GET, &url, Some(&admin), None).await;
    assert_eq!(res.status, StatusCode::OK);

    // The queue makes them in the background.
    let made = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        loop {
            if chapter_images::ready(&t.state, &file) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(made.is_ok(), "the pictures were made");
    let body = testing::request(&t.state, Method::GET, &url, Some(&admin), None)
        .await
        .json();
    assert!(body["chapters"][0]["image"].is_string());
}
