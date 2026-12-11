//! servers on 127.0.0.1 (never the network).

use std::path::Path;

use axum::Router;
use axum::extract::Query;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use serde_json::{Value, json};
use std::collections::HashMap;

use crate::db::Ts;
use crate::db::models::MetadataProvider;
use crate::metadata::refresh;
use crate::scanner::tests::{MEDIA, library, wait_for_completed};
use crate::scope::Scope;
use crate::state::AppState;
use crate::testing;

async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    url
}

fn keyed(headers: &HeaderMap, body: Value) -> Result<axum::Json<Value>, StatusCode> {
    if headers.get("x-api-key").and_then(|v| v.to_str().ok()) == Some("secret") {
        Ok(axum::Json(body))
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}

#[allow(clippy::too_many_arguments)]
async fn insert_item(
    state: &AppState,
    library_id: i64,
    parent: Option<i64>,
    key: &str,
    kind: &str,
    title: &str,
    year: Option<i64>,
    numbers: (Option<i64>, Option<i64>),
) -> i64 {
    let now = Ts::now();
    sqlx::query_scalar(
        "INSERT INTO items (library_id, parent_id, key, type, title, sort_title, year, \
         season_number, episode_number, added_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(library_id)
    .bind(parent)
    .bind(key)
    .bind(kind)
    .bind(title)
    .bind(title.to_lowercase())
    .bind(year)
    .bind(numbers.0)
    .bind(numbers.1)
    .bind(now)
    .bind(now)
    .fetch_one(state.db())
    .await
    .unwrap()
}

async fn add_provider(state: &AppState, scope: &Scope, kind: &str, url: Option<&str>, key: &str) {
    crate::metadata::create_provider(
        state,
        scope,
        crate::metadata::ProviderAttrs {
            kind: Some(kind.into()),
            name: Some(kind.into()),
            url: url.map(str::to_string),
            api_key: Some(key.into()),
            enabled: None,
        },
    )
    .await
    .unwrap();
}

async fn meta(state: &AppState, item_id: i64) -> crate::db::models::ItemMetadata {
    sqlx::query_as("SELECT * FROM item_metadata WHERE item_id = ?")
        .bind(item_id)
        .fetch_one(state.db())
        .await
        .unwrap()
}

#[tokio::test]
async fn sonarr_fills_a_show_its_seasons_and_episodes() {
    let sonarr = Router::new()
        .route(
            "/api/v3/series",
            get(|h: HeaderMap| async move {
                keyed(
                    &h,
                    json!([{
                        "id": 7, "title": "Firefly", "year": 2002, "tvdbId": 78874,
                        "imdbId": "tt0303461", "overview": " Space western. ",
                        "status": "ended", "genres": ["Sci-Fi"],
                        "ratings": {"value": 9.0, "votes": 10},
                        "images": [{"coverType": "poster", "remoteUrl": "https://cdn/p.jpg"}],
                        "seasons": [{"seasonNumber": 1,
                            "images": [{"coverType": "poster", "remoteUrl": "https://cdn/s1.jpg"}]}]
                    }]),
                )
            }),
        )
        .route(
            "/api/v3/episode",
            get(
                |h: HeaderMap, Query(q): Query<HashMap<String, String>>| async move {
                    assert_eq!(q["seriesId"], "7");
                    assert_eq!(q["seasonNumber"], "1");
                    keyed(
                        &h,
                        json!([
                            {"episodeNumber": 1, "title": "Serenity", "airDate": "2002-12-20"},
                            {"episodeNumber": 2, "title": "TBA"}
                        ]),
                    )
                },
            ),
        );
    let url = serve(sonarr).await;

    let t = testing::app().await;
    let lib = library(&t.state, &t.dir.path().join("tv"), "TV", "shows", None).await;
    let admin = testing::user(&t.state, "root", "admin").await;
    let scope = Scope::for_user(admin);
    add_provider(&t.state, &scope, "sonarr", Some(&url), "secret").await;

    let show = insert_item(
        &t.state,
        lib,
        None,
        "show:firefly",
        "show",
        "Firefly",
        Some(2002),
        (None, None),
    )
    .await;
    let season = insert_item(
        &t.state,
        lib,
        Some(show),
        "show:firefly/season:1",
        "season",
        "Season 1",
        None,
        (Some(1), None),
    )
    .await;
    let ep1 = insert_item(
        &t.state,
        lib,
        Some(season),
        "show:firefly/episode:1:1",
        "episode",
        "E1",
        None,
        (Some(1), Some(1)),
    )
    .await;
    let ep2 = insert_item(
        &t.state,
        lib,
        Some(season),
        "show:firefly/episode:1:2",
        "episode",
        "E2",
        None,
        (Some(1), Some(2)),
    )
    .await;

    let result = refresh::refresh_all(&t.state, lib, |_, _| {})
        .await
        .unwrap();
    assert_eq!((result.shows, result.seasons, result.episodes), (1, 1, 2));
    assert!(result.failures.is_empty(), "{:?}", result.failures);

    let m = meta(&t.state, show).await;
    let strings = (
        m.title.as_deref(),
        m.overview.as_deref(),
        m.status.as_deref(),
        m.tvdb_id.as_deref(),
    );
    assert_eq!(
        strings,
        (
            Some("Firefly"),
            Some("Space western."),
            Some("ended"),
            Some("78874")
        )
    );
    assert_eq!(m.images.0["poster"], "https://cdn/p.jpg");
    assert_eq!(m.sources.0, vec!["sonarr"]);
    assert_eq!(
        meta(&t.state, season).await.images.0["poster"],
        "https://cdn/s1.jpg"
    );
    assert_eq!(meta(&t.state, ep1).await.title.as_deref(), Some("Serenity"));
    // "TBA" is no title: nobody had anything for the second episode.
    assert_eq!(meta(&t.state, ep2).await.title, None);

    // Fresh now: a plain refresh leaves it, until the chain changes.
    let again = refresh::refresh(&t.state, lib).await.unwrap();
    assert_eq!((again.shows, again.fresh), (0, 1));
}

#[tokio::test]
async fn radarr_and_fanart_fill_a_movie_and_a_bad_key_is_a_failure_not_a_crash() {
    let radarr = Router::new()
        .route(
            "/api/v3/series",
            get(|h: HeaderMap| async move { keyed(&h, json!([])) }),
        )
        .route(
            "/api/v3/movie",
            get(|h: HeaderMap| async move {
                keyed(
                    &h,
                    json!([{
                        "id": 3, "title": "Serenity", "year": 2005, "tmdbId": 16320,
                        "inCinemas": "2005-09-30T00:00:00Z", "youTubeTrailerId": "abc",
                        "ratings": {"imdb": {"value": 7.8, "votes": 5},
                                    "metacritic": {"value": 74, "votes": 0}},
                        "collection": {"title": "Firefly", "tmdbId": 99},
                        "images": [{"coverType": "poster", "remoteUrl": "https://cdn/m.jpg"}]
                    }]),
                )
            }),
        )
        .route(
            "/api/v3/credit",
            get(|h: HeaderMap, Query(q): Query<HashMap<String, String>>| async move {
                assert_eq!(q["movieId"], "3");
                keyed(
                    &h,
                    json!([
                        {"type": "crew", "job": "Director", "personName": "Joss Whedon"},
                        {"type": "cast", "order": 1, "personName": "Gina Torres", "character": "Zoe"},
                        {"type": "cast", "order": 0, "personName": "Nathan Fillion",
                         "character": "Mal", "personTmdbId": 1,
                         "images": [{"coverType": "headshot", "remoteUrl": "https://cdn/nf.jpg"}]},
                        {"type": "crew", "job": "Gaffer", "personName": "Nobody"}
                    ]),
                )
            }),
        );
    let radarr_url = serve(radarr).await;
    let fanart = Router::new().route(
        "/movies/{id}",
        get(
            |axum::extract::Path(id): axum::extract::Path<String>,
             Query(q): Query<HashMap<String, String>>| async move {
                assert_eq!(q["api_key"], "fkey");
                if id == "603" || id == "16320" {
                    Ok(axum::Json(json!({"hdmovielogo": [
                    {"url": "https://fan/de.png", "lang": "de", "likes": "9"},
                    {"url": "https://fan/en.png", "lang": "en", "likes": "3"}]})))
                } else {
                    Err(StatusCode::NOT_FOUND)
                }
            },
        ),
    );
    let fanart_url = serve(fanart).await;

    let t = testing::app().await;
    let lib = library(
        &t.state,
        &t.dir.path().join("movies"),
        "Movies",
        "movies",
        None,
    )
    .await;
    let admin = testing::user(&t.state, "root", "admin").await;
    let scope = Scope::for_user(admin);
    add_provider(&t.state, &scope, "radarr", Some(&radarr_url), "secret").await;
    // Set straight in the table: the form never keeps a fanart.tv URL, tests point it at a mock.
    let now = Ts::now();
    sqlx::query(
        "INSERT INTO metadata_providers (kind, name, url, api_key, position, enabled, inserted_at, updated_at) \
         VALUES ('fanart', 'fanart', ?, 'fkey', 2, 1, ?, ?)",
    )
    .bind(&fanart_url)
    .bind(now)
    .bind(now)
    .execute(t.state.db())
    .await
    .unwrap();
    // A Sonarr with the wrong key: skipped for the whole refresh.
    add_provider(&t.state, &scope, "sonarr", Some(&radarr_url), "wrong").await;
    sqlx::query("UPDATE metadata_providers SET position = 3 WHERE kind = 'sonarr'")
        .execute(t.state.db())
        .await
        .unwrap();

    let movie = insert_item(
        &t.state,
        lib,
        None,
        "movie:serenity:2005",
        "movie",
        "Serenity",
        Some(2005),
        (None, None),
    )
    .await;

    let result = refresh::refresh_all(&t.state, lib, |_, _| {})
        .await
        .unwrap();
    assert_eq!(result.movies, 1);
    assert_eq!(result.failures.len(), 1, "{:?}", result.failures);
    assert!(
        result.failures[0].starts_with("sonarr: GET "),
        "{:?}",
        result.failures
    );
    assert!(result.failures[0].contains("check the API key"));

    let m = meta(&t.state, movie).await;
    assert_eq!(
        m.air_date.map(|d| d.to_string()).as_deref(),
        Some("2005-09-30")
    );
    assert_eq!(
        m.trailer_url.as_deref(),
        Some("https://www.youtube.com/watch?v=abc")
    );
    let collection = (
        m.collection_id.as_deref(),
        m.collection_name.as_deref(),
        m.rating.map(|r| r.0),
    );
    assert_eq!(collection, (Some("99"), Some("Firefly"), Some(7.8)));
    assert_eq!(m.images.0["poster"], "https://cdn/m.jpg");
    assert_eq!(m.images.0["logo"], "https://fan/en.png");
    assert_eq!(m.sources.0, vec!["radarr", "fanart"]);
    assert_eq!(
        m.ratings.0,
        vec![
            json!({"source": "imdb", "value": 7.8, "votes": 5}),
            json!({"source": "metacritic", "value": 74.0, "votes": null}),
        ]
    );

    let people = crate::metadata::people(&t.state, movie).await.unwrap();
    let names: Vec<_> = people
        .iter()
        .map(|p| (p.name.as_str(), p.kind.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("Nathan Fillion", "actor"),
            ("Gina Torres", "actor"),
            ("Joss Whedon", "director")
        ]
    );
    assert_eq!(
        (people[0].image.as_deref(), people[0].tmdb_id.as_deref()),
        (Some("https://cdn/nf.jpg"), Some("1"))
    );
}

#[tokio::test]
async fn test_provider_reports_a_rejected_key() {
    let radarr = Router::new().route(
        "/api/v3/movie",
        get(|h: HeaderMap| async move { keyed(&h, json!([])) }),
    );
    let url = serve(radarr).await;
    let t = testing::app().await;
    let admin = testing::user(&t.state, "root", "admin").await;
    let scope = Scope::for_user(admin);
    add_provider(&t.state, &scope, "radarr", Some(&url), "secret").await;
    add_provider(&t.state, &scope, "radarr", Some(&url), "nope").await;
    let all = crate::metadata::list_providers(&t.state, &scope)
        .await
        .unwrap();
    let find = |k: &str| -> &MetadataProvider {
        all.iter()
            .find(|p| p.api_key.as_deref() == Some(k))
            .unwrap()
    };
    assert_eq!(crate::metadata::test_provider(find("secret")).await, Ok(()));
    let err = crate::metadata::test_provider(find("nope"))
        .await
        .unwrap_err();
    assert!(err.contains("HTTP 401, check the API key"), "{err}");
}

#[tokio::test]
async fn provider_validation_follows_the_changeset() {
    let t = testing::app().await;
    let admin = testing::user(&t.state, "root", "admin").await;
    let scope = Scope::for_user(admin);
    let bad = |attrs| async {
        match crate::metadata::create_provider(&t.state, &scope, attrs).await {
            Err(crate::metadata::ProviderError::Invalid(e)) => e,
            other => panic!("{other:?}"),
        }
    };
    let e = bad(crate::metadata::ProviderAttrs {
        kind: Some("sonarr".into()),
        name: Some("S".into()),
        url: Some("not a url".into()),
        api_key: Some(" k ".into()),
        enabled: None,
    })
    .await;
    assert_eq!(
        e.get("url"),
        ["must be an http:// or https:// address, without spaces"]
    );
    let e = bad(crate::metadata::ProviderAttrs {
        kind: Some("local".into()),
        name: Some("L".into()),
        ..Default::default()
    })
    .await;
    assert_eq!(e.get("kind"), ["must be Sonarr, Radarr or fanart.tv"]);

    let ok = crate::metadata::create_provider(
        &t.state,
        &scope,
        crate::metadata::ProviderAttrs {
            kind: Some("fanart".into()),
            name: Some("F".into()),
            url: Some("http://ignored".into()),
            api_key: Some(" key ".into()),
            enabled: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        (ok.url, ok.api_key.as_deref(), ok.position),
        (None, Some("key"), 1)
    );

    let local: i64 = sqlx::query_scalar("SELECT id FROM metadata_providers WHERE kind = 'local'")
        .fetch_one(t.state.db())
        .await
        .unwrap();
    assert!(matches!(
        crate::metadata::delete_provider(&t.state, &scope, local).await,
        Err(crate::metadata::ProviderError::LocalProvider)
    ));
    crate::metadata::reorder_providers(&t.state, &scope, &[ok.id, local])
        .await
        .unwrap();
    let order: Vec<i64> = crate::metadata::list_providers(&t.state, &scope)
        .await
        .unwrap()
        .iter()
        .map(|p| p.id)
        .collect();
    assert_eq!(order, vec![ok.id, local]);
    assert!(matches!(
        crate::metadata::reorder_providers(&t.state, &scope, &[local]).await,
        Err(crate::metadata::ProviderError::NotFound)
    ));
}

#[tokio::test]
async fn a_scan_reads_nfo_and_artwork_beside_the_media_and_an_admin_refresh_runs_in_the_background()
{
    let t = testing::app().await;
    let dir = t.dir.path().join("movies");
    let folder = dir.join("Serenity (2005)");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::copy(
        Path::new(MEDIA).join("sample.mkv"),
        folder.join("Serenity (2005).mkv"),
    )
    .unwrap();
    std::fs::write(
        folder.join("movie.nfo"),
        "<movie><title>Serenity</title><plot>Browncoats.</plot><genre>Sci-Fi</genre>\
         <uniqueid type=\"tmdb\">16320</uniqueid></movie>",
    )
    .unwrap();
    std::fs::write(folder.join("poster.jpg"), b"x").unwrap();

    let mut events = t.state.events.subscribe();
    let lib = library(&t.state, &dir, "Movies", "movies", None).await;
    let admin = testing::user(&t.state, "root", "admin").await;
    let scope = Scope::for_user(admin);
    crate::libraries::start_scan(&t.state, &scope, lib)
        .await
        .unwrap();
    wait_for_completed(&mut events, lib).await;

    let id: i64 = sqlx::query_scalar("SELECT id FROM items WHERE library_id = ?")
        .bind(lib)
        .fetch_one(t.state.db())
        .await
        .unwrap();
    let m = meta(&t.state, id).await;
    assert_eq!(m.overview.as_deref(), Some("Browncoats."));
    assert_eq!(m.genres.0, vec!["Sci-Fi"]);
    assert_eq!(m.tmdb_id.as_deref(), Some("16320"));
    assert_eq!(m.sources.0, vec!["Local .nfo files"]);
    assert_eq!(
        m.images.0["poster"].as_str().map(Path::new),
        Some(folder.join("poster.jpg").as_path())
    );

    // The admin's refresh: running, then done.
    let mut events = t.state.events.subscribe();
    crate::metadata::refresh_library(&t.state, &scope, lib)
        .await
        .unwrap();
    let mut seen = vec![];
    while seen.last().map(String::as_str) != Some("done") {
        let e = tokio::time::timeout(std::time::Duration::from_secs(30), events.recv())
            .await
            .unwrap()
            .unwrap();
        if e.topic == "metadata_refreshes" {
            assert_eq!(e.payload["library_id"], lib);
            seen.push(e.payload["status"].as_str().unwrap().to_string());
            if seen.last().unwrap() == "done" {
                assert_eq!(e.payload["result"]["movies"], 1);
            }
        }
    }
    assert_eq!(seen, vec!["running", "done"]);
    assert!(t.state.services.metadata_refresher.running().is_empty());

    assert!(matches!(
        crate::metadata::refresh_library(&t.state, &scope, 9999).await,
        Err(crate::metadata::RefreshError::NotFound)
    ));
}
