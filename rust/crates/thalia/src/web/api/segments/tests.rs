//! GET /files/{fileId}/segments.

use axum::http::{Method, StatusCode};

use crate::testing::fixtures::{file, library_fixture};
use crate::testing;
use crate::web::api::items::openapi_check::assert_schema;

#[tokio::test]
async fn a_files_segments_by_start() {
    let t = testing::app().await;
    let user = testing::user(&t.state, "viewer", "user").await;
    let lib = library_fixture(&t.state, "movies", "/m", &[], 1000).await;
    let id = file(&t.state, lib.id, "/m/a.mkv", 100_000).await;
    for (kind, start, end) in [("credits", 90_000, 100_000), ("intro", 1_000, 30_000)] {
        sqlx::query(
            "INSERT INTO media_segments (file_id, type, start_ms, end_ms, source, confidence, created_at) \
             VALUES (?, ?, ?, ?, 'chapter', 0.9, '2024-01-01T00:00:00Z')",
        )
        .bind(id)
        .bind(kind)
        .bind(start)
        .bind(end)
        .execute(t.state.db())
        .await
        .unwrap();
    }
    let res = testing::request(
        &t.state,
        Method::GET,
        &format!("/api/v1/files/{id}/segments"),
        Some(&user),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::OK);
    let body = res.json();
    assert_eq!(body[0]["type"], "intro");
    assert_eq!(body[1]["type"], "credits");
    assert_schema(&body[0], "Segment");

    let res = testing::request(
        &t.state,
        Method::GET,
        "/api/v1/files/999/segments",
        Some(&user),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
}
