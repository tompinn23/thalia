//! The JSON API (docs/openapi.yaml), one file per Phoenix controller. Each file exports
//! `routes()`, with paths relative to `/api/v1` (or `/api` for [`public_routes`]).

use axum::Router;

use crate::state::AppState;

pub mod chapters;
pub mod clients;
pub mod health;
pub mod hooks;
pub mod images;
pub mod items;
pub mod libraries;
pub mod library_health;
pub mod library_manage;
pub mod lists;
pub mod logs;
pub mod me;
pub mod metadata;
pub mod now_playing;
pub mod playback;
pub mod scans;
pub mod security;
pub mod segments;
pub mod sessions;
pub mod settings;
pub mod setup;
pub mod stream;
pub mod subtitles;
pub mod system;
pub mod tasks;
pub mod trickplay;
pub mod users;
pub mod watch;

/// `/api/health`, `/api/v1/system/info`, `/api/v1/setup` and `/api/hooks/arr`: no token or
/// cookie.
pub fn public_routes() -> Router<AppState> {
    Router::new()
        .merge(health::public_routes())
        .merge(system::public_routes())
        .merge(setup::public_routes())
        .merge(hooks::public_routes())
}

/// `/api/v1`, behind `web::auth::api_pipeline`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .merge(system::routes())
        .merge(libraries::routes())
        .merge(library_manage::routes())
        .merge(library_health::routes())
        .merge(logs::routes())
        .merge(metadata::routes())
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
