//! The account, app, audit and setup API, and /me's preferences, continue watching and
//! history.

use axum::http::Method;
use serde_json::{Value, json};

use crate::db::models::User;
use crate::state::AppState;
use crate::testing::fixtures::{item_id, library_fixture};
use crate::testing::{self, TestResponse};
use crate::web::api::items::openapi_check::assert_schema;
use crate::web::auth::test_support::{Client, PASSWORD, user_fixture};

/// A browser signed in as `user`, sending `X-CSRF: 1` as calliope's web client does.
struct Browser<'a> {
    c: Client,
    state: &'a AppState,
}

impl<'a> Browser<'a> {
    async fn new(state: &'a AppState, user: &User) -> Browser<'a> {
        let mut c = Client::new();
        c.log_in(state, user).await;
        Browser {
            c: c.header("x-csrf", "1"),
            state,
        }
    }

    async fn get(&mut self, path: &str) -> TestResponse {
        self.c.get(self.state, path).await
    }

    async fn call(&mut self, method: Method, path: &str, body: Value) -> TestResponse {
        self.c.json(self.state, method, path, body).await
    }

    async fn post(&mut self, path: &str, body: Value) -> TestResponse {
        self.call(Method::POST, path, body).await
    }

    /// The status of a request with a JSON body, for the many that only check that.
    async fn status(&mut self, method: Method, path: &str, body: Value) -> u16 {
        self.call(method, path, body).await.status.as_u16()
    }

    async fn delete(&mut self, path: &str) -> TestResponse {
        self.call(Method::DELETE, path, json!({})).await
    }

    async fn audit(&mut self) -> Vec<Value> {
        let res = self.get("/api/v1/audit").await;
        assert_eq!(res.status, 200);
        res.json()["items"].as_array().unwrap().clone()
    }
}

#[tokio::test]
async fn an_admin_manages_accounts() {
    let t = testing::app().await;
    let admin = user_fixture(&t.state, "admin", "admin").await;
    let mut b = Browser::new(&t.state, &admin).await;
    let body = json!({"username": "river", "password": "a long password"});
    let created = b.post("/api/v1/users", body.clone()).await;
    assert_eq!(created.status, 201);
    let created = created.json();
    assert_eq!(
        (&created["username"], &created["role"], &created["disabled"]),
        (&json!("river"), &json!("user"), &json!(false))
    );
    assert!(created["libraries"].is_null());
    assert!(created["createdAt"].is_string());
    let id = created["id"].as_i64().unwrap();
    let user = format!("/api/v1/users/{id}");

    let taken = b.post("/api/v1/users", body).await;
    assert_eq!(taken.status, 409);

    for bad in [
        json!({"username": "x", "password": "short", "role": "admin"}),
        json!({"username": "a b c", "password": "a long password"}),
        json!({"password": "a long password"}),
    ] {
        let res = b.post("/api/v1/users", bad.clone()).await;
        assert_eq!(res.status, 400, "{bad}");
        assert!(res.json()["details"]["username"].is_array(), "{bad}");
    }
    let res = b
        .post(
            "/api/v1/users",
            json!({"username": "kaylee", "password": "a long password", "role": "owner"}),
        )
        .await;
    assert_eq!(res.status, 400);
    let admin_made = b
        .post(
            "/api/v1/users",
            json!({"username": "kaylee", "password": "a long password", "role": "admin"}),
        )
        .await;
    let admin_made = admin_made.json();
    assert_eq!(admin_made["role"], "admin");
    let kaylee = format!("/api/v1/users/{}", admin_made["id"]);
    assert_eq!(b.delete(&kaylee).await.status, 204);
    let listed = b.get("/api/v1/users").await.json();
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["username"] == "river")
    );

    let disabled = b
        .call(Method::PATCH, &user, json!({"disabled": true}))
        .await;
    assert_eq!(disabled.status, 200);
    assert_eq!(disabled.json()["disabled"], true);
    for bad in [json!({"disabled": "maybe"}), json!({"role": "owner"})] {
        assert_eq!(
            b.status(Method::PATCH, &user, bad.clone()).await,
            400,
            "{bad}"
        );
    }
    let res = b
        .call(Method::PATCH, &user, json!({"password": "short"}))
        .await;
    assert_eq!(res.status, 400);
    assert!(res.json()["details"]["password"].is_array());
    assert_eq!(
        b.status(
            Method::PATCH,
            "/api/v1/users/999999",
            json!({"role": "admin"})
        )
        .await,
        404
    );

    assert_eq!(b.get(&format!("{user}/devices")).await.json(), json!([]));
    for path in ["/api/v1/users/999999/devices", "/api/v1/users/nope/devices"] {
        assert_eq!(b.get(path).await.status, 404, "{path}");
    }
    assert_eq!(b.delete(&format!("{user}/devices/nope")).await.status, 404);
    assert_eq!(
        b.status(Method::POST, &format!("{user}/sign-out"), json!({}))
            .await,
        204
    );
    assert_eq!(b.delete(&user).await.status, 204);

    // The last admin stays.
    let own = format!("/api/v1/users/{}", admin.id);
    assert_eq!(
        b.status(Method::PATCH, &own, json!({"role": "user"})).await,
        409
    );
}

#[tokio::test]
async fn an_admin_manages_apps() {
    let t = testing::app().await;
    t.state.apps.ensure_built_in_clients().await.unwrap();
    let admin = user_fixture(&t.state, "admin", "admin").await;
    let mut b = Browser::new(&t.state, &admin).await;
    let body = json!({"name": "kodi", "redirectUris": ["https://kodi.example/cb"]});
    let created = b.post("/api/v1/clients", body).await;
    assert_eq!(created.status, 201);
    let created = created.json();
    let client = &created["client"];
    assert_eq!(
        (&client["name"], &client["type"]),
        (&json!("kodi"), &json!("public"))
    );
    assert_eq!(
        client["grantTypes"],
        json!(["authorization_code", "refresh_token"])
    );
    assert_eq!(client["scopes"], json!(crate::apps::scopes()));
    assert!(created["clientSecret"].is_null());

    let body = json!({"name": "x", "type": "confidential"});
    let confidential = b.post("/api/v1/clients", body).await;
    assert_eq!(confidential.status, 400);
    assert!(confidential.json()["details"]["type"].is_array());
    let body = json!({"name": "x", "redirectUris": ["http://evil.example/cb"], "scopes": ["root"]});
    let invalid = b.post("/api/v1/clients", body).await.json();
    assert_eq!(invalid["status"], 400);
    assert!(invalid["details"]["redirect_uris"].is_array());
    assert!(invalid["details"]["scopes"].is_array());
    // The name defaults to clientId, and a device app needs no redirect.
    let body = json!({"clientId": "tv-app", "grantTypes": [crate::apps::DEVICE_GRANT]});
    let tv = b.post("/api/v1/clients", body).await;
    assert_eq!(tv.status, 201);
    assert_eq!(tv.json()["client"]["name"], "tv-app");

    let listed = b.get("/api/v1/clients").await.json();
    let built_in = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["builtIn"] == true)
        .unwrap();
    let path = format!("/api/v1/clients/{}", built_in["clientId"].as_str().unwrap());
    assert_eq!(b.delete(&path).await.status, 403);
    let path = format!("/api/v1/clients/{}", client["clientId"].as_str().unwrap());
    assert_eq!(b.delete(&path).await.status, 204);
}

#[tokio::test]
async fn changing_your_password_needs_the_current_one_and_signs_you_out() {
    let t = testing::app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut b = Browser::new(&t.state, &user).await;
    assert_eq!(b.get("/api/v1/me/devices").await.json(), json!([]));

    let res = b.post("/api/v1/me/password", json!({})).await;
    assert_eq!(res.status, 400);
    let short = json!({"currentPassword": PASSWORD, "newPassword": "short"});
    let res = b.post("/api/v1/me/password", short).await;
    assert_eq!(res.status, 400);
    assert!(res.json()["details"]["newPassword"].is_array());
    let wrong = json!({"currentPassword": "nope", "newPassword": "another long password"});
    assert_eq!(b.post("/api/v1/me/password", wrong).await.status, 403);
    let right = json!({"currentPassword": PASSWORD, "newPassword": "another long password"});
    assert_eq!(b.post("/api/v1/me/password", right).await.status, 204);
    assert_eq!(b.get("/api/v1/me").await.status, 401);
}

#[tokio::test]
async fn your_email_is_saved_checked_and_removed() {
    let t = testing::app().await;
    let user = testing::user(&t.state, "alice", "user").await;
    let path = "/api/v1/me/email";
    let put = async |email: Value| t.put(&user, path, json!({ "email": email })).await.status;
    assert_eq!(put(json!("a@example.com")).await, 204);
    assert_eq!(t.get_ok(&user, path).await["email"], "a@example.com");
    assert_eq!(put(json!("not an address")).await, 400);
    assert_eq!(put(Value::Null).await, 204);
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
        assert_eq!(t.get(&user, path).await.status, 403, "{path}");
    }
}

#[tokio::test]
async fn what_admins_and_sign_ins_do_is_in_the_audit_log() {
    let t = testing::app().await;
    let admin = user_fixture(&t.state, "admin", "admin").await;
    let mut b = Browser::new(&t.state, &admin).await;
    let body = json!({"username": "wash", "password": "a long password"});
    let wash = b.post("/api/v1/users", body).await.json()["id"]
        .as_i64()
        .unwrap();
    let path = format!("/api/v1/users/{wash}");
    b.call(Method::PATCH, &path, json!({"role": "admin"})).await;

    // A wrong password, in the browser.
    let mut other = Client::new();
    let csrf = other.csrf(&t.state).await;
    let fields = [
        ("_csrf_token", csrf.as_str()),
        ("user[username]", "wash"),
        ("user[password]", "nope"),
    ];
    other
        .form(&t.state, Method::POST, "/users/log-in", &fields)
        .await;

    let events = b.audit().await;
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

    let page = b.get("/api/v1/audit?limit=1&offset=1").await.json();
    assert_eq!((&page["limit"], &page["offset"]), (&json!(1), &json!(1)));
    assert_eq!(page["items"][0]["type"], "role_changed");
    assert!(page["total"].as_i64().unwrap() >= 3);
}

#[tokio::test]
async fn keys_are_listed_and_rotated() {
    let t = testing::app().await;
    crate::oauth::keys::Keys::new(t.state.db.clone())
        .signing_key()
        .await
        .unwrap();
    let admin = user_fixture(&t.state, "admin", "admin").await;
    let mut b = Browser::new(&t.state, &admin).await;
    let res = b.post("/api/v1/keys/rotate", json!({})).await;
    assert_eq!(res.status, 200);
    let kid = res.json()["kid"].as_str().unwrap().to_string();
    let keys = b.get("/api/v1/keys").await.json();
    let keys = keys.as_array().unwrap();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0]["kid"], kid.as_str());
    assert_eq!(keys[0]["use"], "access-token");
    assert!(keys[0]["retiredAt"].is_null());
    assert!(keys[1]["retiredAt"].is_string());
    assert_eq!(b.audit().await[0]["detail"], kid.as_str());

    let res = b
        .post("/api/v1/keys/rotate", json!({"immediate": "yes"}))
        .await;
    assert_eq!(res.status, 400);
    // The body may be left out.
    let res =
        b.c.send(&t.state, Method::POST, "/api/v1/keys/rotate", None, None)
            .await;
    assert_eq!(res.status, 200);
    let res = b
        .post("/api/v1/keys/rotate", json!({"immediate": true}))
        .await;
    assert_eq!(res.status, 200);
    assert!(
        b.audit().await[0]["detail"]
            .as_str()
            .unwrap()
            .contains("revoked at once")
    );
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
    t.state.setup.set_token_for_test("the-token");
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
    for client in [
        json!("kodi"),
        json!({"name": "x", "type": "confidential"}),
        json!({}),
    ] {
        let mut bad_client = admin.clone();
        bad_client["client"] = client.clone();
        assert_eq!(
            post_setup(&t.state, bad_client).await.status,
            400,
            "{client}"
        );
    }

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
            .fetch_one(&t.state.db)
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
    t.state.setup.set_token_for_test("the-token");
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
    let me = t.get_ok(&user, "/api/v1/me").await;
    assert_eq!(
        (&me["id"], &me["username"], &me["role"]),
        (&json!(user.id), &json!("alice"), &json!("user"))
    );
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
    assert_eq!(t.state.media_tokens.verify(token, &grant).unwrap(), user.id);
}

#[tokio::test]
async fn preferences_are_saved_as_three_letter_codes() {
    let t = testing::app().await;
    let user = testing::user(&t.state, "alice", "user").await;
    let defaults = json!({"audioLanguages": [], "subtitleLanguages": [], "subtitleMode": "off"});
    let get = || t.get(&user, "/api/v1/me/preferences");
    let put = |body: Value| t.put(&user, "/api/v1/me/preferences", body);
    assert_eq!(get().await.json(), defaults);
    let res = put(json!({"audioLanguages": ["en", "JPN", "eng"], "subtitleLanguages": ["French"], "subtitleMode": "foreign"})).await;
    assert_eq!(res.status, 200);
    let saved = json!({"audioLanguages": ["eng", "jpn"], "subtitleLanguages": ["fre"], "subtitleMode": "foreign"});
    assert_eq!(res.json(), saved);
    assert_eq!(get().await.json(), saved);

    let res = put(json!({"audioLanguages": ["xx", "klingon"], "subtitleMode": "sometimes"})).await;
    assert_eq!(res.status, 400);
    let details = &res.json()["details"];
    assert!(details["audio_languages"].is_array());
    assert!(details["subtitle_mode"].is_array());
    let res = put(json!({"audioLanguages": "eng"})).await;
    assert_eq!(res.status, 400);
    // Unchanged.
    assert_eq!(get().await.json(), saved);
    // Left out, they're the defaults.
    assert_eq!(put(json!({})).await.json(), defaults);
}

/// A show with one season of two episodes, and a movie: `(show, e1, movie)`.
async fn library(state: &AppState) -> (i64, i64, i64) {
    library_fixture(
        state,
        "shows",
        "/lib",
        &[
            "Show/Season 01/Show - S01E01 - e1.mkv",
            "Show/Season 01/Show - S01E02 - e2.mkv",
            "Movie (2001)/Movie (2001).mkv",
        ],
        1000,
    )
    .await;
    (
        item_id(state, "show", "Show").await,
        item_id(state, "episode", "e1").await,
        item_id(state, "movie", "Movie").await,
    )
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
    .execute(&state.db)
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
    .execute(&t.state.db)
    .await
    .unwrap();

    let get = |path: &'static str| t.get_ok(&user, path);
    let page = get("/api/v1/me/continue").await;
    assert_eq!((&page["total"], &page["limit"]), (&json!(2), &json!(100)));
    let items = page["items"].as_array().unwrap();
    // The movie, stopped part-way; then the show's next episode (e1 was finished).
    let movie_json = json!({
        "id": movie, "title": "The Movie", "year": 2001, "genres": ["Drama"], "images": ["poster"],
        "rating": 7.0, "airDate": "2001-05-01",
        "ratings": [{"source": "rottenTomatoes", "value": 91.0, "votes": null}],
    });
    let shown: serde_json::Map<String, Value> = movie_json
        .as_object()
        .unwrap()
        .keys()
        .map(|k| (k.clone(), items[0][k].clone()))
        .collect();
    assert_eq!(Value::Object(shown), movie_json);
    let watch = &items[0]["watch"];
    assert_eq!(
        (
            &watch["positionMs"],
            &watch["lastPlayedAt"],
            &watch["unplayedCount"]
        ),
        (&json!(60_000), &json!("2026-01-02T10:00:00Z"), &Value::Null)
    );
    let next = &items[1];
    assert_eq!(
        (&next["title"], &next["type"], &next["childCount"]),
        (&json!("e2"), &json!("episode"), &json!(0))
    );

    let page = get("/api/v1/me/continue?limit=1&offset=1").await;
    assert_eq!(page["total"], 2);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["title"], "e2");

    let home = get("/api/v1/me/home").await;
    assert_schema(&home, "Home");
    let continuing = home["continueWatching"].as_array().unwrap();
    assert_eq!(continuing[0]["show"], Value::Null);
    assert_eq!(continuing[1]["item"]["title"], "e2");
    assert_eq!(continuing[1]["show"]["type"], "show");
    assert!(
        !home["libraries"][0]["recent"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let history = get("/api/v1/me/history").await;
    assert_eq!(history["total"], 2);
    let ids: Vec<&Value> = history["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| &i["id"])
        .collect();
    assert_eq!(ids, [&json!(movie), &json!(e1)]);
    assert_eq!(history["items"][1]["watch"]["played"], true);
    assert_eq!(history["items"][1]["watch"]["playCount"], 1);

    assert_eq!(t.get(&user, "/api/v1/me/history?limit=0").await.status, 400);
}

#[tokio::test]
async fn the_watchlist_holds_movies_and_shows_newest_first() {
    let t = testing::app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let root = t.dir.path().to_string_lossy().into_owned();
    let paths = ["Old (2001)/Old (2001).mkv", "Show/Show - S01E01 - e1.mkv"];
    library_fixture(&t.state, "shows", &root, &paths, 60_000).await;
    let movie = item_id(&t.state, "movie", "Old").await;
    let show = item_id(&t.state, "show", "Show").await;
    let episode = item_id(&t.state, "episode", "e1").await;

    let call = async |method: Method, id: i64| {
        let path = format!("/api/v1/items/{id}/watchlist");
        t.call(method, &user, &path, Value::Null).await.status
    };
    assert_eq!(call(Method::PUT, movie).await, 204);
    assert_eq!(call(Method::PUT, show).await, 204);
    assert_eq!(call(Method::PUT, movie).await, 204);
    assert_eq!(call(Method::PUT, episode).await, 400);

    let page = t.get(&user, "/api/v1/me/watchlist").await.json();
    assert_schema(&page, "ItemPage");
    assert_eq!(page["total"], 2);
    let titles: Vec<&Value> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| &i["title"])
        .collect();
    assert_eq!(titles, [&json!("Show"), &json!("Old")]);

    assert_eq!(call(Method::DELETE, show).await, 204);
    let page = t.get(&user, "/api/v1/me/watchlist").await.json();
    assert_eq!(page["total"], 1);
}
