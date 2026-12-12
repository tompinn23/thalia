//! calliope's web UI: LiveViews (lv, speaking Phoenix LiveView's protocol) over the same
//! services as the API, ported from the Elixir server's. [`view`] is what each page
//! implements, [`pages`] the pages; sign-in, setup and the other plain forms are
//! [`crate::web::pages`].
//!
//! There is no downloads page: the server makes no downloads.

mod actions;
mod assets;
mod components;
mod helpers;
mod images;
mod media;
mod pages;
mod session;
mod shell;
mod view;

use axum::{Router, middleware};
use lv::LiveRoutes;

use crate::state::AppState;
use crate::web::pages::secure_browser_headers;
use pages::admin::{
    apps, health, libraries, logs, metadata, playback, security, server, tasks, users,
};
use pages::{account, home, library, lists, movie, search, show, watch};
use session::WebSession;
use view::Live;

/// The session [`session::guard`] left for lv.
fn web_session(parts: &axum::http::request::Parts) -> WebSession {
    parts
        .extensions
        .get::<WebSession>()
        .expect("every LiveView page goes through session::guard")
        .clone()
}

fn live_pages(state: AppState) -> Router {
    // The socket also accepts the page's own host, so this only matters behind a proxy.
    let issuer = state.config.issuer();
    let host = issuer.split("://").nth(1).unwrap_or(&issuer);
    let config = lv::Config::new(
        state.config.secret_key_base.as_bytes(),
        [host.trim_end_matches('/')],
    )
    .expect("SECRET_KEY_BASE is at least 32 bytes");

    let routes = LiveRoutes::with_session(config, state.clone(), web_session)
        .layout(shell::root)
        .live::<Live<home::Home>>("/")
        .live::<Live<search::Search>>("/search")
        .live::<Live<library::LibraryPage>>("/libraries/{id}")
        .live::<Live<movie::Movie>>("/movies/{id}")
        .live::<Live<show::Show>>("/shows/{id}")
        .live::<Live<watch::Play>>("/play/{id}")
        .live::<Live<watch::Watch>>("/watch/{id}")
        .live::<Live<lists::Index<lists::Collections>>>("/collections")
        .live::<Live<lists::Show<lists::Collections>>>("/collections/{id}")
        .live::<Live<lists::Index<lists::Playlists>>>("/playlists")
        .live::<Live<lists::Show<lists::Playlists>>>("/playlists/{id}")
        .live::<Live<account::Profile>>("/account")
        .live::<Live<account::Playback>>("/account/playback")
        .live::<Live<account::Devices>>("/account/devices")
        .live::<Live<account::ThisDevice>>("/device")
        .live::<Live<account::Settings>>("/users/settings")
        .live::<Live<libraries::Libraries>>("/admin")
        .live::<Live<metadata::Metadata>>("/admin/metadata")
        .live::<Live<tasks::Tasks>>("/admin/tasks")
        .live::<Live<health::Health>>("/admin/health")
        .live::<Live<server::Server>>("/admin/server")
        .live::<Live<playback::Playback>>("/admin/playback")
        .live::<Live<users::Users>>("/admin/users")
        .live::<Live<apps::Apps>>("/admin/apps")
        .live::<Live<security::Security>>("/admin/security")
        .live::<Live<logs::Logs>>("/admin/logs");
    // Open sockets would keep the server from stopping.
    let sockets = routes.shutdown();
    let stop = state.shutdown.clone();
    tokio::spawn(async move {
        stop.cancelled().await;
        sockets.start();
    });
    routes
        .into_router()
        .layer(middleware::from_fn_with_state(state, session::guard_pages))
}

pub fn routes(state: AppState) -> Router<AppState> {
    images::routes()
        .with_state(state.clone())
        .merge(live_pages(state))
        .merge(assets::routes())
        .layer(middleware::map_response(secure_browser_headers))
        .with_state(())
}

#[cfg(test)]
mod tests;
