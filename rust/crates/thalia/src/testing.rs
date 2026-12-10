//! Helpers for in-crate tests (`#[cfg(test)]`): a fresh state, users, and requests through the
//! real router. Requests sign in with `web::auth::TEST_USER_HEADER`.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

use crate::db::Ts;
use crate::db::models::User;
use crate::state::AppState;

pub struct TestApp {
    pub state: AppState,
    pub dir: tempfile::TempDir,
}

pub async fn app() -> TestApp {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::for_test(dir.path()).await;
    TestApp { state, dir }
}

/// A user straight into the table (no password), `role` "user" or "admin".
pub async fn user(state: &AppState, username: &str, role: &str) -> User {
    let now = Ts::now();
    sqlx::query_as::<_, User>(
        "INSERT INTO users (username, role, inserted_at, updated_at) VALUES (?, ?, ?, ?) RETURNING *",
    )
    .bind(username)
    .bind(role)
    .bind(now)
    .bind(now)
    .fetch_one(state.db())
    .await
    .unwrap()
}

pub struct TestResponse {
    pub status: StatusCode,
    pub headers: axum::http::HeaderMap,
    pub body: bytes::Bytes,
}

impl TestResponse {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|_| panic!("not JSON: {:?}", String::from_utf8_lossy(&self.body)))
    }
}

/// A request through the whole router, as `user` (None: not signed in).
pub async fn request(
    state: &AppState,
    method: Method,
    path: &str,
    user: Option<&User>,
    body: Option<Value>,
) -> TestResponse {
    let mut req = Request::builder().method(method).uri(path);
    if let Some(u) = user {
        req = req.header(crate::web::auth::TEST_USER_HEADER, u.id.to_string());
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
