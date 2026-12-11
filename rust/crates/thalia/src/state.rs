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
    pub probe: crate::probe::Probe,
    pub ffmpeg: crate::ffmpeg::Ffmpeg,
    pub keyframes: crate::keyframes::Keyframes,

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

    // ---- subtitles, transcode and playback ----
    pub subtitles: crate::subtitles::Subtitles,
    pub capabilities: crate::transcode::Capabilities,
    pub transcoder: crate::transcode::Transcoder,
    pub playback: crate::playback::Playback,
    // ---- end subtitles, transcode and playback ----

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
    pub scanner: crate::scanner::Scanner,
    pub metadata_refresher: crate::metadata::Refresher,
    pub trickplay: crate::trickplay::Queue,
    pub segments: crate::segments::Queue,
    pub chapter_images: crate::chapter_images::Queue,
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
            scanner: crate::scanner::Scanner::new(),
            metadata_refresher: crate::metadata::Refresher::new(),
            trickplay: crate::trickplay::Queue::new(),
            segments: crate::segments::Queue::new(),
            chapter_images: crate::chapter_images::Queue::new(),
        };
        let settings = SharedSettings::default();
        let events = Events::default();
        let probe = crate::probe::Probe::new();
        let keyframes = crate::keyframes::Keyframes::new(db.clone(), probe.clone());
        let ffmpeg =
            crate::ffmpeg::Ffmpeg::configured(config.ffmpeg_path.clone(), settings.clone());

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

        let accounts_area = AccountsArea::new(&config, &db);

        // ---- subtitles, transcode and playback ----
        let subtitles = crate::subtitles::Subtitles::new(
            ffmpeg.clone(),
            media.clone(),
            config.data_dir().join("subtitles"),
        );
        let capabilities = crate::transcode::Capabilities::new(ffmpeg.clone(), settings.clone());
        let transcoder = crate::transcode::Transcoder::new(
            ffmpeg.clone(),
            keyframes.clone(),
            capabilities.clone(),
            config.data_dir().join("transcodes"),
        );
        let playback = crate::playback::Playback::new(
            media.clone(),
            preferences.clone(),
            transcoder.clone(),
            subtitles.clone(),
            now_playing.clone(),
            accounts_area.media_tokens.clone(),
            probe.clone(),
        );
        // ---- end subtitles, transcode and playback ----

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
            settings,
            events,
            probe,
            ffmpeg,
            keyframes,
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
            // ---- subtitles, transcode and playback ----
            subtitles,
            capabilities,
            transcoder,
            playback,
            // ---- end subtitles, transcode and playback ----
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
        self.transcoder.sweep().await;
        self.apps.ensure_built_in_clients().await?;
        self.server_settings.apply_saved().await?;
        self.setup.start().await?;
        crate::scanner::start(self).await?;
        crate::metadata::start(self).await?;
        crate::trickplay::start(self).await?;
        crate::segments::start(self).await?;
        crate::chapter_images::start(self).await?;
        self.capabilities.spawn();
        self.subtitles.start().await?;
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

// ---- subtitles, transcode and playback ----

impl axum::extract::FromRef<AppState> for crate::subtitles::Subtitles {
    fn from_ref(s: &AppState) -> Self {
        s.subtitles.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::transcode::Capabilities {
    fn from_ref(s: &AppState) -> Self {
        s.capabilities.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::transcode::Transcoder {
    fn from_ref(s: &AppState) -> Self {
        s.transcoder.clone()
    }
}

impl axum::extract::FromRef<AppState> for crate::playback::Playback {
    fn from_ref(s: &AppState) -> Self {
        s.playback.clone()
    }
}

// ---- end subtitles, transcode and playback ----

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
