//! test/thalia/libraries_test.exs, and scans queued as Thalia.Scanner queued them.

use super::*;
use crate::testing;

async fn setup() -> (testing::TestApp, Library, Scope) {
    let t = testing::app().await;
    let dir = t.dir.path().join("TV");
    std::fs::create_dir_all(&dir).unwrap();
    let admin = testing::user(&t.state, "admin", "admin").await;
    let scope = Scope::for_user(admin);
    let library = create_library(
        &t.state,
        &scope,
        NewLibrary {
            name: Some("TV".into()),
            library_type: Some("shows".into()),
            roots: vec![dir.to_string_lossy().into_owned()],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    (t, library, scope)
}

#[tokio::test]
async fn naming_templates_are_checked_and_can_be_cleared() {
    let (t, library, scope) = setup().await;
    let naming = LibraryNaming {
        season_folder: Some("Season {season:00}".into()),
        ..Default::default()
    };
    let named = update_naming(&t.state, &scope, library.id, Some(naming.clone()))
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
    let err = update_naming(&t.state, &scope, library.id, Some(bad))
        .await
        .unwrap_err();
    assert_eq!(err.status, axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(
        err.details["naming"]["season_folder"],
        json!(["missing season from template"])
    );
    let cleared = update_naming(&t.state, &scope, library.id, None)
        .await
        .unwrap();
    assert_eq!(cleared.naming, None);
}

#[tokio::test]
async fn automation_is_replaced_as_a_whole() {
    let (t, library, scope) = setup().await;
    let lib = update_automation(&t.state, &scope, library.id, Some(60), Some(true))
        .await
        .unwrap();
    assert_eq!(
        (lib.scan_interval_minutes, lib.auto_trickplay),
        (Some(60), true)
    );
    let lib = update_automation(&t.state, &scope, library.id, None, Some(false))
        .await
        .unwrap();
    assert_eq!(lib.scan_interval_minutes, None);
    let err = update_automation(&t.state, &scope, library.id, Some(1), Some(false))
        .await
        .unwrap_err();
    assert_eq!(
        err.details["scan_interval_minutes"],
        json!(["must be greater than or equal to 5"])
    );
    let err = update_automation(&t.state, &scope, -1, None, Some(false))
        .await
        .unwrap_err();
    assert_eq!(err.status, axum::http::StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_library_scans_once_at_a_time() {
    let (t, library, scope) = setup().await;
    let mut events = t.state.events.subscribe();
    let scan = start_scan(&t.state, &scope, library.id).await.unwrap();
    assert_eq!(scan.status, "queued");
    let event = events.recv().await.unwrap();
    assert_eq!(
        (event.topic.as_str(), event.name.as_str()),
        ("scans", "scan")
    );
    assert_eq!(event.payload["id"], scan.id);

    let err = start_scan(&t.state, &scope, library.id).await.unwrap_err();
    assert_eq!(err.status, axum::http::StatusCode::CONFLICT);
    assert_eq!(err.details["scanId"], scan.id.to_string());

    assert_eq!(list_active_scans(&t.state, &scope).await.unwrap().len(), 1);
    sqlx::query("UPDATE scans SET status = 'completed' WHERE id = ?")
        .bind(scan.id)
        .execute(t.state.db())
        .await
        .unwrap();
    let again = start_scan(&t.state, &scope, library.id).await.unwrap();
    let listed = list_scans(&t.state, &scope, library.id).await.unwrap();
    assert_eq!(
        listed.iter().map(|s| s.id).collect::<Vec<_>>(),
        [again.id, scan.id]
    );
}

#[tokio::test]
async fn folders_may_not_overlap_and_a_library_keeps_one() {
    let (t, library, scope) = setup().await;
    let inside = t.dir.path().join("TV/Inside");
    std::fs::create_dir_all(&inside).unwrap();
    let err = add_root(&t.state, &scope, library.id, &inside.to_string_lossy())
        .await
        .unwrap_err();
    assert_eq!(err.status, axum::http::StatusCode::CONFLICT);
    let err = add_root(&t.state, &scope, library.id, "/no/such/folder")
        .await
        .unwrap_err();
    assert_eq!(err.details["path"], json!(["doesn't exist"]));

    let more = t.dir.path().join("More");
    std::fs::create_dir_all(&more).unwrap();
    let lib = add_root(&t.state, &scope, library.id, &more.to_string_lossy())
        .await
        .unwrap();
    assert_eq!(lib.roots.len(), 2);
    let lib = remove_root(&t.state, &scope, library.id, lib.roots[1].id)
        .await
        .unwrap();
    let err = remove_root(&t.state, &scope, library.id, lib.roots[0].id)
        .await
        .unwrap_err();
    assert_eq!(err.title, ApiError::last_root().title);

    let lib = rename_library(&t.state, &scope, library.id, Some("Shows".into()))
        .await
        .unwrap();
    assert_eq!(lib.name, "Shows");
    delete_library(&t.state, &scope, library.id).await.unwrap();
    assert!(
        media::load_library(t.state.db(), library.id)
            .await
            .unwrap()
            .is_none()
    );
}
