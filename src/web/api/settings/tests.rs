//! The admin side of the API: settings, system info, libraries and scans. JSON responses are
//! checked against docs/openapi.yaml.
//!
//! Scans: there's no scanner in these tests (it's another module's), so a queued scan stays
//! queued until the test finishes it as the scanner would. The tasks snapshot and trickplay
//! queue (`/tasks`, `/trickplay/queue`) are the task side's.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::db::models::User;
use crate::state::AppState;
use crate::testing::fixtures::library_fixture;
use crate::testing::{self, TestResponse};
use crate::web::api::items::openapi_check::{assert_each, assert_schema};

async fn put_setting(state: &AppState, user: &User, key: &str, value: Value) -> TestResponse {
    let body = Some(json!({ "value": value }));
    let path = format!("/api/v1/settings/{key}");
    testing::request(state, Method::PUT, &path, Some(user), body).await
}

async fn setting(state: &AppState, user: &User, key: &str) -> Value {
    let res = testing::request(state, Method::GET, "/api/v1/settings", Some(user), None).await;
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
    assert_each(&t.get_ok(&admin, "/api/v1/settings").await, "SettingEntry");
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
    .fetch_all(&t.state.db)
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
    let state = AppState::new(config, t.state.db.clone());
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
    assert_ne!(t.state.settings.get().trickplay_workers, Some(3));

    // What the server's start does.
    t.state.server_settings.apply_saved().await.unwrap();
    assert_eq!(t.state.settings.get().trickplay_workers, Some(3));
    let after = setting(&t.state, &admin, "trickplay.max-concurrent").await;
    assert_eq!(after["pendingRestart"], false);
}

#[tokio::test]
async fn the_machines_addresses_are_suggested_with_the_servers_port() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    let addresses = t.get_ok(&admin, "/api/v1/system/addresses").await;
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
async fn settings_addresses_and_library_changes_are_for_admins_only() {
    let t = testing::app().await;
    let user = testing::user(&t.state, "viewer", "user").await;
    for path in ["/api/v1/settings", "/api/v1/system/addresses"] {
        assert_eq!(
            t.get(&user, path).await.status,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    let body = json!({"name": "TV", "type": "shows", "roots": [t.dir.path()]});
    let res = t.post(&user, "/api/v1/libraries", body).await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);
}

/// Finishes every queued or running scan, as the scanner would.
async fn finish_scans(state: &AppState) {
    sqlx::query(
        "UPDATE scans SET status = 'completed', started_at = queued_at, finished_at = queued_at \
         WHERE status IN ('queued', 'running')",
    )
    .execute(&state.db)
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

    let body = json!({"name": "TV", "type": "shows", "roots": [tv], "autoTrickplay": false});
    let res = t.post(&admin, "/api/v1/libraries", body).await;
    assert_eq!(res.status, StatusCode::CREATED, "{:?}", res.body);
    let library = res.json();
    assert_schema(&library, "Library");
    let id = library["id"].as_i64().unwrap();
    let lib = format!("/api/v1/libraries/{id}");

    // A folder inside one a library reads would be scanned twice.
    let body = json!({"name": "Again", "type": "shows", "roots": [format!("{tv}/Inside")]});
    let res = t.post(&admin, "/api/v1/libraries", body).await;
    assert_eq!(res.status, StatusCode::CONFLICT);
    assert_schema(&res.json(), "Error");

    let body = json!({"seasonFolder": "Season {season}", "episode": "{Series Title} - {episode}"});
    let res = t.put(&admin, &format!("{lib}/naming"), body).await;
    assert_eq!(res.status, StatusCode::OK, "{:?}", res.body);
    let named = res.json();
    assert_schema(&named, "Library");
    assert_eq!(named["naming"]["seasonFolder"], "Season {season}");
    let res = t
        .put(
            &admin,
            &format!("{lib}/naming"),
            json!({"seasonFolder": "Season"}),
        )
        .await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
    assert_schema(&res.json(), "Error");

    let body = json!({"scanIntervalMinutes": 60, "autoTrickplay": false});
    let res = t.put(&admin, &format!("{lib}/settings"), body).await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.json()["scanIntervalMinutes"], 60);

    let res = t
        .post(&admin, &format!("{lib}/roots"), json!({"path": more}))
        .await;
    assert_eq!(res.status, StatusCode::CREATED);
    let roots = res.json()["roots"].as_array().unwrap().clone();
    assert_eq!(roots.len(), 2);
    let res = t.post(&admin, &format!("{lib}/roots"), json!({})).await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);

    let res = t
        .delete(&admin, &format!("{lib}/roots/{}", roots[1]["id"]))
        .await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.json()["roots"], json!([roots[0]]));
    let res = t
        .delete(&admin, &format!("{lib}/roots/{}", roots[0]["id"]))
        .await;
    assert_eq!(res.status, StatusCode::CONFLICT);

    // While a scan is running, a second one is refused with its id. (The rescans the folder
    // changes queued run in the background and may be done by now, so make one.)
    finish_scans(state).await;
    sqlx::query("INSERT INTO scans (library_id, status, queued_at) VALUES (?, 'running', ?)")
        .bind(id)
        .bind(crate::db::TsUsec::now())
        .execute(&state.db)
        .await
        .unwrap();
    let res = t.post(&admin, &format!("{lib}/scans"), Value::Null).await;
    assert_eq!(res.status, StatusCode::CONFLICT);
    assert_schema(&res.json(), "Error");
    assert!(res.json()["details"]["scanId"].is_string());

    finish_scans(state).await;
    let res = t.post(&admin, &format!("{lib}/scans"), Value::Null).await;
    assert_eq!(res.status, StatusCode::ACCEPTED);
    let scan = res.json();
    assert_schema(&scan, "Scan");
    finish_scans(state).await;
    let shown = t
        .get_ok(&admin, &format!("/api/v1/scans/{}", scan["id"]))
        .await;
    assert_schema(&shown, "Scan");
    assert_eq!(shown["status"], "completed");
    let listed = t.get_ok(&admin, &format!("{lib}/scans")).await;
    assert_each(&listed, "Scan");
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == scan["id"])
    );

    assert_eq!(
        t.get(&admin, "/api/v1/scans/999999").await.status,
        StatusCode::NOT_FOUND
    );
    let res = t
        .post(&admin, "/api/v1/libraries/999999/scans", Value::Null)
        .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);

    let res = t
        .post(&admin, &format!("{lib}/trickplay"), Value::Null)
        .await;
    assert_eq!(res.status, StatusCode::ACCEPTED);
    assert_eq!(res.json(), json!({"queued": 0}));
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
    let body = json!({"name": "Movies", "type": "movies", "roots": [dir]});
    let id = t.post(&admin, "/api/v1/libraries", body).await.json()["id"]
        .as_i64()
        .unwrap();
    let queued: Option<i64> =
        sqlx::query_scalar("SELECT id FROM scans WHERE library_id = ? AND status = 'queued'")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .unwrap();

    let req = testing::build(Method::GET, "/api/v1/scans/events", Some(&admin), &[], None);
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

    let res = t
        .post(
            &admin,
            &format!("/api/v1/libraries/{id}/scans"),
            Value::Null,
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

#[tokio::test]
async fn a_library_is_renamed_refreshed_and_deleted() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    let user = testing::user(&t.state, "alice", "user").await;
    let library = library_fixture(
        &t.state,
        "movies",
        "/m",
        &["Heat (1995)/Heat (1995).mkv"],
        1,
    )
    .await;
    let path = format!("/api/v1/libraries/{}", library.id);

    assert_eq!(t.delete(&user, &path).await.status, 403);
    let blank = t.patch(&admin, &path, json!({"name": " "})).await;
    assert_eq!(blank.status, 400);
    assert!(blank.json()["details"]["name"].is_array());
    let renamed = t
        .patch(&admin, &path, json!({"name": "Films"}))
        .await
        .json();
    assert_schema(&renamed, "Library");
    assert_eq!(renamed["name"], "Films");

    let refresh = format!("{path}/refresh");
    assert_eq!(t.post(&admin, &refresh, json!({})).await.status, 202);
    let none = "/api/v1/libraries/999/refresh";
    assert_eq!(t.post(&admin, none, json!({})).await.status, 404);

    assert_eq!(t.delete(&admin, &path).await.status, 204);
    assert_eq!(t.get(&admin, &path).await.status, 404);
    assert_eq!(t.delete(&admin, &path).await.status, 404);
}

#[tokio::test]
async fn library_health_counts_and_lists_problems() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    let library = library_fixture(
        &t.state,
        "movies",
        "/m",
        &["Heat (1995)/Heat (1995).mkv"],
        1,
    )
    .await;
    let summaries = t.get_ok(&admin, "/api/v1/health").await;
    assert_each(&summaries, "HealthSummary");
    assert_eq!(
        summaries[0]["counts"][0],
        json!({"category": "unmatched", "count": 1})
    );
    let path = format!("/api/v1/health/{}/unmatched", library.id);
    let page = t.get_ok(&admin, &path).await;
    assert_schema(&page, "HealthProblemPage");
    assert_eq!(page["items"][0]["title"], "Heat");
    let unknown = format!("/api/v1/health/{}/nope", library.id);
    assert_eq!(t.get(&admin, &unknown).await.status, 404);
}

#[tokio::test]
async fn admins_read_the_log_and_the_hardware_report() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    let user = testing::user(&t.state, "alice", "user").await;
    let dir = t.state.config.data_dir.join("logs");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        crate::logs::path(&dir),
        "2026-01-02 03:04:05.678 [info] started\n2026-01-02 03:04:06.000 [error] broke\n",
    )
    .unwrap();

    let all = t.get_ok(&admin, "/api/v1/logs").await;
    assert_each(&all, "LogEvent");
    assert_eq!(all[0]["message"], "broke");
    assert_eq!(all.as_array().unwrap().len(), 2);
    let errors = t.get_ok(&admin, "/api/v1/logs?level=error").await;
    assert_eq!(errors.as_array().unwrap().len(), 1);
    assert_eq!(t.get(&admin, "/api/v1/logs?level=x").await.status, 400);

    assert_eq!(t.get_ok(&admin, "/api/v1/hardware").await, Value::Null);
    t.state.capabilities.get().await;
    let report = t.get_ok(&admin, "/api/v1/hardware").await;
    assert_schema(&report, "HardwareReport");

    for path in ["/api/v1/logs", "/api/v1/hardware", "/api/v1/health"] {
        assert_eq!(t.get(&user, path).await.status, 403, "{path}");
    }
}

#[tokio::test]
async fn admins_manage_the_metadata_providers_without_seeing_their_keys() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    let user = testing::user(&t.state, "alice", "user").await;
    let root = "/api/v1/metadata";
    assert_eq!(t.get(&user, root).await.status, 403);

    let providers = format!("{root}/providers");
    let new = |url: &str| json!({"kind": "sonarr", "name": "TV", "url": url, "apiKey": "s3cret"});
    let refused = t.post(&admin, &providers, new("nonsense")).await;
    assert_eq!(refused.status, 400);
    assert!(refused.json()["details"]["url"].is_array());
    // Nothing listens on port 1.
    let made = t.post(&admin, &providers, new("http://127.0.0.1:1")).await;
    assert_eq!(made.status, 201);
    let sonarr = made.json();
    assert_schema(&sonarr, "MetadataProvider");
    let path = format!("{providers}/{}", sonarr["id"]);

    let sources = t.get(&admin, root).await;
    assert!(!sources.text().contains("s3cret"));
    let sources = sources.json();
    assert_schema(&sources, "MetadataSources");
    let local = &sources["providers"][0];
    assert_eq!(local["kind"], "local");

    let order = json!({"ids": [sonarr["id"], local["id"]]});
    let put = t.put(&admin, &format!("{providers}/order"), order).await;
    assert_eq!(put.status, 204);
    let off = t.patch(&admin, &path, json!({"enabled": false})).await;
    assert_eq!(off.status, 200);
    let sources = t.get_ok(&admin, root).await;
    assert_eq!(sources["providers"][0]["id"], sonarr["id"]);
    assert_eq!(sources["providers"][0]["enabled"], false);

    let stays = format!("{providers}/{}", local["id"]);
    assert_eq!(t.delete(&admin, &stays).await.status, 403);
    assert_eq!(t.delete(&admin, &path).await.status, 204);
    assert_eq!(t.delete(&admin, &path).await.status, 404);

    let fanart = format!("{root}/fanart");
    let enabled = json!({"enabled": false});
    assert_eq!(t.patch(&admin, &fanart, enabled.clone()).await.status, 404);
    let key = json!({"apiKey": "k"});
    assert_eq!(t.put(&admin, &fanart, key).await.status, 204);
    assert_eq!(t.patch(&admin, &fanart, enabled).await.status, 204);
    let sources = t.get_ok(&admin, root).await;
    assert_schema(&sources, "MetadataSources");
    assert_eq!(sources["fanart"]["enabled"], false);
    assert_eq!(t.delete(&admin, &fanart).await.status, 204);
}
