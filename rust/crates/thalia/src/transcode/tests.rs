use super::*;

#[tokio::test]
async fn sweep_deletes_what_a_stopped_server_left() {
    let app = crate::testing::app().await;
    let dir = transcodes_dir(&app.state);
    std::fs::create_dir_all(dir.join("old-session")).unwrap();
    std::fs::write(dir.join("old-session/0.m4s"), b"x").unwrap();
    std::fs::write(dir.join("stray"), b"x").unwrap();
    sweep(&app.state).await;
    assert!(dir.is_dir());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    // Nothing there at all is fine too.
    std::fs::remove_dir(&dir).unwrap();
    sweep(&app.state).await;
}

#[tokio::test]
async fn no_session_for_an_unknown_id() {
    let app = crate::testing::app().await;
    let user = crate::testing::user(&app.state, "u", "user").await;
    let scope = Scope::for_user(user);
    assert!(get_session(&app.state, &scope, "nope").is_none());
    assert!(close_session(&app.state, &scope, "nope").await.is_none());
    assert!(app.state.services.transcode.is_empty());
}
