use super::*;
use crate::config::SharedSettings;
use crate::probe::Probe;

async fn transcoder(dir: &Path) -> Transcoder {
    let db = crate::db::connect_memory().await.unwrap();
    let ffmpeg = Ffmpeg::new("ffmpeg", 0);
    Transcoder::new(
        ffmpeg.clone(),
        Keyframes::new(db, Probe::new()),
        Capabilities::new(ffmpeg, SharedSettings::default()),
        dir.join("transcodes"),
    )
}

#[tokio::test]
async fn sweep_deletes_what_a_stopped_server_left() {
    let tmp = tempfile::tempdir().unwrap();
    let transcoder = transcoder(tmp.path()).await;
    let dir = transcoder.dir().to_path_buf();
    std::fs::create_dir_all(dir.join("old-session")).unwrap();
    std::fs::write(dir.join("old-session/0.m4s"), b"x").unwrap();
    std::fs::write(dir.join("stray"), b"x").unwrap();
    transcoder.sweep().await;
    assert!(dir.is_dir());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    // Nothing there at all is fine too.
    std::fs::remove_dir(&dir).unwrap();
    transcoder.sweep().await;
}

#[tokio::test]
async fn no_session_for_an_unknown_id() {
    let tmp = tempfile::tempdir().unwrap();
    let transcoder = transcoder(tmp.path()).await;
    let state = crate::testing::app().await.state;
    let user = crate::testing::user(&state, "u", "user").await;
    let scope = Scope::for_user(user);
    assert!(transcoder.get_session(&scope, "nope").is_none());
    assert!(transcoder.close_session(&scope, "nope").await.is_none());
    assert!(transcoder.is_empty());
}
