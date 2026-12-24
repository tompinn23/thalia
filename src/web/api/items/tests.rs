//! The browsing API end to end, as an app would use it. JSON responses are checked against
//! docs/openapi.yaml.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use super::openapi_check::{assert_each, assert_schema};
use super::*;
use crate::db::Ts;
use crate::db::models::User;
use crate::media::ItemType;
use crate::testing;
use crate::testing::fixtures::{item_id, library_fixture};

fn titles(page: &Value) -> Vec<String> {
    assert_schema(page, "ItemPage");
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["title"].as_str().unwrap().to_string())
        .collect()
}

fn ts(s: &str) -> Ts {
    Ts::from(chrono::DateTime::parse_from_rfc3339(s).unwrap().to_utc())
}

fn episode() -> Item {
    Item {
        id: 42,
        library_id: 1,
        parent_id: Some(41),
        key: "e".into(),
        item_type: ItemType::Episode,
        title: "Second Hand News".into(),
        sort_title: "second hand news".into(),
        year: Some(2019),
        season_number: Some(1),
        episode_number: Some(2),
        imdb_id: Some("tt0436992".into()),
        tmdb_id: Some("1234".into()),
        tvdb_id: None,
        added_at: ts("2026-01-02T03:04:05Z"),
        updated_at: ts("2026-01-03T03:04:05Z"),
        content_updated_at: Some(ts("2026-01-02T03:04:05Z")),
        child_count: 0,
        episode_count: None,
        duration_ms: Some(2_640_000),
        images: vec!["thumb".into(), "backdrop".into()],
        overview: Some("…".into()),
        genres: vec!["Drama".into()],
        rating: Some(8.1),
        air_date: chrono::NaiveDate::from_ymd_opt(2019, 5, 1),
        network: Some("BBC One".into()),
        content_rating: None,
        original_title: None,
        status: None,
        trailer_url: None,
        ratings: vec![],
        watchlisted: false,
        watch: Some(WatchState {
            position_ms: 60_000,
            played: false,
            play_count: 0,
            last_played_at: Some(ts("2026-02-01T20:00:00Z")),
            unplayed_count: None,
        }),
    }
}

#[test]
fn items_and_pages_match_their_schemas() {
    let json = item_json(&episode());
    assert_schema(&json, "Item");
    assert_eq!(json["addedAt"], "2026-01-02T03:04:05Z");
    assert_eq!(json["airDate"], "2019-05-01");
    assert_eq!(json["images"], json!(["backdrop", "thumb"]));

    // An item without watch state still has one.
    let json = item_json(&Item {
        watch: None,
        ..episode()
    });
    assert_schema(&json, "Item");
    assert_eq!(json["watch"]["positionMs"], 0);

    let page = ItemPage {
        items: vec![episode()],
        total: 1,
        limit: 100,
        offset: 0,
    };
    assert_schema(&page_json(&page), "ItemPage");
}

#[test]
fn rating_sources_are_lower_camel_case() {
    assert_eq!(lower_camel("rotten_tomatoes"), "rottenTomatoes");
    assert_eq!(lower_camel("imdb"), "imdb");
}

#[tokio::test]
async fn without_a_signed_in_user_401() {
    let t = testing::app().await;
    let res = testing::request(
        &t.state,
        Method::GET,
        "/api/v1/libraries/1/items",
        None,
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::UNAUTHORIZED);
    assert_schema(&res.json(), "Error");
}

#[tokio::test]
async fn lists_a_librarys_shows_sorted_and_paged() {
    let t = testing::app().await;
    let user = testing::user(&t.state, "viewer", "user").await;
    let library = library_fixture(
        &t.state,
        "shows",
        "/tv",
        &[
            "Firefly/Season 01/Firefly - S01E01 - Serenity.mkv",
            "The Office/Season 01/The Office - S01E01 - Pilot.mkv",
            "Lost/Season 01/Lost - S01E01 - Pilot.mkv",
        ],
        1000,
    )
    .await
    .id;
    let mut ids = std::collections::HashMap::new();
    for (title, year) in [("Firefly", 2002), ("The Office", 2005), ("Lost", 2004)] {
        sqlx::query("UPDATE items SET year = ? WHERE type = 'show' AND title = ?")
            .bind(year)
            .bind(title)
            .execute(&t.state.db)
            .await
            .unwrap();
        ids.insert(title, item_id(&t.state, "show", title).await);
    }

    let list = async |query: &str| {
        let body = t
            .get_ok(&user, &format!("/api/v1/libraries/{library}/items{query}"))
            .await;
        assert_schema(&body, "ItemPage");
        let ids: Vec<i64> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_i64().unwrap())
            .collect();
        (ids, body["total"].as_i64().unwrap())
    };
    let (f, o, l) = (ids["Firefly"], ids["The Office"], ids["Lost"]);
    // Seasons and episodes aren't listed.
    assert_eq!(list("").await, (vec![f, l, o], 3));
    assert_eq!(
        list("?sort=year-desc&limit=2&offset=1").await,
        (vec![l, f], 3)
    );
    assert_eq!(list("?year=2004").await, (vec![l], 1));
    assert_eq!(list("?watch=watched").await, (vec![], 0));
}

#[tokio::test]
async fn a_library_that_doesnt_exist_404_and_bad_paging_400() {
    let t = testing::app().await;
    let user = testing::user(&t.state, "viewer", "user").await;
    let res = t.get(&user, "/api/v1/libraries/1/items").await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    assert_schema(&res.json(), "Error");
    assert_eq!(res.json()["status"], 404);

    let res = t
        .get(&user, "/api/v1/libraries/1/items?limit=0&sort=sideways")
        .await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
    let body = res.json();
    assert_schema(&body, "Error");
    // The sort is out of the closed set: the shape is wrong before any value is checked.
    assert!(body["details"]["query"].is_array());
    let res = t.get(&user, "/api/v1/libraries/1/items?limit=0").await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
    assert!(res.json()["details"]["limit"].is_array());
}

async fn browse_setup() -> (testing::TestApp, i64, User) {
    let t = testing::app().await;
    let library = library_fixture(
        &t.state,
        "shows",
        "E:/TV",
        &[
            "Firefly/Season 01/Firefly - S01E01 - Serenity.mkv",
            "Firefly/Season 01/Firefly - S01E02 - The Train Job.mkv",
            "Firefly/Specials/Firefly - S00E01 - Gag Reel.mkv",
        ],
        1_500_000,
    )
    .await;
    let admin = testing::user(&t.state, "admin", "admin").await;
    (t, library.id, admin)
}

#[tokio::test]
async fn browsing_a_library_down_to_an_episodes_files() {
    let (t, library, admin) = browse_setup().await;
    let listed = t.get_ok(&admin, "/api/v1/libraries").await;
    assert_each(&listed, "Library");
    assert_eq!(listed[0]["name"], "shows E:/TV");
    assert_eq!(listed[0]["type"], "shows");
    assert_eq!(listed[0]["roots"][0]["path"], "E:/TV");
    assert_schema(
        &t.get_ok(&admin, &format!("/api/v1/libraries/{library}"))
            .await,
        "Library",
    );
    assert_eq!(
        t.get_ok(&admin, &format!("/api/v1/libraries/{library}/filters"))
            .await,
        json!({"genres": [], "years": []})
    );
    let recent = t
        .get_ok(&admin, &format!("/api/v1/libraries/{library}/recent"))
        .await;
    assert_eq!(titles(&recent), ["Firefly"]);
    assert_eq!(
        titles(&t.get_ok(&admin, "/api/v1/search/fire").await),
        ["Firefly"]
    );

    let show = item_id(&t.state, "show", "Firefly").await;
    let detail = t.get_ok(&admin, &format!("/api/v1/items/{show}")).await;
    assert_schema(&detail, "ItemDetail");
    assert_eq!(detail["ancestors"], json!([]));
    assert_eq!(detail["nextUp"]["title"], "Serenity");

    // Seasons in number order, specials first; every episode flat, likewise.
    let children = t
        .get_ok(&admin, &format!("/api/v1/items/{show}/children"))
        .await;
    assert_eq!(titles(&children), ["Specials", "Season 1"]);
    let episodes = t
        .get_ok(&admin, &format!("/api/v1/items/{show}/episodes?limit=2"))
        .await;
    assert_eq!(titles(&episodes), ["Gag Reel", "Serenity"]);

    let special = item_id(&t.state, "episode", "Gag Reel").await;
    let detail = t.get_ok(&admin, &format!("/api/v1/items/{special}")).await;
    assert_schema(&detail, "ItemDetail");
    assert_eq!(detail["nextEpisode"]["title"], "Serenity");

    let watchlist = format!("/api/v1/items/{show}/watchlist");
    assert_eq!(t.put(&admin, &watchlist, json!({})).await.status, 204);
    let listed = t.get_ok(&admin, &format!("/api/v1/items/{show}")).await;
    assert_eq!(listed["watchlisted"], true);

    let episode = item_id(&t.state, "episode", "Serenity").await;
    let detail = t.get_ok(&admin, &format!("/api/v1/items/{episode}")).await;
    assert_schema(&detail, "ItemDetail");
    assert_eq!(detail["ancestors"][0]["type"], "show");
    assert_eq!(detail["ancestors"][1]["type"], "season");
    assert_eq!(detail["ancestors"][1]["seasonNumber"], 1);
    assert_eq!(detail["nextUp"], Value::Null);

    let files = t
        .get_ok(&admin, &format!("/api/v1/items/{episode}/files"))
        .await;
    assert_eq!(files.as_array().unwrap().len(), 1);
    assert_each(&files, "MediaFile");

    for (path, status) in [
        (
            format!("/api/v1/items/{episode}/episodes"),
            StatusCode::BAD_REQUEST,
        ),
        ("/api/v1/items/999999".to_string(), StatusCode::NOT_FOUND),
        (
            "/api/v1/libraries/1/recent?limit=0".to_string(),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let res = t.get(&admin, &path).await;
        assert_eq!(res.status, status, "{path}");
        assert_schema(&res.json(), "Error");
    }
}

#[tokio::test]
async fn an_items_ratings_cast_and_crew() {
    let (t, _library, admin) = browse_setup().await;
    let show = item_id(&t.state, "show", "Firefly").await;
    sqlx::query(
        "INSERT INTO item_metadata (item_id, content_rating, status, ratings, people, fetched_at) \
         VALUES (?, 'TV-14', 'ended', ?, ?, ?)",
    )
    .bind(show)
    .bind(json!([{"source": "rotten_tomatoes", "value": 76.0, "votes": null}]).to_string())
    .bind(
        json!([
            {"name": "Nathan Fillion", "kind": "actor", "role": "Mal",
             "image": "https://image.example/headshots/nathan.jpg"},
            {"name": "Joss Whedon", "kind": "director", "role": "Director"}
        ])
        .to_string(),
    )
    .bind(Ts::now())
    .execute(&t.state.db)
    .await
    .unwrap();

    let detail = t.get_ok(&admin, &format!("/api/v1/items/{show}")).await;
    assert_schema(&detail, "ItemDetail");
    assert_eq!(detail["contentRating"], "TV-14");
    assert_eq!(detail["status"], "ended");
    assert_eq!(
        detail["ratings"],
        json!([{"source": "rottenTomatoes", "value": 76.0, "votes": null}])
    );
    assert_eq!(detail["people"][0]["name"], "Nathan Fillion");
    assert_eq!(detail["people"][0]["kind"], "actor");
    assert_eq!(detail["people"][0]["hasImage"], true);
    assert_eq!(detail["people"][1]["hasImage"], false);

    // Lists carry the ratings, not the people.
    let listed = &t.get_ok(&admin, "/api/v1/search/fire").await["items"][0];
    assert_eq!(listed["ratings"].as_array().unwrap().len(), 1);
    assert!(listed.get("people").is_none());
}

#[tokio::test]
async fn watching_progress_and_played() {
    let (t, _library, admin) = browse_setup().await;
    let serenity = item_id(&t.state, "episode", "Serenity").await;
    let progress = format!("/api/v1/items/{serenity}/progress");
    let res = t
        .put(&admin, &progress, json!({"positionMs": 600_000}))
        .await;
    assert_eq!(res.status, StatusCode::OK);
    let body = res.json();
    assert_schema(&body, "Item");
    assert_eq!(body["watch"]["positionMs"], 600_000);

    let played = format!("/api/v1/items/{serenity}/played");
    let body = t.put(&admin, &played, Value::Null).await.json();
    assert_eq!(body["watch"]["played"], true);
    assert_eq!(body["watch"]["positionMs"], 0);
    // Finished: the show picks up at the next episode.
    let show = item_id(&t.state, "show", "Firefly").await;
    assert_eq!(
        t.get_ok(&admin, &format!("/api/v1/items/{show}")).await["nextUp"]["title"],
        "The Train Job"
    );
    let body = t.delete(&admin, &played).await.json();
    assert_eq!(body["watch"]["played"], false);

    let res = t.put(&admin, &progress, json!({})).await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
    assert_schema(&res.json(), "Error");
    let res = t.put(&admin, &progress, json!({"positionMs": -1})).await;
    assert!(res.json()["details"]["positionMs"].is_array());
}

#[tokio::test]
async fn playlists_and_collections() {
    let (t, _library, admin) = browse_setup().await;
    let serenity = item_id(&t.state, "episode", "Serenity").await;
    let train_job = item_id(&t.state, "episode", "The Train Job").await;

    let res = t
        .post(
            &admin,
            "/api/v1/playlists",
            json!({"name": "Firefly night"}),
        )
        .await;
    assert_eq!(res.status, StatusCode::CREATED);
    let playlist = res.json();
    assert_schema(&playlist, "ItemList");
    let id = playlist["id"].as_i64().unwrap();
    let items = format!("/api/v1/playlists/{id}/items");

    let res = t.post(&admin, &items, json!({"itemIds": [serenity]})).await;
    assert_eq!(res.status, StatusCode::OK);
    let added = res.json();
    assert_schema(&added, "ListAdded");
    assert_eq!(added["added"], 1);
    assert_eq!(added["list"]["itemCount"], 1);

    let res = t
        .put(&admin, &items, json!({"itemIds": [train_job, serenity]}))
        .await;
    assert_eq!(res.status, StatusCode::OK);
    assert_schema(&res.json(), "ItemList");
    assert_eq!(
        titles(&t.get_ok(&admin, &items).await),
        ["The Train Job", "Serenity"]
    );

    let res = t.delete(&admin, &format!("{items}/{serenity}")).await;
    assert_eq!(res.status, StatusCode::NO_CONTENT);
    assert_eq!(
        t.get_ok(&admin, "/api/v1/playlists").await[0]["itemCount"],
        1
    );
    let res = t.delete(&admin, &format!("/api/v1/playlists/{id}")).await;
    assert_eq!(res.status, StatusCode::NO_CONTENT);
    let res = t.get(&admin, &format!("/api/v1/playlists/{id}")).await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    assert_schema(&res.json(), "Error");

    let res = t.post(&admin, &items, json!({"itemIds": "all"})).await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
    assert_schema(&res.json(), "Error");

    let body = json!({"name": "Whedon", "overview": "Space westerns"});
    let res = t.post(&admin, "/api/v1/collections", body).await;
    assert_eq!(res.status, StatusCode::CREATED);
    let collection = res.json();
    assert_eq!(collection["kind"], "collection");
    assert_eq!(collection["overview"], "Space westerns");
    assert_eq!(collection["ownerId"], Value::Null);
    let path = format!("/api/v1/collections/{}", collection["id"]);
    let patched = t.patch(&admin, &path, json!({"name": "Joss"})).await;
    assert_eq!(patched.status, StatusCode::OK);
    assert_eq!(patched.json()["name"], "Joss");
}

#[tokio::test]
async fn now_playing_is_for_admins_health_is_for_anyone() {
    let (t, _library, admin) = browse_setup().await;
    assert_schema(&t.get_ok(&admin, "/api/v1/now-playing").await, "NowPlaying");

    let user = testing::user(&t.state, "viewer", "user").await;
    let res = t.get(&user, "/api/v1/now-playing").await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);
    assert_schema(&res.json(), "Error");
    // Collections are everybody's to read, admins' to change.
    t.get_ok(&user, "/api/v1/collections").await;
    let res = t
        .post(&user, "/api/v1/collections", json!({"name": "Mine"}))
        .await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);
    assert_schema(&res.json(), "Error");

    let res = testing::request(&t.state, Method::GET, "/api/health", None, None).await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.json(), json!({"status": "ok"}));
}

#[tokio::test]
async fn now_playing_lists_who_is_playing() {
    let (t, _library, admin) = browse_setup().await;
    let serenity = item_id(&t.state, "episode", "Serenity").await;
    let file: i64 = sqlx::query_scalar("SELECT file_id FROM item_files WHERE item_id = ?")
        .bind(serenity)
        .fetch_one(&t.state.db)
        .await
        .unwrap();
    t.state.now_playing.started(
        admin.id,
        serenity,
        Some("iPhone".into()),
        crate::now_playing::Decision {
            file_id: file,
            method: "transcode".into(),
            reasons: vec!["video codec".into()],
            video: Some(crate::now_playing::Track {
                codec: "h264".into(),
                copy: false,
            }),
            audio: None,
            subtitle: Some("burn".into()),
        },
        Some("abc".into()),
    );
    let body = t.get_ok(&admin, "/api/v1/now-playing").await;
    assert_schema(&body, "NowPlaying");
    let p = &body["items"][0];
    assert_eq!(p["method"], "TRANSCODE");
    assert_eq!(p["subtitle"], "BURN");
    assert_eq!(p["username"], "admin");
    assert_eq!(p["showTitle"], "Firefly");
    assert_eq!(p["item"]["title"], "Serenity");
}
