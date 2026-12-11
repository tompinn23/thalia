//! playback_controller_test.exs: direct play end to end, a movie, a device that plays it as
//! stored, the playback decision, then the file served by range.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::testing::{app, user};
use crate::transcode::test_media::{self, FIXTURES, header, send};

#[tokio::test]
async fn a_movie_plays_directly_by_range() {
    let app = app().await;
    let state = &app.state;
    let admin = user(state, "admin", "admin").await;
    let root = app.dir.path().join("media");
    let source = std::path::Path::new(FIXTURES).join("sample.mkv");
    let movie = test_media::movie(state, &root, "Alien", &source).await;
    let bytes = std::fs::read(&movie.path).unwrap();
    let path = format!("/api/v1/items/{}/playback", movie.item_id);

    let device = json!({
        "name": "test",
        "codecs": {"h264": {}, "aac": {}, "ac3": {}},
        "directPlay": [{"container": "mkv", "codecs": ["h264", "aac", "ac3"]}]
    });
    let start = |body: Value| {
        let path = path.clone();
        let admin = admin.clone();
        async move { send(state, Method::POST, &path, Some(&admin), &[], Some(body)).await }
    };

    let r = start(json!({"device": device})).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.json());
    let body = r.json();
    assert_eq!(body["method"], "DIRECT");
    assert_eq!(body["fileId"], movie.file_id);
    assert_eq!(body["audioStream"], 1);
    assert_eq!(body["session"], Value::Null);
    let url = body["url"].as_str().unwrap().to_string();
    assert!(url.contains("?t=v1."), "{url}");

    // A device that plays none of it, and can't stream: 422 with the reasons.
    let r = start(json!({"device": {"codecs": {"opus": {}}}})).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    let body = r.json();
    assert_eq!(body["method"], "UNPLAYABLE");
    assert_eq!(body["url"], Value::Null);
    assert!(!body["reasons"].as_array().unwrap().is_empty());

    let r = start(json!({"device": {"codecs": {"h264": {"maxWidth": "wide"}}}})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // An id that isn't one, or no such item: 404.
    let r = send(
        state,
        Method::POST,
        "/api/v1/items/x/playback",
        Some(&admin),
        &[],
        Some(json!({"device": device})),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = send(
        state,
        Method::POST,
        "/api/v1/items/99999/playback",
        Some(&admin),
        &[],
        Some(json!({"device": device})),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // The URL carries a media token, so a player with nothing else can fetch it.
    let r = send(state, Method::GET, &url, None, &[], None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(&r.body[..], &bytes[..]);

    // The play shows as now playing.
    let active = state.services.now_playing.active();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].decision.method, "direct");

    // Asked not to, it carries none.
    let r = start(json!({"device": device, "mediaTokens": false})).await;
    let plain = r.json()["url"].as_str().unwrap().to_string();
    assert_eq!(plain, format!("/api/v1/files/{}/stream", movie.file_id));
    let r = send(state, Method::GET, &plain, None, &[], None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);

    let whole = get(state, &plain, &admin, &[]).await;
    assert_eq!(whole.status, StatusCode::OK);
    assert_eq!(&whole.body[..], &bytes[..]);
    assert_eq!(header(&whole, "accept-ranges"), "bytes");
    assert_eq!(header(&whole, "content-type"), "video/x-matroska");
    assert_eq!(header(&whole, "cache-control"), "private, no-cache");
    assert_eq!(
        header(&whole, "content-disposition"),
        "inline; filename=\"Alien (2020).mkv\"; filename*=UTF-8''Alien%20%282020%29.mkv"
    );
    let etag = header(&whole, "etag").to_string();
    let last_modified = header(&whole, "last-modified").to_string();
    assert!(last_modified.ends_with(" GMT"), "{last_modified}");

    let part = get(state, &plain, &admin, &[("range", "bytes=100-199")]).await;
    assert_eq!(part.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(&part.body[..], &bytes[100..200]);
    assert_eq!(
        header(&part, "content-range"),
        format!("bytes 100-199/{}", bytes.len())
    );
    assert_eq!(header(&part, "content-length"), "100");

    // HEAD: the headers, no body.
    let head = send(
        state,
        Method::HEAD,
        &plain,
        Some(&admin),
        &[("range", "bytes=-10")],
        None,
    )
    .await;
    assert_eq!(head.status, StatusCode::PARTIAL_CONTENT);
    assert!(head.body.is_empty());
    assert_eq!(header(&head, "content-length"), "10");

    // If-Range with an old version's tag: the whole (new) file; with this one, the range.
    let stale = get(
        state,
        &plain,
        &admin,
        &[("range", "bytes=100-199"), ("if-range", "\"0-0\"")],
    )
    .await;
    assert_eq!(stale.status, StatusCode::OK);
    assert_eq!(stale.body.len(), bytes.len());
    assert_eq!(
        get(
            state,
            &plain,
            &admin,
            &[("range", "bytes=100-199"), ("if-range", &etag)]
        )
        .await
        .status,
        StatusCode::PARTIAL_CONTENT
    );
    assert_eq!(
        get(
            state,
            &plain,
            &admin,
            &[("range", "bytes=100-199"), ("if-range", &last_modified)]
        )
        .await
        .status,
        StatusCode::PARTIAL_CONTENT
    );

    let r = get(state, &plain, &admin, &[("if-none-match", &etag)]).await;
    assert_eq!(r.status, StatusCode::NOT_MODIFIED);
    assert!(r.body.is_empty());
    assert_eq!(
        get(
            state,
            &plain,
            &admin,
            &[("if-modified-since", &last_modified)]
        )
        .await
        .status,
        StatusCode::NOT_MODIFIED
    );

    let range = format!("bytes={}-", bytes.len());
    let past_end = get(state, &plain, &admin, &[("range", &range)]).await;
    assert_eq!(past_end.status, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(
        header(&past_end, "content-range"),
        format!("bytes */{}", bytes.len())
    );
    assert_eq!(
        past_end.json()["title"],
        format!("Range not satisfiable: the file is {} bytes", bytes.len())
    );

    std::fs::remove_file(&movie.path).unwrap();
    assert_eq!(
        get(state, &plain, &admin, &[]).await.status,
        StatusCode::NOT_FOUND
    );
}

async fn get(
    state: &crate::state::AppState,
    path: &str,
    user: &crate::db::models::User,
    headers: &[(&str, &str)],
) -> crate::testing::TestResponse {
    send(state, Method::GET, path, Some(user), headers, None).await
}
