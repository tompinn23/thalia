//! The JSON API (priv/openapi.yaml), one file per Phoenix controller. Each file exports
//! `routes()`, with paths relative to `/api/v1` (or `/api` for [`public_routes`]).

use axum::Router;

use crate::state::AppState;

pub mod health;
pub mod system;
pub mod setup;
pub mod libraries;
pub mod library_manage;
pub mod items;
pub mod images;
pub mod watch;
pub mod lists;
pub mod scans;
pub mod settings;
pub mod now_playing;
pub mod me;
pub mod users;
pub mod clients;
pub mod security;
pub mod tasks;
pub mod trickplay;
pub mod segments;
pub mod chapters;
pub mod stream;
pub mod subtitles;
pub mod playback;
pub mod sessions;

/// `/api/health`, `/api/v1/system/info`, `/api/v1/setup`: no credentials.
pub fn public_routes() -> Router<AppState> {
    Router::new()
        .merge(health::public_routes())
        .merge(system::public_routes())
        .merge(setup::public_routes())
}

/// `/api/v1`, behind `web::auth::api_pipeline`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .merge(system::routes())
        .merge(libraries::routes())
        .merge(library_manage::routes())
        .merge(items::routes())
        .merge(images::routes())
        .merge(watch::routes())
        .merge(lists::routes())
        .merge(scans::routes())
        .merge(settings::routes())
        .merge(now_playing::routes())
        .merge(me::routes())
        .merge(users::routes())
        .merge(clients::routes())
        .merge(security::routes())
        .merge(tasks::routes())
        .merge(trickplay::routes())
        .merge(segments::routes())
        .merge(chapters::routes())
        .merge(stream::routes())
        .merge(subtitles::routes())
        .merge(playback::routes())
        .merge(sessions::routes())
}
