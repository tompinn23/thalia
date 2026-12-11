//! GET /tasks and DELETE /trickplay/queue (test/thalia_web/controllers/api/task_controller).

use axum::http::{Method, StatusCode};

use crate::testing;
use crate::web::api::items::openapi_check::assert_schema;

#[tokio::test]
async fn tasks_overview_and_clearing_need_library_manage() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    let user = testing::user(&t.state, "viewer", "user").await;

    let res = testing::request(&t.state, Method::GET, "/api/v1/tasks", Some(&user), None).await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);

    let res = testing::request(&t.state, Method::GET, "/api/v1/tasks", Some(&admin), None).await;
    assert_eq!(res.status, StatusCode::OK);
    let body = res.json();
    assert_schema(&body, "Tasks");
    assert_eq!(body["trickplay"]["enabled"], true);
    assert_eq!(body["segments"]["running"], serde_json::Value::Null);

    let res =
        testing::request(&t.state, Method::DELETE, "/api/v1/trickplay/queue", Some(&admin), None)
            .await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.json()["dropped"], 0);
    assert_schema(&res.json(), "TrickplayDropped");
}

#[tokio::test]
async fn timed_scans_are_listed_soonest_first() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    for (name, minutes) in [("Slow", 600), ("Fast", 5)] {
        sqlx::query(
            "INSERT INTO libraries (name, type, auto_trickplay, scan_interval_minutes, inserted_at, updated_at) \
             VALUES (?, 'movies', 0, ?, '2024-01-01T00:00:00Z', '2024-01-01T00:00:00Z')",
        )
        .bind(name)
        .bind(minutes)
        .execute(t.state.db())
        .await
        .unwrap();
    }
    let body = testing::request(&t.state, Method::GET, "/api/v1/tasks", Some(&admin), None)
        .await
        .json();
    assert_schema(&body, "Tasks");
    let timers = body["timers"].as_array().unwrap();
    assert_eq!(timers.len(), 2);
    assert_eq!(timers[0]["nextScanAt"], "2024-01-01T00:05:00Z");
    assert_eq!(timers[1]["nextScanAt"], "2024-01-01T10:00:00Z");
}
