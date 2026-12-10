//! test/thalia_web/controllers/api/{settings_api,system_controller,library_admin_api}_test.exs:
//! the admin side of the API. JSON responses are checked against priv/openapi.yaml.
//!
//! Scans: there's no scanner in these tests (it's another module's), so a queued scan stays
//! queued until the test finishes it as the scanner would. The tasks snapshot and trickplay
//! queue (`/tasks`, `/trickplay/queue`) are the task side's.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::db::models::User;
use crate::state::AppState;
use crate::testing::{self, TestResponse};
use crate::web::api::items::openapi_check::{assert_each, assert_schema};

async fn call(
    state: &AppState,
    user: &User,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> TestResponse {
    testing::request(state, method, path, Some(user), body).await
}

async fn put_setting(state: &AppState, user: &User, key: &str, value: Value) -> TestResponse {
    call(
        state,
        user,
        Method::PUT,
        &format!("/api/v1/settings/{key}"),
        Some(json!({ "value": value })),
    )
    .await
}

async fn setting(state: &AppState, user: &User, key: &str) -> Value {
    let res = call(state, user, Method::GET, "/api/v1/settings", None).await;
    assert_eq!(res.status, StatusCode::OK);
    res.json()
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == key)
        .cloned()
        .unwrap()
}

async fn info(state: &AppState) -> Value {
    let res = testing::request(state, Method::GET, "/api/v1/system/info", None, None).await;
    assert_eq!(res.status, StatusCode::OK);
    let body = res.json();
    assert_schema(&body, "SystemInfo");
    body
}

#[tokio::test]
async fn anyone_can_ask_who_the_server_is_and_its_the_same_server_each_time() {
    let t = testing::app().await;
    let a = info(&t.state).await;
    assert_eq!(a["url"], t.state.config.issuer());
    assert_eq!(a["endpoints"][0], a["url"]);
    let b = info(&t.state).await;
    assert_eq!(a["id"], b["id"]);
    assert_ne!(a["id"], "");
}

#[tokio::test]
async fn a_setting_read_as_its_used_changes_at_once_and_resets() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    let listed = call(&t.state, &admin, Method::GET, "/api/v1/settings", None)
        .await
        .json();
    assert_each(&listed, "SettingEntry");
    let name = setting(&t.state, &admin, "server.name").await;
    assert_eq!(
        (&name["value"], &name["source"]),
        (&Value::Null, &json!("default"))
    );

    let named = put_setting(&t.state, &admin, "server.name", json!("Den")).await;
    assert_eq!(named.status, StatusCode::OK);
    let named = named.json();
    assert_schema(&named, "SettingEntry");
    assert_eq!(named["value"], "Den");
    assert_eq!(named["source"], "file");
    assert_eq!(named["pendingRestart"], false);
    assert_eq!(info(&t.state).await["name"], "Den");

    let reset = put_setting(&t.state, &admin, "server.name", Value::Null)
        .await
        .json();
    assert_eq!(reset["value"], Value::Null);
    assert_eq!(reset["source"], "default");
    assert_eq!(info(&t.state).await["name"], "calliope");

    // Each change is in the audit log.
    let details: Vec<String> = sqlx::query_scalar(
        "SELECT detail FROM audit_events WHERE type = 'setting_changed' ORDER BY id",
    )
    .fetch_all(t.state.db())
    .await
    .unwrap();
    assert_eq!(
        details,
        ["server.name = Den", "server.name back to its default"]
    );
}

#[tokio::test]
async fn values_are_checked() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    for (key, value, status) in [
        ("trickplay.width", json!("9999"), StatusCode::BAD_REQUEST),
        ("trickplay.width", json!("wide"), StatusCode::BAD_REQUEST),
        ("trickplay.enabled", json!("yes"), StatusCode::BAD_REQUEST),
        ("cors.origins", json!("x"), StatusCode::NOT_FOUND),
        ("trickplay.width", json!(320), StatusCode::BAD_REQUEST),
    ] {
        let res = put_setting(&t.state, &admin, key, value).await;
        assert_eq!(res.status, status, "{key}");
        assert_schema(&res.json(), "Error");
    }

    // Locked by the config.
    let mut config = crate::config::Config::for_test(t.dir.path());
    config.locked_settings = vec!["discovery.enabled".into()];
    let state = AppState::new(config, t.state.db().clone());
    let res = put_setting(&state, &admin, "discovery.enabled", json!("true")).await;
    assert_eq!(res.status, StatusCode::CONFLICT);
    assert_eq!(
        setting(&state, &admin, "discovery.enabled").await["source"],
        "locked"
    );
}

#[tokio::test]
async fn one_read_at_startup_waits_for_a_restart() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    let saved = put_setting(&t.state, &admin, "trickplay.max-concurrent", json!("3"))
        .await
        .json();
    assert_eq!(saved["value"], "3");
    assert_eq!(saved["pendingRestart"], true);
    assert_ne!(t.state.settings().trickplay_workers, Some(3));

    // What the server's start does.
    crate::server::settings::apply_saved(&t.state)
        .await
        .unwrap();
    assert_eq!(t.state.settings().trickplay_workers, Some(3));
    assert_eq!(
        setting(&t.state, &admin, "trickplay.max-concurrent").await["pendingRestart"],
        false
    );
}

#[tokio::test]
async fn the_machines_addresses_are_suggested_with_the_servers_port() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    let res = call(
        &t.state,
        &admin,
        Method::GET,
        "/api/v1/system/addresses",
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::OK);
    let addresses = res.json();
    assert_each(&addresses, "DetectedAddress");
    for a in addresses.as_array().unwrap() {
        let url = a["url"].as_str().unwrap();
        assert!(
            url.starts_with("http://") || url.starts_with("https://"),
            "{url}"
        );
        assert!(
            !url.contains("://127.") && !url.contains("://169.254."),
            "{url}"
        );
    }
}

#[tokio::test]
async fn apps_are_told_every_address_until_an_admin_lists_them() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    let issuer = t.state.config.issuer();
    let endpoints = info(&t.state).await["endpoints"].clone();
    let endpoints = endpoints.as_array().unwrap();
    assert_eq!(endpoints[0], issuer.as_str());
    assert!(
        endpoints[1..]
            .iter()
            .all(|e| e.as_str().unwrap().starts_with("http://"))
    );

    let listed =
        "https://media.example.com/, http://100.101.102.103:4000,https://media.example.com";
    let saved = put_setting(&t.state, &admin, "server.endpoints", json!(listed))
        .await
        .json();
    assert_eq!(
        saved["value"],
        "https://media.example.com,http://100.101.102.103:4000"
    );
    assert_eq!(
        info(&t.state).await["endpoints"],
        json!(["https://media.example.com", "http://100.101.102.103:4000"])
    );
    for bad in [
        "media.example.com",
        "https://media.example.com/thalia",
        "ftp://media.example.com",
    ] {
        let res = put_setting(&t.state, &admin, "server.endpoints", json!(bad)).await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let res = put_setting(&t.state, &admin, "server.endpoints", Value::Null).await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(info(&t.state).await["endpoints"][0], issuer.as_str());
}

#[tokio::test]
async fn settings_and_addresses_are_for_admins_only() {
    let t = testing::app().await;
    let user = testing::user(&t.state, "viewer", "user").await;
    for path in ["/api/v1/settings", "/api/v1/system/addresses"] {
        let res = call(&t.state, &user, Method::GET, path, None).await;
        assert_eq!(res.status, StatusCode::FORBIDDEN, "{path}");
    }
}

/// Finishes every queued or running scan, as the scanner would.
async fn finish_scans(state: &AppState) {
    sqlx::query(
        "UPDATE scans SET status = 'completed', started_at = queued_at, finished_at = queued_at \
         WHERE status IN ('queued', 'running')",
    )
    .execute(state.db())
    .await
    .unwrap();
}

#[tokio::test]
async fn an_admin_makes_and_changes_a_library() {
    let t = testing::app().await;
    let state = &t.state;
    let admin = testing::user(state, "admin", "admin").await;
    let dir = t.dir.path();
    let tv = dir.join("TV");
    let more = dir.join("More TV");
    for d in [&tv, &more, &tv.join("Inside")] {
        std::fs::create_dir_all(d).unwrap();
    }
    let tv = tv.to_string_lossy().into_owned();
    let more = more.to_string_lossy().into_owned();

    let res = call(
        state,
        &admin,
        Method::POST,
        "/api/v1/libraries",
        Some(json!({"name": "TV", "type": "shows", "roots": [tv], "autoTrickplay": false})),
    )
    .await;
    assert_eq!(res.status, StatusCode::CREATED, "{:?}", res.body);
    let library = res.json();
    assert_schema(&library, "Library");
    let id = library["id"].as_i64().unwrap();

    // A folder inside one a library reads would be scanned twice.
    let res = call(
        state,
        &admin,
        Method::POST,
        "/api/v1/libraries",
        Some(json!({"name": "Again", "type": "shows", "roots": [format!("{tv}/Inside")]})),
    )
    .await;
    assert_eq!(res.status, StatusCode::CONFLICT);
    assert_schema(&res.json(), "Error");

    let res = call(
        state,
        &admin,
        Method::PUT,
        &format!("/api/v1/libraries/{id}/naming"),
        Some(json!({"seasonFolder": "Season {season}", "episode": "{Series Title} - {episode}"})),
    )
    .await;
    assert_eq!(res.status, StatusCode::OK, "{:?}", res.body);
    let named = res.json();
    assert_schema(&named, "Library");
    assert_eq!(named["naming"]["seasonFolder"], "Season {season}");

    let res = call(
        state,
        &admin,
        Method::PUT,
        &format!("/api/v1/libraries/{id}/naming"),
        Some(json!({"seasonFolder": "Season"})),
    )
    .await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
    assert_schema(&res.json(), "Error");

    let res = call(
        state,
        &admin,
        Method::PUT,
        &format!("/api/v1/libraries/{id}/settings"),
        Some(json!({"scanIntervalMinutes": 60, "autoTrickplay": false})),
    )
    .await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.json()["scanIntervalMinutes"], 60);

    let res = call(
        state,
        &admin,
        Method::POST,
        &format!("/api/v1/libraries/{id}/roots"),
        Some(json!({"path": more})),
    )
    .await;
    assert_eq!(res.status, StatusCode::CREATED);
    let added = res.json();
    let roots = added["roots"].as_array().unwrap().clone();
    assert_eq!(roots.len(), 2);
    let res = call(
        state,
        &admin,
        Method::POST,
        &format!("/api/v1/libraries/{id}/roots"),
        Some(json!({})),
    )
    .await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
    assert_eq!(res.json()["title"], "path is required");

    let res = call(
        state,
        &admin,
        Method::DELETE,
        &format!("/api/v1/libraries/{id}/roots/{}", roots[1]["id"]),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.json()["roots"], json!([roots[0]]));
    let res = call(
        state,
        &admin,
        Method::DELETE,
        &format!("/api/v1/libraries/{id}/roots/{}", roots[0]["id"]),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::CONFLICT);

    // A scan is queued already (the folders changed): a second one is refused with its id.
    let res = call(
        state,
        &admin,
        Method::POST,
        &format!("/api/v1/libraries/{id}/scans"),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::CONFLICT);
    assert_schema(&res.json(), "Error");
    assert!(res.json()["details"]["scanId"].is_string());

    finish_scans(state).await;
    let res = call(
        state,
        &admin,
        Method::POST,
        &format!("/api/v1/libraries/{id}/scans"),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::ACCEPTED);
    let scan = res.json();
    assert_schema(&scan, "Scan");
    finish_scans(state).await;
    let res = call(
        state,
        &admin,
        Method::GET,
        &format!("/api/v1/scans/{}", scan["id"]),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::OK);
    let shown = res.json();
    assert_schema(&shown, "Scan");
    assert_eq!(shown["status"], "completed");
    let listed = call(
        state,
        &admin,
        Method::GET,
        &format!("/api/v1/libraries/{id}/scans"),
        None,
    )
    .await
    .json();
    assert_each(&listed, "Scan");
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == scan["id"])
    );

    let res = call(state, &admin, Method::GET, "/api/v1/scans/999999", None).await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    let res = call(
        state,
        &admin,
        Method::POST,
        "/api/v1/libraries/999999/scans",
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);

    let res = call(
        state,
        &admin,
        Method::POST,
        &format!("/api/v1/libraries/{id}/trickplay"),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::ACCEPTED);
    assert_eq!(res.json(), json!({"queued": 0}));
}

#[tokio::test]
async fn only_accounts_that_manage_libraries_may_change_them() {
    let t = testing::app().await;
    let user = testing::user(&t.state, "viewer", "user").await;
    let res = call(
        &t.state,
        &user,
        Method::POST,
        "/api/v1/libraries",
        Some(json!({"name": "TV", "type": "shows", "roots": [t.dir.path()]})),
    )
    .await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn scan_events_stream_the_active_scans_then_changes() {
    use futures::StreamExt;
    use tower::ServiceExt;

    let t = testing::app().await;
    let state = &t.state;
    let admin = testing::user(state, "admin", "admin").await;
    let dir = t.dir.path().join("Movies");
    std::fs::create_dir_all(&dir).unwrap();
    let res = call(
        state,
        &admin,
        Method::POST,
        "/api/v1/libraries",
        Some(json!({"name": "Movies", "type": "movies", "roots": [dir]})),
    )
    .await;
    let id = res.json()["id"].as_i64().unwrap();
    let queued: Option<i64> =
        sqlx::query_scalar("SELECT id FROM scans WHERE library_id = ? AND status = 'queued'")
            .bind(id)
            .fetch_optional(state.db())
            .await
            .unwrap();

    let req = axum::http::Request::builder()
        .uri("/api/v1/scans/events")
        .header(crate::web::auth::TEST_USER_HEADER, admin.id.to_string())
        .body(axum::body::Body::empty())
        .unwrap();
    let res = crate::web::router(state.clone())
        .oneshot(req)
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()["content-type"], "text/event-stream");
    assert_eq!(res.headers()["cache-control"], "no-cache");
    let mut body = res.into_body().into_data_stream();

    if let Some(scan_id) = queued {
        let first = body.next().await.unwrap().unwrap();
        let text = String::from_utf8_lossy(&first).into_owned();
        assert!(
            text.starts_with(&format!("event: scan\nid: {scan_id}\ndata: {{")),
            "{text}"
        );
        finish_scans(state).await;
    }

    let res = call(
        state,
        &admin,
        Method::POST,
        &format!("/api/v1/libraries/{id}/scans"),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::ACCEPTED);
    let scan_id = res.json()["id"].as_i64().unwrap();
    let next = body.next().await.unwrap().unwrap();
    let text = String::from_utf8_lossy(&next).into_owned();
    assert!(
        text.starts_with(&format!("event: scan\nid: {scan_id}\n")),
        "{text}"
    );
    let data: Value =
        serde_json::from_str(text.trim_end().split_once("data: ").unwrap().1).unwrap();
    assert_schema(&data, "Scan");
}
