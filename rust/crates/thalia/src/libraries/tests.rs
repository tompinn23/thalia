//! Library management and scan queueing.

use super::*;
use serde_json::json;

use crate::testing;

async fn setup() -> (testing::TestApp, Library) {
    let t = testing::app().await;
    let dir = t.dir.path().join("TV");
    std::fs::create_dir_all(&dir).unwrap();
    let library = t
        .state
        .libraries
        .create_library(NewLibrary {
            name: "TV".into(),
            library_type: LibraryType::Shows,
            roots: vec![dir.to_string_lossy().into_owned()],
            naming: None,
            scan_interval_minutes: None,
            auto_trickplay: false,
        })
        .await
        .unwrap();
    (t, library)
}

#[tokio::test]
async fn naming_templates_are_checked_and_can_be_cleared() {
    let (t, library) = setup().await;
    let naming = LibraryNaming {
        season_folder: Some("Season {season:00}".into()),
        ..Default::default()
    };
    let named = t
        .state
        .libraries
        .update_naming(library.id, naming.clone())
        .await
        .unwrap();
    assert_eq!(
        named.naming.unwrap().season_folder.as_deref(),
        Some("Season {season:00}")
    );
    let bad = LibraryNaming {
        season_folder: Some("Season".into()),
        ..naming
    };
    let err = t
        .state
        .libraries
        .update_naming(library.id, bad)
        .await
        .unwrap_err();
    assert!(matches!(&err, LibraryError::Invalid(e) if e.has("season_folder")));
    let cleared = t
        .state
        .libraries
        .update_naming(library.id, LibraryNaming::default())
        .await
        .unwrap();
    assert_eq!(cleared.naming, Some(LibraryNaming::default()));
}

#[tokio::test]
async fn automation_is_replaced_as_a_whole() {
    let (t, library) = setup().await;
    let settings = |minutes, auto_trickplay| LibrarySettings {
        scan_interval_minutes: minutes,
        auto_trickplay,
    };
    let lib = t
        .state
        .libraries
        .update_automation(library.id, settings(Some(60), true))
        .await
        .unwrap();
    assert_eq!(
        (lib.scan_interval_minutes, lib.auto_trickplay),
        (Some(60), true)
    );
    let lib = t
        .state
        .libraries
        .update_automation(library.id, settings(None, false))
        .await
        .unwrap();
    assert_eq!(lib.scan_interval_minutes, None);
    let err = t
        .state
        .libraries
        .update_automation(library.id, settings(Some(1), false))
        .await
        .unwrap_err();
    assert!(matches!(&err, LibraryError::Invalid(e) if e.has("scan_interval_minutes")));
    let err = t
        .state
        .libraries
        .update_automation(-1, settings(None, false))
        .await
        .unwrap_err();
    assert!(matches!(err, LibraryError::NotFound));
}

#[tokio::test]
async fn a_library_scans_once_at_a_time() {
    let (t, library) = setup().await;
    let mut events = t.state.events.subscribe();
    let scan = start_scan(&t.state, library.id).await.unwrap();
    assert_eq!(scan.status, "queued");
    let event = events.recv().await.unwrap();
    assert_eq!(
        (event.topic.as_str(), event.name.as_str()),
        ("scans", "scan")
    );
    assert_eq!(event.payload["id"], scan.id);

    let err = ApiError::from(start_scan(&t.state, library.id).await.unwrap_err());
    assert_eq!(err.status, axum::http::StatusCode::CONFLICT);
    assert_eq!(err.details["scanId"], scan.id.to_string());

    assert_eq!(list_active_scans(&t.state).await.unwrap().len(), 1);
    sqlx::query("UPDATE scans SET status = 'completed' WHERE id = ?")
        .bind(scan.id)
        .execute(t.state.db())
        .await
        .unwrap();
    let again = start_scan(&t.state, library.id).await.unwrap();
    let listed = list_scans(&t.state, library.id).await.unwrap();
    assert_eq!(
        listed.iter().map(|s| s.id).collect::<Vec<_>>(),
        [again.id, scan.id]
    );
}

#[tokio::test]
async fn folders_may_not_overlap_and_a_library_keeps_one() {
    let (t, library) = setup().await;
    let inside = t.dir.path().join("TV/Inside");
    std::fs::create_dir_all(&inside).unwrap();
    let err = t
        .state
        .libraries
        .add_root(library.id, &inside.to_string_lossy())
        .await
        .unwrap_err();
    assert!(matches!(err, LibraryError::Overlap(_)));
    let err = t
        .state
        .libraries
        .add_root(library.id, "/no/such/folder")
        .await
        .unwrap_err();
    assert!(matches!(&err, LibraryError::Invalid(e) if e.has("path")));

    let more = t.dir.path().join("More");
    std::fs::create_dir_all(&more).unwrap();
    let lib = t
        .state
        .libraries
        .add_root(library.id, &more.to_string_lossy())
        .await
        .unwrap();
    assert_eq!(lib.roots.len(), 2);
    let lib = t
        .state
        .libraries
        .remove_root(library.id, lib.roots[1].id)
        .await
        .unwrap();
    let err = t
        .state
        .libraries
        .remove_root(library.id, lib.roots[0].id)
        .await
        .unwrap_err();
    assert!(matches!(err, LibraryError::LastRoot));

    let lib = t
        .state
        .libraries
        .rename_library(library.id, "Shows")
        .await
        .unwrap();
    assert_eq!(lib.name, "Shows");
    t.state.libraries.delete_library(library.id).await.unwrap();
    assert!(
        t.state
            .media
            .load_library(library.id)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn the_api_checks_what_a_new_library_is_made_of() {
    use axum::http::StatusCode;

    let (t, library) = setup().await;
    let admin = testing::user(&t.state, "boss", "admin").await;
    let user = testing::user(&t.state, "viewer", "user").await;
    let dir = t.dir.path().join("Movies");
    std::fs::create_dir_all(&dir).unwrap();
    let new = |body| t.post(&admin, "/api/v1/libraries", body);

    // Wrong shapes and unknown types never reach the checks.
    for body in [
        json!({"name": "M", "type": "music", "roots": []}),
        json!({"name": "M", "type": "movies"}),
        json!({"name": 1, "type": "movies", "roots": []}),
    ] {
        assert_eq!(new(body).await.status, StatusCode::BAD_REQUEST);
    }
    let res = new(json!({
        "name": " ", "type": "movies", "roots": ["/no/such/folder"], "scanIntervalMinutes": 1,
        "naming": {"episode": "Episode"},
    }))
    .await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
    let details = &res.json()["details"];
    for field in ["name", "roots", "scan_interval_minutes", "naming.episode"] {
        assert!(details[field].is_array(), "{field}: {details}");
    }

    // A folder inside another library's is a conflict, not a validation error.
    let inside = t.dir.path().join("TV");
    let res = new(json!({"name": "M", "type": "movies", "roots": [inside]})).await;
    assert_eq!(res.status, StatusCode::CONFLICT);

    let res = new(json!({"name": "M", "type": "movies", "roots": [dir]})).await;
    assert_eq!(res.status, StatusCode::CREATED);
    assert_eq!(res.json()["type"], "movies");

    let res = t
        .post(
            &user,
            "/api/v1/libraries",
            json!({"name": "M", "type": "movies", "roots": []}),
        )
        .await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);
    let res = t
        .put(
            &admin,
            &format!("/api/v1/libraries/{}/settings", library.id),
            json!({"scanIntervalMinutes": "soon"}),
        )
        .await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
}
