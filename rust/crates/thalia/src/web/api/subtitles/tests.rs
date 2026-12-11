//! test/thalia_web/controllers/api/subtitle_controller_test.exs: a movie with an embedded SubRip
//! track and a Windows-1252 subtitle file beside it, served as SubRip and WebVTT, as UTF-8.
//! (The playback response naming the subtitle's URL is the playback module's test.)

use axum::http::{Method, StatusCode};

use crate::db::Ts;
use crate::db::models::User;
use crate::media::MediaFile;
use crate::testing::{self, TestApp, TestResponse};
use crate::trickplay::tests::{FIXTURES, ffmpeg_ok, first_file, scanned};
use crate::web::api::items::openapi_check::assert_schema;

struct Setup {
    t: TestApp,
    admin: User,
    file: MediaFile,
}

async fn setup() -> Setup {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    let (_, root) = scanned(
        &t,
        "movies",
        &["Alien (1979)/Alien (1979).mkv"],
        |_, target| {
            std::fs::copy(format!("{FIXTURES}/sample.mkv"), target).unwrap();
        },
    )
    .await;
    // "Café 5 €" in Windows-1252: é is 0xE9, € is 0x80.
    let srt = root.join("Alien (1979)/Alien (1979).fr.srt");
    std::fs::write(
        &srt,
        b"1\r\n00:00:00,500 --> 00:00:01,500\r\nCaf\xE9 5 \x80\r\n",
    )
    .unwrap();
    let file = first_file(&t.state).await;
    sqlx::query(
        "INSERT INTO subtitle_files (file_id, path, size_bytes, mtime, codec, language, \"default\", forced) \
         VALUES (?, ?, ?, ?, 'subrip', 'fra', 0, 0)",
    )
    .bind(file.id)
    .bind(srt.to_str().unwrap())
    .bind(std::fs::metadata(&srt).unwrap().len() as i64)
    .bind(Ts::now())
    .execute(t.state.db())
    .await
    .unwrap();
    Setup { t, admin, file }
}

impl Setup {
    async fn get(&self, path: &str) -> TestResponse {
        testing::request(&self.t.state, Method::GET, path, Some(&self.admin), None).await
    }
}

fn text(res: &TestResponse) -> String {
    String::from_utf8(res.body.to_vec()).unwrap()
}

#[tokio::test]
async fn an_embedded_subrip_track_as_subrip_and_webvtt() {
    let s = setup().await;
    // Stream 3 is the fixture's forced English SubRip track.
    let srt = s
        .get(&format!("/api/v1/files/{}/subtitles/3.srt", s.file.id))
        .await;
    assert_eq!(srt.status, StatusCode::OK);
    assert!(text(&srt).contains("Hello"));
    assert_eq!(
        srt.headers["content-type"],
        "application/x-subrip; charset=utf-8"
    );
    assert_eq!(srt.headers["cache-control"], "private, max-age=86400");

    let vtt = text(
        &s.get(&format!("/api/v1/files/{}/subtitles/3.vtt", s.file.id))
            .await,
    );
    assert!(vtt.starts_with("WEBVTT"), "{vtt}");
    assert!(vtt.contains("World"));

    let res = s
        .get(&format!("/api/v1/files/{}/subtitles/9.srt", s.file.id))
        .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    assert_schema(&res.json(), "Error");
    let res = s
        .get(&format!("/api/v1/files/{}/subtitles/3.txt", s.file.id))
        .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    assert_schema(&res.json(), "Error");
}

#[tokio::test]
async fn a_subtitle_file_beside_the_media_decoded_to_utf8() {
    let s = setup().await;
    // Numbered after the file's own four streams.
    let srt = s
        .get(&format!("/api/v1/files/{}/subtitles/4.srt", s.file.id))
        .await;
    assert_eq!(srt.status, StatusCode::OK);
    assert!(text(&srt).contains("Café 5 €"), "{}", text(&srt));

    let vtt = text(
        &s.get(&format!("/api/v1/files/{}/subtitles/4.vtt", s.file.id))
            .await,
    );
    assert!(vtt.starts_with("WEBVTT"));
    assert!(vtt.contains("Café 5 €"));
}

#[tokio::test]
async fn pictures_can_only_be_burned_in() {
    let s = setup().await;
    sqlx::query("UPDATE media_files SET streams = REPLACE(streams, 'subrip', 'hdmv_pgs_subtitle')")
        .execute(s.t.state.db())
        .await
        .unwrap();
    let res = s
        .get(&format!("/api/v1/files/{}/subtitles/3.srt", s.file.id))
        .await;
    assert_eq!(res.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        res.json()["title"],
        "Subtitle 3 (hdmv_pgs_subtitle) is pictures; it can only be burned into the video"
    );
}

#[tokio::test]
async fn concurrent_requests_share_one_extraction() {
    let s = setup().await;
    let file = s.file.clone();
    let source = crate::media::subtitle_source(
        &s.t.state,
        &crate::scope::Scope::for_user(s.admin.clone()),
        file.id,
        3,
    )
    .await
    .unwrap();
    let results = futures::future::join_all((0..4).map(|_| {
        crate::subtitles::subtitle(
            &s.t.state,
            &source.file,
            &source.stream,
            source.sidecar.as_ref(),
            crate::subtitles::Format::Vtt,
        )
    }))
    .await;
    let paths: Vec<_> = results.into_iter().map(|r| r.unwrap()).collect();
    assert!(paths.windows(2).all(|w| w[0] == w[1]));
}

#[tokio::test]
async fn a_files_font_attachments() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    let font = t.dir.path().join("Fake.ttf");
    std::fs::write(&font, b"not really a font").unwrap();
    scanned(
        &t,
        "movies",
        &["Clip (2020)/Clip (2020).mkv"],
        |_, target| {
            ffmpeg_ok(&[
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=64x36:r=1:d=2",
                "-map",
                "0:v",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-attach",
                font.to_str().unwrap(),
                "-metadata:s:t",
                "mimetype=application/x-truetype-font",
                target.to_str().unwrap(),
            ]);
        },
    )
    .await;
    let file = first_file(&t.state).await;
    let fonts = crate::subtitles::fonts(&file);
    assert_eq!(fonts.len(), 1, "{:?}", file.streams);
    let (&index, content_type) = fonts.iter().next().unwrap();
    assert_eq!(*content_type, "font/ttf");

    let res = testing::request(
        &t.state,
        Method::GET,
        &format!("/api/v1/files/{}/fonts/{index}", file.id),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.headers["content-type"], "font/ttf");
    assert_eq!(&res.body[..], b"not really a font");
    for bad in ["99", "x", "-1"] {
        let res = testing::request(
            &t.state,
            Method::GET,
            &format!("/api/v1/files/{}/fonts/{bad}", file.id),
            Some(&admin),
            None,
        )
        .await;
        assert_eq!(res.status, StatusCode::NOT_FOUND, "{bad}");
    }
}
