//! test/thalia_web/controllers/image_controller_test.exs, through the API's routes.

use axum::http::{Method, StatusCode};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::types::Json;

use crate::db::Ts;
use crate::state::AppState;
use crate::testing::fixtures::{item_id, library_fixture};
use crate::testing::{self, TestApp, TestResponse, send};

const URL: &str = "https://artworks.example/posters/78874-1.jpg";

fn images_dir() -> std::path::PathBuf {
    std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../test/support/fixtures/images"
    ))
    .to_path_buf()
}

struct Fixture {
    t: TestApp,
    item_id: i64,
    original: Vec<u8>,
    user: crate::db::models::User,
}

/// Where a downloaded image is kept: named after its URL's hash.
fn cached_path(t: &TestApp, url: &str) -> std::path::PathBuf {
    let hash: String = Sha256::digest(url.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    t.state
        .config
        .data_dir()
        .join("metadata-images")
        .join(format!("{hash}.jpg"))
}

async fn fixture() -> Fixture {
    let t = testing::app().await;
    let user = testing::user(&t.state, "viewer", "user").await;
    library_fixture(
        &t.state,
        "shows",
        "/tv",
        &["Firefly/Season 01/Firefly - S01E01 - Serenity.mkv"],
        1000,
    )
    .await;
    let item_id = item_id(&t.state, "show", "Firefly").await;
    set_images(&t.state, item_id, json!({"poster": URL})).await;

    // As if it was downloaded before.
    let path = cached_path(&t, URL);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::copy(images_dir().join("680x1000.jpg"), &path).unwrap();
    let original = std::fs::read(&path).unwrap();
    Fixture {
        t,
        item_id,
        original,
        user,
    }
}

async fn set_images(state: &AppState, item_id: i64, images: serde_json::Value) {
    sqlx::query(
        "INSERT INTO item_metadata (item_id, images, fetched_at) VALUES (?, ?, ?) \
         ON CONFLICT(item_id) DO UPDATE SET images = excluded.images",
    )
    .bind(item_id)
    .bind(Json(images))
    .bind(Ts::now())
    .execute(state.db())
    .await
    .unwrap();
}

fn etag(res: &TestResponse) -> String {
    res.header("etag").to_string()
}

#[tokio::test]
async fn sends_the_kept_image_as_it_is_or_scaled() {
    let f = fixture().await;
    let base = format!("/api/v1/items/{}/images/poster", f.item_id);

    let original = f.t.get(&f.user, &base).await;
    assert_eq!(original.status, StatusCode::OK);
    assert_eq!(original.body.as_ref(), f.original.as_slice());
    assert_eq!(original.header("content-type"), "image/jpeg");
    assert_eq!(original.header("cache-control"), "private, max-age=86400");

    let scaled = f.t.get(&f.user, &format!("{base}?maxWidth=160")).await;
    assert_eq!(scaled.status, StatusCode::OK);
    assert_eq!(scaled.header("content-type"), "image/jpeg");
    assert!(scaled.body.len() < f.original.len());
    assert_ne!(etag(&scaled), etag(&original));
    assert!(etag(&scaled).ends_with("-160\""));

    let height = f.t.get(&f.user, &format!("{base}?maxHeight=100")).await;
    assert!(etag(&height).ends_with("-h100\""));
}

#[tokio::test]
async fn rejects_bounds_outside_one_to_4096() {
    let f = fixture().await;
    let base = format!("/api/v1/items/{}/images/poster", f.item_id);
    for query in [
        "maxWidth=0",
        "maxWidth=4097",
        "maxWidth=abc",
        "maxHeight=0",
        "maxHeight=1.5",
    ] {
        let res = f.t.get(&f.user, &format!("{base}?{query}")).await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST, "{query}");
    }
    let res = f.t.get(&f.user, &format!("{base}?maxWidth=0")).await;
    assert_eq!(
        res.json()["title"],
        "maxWidth must be a whole number from 1 to 4096"
    );
}

#[tokio::test]
async fn answers_304_for_the_etag_the_client_has() {
    let f = fixture().await;
    let path = format!("/api/v1/items/{}/images/poster?maxWidth=160", f.item_id);
    let tag = etag(&f.t.get(&f.user, &path).await);
    let conditional = async |tag: &str| {
        send(
            &f.t.state,
            Method::GET,
            &path,
            Some(&f.user),
            &[("if-none-match", tag)],
            None,
        )
        .await
    };

    let again = conditional(&tag).await;
    assert_eq!(again.status, StatusCode::NOT_MODIFIED);
    assert!(again.body.is_empty());
    assert_eq!(conditional("\"nope\"").await.status, StatusCode::OK);
}

#[tokio::test]
async fn sends_a_local_image_file_and_404s_once_its_gone() {
    let f = fixture().await;
    let banner = f.t.dir.path().join("banner.png");
    std::fs::copy(images_dir().join("100x50.png"), &banner).unwrap();
    let images = json!({"poster": URL, "banner": banner.to_str().unwrap()});
    set_images(&f.t.state, f.item_id, images).await;

    let path = format!("/api/v1/items/{}/images/banner", f.item_id);
    let original = f.t.get(&f.user, &path).await;
    assert_eq!(original.status, StatusCode::OK);
    assert_eq!(
        original.body.as_ref(),
        std::fs::read(&banner).unwrap().as_slice()
    );
    assert_eq!(original.header("content-type"), "image/png");

    let scaled = f.t.get(&f.user, &format!("{path}?maxWidth=40")).await;
    assert_eq!(scaled.status, StatusCode::OK);
    assert_eq!(scaled.header("content-type"), "image/png");
    assert_ne!(
        scaled.body.as_ref(),
        std::fs::read(&banner).unwrap().as_slice()
    );

    std::fs::remove_file(&banner).unwrap();
    assert_eq!(f.t.get(&f.user, &path).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn is_404_for_a_kind_the_item_has_no_image_of_or_a_missing_item() {
    let f = fixture().await;
    let item = f.item_id;
    for path in [
        format!("/api/v1/items/{item}/images/backdrop"),
        format!("/api/v1/items/{item}/images/nonsense"),
        "/api/v1/items/9999/images/poster".to_string(),
        "/api/v1/items/abc/images/poster".to_string(),
    ] {
        assert_eq!(
            f.t.get(&f.user, &path).await.status,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
}

#[tokio::test]
async fn a_people_headshot_comes_from_its_url() {
    let f = fixture().await;
    let url = "https://artworks.example/people/1.jpg";
    sqlx::query("UPDATE item_metadata SET people = ? WHERE item_id = ?")
        .bind(Json(json!([
            {"name": "Nathan Fillion", "kind": "actor", "role": "Mal", "image": url},
            {"name": "No Photo", "kind": "actor", "role": null, "image": null},
        ])))
        .bind(f.item_id)
        .execute(f.t.state.db())
        .await
        .unwrap();
    std::fs::copy(images_dir().join("800x400.jpg"), cached_path(&f.t, url)).unwrap();

    let ok =
        f.t.get(
            &f.user,
            &format!("/api/v1/items/{}/people/0/image", f.item_id),
        )
        .await;
    assert_eq!(ok.status, StatusCode::OK);
    assert_eq!(ok.header("content-type"), "image/jpeg");

    for (index, status) in [
        ("1", StatusCode::NOT_FOUND),
        ("7", StatusCode::NOT_FOUND),
        ("-1", StatusCode::BAD_REQUEST),
        ("x", StatusCode::BAD_REQUEST),
    ] {
        let res =
            f.t.get(
                &f.user,
                &format!("/api/v1/items/{}/people/{index}/image", f.item_id),
            )
            .await;
        assert_eq!(res.status, status, "index {index}");
    }
}

#[tokio::test]
async fn needs_a_signed_in_user() {
    let f = fixture().await;
    let path = format!("/api/v1/items/{}/images/poster", f.item_id);
    let res = testing::request(&f.t.state, Method::GET, &path, None, None).await;
    assert_eq!(res.status, StatusCode::UNAUTHORIZED);
}
