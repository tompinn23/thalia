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
    pub services: Services,

    // ---- accounts, auth and OAuth ----
    pub media_tokens: crate::media_tokens::MediaTokens,
    pub accounts: crate::accounts::Accounts,
    pub users: crate::users::Users,
    pub apps: crate::apps::Apps,
    pub security: crate::security::Security,
    pub oauth: crate::oauth::OAuth,
    pub device_auth: crate::device_auth::DeviceAuth,
    pub setup: crate::setup::Setup,
    pub auth: crate::web::auth::AuthServices,
    // ---- end accounts, auth and OAuth ----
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
            now_playing: crate::now_playing::NowPlaying::new(),
        };
        let accounts_area = AccountsArea::new(&config, &db);
        AppState(Arc::new(Inner {
            // ---- accounts, auth and OAuth ----
            media_tokens: accounts_area.media_tokens,
            accounts: accounts_area.accounts,
            users: accounts_area.users,
            apps: accounts_area.apps,
            security: accounts_area.security,
            oauth: accounts_area.oauth,
            device_auth: accounts_area.device_auth,
            setup: accounts_area.setup,
            auth: accounts_area.auth,
            // ---- end accounts, auth and OAuth ----
            config,
            db,
            settings: SharedSettings::default(),
            events: Events::default(),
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
        self.apps.ensure_built_in_clients().await?;
        crate::server::settings::apply_saved(self).await?;
        self.setup.start().await?;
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

// ---- accounts, auth and OAuth ----

/// The accounts area's services, built from the config and the database. Dependencies point
/// one way: MediaTokens, Keys, Accounts, Apps, Security; then Users, OAuth; then DeviceAuth,
/// Setup and the web layer's AuthServices.
struct AccountsArea {
    media_tokens: crate::media_tokens::MediaTokens,
    accounts: crate::accounts::Accounts,
    users: crate::users::Users,
    apps: crate::apps::Apps,
    security: crate::security::Security,
    oauth: crate::oauth::OAuth,
    device_auth: crate::device_auth::DeviceAuth,
    setup: crate::setup::Setup,
    auth: crate::web::auth::AuthServices,
}

impl AccountsArea {
    fn new(config: &Config, db: &Pool) -> Self {
        let media_tokens = crate::media_tokens::MediaTokens::new(&config.secret_key_base);
        let keys = crate::oauth::keys::Keys::new(db.clone());
        let accounts = crate::accounts::Accounts::new(db.clone());
        let apps = crate::apps::Apps::new(db.clone());
        let security = crate::security::Security::new(db.clone(), keys.clone());
        let users = crate::users::Users::new(db.clone(), accounts.clone());
        let oauth = crate::oauth::OAuth::new(
            db.clone(),
            config.issuer(),
            keys,
            apps.clone(),
            accounts.clone(),
            security.clone(),
        );
        let device_auth = crate::device_auth::DeviceAuth::new(db.clone(), oauth.clone());
        let setup = crate::setup::Setup::new(db.clone());
        let auth = crate::web::auth::AuthServices::new(
            accounts.clone(),
            oauth.clone(),
            media_tokens.clone(),
            &config.secret_key_base,
        );
        AccountsArea {
            media_tokens,
            accounts,
            users,
            apps,
            security,
            oauth,
            device_auth,
            setup,
            auth,
        }
    }
}

impl axum::extract::FromRef<AppState> for crate::media_tokens::MediaTokens {
    fn from_ref(s: &AppState) -> Self {
        s.media_tokens.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::accounts::Accounts {
    fn from_ref(s: &AppState) -> Self {
        s.accounts.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::users::Users {
    fn from_ref(s: &AppState) -> Self {
        s.users.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::apps::Apps {
    fn from_ref(s: &AppState) -> Self {
        s.apps.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::security::Security {
    fn from_ref(s: &AppState) -> Self {
        s.security.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::oauth::OAuth {
    fn from_ref(s: &AppState) -> Self {
        s.oauth.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::device_auth::DeviceAuth {
    fn from_ref(s: &AppState) -> Self {
        s.device_auth.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::setup::Setup {
    fn from_ref(s: &AppState) -> Self {
        s.setup.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::web::auth::AuthServices {
    fn from_ref(s: &AppState) -> Self {
        s.auth.clone()
    }
}

// ---- end accounts, auth and OAuth ----
