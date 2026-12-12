//! The composition root. [`AppState::new`] builds every service once, in dependency order
//! (each takes what it needs from the ones above it; see PORTING.md), and [`AppState::start`]
//! starts the background work. Handlers never see this struct: the router hands each one the
//! services it names, through the `FromRef` impls the derive writes.

use axum::extract::FromRef;
use tokio_util::sync::CancellationToken;

use crate::config::{Config, SharedSettings};
use crate::db::Pool;
use crate::events::Events;
use crate::{
    accounts::Accounts, apps::Apps, backup::Backups, chapter_images::ChapterImages,
    device_auth::DeviceAuth, discovery::Discovery, ffmpeg::Ffmpeg, health::Health,
    image_resizer::ImageResizer, keyframes::Keyframes, libraries::Libraries, lists::Lists,
    media::Media, media_tokens::MediaTokens, metadata::Metadata, now_playing::NowPlaying,
    oauth::OAuth, oauth::keys::Keys, playback::Playback, preferences::Preferences, probe::Probe,
    scanner::Scanner, security::Security, segments::Segments, server::ServerInfo,
    server::ServerSettings, setup::Setup, subtitles::Subtitles, tasks::Tasks,
    transcode::Capabilities, transcode::Transcoder, trickplay::Trickplay, users::Users,
    web::auth::AuthServices, webhooks::Webhooks,
};

#[derive(Clone, FromRef)]
pub struct AppState {
    pub config: Config,
    pub db: Pool,
    pub settings: SharedSettings,
    pub events: Events,
    pub probe: Probe,
    pub ffmpeg: Ffmpeg,
    pub keyframes: Keyframes,
    pub media: Media,
    pub libraries: Libraries,
    pub lists: Lists,
    pub preferences: Preferences,
    pub now_playing: NowPlaying,
    pub server_settings: ServerSettings,
    pub server_info: ServerInfo,
    pub health: Health,
    pub discovery: Discovery,
    pub metadata: Metadata,
    pub scanner: Scanner,
    pub trickplay: Trickplay,
    pub segments: Segments,
    pub chapter_images: ChapterImages,
    pub image_resizer: ImageResizer,
    pub tasks: Tasks,
    pub subtitles: Subtitles,
    pub capabilities: Capabilities,
    pub transcoder: Transcoder,
    pub playback: Playback,
    pub media_tokens: MediaTokens,
    pub accounts: Accounts,
    pub users: Users,
    pub apps: Apps,
    pub security: Security,
    pub oauth: OAuth,
    pub device_auth: DeviceAuth,
    pub setup: Setup,
    pub auth: AuthServices,
    pub webhooks: Webhooks,
    pub backups: Backups,
    /// Cancelled when the server is asked to stop: what stays open closes then.
    pub shutdown: CancellationToken,
}

impl AppState {
    /// Builds every service; nothing is started yet (see [`AppState::start`]).
    pub fn new(config: Config, db: Pool) -> Self {
        let settings = SharedSettings::default();
        let events = Events::default();
        let probe = Probe::new();
        let keyframes = Keyframes::new(db.clone(), probe.clone());
        let ffmpeg = Ffmpeg::configured(config.ffmpeg_path(), settings.clone());

        let media = Media::new(db.clone());
        let libraries = Libraries::new(db.clone(), media.clone());
        let lists = Lists::new(db.clone());
        let preferences = Preferences::new(db.clone());
        let now_playing = NowPlaying::new();
        let server_settings =
            ServerSettings::new(db.clone(), settings.clone(), config.locked_settings.clone());
        let server_info = ServerInfo::new(
            &config,
            db.clone(),
            settings.clone(),
            media.clone(),
            now_playing.clone(),
        );
        let health = Health::new(db.clone());
        let discovery = Discovery::new(server_info.clone(), settings.clone(), config.port);

        let data_dir = config.data_dir.clone();
        let metadata = Metadata::new(db.clone(), events.clone(), media.clone(), data_dir.clone());
        let scanner = Scanner::new(
            db.clone(),
            events.clone(),
            probe.clone(),
            media.clone(),
            libraries.clone(),
            keyframes.clone(),
            metadata.clone(),
        );
        let trickplay = Trickplay::new(
            db.clone(),
            events.clone(),
            ffmpeg.clone(),
            media.clone(),
            settings.clone(),
            data_dir.clone(),
        );
        let segments = Segments::new(
            db.clone(),
            ffmpeg.clone(),
            settings.clone(),
            data_dir.clone(),
        );
        let chapter_images = ChapterImages::new(ffmpeg.clone(), settings.clone(), data_dir.clone());
        let image_resizer = ImageResizer::new(data_dir);
        let tasks = Tasks::new(
            scanner.clone(),
            metadata.clone(),
            trickplay.clone(),
            segments.clone(),
        );

        let media_tokens = MediaTokens::new(&config.secret_key_base);
        let keys = Keys::new(db.clone());
        let accounts = Accounts::new(db.clone());
        let apps = Apps::new(db.clone());
        let security = Security::new(db.clone(), keys.clone());
        let users = Users::new(db.clone(), accounts.clone());
        let oauth = OAuth::new(
            db.clone(),
            config.issuer(),
            keys,
            apps.clone(),
            accounts.clone(),
            security.clone(),
        );
        let device_auth = DeviceAuth::new(db.clone(), oauth.clone());
        let setup = Setup::new(db.clone());
        let auth = AuthServices::new(
            accounts.clone(),
            oauth.clone(),
            media_tokens.clone(),
            &config.secret_key_base,
        );

        let backups = Backups::new(db.clone(), config.data_dir.join("backups"));
        let webhooks = Webhooks::new(&config.secret_key_base, &config.issuer());

        let subtitles = Subtitles::new(
            ffmpeg.clone(),
            media.clone(),
            config.data_dir.clone().join("subtitles"),
        );
        let capabilities = Capabilities::new(ffmpeg.clone(), settings.clone());
        let transcoder = Transcoder::new(
            ffmpeg.clone(),
            keyframes.clone(),
            capabilities.clone(),
            config.data_dir.clone().join("transcodes"),
        );
        let playback = Playback::new(
            media.clone(),
            preferences.clone(),
            transcoder.clone(),
            subtitles.clone(),
            now_playing.clone(),
            media_tokens.clone(),
            probe.clone(),
        );

        AppState {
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
            metadata,
            scanner,
            trickplay,
            segments,
            chapter_images,
            image_resizer,
            tasks,
            subtitles,
            capabilities,
            transcoder,
            playback,
            media_tokens,
            accounts,
            users,
            apps,
            security,
            oauth,
            device_auth,
            setup,
            auth,
            webhooks,
            backups,
            shutdown: CancellationToken::new(),
        }
    }

    /// Starts the background work, in Thalia.Application's order. Call once, after migrating.
    pub async fn start(&self) -> anyhow::Result<()> {
        self.transcoder.sweep().await;
        self.apps.ensure_built_in_clients().await?;
        self.server_settings.apply_saved().await?;
        self.setup.start().await?;
        self.scanner.start().await?;
        self.trickplay.spawn();
        self.segments.spawn();
        self.capabilities.spawn();
        self.subtitles.start().await?;
        self.backups.spawn();
        Ok(())
    }

    /// For tests: a migrated in-memory database and a config under `dir`. Nothing started.
    pub async fn for_test(dir: &std::path::Path) -> Self {
        let db = crate::db::connect_memory().await.expect("test database");
        AppState::new(Config::for_test(dir), db)
    }
}
