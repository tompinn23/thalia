//! Browsing, watch state and search.

use super::*;
use crate::testing;
use crate::testing::fixtures::{item_id, library_fixture};

struct Setup {
    t: testing::TestApp,
    library: models::Library,
    scope: Scope,
}

async fn setup() -> Setup {
    let t = testing::app().await;
    let library = library_fixture(
        &t.state,
        "shows",
        "E:/TV",
        &[
            "Firefly/Season 01/Firefly - S01E01 - Serenity.mkv",
            "Firefly/Season 01/Firefly - S01E02 - The Train Job.mkv",
            "Firefly/Season 02/Firefly - S02E01 - Bushwhacked.mkv",
            "Firefly/Specials/Firefly - S00E01 - Gag Reel.mkv",
            "Lost/Season 01/Lost - S01E01 - Pilot.mkv",
        ],
        1_500_000,
    )
    .await;
    let user = testing::user(&t.state, "viewer", "user").await;
    Setup {
        t,
        library,
        scope: Scope::for_user(user),
    }
}

impl Setup {
    async fn episode(&self, title: &str) -> Item {
        let id = item_id(&self.t.state, "episode", title).await;
        get_item(&self.t.state, &self.scope, id)
            .await
            .unwrap()
            .unwrap()
    }
}

fn titles(items: &[Item]) -> Vec<&str> {
    items.iter().map(|i| i.title.as_str()).collect()
}

#[tokio::test]
async fn browsing_a_library_counts_each_shows_seasons_and_episodes() {
    let s = setup().await;
    let page = list_library_items(&s.t.state, &s.scope, s.library.id, &ListOptions::default())
        .await
        .unwrap();
    assert_eq!(titles(&page.items), ["Firefly", "Lost"]);
    let firefly = &page.items[0];
    assert_eq!(firefly.child_count, 3);
    assert_eq!(firefly.episode_count, Some(4));
    assert!(firefly.content_updated_at.is_some());
    assert_eq!(page.items[1].child_count, 1);
    assert_eq!(page.items[1].episode_count, Some(1));
    assert_eq!(page.total, 2);
    assert_eq!(firefly.watch.as_ref().unwrap().unplayed_count, Some(4));
}

#[tokio::test]
async fn watching_a_show_moves_what_plays_next_and_whats_watched() {
    let s = setup().await;
    let state = &s.t.state;
    let scope = &s.scope;
    let firefly = item_id(state, "show", "Firefly").await;

    let page = get_show_page(state, scope, firefly, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(titles(&page.seasons), ["Season 1", "Season 2", "Specials"]);
    assert_eq!(page.up_next.unwrap().episode.title, "Serenity");
    assert_eq!(titles(&page.episodes), ["Serenity", "The Train Job"]);

    let serenity = s.episode("Serenity").await;
    let played = set_watched(state, scope, serenity.id, true).await.unwrap();
    let w = played.watch.unwrap();
    assert!(w.played);
    assert_eq!(w.play_count, 1);
    let page = get_show_page(state, scope, firefly, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(page.up_next.unwrap().episode.title, "The Train Job");

    let train_job = s.episode("The Train Job").await;
    let partway = report_progress(state, scope, train_job.id, 300_000)
        .await
        .unwrap();
    let w = partway.watch.unwrap();
    assert_eq!((w.position_ms, w.played), (300_000, false));

    let dash = dashboard(state, scope).await.unwrap();
    assert_eq!(dash.continue_watching.len(), 1);
    assert_eq!(dash.continue_watching[0].item.title, "The Train Job");
    assert_eq!(
        dash.continue_watching[0].show.as_ref().unwrap().title,
        "Firefly"
    );

    let finished = report_progress(state, scope, train_job.id, 1_400_000)
        .await
        .unwrap();
    let w = finished.watch.unwrap();
    assert_eq!((w.position_ms, w.played, w.play_count), (0, true, 1));

    let (season_one,): (i64,) = sqlx::query_as(
        "SELECT id FROM items WHERE type = 'season' AND parent_id = ? AND season_number = 1",
    )
    .bind(firefly)
    .fetch_one(state.db())
    .await
    .unwrap();
    set_watched(state, scope, season_one, true).await.unwrap();
    let bushwhacked = s.episode("Bushwhacked").await;
    set_watched(state, scope, bushwhacked.id, true)
        .await
        .unwrap();
    // Specials count too: a show is watched when every episode is.
    let gag_reel = s.episode("Gag Reel").await;
    set_watched(state, scope, gag_reel.id, true).await.unwrap();

    let watched = ListOptions {
        watch: WatchFilter::Watched,
        ..Default::default()
    };
    let page = list_library_items(state, scope, s.library.id, &watched)
        .await
        .unwrap();
    assert_eq!(titles(&page.items), ["Firefly"]);
    let unwatched = ListOptions {
        watch: WatchFilter::Unwatched,
        ..Default::default()
    };
    let page = list_library_items(state, scope, s.library.id, &unwatched)
        .await
        .unwrap();
    assert_eq!(titles(&page.items), ["Lost"]);

    let unplayed = set_watched(state, scope, firefly, false).await.unwrap();
    assert_eq!(unplayed.watch.unwrap().unplayed_count, Some(4));
}

#[tokio::test]
async fn a_next_up_episode_opened_and_left_within_a_minute_stays_next_up() {
    let s = setup().await;
    let state = &s.t.state;
    let scope = &s.scope;
    let firefly = item_id(state, "show", "Firefly").await;
    let serenity = s.episode("Serenity").await;
    set_watched(state, scope, serenity.id, true).await.unwrap();
    let train_job = s.episode("The Train Job").await;
    report_progress(state, scope, train_job.id, 20_000)
        .await
        .unwrap();

    let dash = dashboard(state, scope).await.unwrap();
    assert_eq!(dash.continue_watching.len(), 1);
    assert_eq!(dash.continue_watching[0].item.title, "The Train Job");
    let page = continue_watching(
        state,
        scope,
        Page {
            limit: 100,
            offset: 0,
        },
    )
    .await
    .unwrap();
    assert_eq!(titles(&page.items), ["The Train Job"]);
    let show = get_show_page(state, scope, firefly, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(show.up_next.unwrap().episode.title, "The Train Job");
}

#[tokio::test]
async fn each_user_has_their_own_progress() {
    let s = setup().await;
    let pilot = s.episode("Pilot").await;
    set_watched(&s.t.state, &s.scope, pilot.id, true)
        .await
        .unwrap();
    let other = Scope::for_user(testing::user(&s.t.state, "other", "user").await);
    let info = get_watch_info(&s.t.state, &other, pilot.id)
        .await
        .unwrap()
        .unwrap();
    assert!(!info.item.watch.unwrap().played);
}

#[tokio::test]
async fn watch_info_has_the_episodes_season_show_and_files() {
    let s = setup().await;
    let serenity = s.episode("Serenity").await;
    let info = get_watch_info(&s.t.state, &s.scope, serenity.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(info.season.unwrap().title, "Season 1");
    assert_eq!(info.show.unwrap().title, "Firefly");
    assert_eq!(info.files.len(), 1);
    assert_eq!(
        info.files[0].path,
        "E:/TV/Firefly/Season 01/Firefly - S01E01 - Serenity.mkv"
    );
    assert_eq!(info.item.duration_ms, Some(1_500_000));
}

#[tokio::test]
async fn the_next_episode_crosses_into_the_next_numbered_season() {
    let s = setup().await;
    let state = &s.t.state;
    let next = |title: &'static str| {
        let s = &s;
        async move {
            let ep = s.episode(title).await;
            next_episode(state, &s.scope, &ep)
                .await
                .unwrap()
                .map(|i| i.title)
        }
    };
    assert_eq!(next("Serenity").await.as_deref(), Some("The Train Job"));
    assert_eq!(next("The Train Job").await.as_deref(), Some("Bushwhacked"));
    assert_eq!(next("Bushwhacked").await, None);
}

#[tokio::test]
async fn search_matches_titles_anywhere_ignoring_case() {
    let s = setup().await;
    let page = Page {
        limit: 100,
        offset: 0,
    };
    let found = search(&s.t.state, &s.scope, "FLY", page).await.unwrap();
    assert_eq!(titles(&found.items), ["Firefly"]);
    let none = search(&s.t.state, &s.scope, "100%", page).await.unwrap();
    assert!(none.items.is_empty());
}

#[tokio::test]
async fn shows_and_seasons_cant_report_progress() {
    let s = setup().await;
    let lost = item_id(&s.t.state, "show", "Lost").await;
    let err = report_progress(&s.t.state, &s.scope, lost, 1000)
        .await
        .unwrap_err();
    assert_eq!(err.title, ApiError::not_playable().title);
    let err = report_progress(&s.t.state, &s.scope, -1, 1000)
        .await
        .unwrap_err();
    assert_eq!(err.status, axum::http::StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn sidecars_are_numbered_after_the_files_streams() {
    let s = setup().await;
    let state = &s.t.state;
    let serenity = s.episode("Serenity").await;
    let file_id = files_for_item(state.db(), serenity.id).await.unwrap()[0].id;
    let streams = vec![
        MediaStream {
            stream_index: 0,
            stream_type: StreamType::Video,
            codec: Some("h264".into()),
            ..Default::default()
        },
        MediaStream {
            stream_index: 1,
            stream_type: StreamType::Audio,
            codec: Some("aac".into()),
            ..Default::default()
        },
    ];
    sqlx::query("UPDATE media_files SET streams = ? WHERE id = ?")
        .bind(streams_json(&streams))
        .bind(file_id)
        .execute(state.db())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO subtitle_files (file_id, path, size_bytes, mtime, codec, language, \"default\", forced) \
         VALUES (?, 'E:/TV/Firefly/Season 01/Serenity.en.srt', 1, ?, 'subrip', 'eng', 0, 0)",
    )
    .bind(file_id)
    .bind(Ts::now())
    .execute(state.db())
    .await
    .unwrap();

    let files = list_files(state, &s.scope, serenity.id).await.unwrap();
    let sub = &files[0].streams[2];
    assert_eq!(sub.stream_index, 2);
    assert!(sub.external);
    assert_eq!(sub.stream_type, StreamType::Subtitle);
    let source = subtitle_source(state, &s.scope, file_id, 2).await.unwrap();
    assert!(source.sidecar.is_some());
    assert!(subtitle_source(state, &s.scope, file_id, 1).await.is_err());

    // The JSON column keeps Ecto's field names.
    save_stream(state.db(), file_id, 0, |s| s.width = Some(1920))
        .await
        .unwrap();
    let (raw,): (String,) = sqlx::query_as("SELECT streams FROM media_files WHERE id = ?")
        .bind(file_id)
        .fetch_one(state.db())
        .await
        .unwrap();
    let raw: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(raw[0]["type"], "video");
    assert_eq!(raw[0]["width"], 1920);
    assert_eq!(raw[0]["attached_pic"], false);
    assert!(raw[0]["dynamic_range"].is_null());
}
