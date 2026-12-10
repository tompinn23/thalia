//! What every handler and background task shares. Cheap to clone.
//!
//! Each long-running part of the server (probe workers, scanner, queues, transcode sessions)
//! owns a handle type in its own module, built here with `new` and started in `start` once the
//! database is migrated.

use std::sync::{Arc, RwLock};

use crate::config::{Config, Settings};
use crate::db::Pool;
use crate::events::Events;

#[derive(Clone)]
pub struct AppState(Arc<Inner>);

pub struct Inner {
    pub config: Config,
    pub db: Pool,
    pub settings: RwLock<Settings>,
    pub events: Events,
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
    pub now_playing: crate::now_playing::NowPlaying,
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
            probe: crate::probe::ProbePool::new(&config),
            scanner: crate::scanner::Scanner::new(),
            metadata_refresher: crate::metadata::Refresher::new(),
            trickplay: crate::trickplay::Queue::new(),
            segments: crate::segments::Queue::new(),
            chapter_images: crate::chapter_images::Queue::new(),
            subtitles: crate::subtitles::Jobs::new(),
            transcode: crate::transcode::Sessions::new(),
            capabilities: crate::transcode::capabilities::Capabilities::new(),
            now_playing: crate::now_playing::NowPlaying::new(),
            setup: crate::setup::Setup::new(),
        };
        AppState(Arc::new(Inner {
            config,
            db,
            settings: RwLock::new(Settings::default()),
            events: Events::default(),
            services,
        }))
    }

    /// The settings as they are now (a copy).
    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    pub fn db(&self) -> &Pool {
        &self.db
    }

    /// Starts the background work, in Thalia.Application's order. Call once, after migrating.
    pub async fn start(&self) -> anyhow::Result<()> {
        crate::transcode::sweep(self).await;
        crate::apps::ensure_built_in_clients(self).await?;
        crate::server::settings::apply_saved(self).await?;
        crate::setup::start(self).await?;
        crate::probe::start(self).await?;
        crate::scanner::start(self).await?;
        crate::metadata::start(self).await?;
        crate::trickplay::start(self).await?;
        crate::segments::start(self).await?;
        crate::chapter_images::start(self).await?;
        crate::transcode::capabilities::start(self).await?;
        crate::now_playing::start(self).await?;
        crate::subtitles::start(self).await?;
        Ok(())
    }

    /// For tests: a migrated in-memory database and a config under `dir`. Nothing started.
    pub async fn for_test(dir: &std::path::Path) -> Self {
        let db = crate::db::connect_memory().await.expect("test database");
        AppState::new(Config::for_test(dir), db)
    }
}
