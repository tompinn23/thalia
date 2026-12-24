//! Configuration: what `config/runtime.exs` read from the environment, plus the server settings
//! admins may change at runtime ([`Settings`], persisted by `server::settings`).

use std::net::IpAddr;
use std::path::PathBuf;

use clap::Args;
use ipnet::IpNet;
use serde::{Deserialize, Serialize};

/// Fixed for the life of the process: from the environment (or flags).
#[derive(Args, Clone, Debug)]
pub struct Config {
    /// The port to serve on.
    #[arg(long, env = "PORT", default_value_t = 4000)]
    pub port: u16,

    /// The address to listen on: `::` every interface, `127.0.0.1`/`::1` this machine only.
    #[arg(long, env = "LISTEN_ADDRESS", default_value = "::")]
    pub listen_address: IpAddr,

    /// This server's public URL, as it goes in tokens' `iss`. Default `http://<hostname>:<port>`.
    #[arg(long, env = "THALIA_ISSUER")]
    pub issuer: Option<String>,

    /// What the server keeps: the database, artwork, trickplay, chapter pictures, transcodes,
    /// logs; and in `native/`, ffmpeg and FFmpeg's libraries, which packaging puts there.
    #[arg(long, env = "DATA_DIR", default_value = "data")]
    pub data_dir: PathBuf,

    #[arg(long, env = "POOL_SIZE", default_value_t = 5)]
    pub pool_size: u32,

    /// Signs cookies and derives the media-token key. Same value as the Elixir server's, so
    /// media URLs it issued keep working.
    #[arg(long, env = "SECRET_KEY_BASE", hide_env_values = true)]
    pub secret_key_base: String,

    /// Settings fixed here that admins can't change (`config :thalia, :locked_settings`).
    #[arg(long, env = "THALIA_LOCKED_SETTINGS", value_delimiter = ',')]
    pub locked_settings: Vec<String>,

    /// Proxies whose `X-Forwarded-For` names the client: addresses or CIDR ranges.
    #[arg(long, env = "THALIA_TRUSTED_PROXIES", value_delimiter = ',', value_parser = parse_proxy)]
    pub trusted_proxies: Vec<IpNet>,

    /// The built web UI: what `trunk build --release` makes in `webapp/`.
    #[arg(long, env = "THALIA_WEB_APP_DIR", default_value = "webapp/dist")]
    pub web_app_dir: PathBuf,
}

/// An address (`127.0.0.1`) or a range (`172.16.0.0/12`).
fn parse_proxy(value: &str) -> Result<IpNet, String> {
    let value = value.trim();
    value
        .parse::<IpAddr>()
        .map(IpNet::from)
        .or_else(|_| value.parse::<IpNet>())
        .map_err(|_| format!("{value:?} is no IP address or CIDR range"))
}

impl Config {
    pub fn issuer(&self) -> String {
        self.issuer.clone().unwrap_or_else(|| {
            let host = hostname();
            format!("http://{host}:{}", self.port)
        })
    }

    /// The SQLite database file.
    pub fn database_path(&self) -> PathBuf {
        self.data_dir.join("thalia.db")
    }

    /// Where ffmpeg and FFmpeg's libraries are.
    pub fn native_dir(&self) -> PathBuf {
        self.data_dir.join("native")
    }

    /// The ffmpeg program. Tests use the one on the PATH.
    pub fn ffmpeg_path(&self) -> PathBuf {
        if cfg!(test) {
            return "ffmpeg".into();
        }
        self.native_dir()
            .join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX))
    }

    /// For tests: everything under `dir`.
    pub fn for_test(dir: &std::path::Path) -> Self {
        Config {
            port: 4002,
            listen_address: "127.0.0.1".parse().unwrap(),
            issuer: Some("http://localhost:4002".into()),
            data_dir: dir.join("data"),
            pool_size: 1,
            secret_key_base:
                "test-secret-key-base-that-is-at-least-sixty-four-bytes-long-0123456789".into(),
            locked_settings: vec![],
            trusted_proxies: vec![],
            web_app_dir: dir.join("webapp"),
        }
    }
}

pub fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .ok()
        .or_else(|| std::env::var("HOSTNAME").ok())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .unwrap_or_else(|| "localhost".into())
}

/// The server settings, as the server runs with them now: defaults, overridden by admins' saved
/// values. Services that read them hold a [`SharedSettings`].
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    pub server_name: String,
    pub server_endpoints: Vec<String>,
    pub discovery_enabled: bool,
    pub transcode_hardware: bool,
    pub segments_enabled: bool,
    pub segments_threads: u32,
    pub trickplay_enabled: bool,
    pub trickplay_width: u32,
    pub trickplay_interval_seconds: u32,
    pub trickplay_columns: u32,
    pub trickplay_rows: u32,
    pub trickplay_keyframes_only: bool,
    /// None: half the cores, at most 4.
    pub trickplay_workers: Option<u32>,
    pub chapter_images_enabled: bool,
    pub chapter_images_width: u32,
    /// 0 normal, 19 lowest.
    pub ffmpeg_nice: u32,
    /// The nightly window background work runs in (`config :thalia, :nightly_window`).
    pub nightly_window: (chrono::NaiveTime, chrono::NaiveTime),
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            server_name: "calliope".into(),
            server_endpoints: vec![],
            discovery_enabled: !cfg!(windows),
            transcode_hardware: true,
            segments_enabled: true,
            segments_threads: 4,
            trickplay_enabled: true,
            trickplay_width: 320,
            trickplay_interval_seconds: 10,
            trickplay_columns: 10,
            trickplay_rows: 10,
            trickplay_keyframes_only: true,
            trickplay_workers: None,
            chapter_images_enabled: true,
            chapter_images_width: 320,
            ffmpeg_nice: 10,
            nightly_window: (
                chrono::NaiveTime::from_hms_opt(2, 0, 0).unwrap(),
                chrono::NaiveTime::from_hms_opt(6, 0, 0).unwrap(),
            ),
        }
    }
}

/// The live settings, shared by the services that read them. Cheap to clone; `get` returns a
/// copy, so a reader never holds the lock across an await.
#[derive(Clone, Default)]
pub struct SharedSettings(std::sync::Arc<std::sync::RwLock<Settings>>);

impl SharedSettings {
    pub fn new(settings: Settings) -> Self {
        SharedSettings(std::sync::Arc::new(std::sync::RwLock::new(settings)))
    }

    pub fn get(&self) -> Settings {
        self.0.read().unwrap().clone()
    }

    pub fn set(&self, settings: Settings) {
        *self.0.write().unwrap() = settings;
    }

    pub fn update(&self, f: impl FnOnce(&mut Settings)) {
        f(&mut self.0.write().unwrap());
    }
}
