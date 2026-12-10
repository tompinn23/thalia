//! The account API (account_api_test.exs, security_api_test.exs, setup_api_test.exs), and
//! /me's preferences, continue watching and history.

use axum::http::Method;
use serde_json::{Value, json};

use crate::db::Ts;
use crate::db::models::User;
use crate::state::AppState;
use crate::testing::{self, TestResponse};
use crate::web::auth::test_support::{Client, PASSWORD, user_fixture};

/// A browser signed in as `user`, sending `X-CSRF: 1` as calliope's web client does.
async fn browser(state: &AppState, user: &User) -> Client {
    let mut c = Client::new();
    c.log_in(state, user).await;
    c.header("x-csrf", "1")
}

async fn call(
    c: &mut Client,
    state: &AppState,
    method: Method,
    path: &str,
    body: Value,
) -> TestResponse {
    c.json(state, method, path, body).await
}

async fn events(c: &mut Client, state: &AppState) -> Vec<Value> {
    let res = c.get(state, "/api/v1/audit").await;
    assert_eq!(res.status, 200);
    res.json()["items"].as_array().unwrap().clone()
}

#[tokio::test]
async fn an_admin_manages_accounts() {
    let t = testing::app().await;
    let admin = user_fixture(&t.state, "admin", "admin").await;
    let mut c = browser(&t.state, &admin).await;
    let body = json!({"username": "river", "password": "a long password"});
    let created = call(
        &mut c,
        &t.state,
        Method::POST,
        "/api/v1/users",
        body.clone(),
    )
    .await;
    assert_eq!(created.status, 201);
    let created = created.json();
    assert_eq!(created["username"], "river");
    assert_eq!(created["role"], "user");
    assert_eq!(created["disabled"], false);
    assert!(created["libraries"].is_null());
    assert!(created["createdAt"].is_string());
    let id = created["id"].as_i64().unwrap();

    let taken = call(&mut c, &t.state, Method::POST, "/api/v1/users", body).await;
    assert_eq!(taken.status, 409);
    assert_eq!(taken.json()["title"], "That username is taken");

    let listed = c.get(&t.state, "/api/v1/users").await.json();
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["username"] == "river")
    );

    let disabled = call(
        &mut c,
        &t.state,
        Method::PATCH,
        &format!("/api/v1/users/{id}"),
        json!({"disabled": true}),
    )
    .await;
    assert_eq!(disabled.status, 200);
    assert_eq!(disabled.json()["disabled"], true);

    let devices = c
        .get(&t.state, &format!("/api/v1/users/{id}/devices"))
        .await;
    assert_eq!(devices.json(), json!([]));
    assert_eq!(
        c.get(&t.state, "/api/v1/users/999999/devices").await.status,
        404
    );
    assert_eq!(
        c.get(&t.state, "/api/v1/users/nope/devices").await.status,
        404
    );
    let res = call(
        &mut c,
        &t.state,
        Method::DELETE,
        &format!("/api/v1/users/{id}/devices/nope"),
        json!({}),
    )
    .await;
    assert_eq!(res.status, 404);

    let res = call(
        &mut c,
        &t.state,
        Method::POST,
        &format!("/api/v1/users/{id}/sign-out"),
        json!({}),
    )
    .await;
    assert_eq!(res.status, 204);
    let res = call(
        &mut c,
        &t.state,
        Method::DELETE,
        &format!("/api/v1/users/{id}"),
        json!({}),
    )
    .await;
    assert_eq!(res.status, 204);

    // The last admin stays.
    let res = call(
        &mut c,
        &t.state,
        Method::PATCH,
        &format!("/api/v1/users/{}", admin.id),
        json!({"role": "user"}),
    )
    .await;
    assert_eq!(res.status, 409);
}

#[tokio::test]
async fn an_admin_manages_apps() {
    let t = testing::app().await;
    crate::apps::ensure_built_in_clients(&t.state)
        .await
        .unwrap();
    let admin = user_fixture(&t.state, "admin", "admin").await;
    let mut c = browser(&t.state, &admin).await;
    let body = json!({"name": "kodi", "redirectUris": ["https://kodi.example/cb"]});
    let created = call(&mut c, &t.state, Method::POST, "/api/v1/clients", body).await;
    assert_eq!(created.status, 201);
    let created = created.json();
    assert_eq!(created["client"]["name"], "kodi");
    assert_eq!(created["client"]["type"], "public");
    assert_eq!(
        created["client"]["grantTypes"],
        json!(["authorization_code", "refresh_token"])
    );
    assert_eq!(created["client"]["scopes"], json!(crate::apps::scopes()));
    assert!(created["clientSecret"].is_null());

    let confidential = call(
        &mut c,
        &t.state,
        Method::POST,
        "/api/v1/clients",
        json!({"name": "x", "type": "confidential"}),
    )
    .await;
    assert_eq!(confidential.status, 400);
    assert_eq!(
        confidential.json()["title"],
        r#"type is "confidential": only public clients are supported"#
    );

    let listed = c.get(&t.state, "/api/v1/clients").await.json();
    let built_in = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["builtIn"] == true)
        .unwrap()
        .clone();
    let res = call(
        &mut c,
        &t.state,
        Method::DELETE,
        &format!("/api/v1/clients/{}", built_in["clientId"].as_str().unwrap()),
        json!({}),
    )
    .await;
    assert_eq!(res.status, 403);
    let id = created["client"]["clientId"].as_str().unwrap();
    let res = call(
        &mut c,
        &t.state,
        Method::DELETE,
        &format!("/api/v1/clients/{id}"),
        json!({}),
    )
    .await;
    assert_eq!(res.status, 204);
}

#[tokio::test]
async fn changing_your_password_needs_the_current_one_and_signs_you_out() {
    let t = testing::app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = browser(&t.state, &user).await;
    assert_eq!(
        c.get(&t.state, "/api/v1/me/devices").await.json(),
        json!([])
    );

    let res = call(
        &mut c,
        &t.state,
        Method::POST,
        "/api/v1/me/password",
        json!({}),
    )
    .await;
    assert_eq!(res.status, 400);
    assert_eq!(res.json()["title"], "newPassword is required");
    let wrong = json!({"currentPassword": "nope", "newPassword": "another long password"});
    let res = call(&mut c, &t.state, Method::POST, "/api/v1/me/password", wrong).await;
    assert_eq!(res.status, 403);
    let right = json!({"currentPassword": PASSWORD, "newPassword": "another long password"});
    let res = call(&mut c, &t.state, Method::POST, "/api/v1/me/password", right).await;
    assert_eq!(res.status, 204);
    assert_eq!(c.get(&t.state, "/api/v1/me").await.status, 401);
}

#[tokio::test]
async fn accounts_apps_audit_and_keys_are_for_admins_only() {
    let t = testing::app().await;
    let user = testing::user(&t.state, "alice", "user").await;
    for path in [
        "/api/v1/users",
        "/api/v1/clients",
        "/api/v1/audit",
        "/api/v1/keys",
    ] {
        let res = testing::request(&t.state, Method::GET, path, Some(&user), None).await;
        assert_eq!(res.status, 403, "{path}");
    }
}

#[tokio::test]
async fn what_admins_and_sign_ins_do_is_in_the_audit_log() {
    let t = testing::app().await;
    let admin = user_fixture(&t.state, "admin", "admin").await;
    let mut c = browser(&t.state, &admin).await;
    let created = call(
        &mut c,
        &t.state,
        Method::POST,
        "/api/v1/users",
        json!({"username": "wash", "password": "a long password"}),
    )
    .await
    .json();
    let wash = created["id"].as_i64().unwrap();
    call(
        &mut c,
        &t.state,
        Method::PATCH,
        &format!("/api/v1/users/{wash}"),
        json!({"role": "admin"}),
    )
    .await;

    // A wrong password, in the browser.
    let mut other = Client::new();
    let csrf = other.csrf(&t.state).await;
    other
        .form(
            &t.state,
            Method::POST,
            "/users/log-in",
            &[
                ("_csrf_token", &csrf),
                ("user[username]", "wash"),
                ("user[password]", "nope"),
            ],
        )
        .await;

    let events = events(&mut c, &t.state).await;
    let (failed, promoted, made) = (&events[0], &events[1], &events[2]);
    assert_eq!(failed["type"], "sign_in_failed");
    assert_eq!(failed["username"], "wash");
    assert!(failed["userId"].is_null());
    assert_eq!(failed["ip"], "127.0.0.1");
    assert_eq!(promoted["type"], "role_changed");
    assert_eq!(promoted["userId"], wash);
    assert_eq!(promoted["detail"], "user → admin");
    assert_eq!(made["type"], "user_created");
    assert_eq!(made["userId"], wash);
    assert_eq!(made["actorId"], admin.id);
    assert_eq!(made["ip"], "127.0.0.1");

    let page = c
        .get(&t.state, "/api/v1/audit?limit=1&offset=1")
        .await
        .json();
    assert_eq!(page["limit"], 1);
    assert_eq!(page["offset"], 1);
    assert_eq!(page["items"][0]["type"], "role_changed");
    assert!(page["total"].as_i64().unwrap() >= 3);
}

#[tokio::test]
async fn keys_are_listed_and_rotated() {
    let t = testing::app().await;
    crate::oauth::keys::signing_key(t.state.db()).await.unwrap();
    let admin = user_fixture(&t.state, "admin", "admin").await;
    let mut c = browser(&t.state, &admin).await;
    let res = call(
        &mut c,
        &t.state,
        Method::POST,
        "/api/v1/keys/rotate",
        json!({}),
    )
    .await;
    assert_eq!(res.status, 200);
    let kid = res.json()["kid"].as_str().unwrap().to_string();
    let keys = c.get(&t.state, "/api/v1/keys").await.json();
    let keys = keys.as_array().unwrap();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0]["kid"], kid.as_str());
    assert_eq!(keys[0]["use"], "access-token");
    assert!(keys[0]["retiredAt"].is_null());
    assert!(keys[1]["retiredAt"].is_string());
    assert_eq!(events(&mut c, &t.state).await[0]["detail"], kid.as_str());

    let res = call(
        &mut c,
        &t.state,
        Method::POST,
        "/api/v1/keys/rotate",
        json!({"immediate": "yes"}),
    )
    .await;
    assert_eq!(res.status, 400);
    assert_eq!(res.json()["title"], "immediate must be true or false");
}

// ---- setup ----

async fn post_setup(state: &AppState, body: Value) -> TestResponse {
    Client::new()
        .json(state, Method::POST, "/api/v1/setup", body)
        .await
}

#[tokio::test]
async fn the_setup_token_makes_the_first_admin_once() {
    let t = testing::app().await;
    t.state.services.setup.set_token_for_test("the-token");
    let open = Client::new().get(&t.state, "/api/v1/setup").await;
    assert_eq!(open.json(), json!({"open": true}));
    assert_eq!(open.headers["cache-control"], "no-store");

    let admin = json!({"token": "the-token", "username": "zoe", "password": "a long password"});
    let mut guess = admin.clone();
    guess["token"] = json!("guess");
    assert_eq!(post_setup(&t.state, guess).await.status, 403);
    let mut short = admin.clone();
    short["password"] = json!("short");
    assert_eq!(post_setup(&t.state, short).await.status, 400);
    let mut bad_client = admin.clone();
    bad_client["client"] = json!("kodi");
    let res = post_setup(&t.state, bad_client).await;
    assert_eq!(res.status, 400);
    assert_eq!(res.json()["title"], "client must be an object");

    let mut with_client = admin.clone();
    with_client["client"] = json!({"name": "web", "redirectUris": ["https://web.example/cb"]});
    let created = post_setup(&t.state, with_client).await;
    assert_eq!(created.status, 201);
    let created = created.json();
    assert_eq!(created["username"], "zoe");
    assert_eq!(created["role"], "admin");
    assert!(created["clientSecret"].is_null());
    assert_eq!(created["client"]["name"], "web");
    let (ip,): (Option<String>,) =
        sqlx::query_as("SELECT ip FROM audit_events WHERE type = 'setup'")
            .fetch_one(t.state.db())
            .await
            .unwrap();
    assert_eq!(ip.as_deref(), Some("127.0.0.1"));

    let open = Client::new().get(&t.state, "/api/v1/setup").await;
    assert_eq!(open.json(), json!({"open": false}));
    let mut again = admin.clone();
    again["username"] = json!("mal");
    assert_eq!(post_setup(&t.state, again).await.status, 409);
}

#[tokio::test]
async fn too_many_wrong_setup_tokens_close_setup_for_a_while() {
    let t = testing::app().await;
    t.state.services.setup.set_token_for_test("the-token");
    for _ in 0..10 {
        assert_eq!(
            post_setup(&t.state, json!({"token": "guess"})).await.status,
            403
        );
    }
    let body = json!({"token": "the-token", "username": "zoe", "password": "a long password"});
    assert_eq!(post_setup(&t.state, body).await.status, 429);
}

// ---- /me ----

#[tokio::test]
async fn me_shows_the_account_and_an_image_token() {
    let t = testing::app().await;
    let user = testing::user(&t.state, "alice", "user").await;
    let res = testing::request(&t.state, Method::GET, "/api/v1/me", Some(&user), None).await;
    let me = res.json();
    assert_eq!(me["id"], user.id);
    assert_eq!(me["username"], "alice");
    assert_eq!(me["role"], "user");
    assert_eq!(
        me["scopes"],
        json!(["openid", "profile", "library:read", "playback"])
    );
    assert!(me["libraries"].is_null());
    let token = me["imageToken"].as_str().unwrap();
    assert!(token.starts_with("v1."));
    assert!(me["imageTokenExpiresAt"].is_string());
    // It opens artwork (GET/HEAD of image paths only).
    let grant = crate::media_tokens::Grant::Images;
    assert_eq!(
        crate::media_tokens::verify(&t.state.config.secret_key_base, token, &grant),
        Ok(user.id)
    );
}

#[tokio::test]
async fn preferences_are_saved_as_three_letter_codes() {
    let t = testing::app().await;
    let user = testing::user(&t.state, "alice", "user").await;
    let get = || {
        testing::request(
            &t.state,
            Method::GET,
            "/api/v1/me/preferences",
            Some(&user),
            None,
        )
    };
    assert_eq!(
        get().await.json(),
        json!({"audioLanguages": [], "subtitleLanguages": [], "subtitleMode": "off"})
    );
    let put = |body: Value| {
        testing::request(
            &t.state,
            Method::PUT,
            "/api/v1/me/preferences",
            Some(&user),
            Some(body),
        )
    };
    let res = put(json!({"audioLanguages": ["en", "JPN", "eng"], "subtitleLanguages": ["French"], "subtitleMode": "foreign"})).await;
    assert_eq!(res.status, 200);
    let saved = json!({"audioLanguages": ["eng", "jpn"], "subtitleLanguages": ["fre"], "subtitleMode": "foreign"});
    assert_eq!(res.json(), saved);
    assert_eq!(get().await.json(), saved);

    let res = put(json!({"audioLanguages": ["xx", "klingon"], "subtitleMode": "sometimes"})).await;
    assert_eq!(res.status, 400);
    let details = &res.json()["details"];
    assert_eq!(
        details["audio_languages"],
        json!(["xx, klingon: use language codes, like en or eng"])
    );
    assert_eq!(details["subtitle_mode"], json!(["is invalid"]));
    // Unchanged.
    assert_eq!(get().await.json(), saved);
    // Left out, they're the defaults.
    assert_eq!(
        put(json!({})).await.json(),
        json!({"audioLanguages": [], "subtitleLanguages": [], "subtitleMode": "off"})
    );
}

// A show with one season of two episodes, and a movie.
async fn library(state: &AppState) -> (i64, i64, i64) {
    let now = Ts::now();
    let db = state.db();
    sqlx::query(
        "INSERT INTO libraries (id, name, type, inserted_at, updated_at) VALUES (1, 'All', 'movies', ?, ?)",
    )
    .bind(now)
    .bind(now)
    .execute(db)
    .await
    .unwrap();
    let insert = |key: &'static str,
                  ty: &'static str,
                  parent: Option<i64>,
                  season: Option<i64>,
                  episode: Option<i64>| {
        sqlx::query_scalar::<_, i64>(
            "INSERT INTO items (library_id, parent_id, key, type, title, sort_title, season_number, episode_number, added_at, updated_at) \
             VALUES (1, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(parent)
        .bind(key)
        .bind(ty)
        .bind(key)
        .bind(key)
        .bind(season)
        .bind(episode)
        .bind(now)
        .bind(now)
        .fetch_one(db)
    };
    let show = insert("show", "show", None, None, None).await.unwrap();
    let season = insert("s1", "season", Some(show), Some(1), None)
        .await
        .unwrap();
    let e1 = insert("e1", "episode", Some(season), None, Some(1))
        .await
        .unwrap();
    insert("e2", "episode", Some(season), None, Some(2))
        .await
        .unwrap();
    let movie = insert("movie", "movie", None, None, None).await.unwrap();
    (show, e1, movie)
}

async fn watched(state: &AppState, user: &User, item: i64, position: i64, played: bool, at: &str) {
    sqlx::query(
        "INSERT INTO watch_states (user_id, item_id, position_ms, played, play_count, last_played_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(user.id)
    .bind(item)
    .bind(position)
    .bind(played)
    .bind(i64::from(played))
    .bind(at)
    .bind(at)
    .execute(state.db())
    .await
    .unwrap();
}

#[tokio::test]
async fn continue_watching_and_history() {
    let t = testing::app().await;
    let user = testing::user(&t.state, "alice", "user").await;
    let (_show, e1, movie) = library(&t.state).await;
    watched(&t.state, &user, e1, 0, true, "2026-01-01T10:00:00Z").await;
    watched(
        &t.state,
        &user,
        movie,
        60_000,
        false,
        "2026-01-02T10:00:00Z",
    )
    .await;
    sqlx::query(
        "INSERT INTO item_metadata (item_id, title, genres, rating, air_date, images, ratings, fetched_at) \
         VALUES (?, 'The Movie', '[\"Drama\"]', 7, '2001-05-01', '{\"poster\": {}, \"weird\": {}}', \
         '[{\"source\": \"rotten_tomatoes\", \"value\": 91, \"votes\": null}]', '2026-01-01T00:00:00Z')",
    )
    .bind(movie)
    .execute(t.state.db())
    .await
    .unwrap();

    let get = |path: &'static str| testing::request(&t.state, Method::GET, path, Some(&user), None);
    let page = get("/api/v1/me/continue").await.json();
    assert_eq!(page["total"], 2);
    assert_eq!(page["limit"], 100);
    let items = page["items"].as_array().unwrap();
    // The movie, stopped part-way; then the show's next episode (e1 was finished).
    assert_eq!(items[0]["id"], movie);
    assert_eq!(items[0]["title"], "The Movie");
    assert_eq!(items[0]["year"], 2001);
    assert_eq!(items[0]["genres"], json!(["Drama"]));
    assert_eq!(items[0]["images"], json!(["poster"]));
    assert_eq!(items[0]["rating"], 7.0);
    assert_eq!(items[0]["airDate"], "2001-05-01");
    assert_eq!(
        items[0]["ratings"],
        json!([{"source": "rottenTomatoes", "value": 91.0, "votes": null}])
    );
    assert_eq!(items[0]["watch"]["positionMs"], 60_000);
    assert_eq!(items[0]["watch"]["lastPlayedAt"], "2026-01-02T10:00:00Z");
    assert!(items[0]["watch"]["unplayedCount"].is_null());
    assert_eq!(items[1]["title"], "e2");
    assert_eq!(items[1]["type"], "episode");
    assert_eq!(items[1]["childCount"], 0);

    let page = get("/api/v1/me/continue?limit=1&offset=1").await.json();
    assert_eq!(page["total"], 2);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["title"], "e2");

    let history = get("/api/v1/me/history").await.json();
    assert_eq!(history["total"], 2);
    let ids: Vec<i64> = history["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![movie, e1]);
    assert_eq!(history["items"][1]["watch"]["played"], true);
    assert_eq!(history["items"][1]["watch"]["playCount"], 1);

    assert_eq!(get("/api/v1/me/history?limit=0").await.status, 400);
}
