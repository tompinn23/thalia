//! What every handler and background task shares. Cheap to clone.
//!
//! Each long-running part of the server (probe workers, scanner, queues, transcode sessions)
//! owns a handle type in its own module, built here with `new` and started in `start` once the
//! database is migrated.

use std::sync::Arc;

use crate::config::{Config, SharedSettings};
use crate::db::Pool;
use crate::events::Events;

#[derive(Clone)]
pub struct AppState(Arc<Inner>);

pub struct Inner {
    pub config: Config,
    pub db: Pool,
    pub settings: SharedSettings,
    pub events: Events,

    // ---- media, libraries, lists, preferences, server ----
    pub media: crate::media::Media,
    pub libraries: crate::libraries::Libraries,
    pub lists: crate::lists::Lists,
    pub preferences: crate::preferences::Preferences,
    pub now_playing: crate::now_playing::NowPlaying,
    pub server_settings: crate::server::ServerSettings,
    pub server_info: crate::server::ServerInfo,
    pub health: crate::health::Health,
    pub discovery: crate::discovery::Discovery,
    // ---- end media, libraries, lists, preferences, server ----
    pub services: Services,
}

/// One handle per long-running part. Each module owns its type and its `new`.
pub struct Services {
    pub probe: crate::probe::ProbePool,
    pub scanner: crate::scanner::Scanner,
    pub metadata_refresher: crate::metadata::Refresher,
    pub trickplay: crate::trickplay::Queue,
    pub segments: crate::segments::Queue,
    pub chapter_images: crate::chapter_images::Queue,
    pub subtitles: crate::subtitles::Jobs,
    pub transcode: crate::transcode::Sessions,
    pub capabilities: crate::transcode::capabilities::Capabilities,
    pub setup: crate::setup::Setup,
}

impl std::ops::Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl AppState {
    /// Builds the state; nothing is started yet (see [`AppState::start`]).
    pub fn new(config: Config, db: Pool) -> Self {
        let services = Services {
            probe: crate::probe::ProbePool::new(),
            scanner: crate::scanner::Scanner::new(),
            metadata_refresher: crate::metadata::Refresher::new(),
            trickplay: crate::trickplay::Queue::new(),
            segments: crate::segments::Queue::new(),
            chapter_images: crate::chapter_images::Queue::new(),
            subtitles: crate::subtitles::Jobs::new(),
            transcode: crate::transcode::Sessions::new(),
            capabilities: crate::transcode::capabilities::Capabilities::new(),
            setup: crate::setup::Setup::new(),
        };
        let settings = SharedSettings::default();
        let events = Events::default();

        // ---- media, libraries, lists, preferences, server ----
        let media = crate::media::Media::new(db.clone());
        let libraries = crate::libraries::Libraries::new(db.clone(), media.clone());
        let lists = crate::lists::Lists::new(db.clone());
        let preferences = crate::preferences::Preferences::new(db.clone());
        let now_playing = crate::now_playing::NowPlaying::new();
        let server_settings = crate::server::ServerSettings::new(
            db.clone(),
            settings.clone(),
            config.locked_settings.clone(),
        );
        let server_info = crate::server::ServerInfo::new(
            &config,
            db.clone(),
            settings.clone(),
            media.clone(),
            now_playing.clone(),
        );
        let health = crate::health::Health::new(db.clone());
        let discovery =
            crate::discovery::Discovery::new(server_info.clone(), settings.clone(), config.port);
        // ---- end media, libraries, lists, preferences, server ----

        AppState(Arc::new(Inner {
            config,
            db,
            settings,
            events,
            media,
            libraries,
            lists,
            preferences,
            now_playing,
            server_settings,
            server_info,
            health,
            discovery,
            services,
        }))
    }

    /// The settings as they are now (a copy).
    pub fn settings(&self) -> crate::config::Settings {
        self.settings.get()
    }

    pub fn db(&self) -> &Pool {
        &self.db
    }

    /// Starts the background work, in Thalia.Application's order. Call once, after migrating.
    pub async fn start(&self) -> anyhow::Result<()> {
        crate::transcode::sweep(self).await;
        crate::apps::ensure_built_in_clients(self).await?;
        self.server_settings.apply_saved().await?;
        crate::setup::start(self).await?;
        crate::scanner::start(self).await?;
        crate::metadata::start(self).await?;
        crate::trickplay::start(self).await?;
        crate::segments::start(self).await?;
        crate::chapter_images::start(self).await?;
        crate::transcode::capabilities::start(self).await?;
        crate::subtitles::start(self).await?;
        Ok(())
    }

    /// For tests: a migrated in-memory database and a config under `dir`. Nothing started.
    pub async fn for_test(dir: &std::path::Path) -> Self {
        let db = crate::db::connect_memory().await.expect("test database");
        AppState::new(Config::for_test(dir), db)
    }
}

// ---- media, libraries, lists, preferences, server ----

impl axum::extract::FromRef<AppState> for crate::media::Media {
    fn from_ref(state: &AppState) -> Self {
        state.media.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::libraries::Libraries {
    fn from_ref(state: &AppState) -> Self {
        state.libraries.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::lists::Lists {
    fn from_ref(state: &AppState) -> Self {
        state.lists.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::preferences::Preferences {
    fn from_ref(state: &AppState) -> Self {
        state.preferences.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::now_playing::NowPlaying {
    fn from_ref(state: &AppState) -> Self {
        state.now_playing.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::server::ServerSettings {
    fn from_ref(state: &AppState) -> Self {
        state.server_settings.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::server::ServerInfo {
    fn from_ref(state: &AppState) -> Self {
        state.server_info.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::health::Health {
    fn from_ref(state: &AppState) -> Self {
        state.health.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::discovery::Discovery {
    fn from_ref(state: &AppState) -> Self {
        state.discovery.clone()
    }
}

// ---- end media, libraries, lists, preferences, server ----
