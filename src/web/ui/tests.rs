//! Every page loads over HTTP with a real library behind it, and only for who may see it.

use crate::testing::fixtures::{item_id, library_fixture};
use crate::testing::{self, TestApp};
use crate::web::auth::test_support::{Client, location, user_fixture};

async fn page(t: &TestApp, c: &mut Client, path: &str, marker: &str) {
    let res = c.get(&t.state, path).await;
    assert_eq!(res.status, 200, "GET {path}: {}", res.text());
    let text = res.text();
    assert!(text.contains(marker), "GET {path} has no {marker}: {text}");
}

#[tokio::test]
async fn the_pages_of_a_library_load() {
    let t = testing::app().await;
    let movies = library_fixture(
        &t.state,
        "movies",
        "/films",
        &["Heat (1995)/Heat (1995).mkv"],
        60_000,
    )
    .await;
    library_fixture(
        &t.state,
        "shows",
        "/tv",
        &["Severance/Severance - S01E01 - Good News.mkv"],
        60_000,
    )
    .await;
    let movie = item_id(&t.state, "movie", "Heat").await;
    let show = item_id(&t.state, "show", "Severance").await;
    let episode = item_id(&t.state, "episode", "Good News").await;
    let user = user_fixture(&t.state, "alice", "admin").await;
    let mut c = Client::new();
    c.log_in(&t.state, &user).await;

    page(&t, &mut c, "/", "id=\"library-row-").await;
    page(
        &t,
        &mut c,
        &format!("/libraries/{}", movies.id),
        "library-items",
    )
    .await;
    page(&t, &mut c, &format!("/movies/{movie}"), "id=\"movie-hero\"").await;
    page(
        &t,
        &mut c,
        &format!("/shows/{show}"),
        &format!("id=\"episode-{episode}\""),
    )
    .await;
    page(
        &t,
        &mut c,
        &format!("/watch/{episode}"),
        "phx-hook=\"Player\"",
    )
    .await;
    page(
        &t,
        &mut c,
        "/search?q=heat",
        &format!("search-results-{movie}"),
    )
    .await;
    let play = c.get(&t.state, &format!("/play/{show}")).await;
    assert_eq!(location(&play), format!("/watch/{episode}"));

    page(&t, &mut c, "/collections", "id=\"no-lists\"").await;
    page(&t, &mut c, "/playlists", "id=\"new-list-form\"").await;
    page(&t, &mut c, "/playlists/999", "id=\"no-list\"").await;
    page(&t, &mut c, "/account", "id=\"sign-out-everywhere\"").await;
    page(&t, &mut c, "/account/playback", "id=\"playback-form\"").await;
    page(&t, &mut c, "/account/devices", "id=\"no-devices\"").await;
    page(&t, &mut c, "/device", "id=\"device-probe\"").await;
    page(&t, &mut c, "/users/settings", "id=\"password_form\"").await;

    page(
        &t,
        &mut c,
        "/admin",
        &format!("id=\"library-{}\"", movies.id),
    )
    .await;
    page(&t, &mut c, "/admin/metadata", "id=\"add-provider\"").await;
    page(&t, &mut c, "/admin/metadata", "id=\"fanart-form\"").await;
    page(&t, &mut c, "/admin/tasks", "id=\"tasks\"").await;
    page(
        &t,
        &mut c,
        "/admin/health",
        &format!("id=\"health-{}\"", movies.id),
    )
    .await;
    page(&t, &mut c, "/admin/server", "id=\"endpoints\"").await;
    page(
        &t,
        &mut c,
        "/admin/playback",
        "id=\"playback-settings-form\"",
    )
    .await;
    page(
        &t,
        &mut c,
        "/admin/users",
        &format!("id=\"user-{}\"", user.id),
    )
    .await;
    page(&t, &mut c, "/admin/apps", "id=\"register-app\"").await;
    page(&t, &mut c, "/admin/security", "id=\"audit-events\"").await;
    page(&t, &mut c, "/admin/logs", "id=\"log-filter\"").await;

    for asset in ["/assets/css/app.css", "/assets/js/app.js", "/_lv/start.js"] {
        assert_eq!(c.get(&t.state, asset).await.status, 200, "{asset}");
    }
}

#[tokio::test]
async fn a_cards_menu_follows_the_watchlist() {
    let t = testing::app().await;
    library_fixture(
        &t.state,
        "movies",
        "/films",
        &["Heat (1995)/Heat (1995).mkv"],
        60_000,
    )
    .await;
    let movie = item_id(&t.state, "movie", "Heat").await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    c.log_in(&t.state, &user).await;
    page(&t, &mut c, "/", "Add to watchlist").await;

    sqlx::query("INSERT INTO watchlist (user_id, item_id, added_at) VALUES (?, ?, ?)")
        .bind(user.id)
        .bind(movie)
        .bind(crate::db::TsUsec::now())
        .execute(&t.state.db)
        .await
        .unwrap();
    page(&t, &mut c, "/", "Remove from watchlist").await;
}

#[tokio::test]
async fn pages_need_a_sign_in_and_the_page_carries_no_session_token() {
    let t = testing::app().await;
    let mut c = Client::new();
    assert_eq!(
        location(&c.get(&t.state, "/account").await),
        "/users/log-in"
    );

    let user = user_fixture(&t.state, "alice", "user").await;
    c.log_in(&t.state, &user).await;
    let text = c.get(&t.state, "/account").await.text();
    let (token,): (Vec<u8>,) = sqlx::query_as("SELECT token FROM users_tokens")
        .fetch_one(&t.state.db)
        .await
        .unwrap();
    assert!(text.contains("data-phx-session"));
    assert_eq!(location(&c.get(&t.state, "/admin/users").await), "/");
    assert!(!text.contains(&crate::accounts::secret::b64url(token)));
}
