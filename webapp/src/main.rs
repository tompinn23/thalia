//! calliope's web UI as a Leptos app: it runs in the browser and talks to `/api/v1`.
//!
//! Trunk builds it (`trunk build --release` in `webapp/`), and the server serves it
//! (`src/web/app.rs`, which lists the routes below too). The stylesheet and the player's JavaScript are the server's own.

mod api;
mod changes;
mod components;
mod flash;
mod form;
mod format;
mod media;
mod menu;
mod pages;
mod place;
mod player;
mod shell;

use leptos::prelude::*;
use leptos_meta::{Title, provide_meta_context};
use leptos_router::components::{ParentRoute, Route, Router, Routes};
use leptos_router::path;

use components::Notice;
use pages::account::{
    DevicesPage, EmailAndPasswordPage, PlaybackPage, ProfilePage, ThisDevicePage,
};
use pages::admin;
use pages::home::HomePage;
use pages::library::LibraryPage;
use pages::lists::{CollectionPage, CollectionsPage, PlaylistPage, PlaylistsPage};
use pages::movie::MoviePage;
use pages::play::PlayPage;
use pages::search::SearchPage;
use pages::show::ShowPage;
use pages::watch::WatchPage;
use shell::Shell;

#[component]
fn App() -> impl IntoView {
    provide_meta_context();
    flash::provide();
    changes::provide();
    place::provide();
    view! {
        <Title formatter=|title: String| format!("{title} · calliope") />
        <Router>
            <Routes fallback=|| view! { <Notice id="no-page" title="No such page" /> }>
                <ParentRoute path=path!("") view=Shell>
                    <Route path=path!("") view=HomePage />
                    <Route path=path!("search") view=SearchPage />
                    <Route path=path!("libraries/:id") view=LibraryPage />
                    <Route path=path!("movies/:id") view=MoviePage />
                    <Route path=path!("shows/:id") view=ShowPage />
                    <Route path=path!("play/:id") view=PlayPage />
                    <Route path=path!("watch/:id") view=WatchPage />
                    <Route path=path!("collections") view=CollectionsPage />
                    <Route path=path!("collections/:id") view=CollectionPage />
                    <Route path=path!("playlists") view=PlaylistsPage />
                    <Route path=path!("playlists/:id") view=PlaylistPage />
                    <Route path=path!("account") view=ProfilePage />
                    <Route path=path!("account/email-and-password") view=EmailAndPasswordPage />
                    <Route path=path!("account/playback") view=PlaybackPage />
                    <Route path=path!("account/devices") view=DevicesPage />
                    <Route path=path!("account/this-device") view=ThisDevicePage />
                    <Route path=path!("admin") view=admin::libraries::LibrariesPage />
                    <Route path=path!("admin/metadata") view=admin::metadata::MetadataPage />
                    <Route path=path!("admin/tasks") view=admin::tasks::TasksPage />
                    <Route path=path!("admin/health") view=admin::health::HealthPage />
                    <Route path=path!("admin/server") view=admin::server::ServerPage />
                    <Route path=path!("admin/playback") view=admin::playback::PlaybackPage />
                    <Route path=path!("admin/users") view=admin::users::UsersPage />
                    <Route path=path!("admin/apps") view=admin::apps::AppsPage />
                    <Route path=path!("admin/security") view=admin::security::SecurityPage />
                    <Route path=path!("admin/logs") view=admin::logs::LogsPage />
                </ParentRoute>
            </Routes>
        </Router>
    }
}

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}
