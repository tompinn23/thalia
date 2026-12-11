//! GET /files/{fileId}/segments.

use axum::http::StatusCode;

use crate::testing;
use crate::testing::fixtures::{file, library_fixture};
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
    let body = t
        .get_ok(&user, &format!("/api/v1/files/{id}/segments"))
        .await;
    assert_eq!(body[0]["type"], "intro");
    assert_eq!(body[1]["type"], "credits");
    assert_schema(&body[0], "Segment");

    assert_eq!(
        t.get(&user, "/api/v1/files/999/segments").await.status,
        StatusCode::NOT_FOUND
    );
}
