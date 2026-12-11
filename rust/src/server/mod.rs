//! Server status ([`ServerInfo`]): the server's addresses and identity, and who is playing what.
//! Settings are [`settings`]'s ([`ServerSettings`]). What ffmpeg and the hardware can do belongs with the transcode capabilities.

pub mod settings;

use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};

use chrono::{DateTime, TimeZone, Utc};

use crate::config::{Config, SharedSettings};
use crate::db::Pool;
use crate::db::models::User;
use crate::error::ApiResult;
use crate::media::{Item, Media};
use crate::now_playing::{self, NowPlaying, Track};
use crate::scope::Scope;

pub use settings::{ServerSettings, Setting, SettingError};

/// Who and where this server is, and who is playing what on it. Cheap to clone.
#[derive(Clone)]
pub struct ServerInfo {
    db: Pool,
    settings: SharedSettings,
    media: Media,
    now_playing: NowPlaying,
    data_dir: PathBuf,
    /// `Config::issuer`.
    issuer: String,
    port: u16,
    listen_address: IpAddr,
}

/// The API's `SystemInfo`. `id` is stable for the life of the server's data; `url` is the
/// OAuth issuer; `endpoints` is every address apps may try ([`ServerInfo::endpoints`]).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SystemInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub url: Option<String>,
    pub endpoints: Vec<String>,
}

impl ServerInfo {
    pub fn new(
        config: &Config,
        db: Pool,
        settings: SharedSettings,
        media: Media,
        now_playing: NowPlaying,
    ) -> Self {
        ServerInfo {
            db,
            settings,
            media,
            now_playing,
            data_dir: config.data_dir.clone(),
            issuer: config.issuer(),
            port: config.port,
            listen_address: config.listen_address,
        }
    }

    /// Who this server is, for anyone: apps ask it at each address they know to find which ones
    /// reach this server (`id`) and which is fastest. `url` is the OAuth issuer (`THALIA_ISSUER`),
    /// a name tokens carry: they're valid whichever address they're used at.
    pub fn system_info(&self) -> anyhow::Result<SystemInfo> {
        Ok(SystemInfo {
            id: server_id(&self.data_dir)?,
            name: self.settings.get().server_name,
            version: env!("CARGO_PKG_VERSION").to_string(),
            url: Some(self.issuer.clone()),
            endpoints: self.endpoints(),
        })
    }

    /// The addresses apps may reach the server at: the `server.endpoints` setting, or when an admin
    /// hasn't set it, the issuer and this machine's interface addresses, looked up each time so a
    /// new address shows at once.
    pub fn endpoints(&self) -> Vec<String> {
        let saved = self.settings.get().server_endpoints;
        if !saved.is_empty() {
            return saved;
        }
        let mut out = vec![self.issuer.clone()];
        for a in self.interface_addresses() {
            if !out.contains(&a.url) {
                out.push(a.url);
            }
        }
        out
    }
}

/// Made the first time it's asked for and kept in the data folder, so it lasts as long as the
/// data. Written exclusively: of two first requests at once, both answer with the one kept.
fn server_id(data_dir: &Path) -> anyhow::Result<String> {
    let path = data_dir.join("server-id");
    loop {
        match std::fs::read_to_string(&path) {
            Ok(id) => return Ok(id.trim().to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir_all(data_dir)?;
                match std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                {
                    Ok(mut f) => {
                        use std::io::Write;
                        f.write_all(uuid::Uuid::new_v4().to_string().as_bytes())?;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e.into()),
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// An address the server might be reached at, and the interface it's on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedAddress {
    pub url: String,
    pub interface_name: String,
}

struct InterfaceAddress {
    ip: Ipv4Addr,
    url: String,
    interface_name: String,
}

/// Addresses the server might be reached at, as suggestions for `server.endpoints`, by URL:
/// each of this machine's IPv4 addresses with the server's port, and for one whose reverse DNS
/// gives a qualified name, that name too: `http://<name>:<port>`, and `https://<name>` for a TLS
/// proxy in front (on a Tailscale node MagicDNS names its address, and `tailscale serve` is such
/// a proxy). Interfaces that are down, loopback and link-local (169.254.x.x) addresses are left
/// out, and when the server listens on one address (`LISTEN_ADDRESS`) only that one is. Whether
/// a route works is up to whoever runs it: apps try each.
impl ServerInfo {
    pub async fn detected_addresses(&self) -> Vec<DetectedAddress> {
        let port = self.port;
        let addresses = self.interface_addresses();
        let lookups = addresses.iter().map(|a| {
            let ip = a.ip;
            async move {
                tokio::task::spawn_blocking(move || dns_name(ip))
                    .await
                    .ok()
                    .flatten()
            }
        });
        let names = futures::future::join_all(lookups).await;

        let mut out: Vec<DetectedAddress> = addresses
            .iter()
            .map(|a| DetectedAddress {
                url: a.url.clone(),
                interface_name: a.interface_name.clone(),
            })
            .collect();
        for (a, name) in addresses.iter().zip(names) {
            if let Some(name) = name {
                out.push(DetectedAddress {
                    url: format!("http://{name}:{port}"),
                    interface_name: a.interface_name.clone(),
                });
                out.push(DetectedAddress {
                    url: format!("https://{name}"),
                    interface_name: a.interface_name.clone(),
                });
            }
        }
        let mut seen = std::collections::HashSet::new();
        out.retain(|a| seen.insert(a.url.clone()));
        out.sort_by_key(|a| a.url.to_lowercase());
        out
    }

    fn interface_addresses(&self) -> Vec<InterfaceAddress> {
        let listen = self.listen_address;
        let every_interface = listen.is_unspecified();
        let port = self.port;
        let interfaces = match if_addrs::get_if_addrs() {
            Ok(i) => i,
            Err(e) => {
                tracing::error!("listing network interfaces failed: {e}");
                return vec![];
            }
        };
        interfaces
            .into_iter()
            .filter(|i| i.is_oper_up() && !i.is_loopback())
            .filter_map(|i| match i.ip() {
                IpAddr::V4(ip) => Some((i.name, ip)),
                IpAddr::V6(_) => None,
            })
            .filter(|(_, ip)| !ip.is_link_local())
            .filter(|(_, ip)| every_interface || listen == IpAddr::V4(*ip))
            .map(|(name, ip)| InterfaceAddress {
                ip,
                url: format!("http://{ip}:{port}"),
                interface_name: name,
            })
            .collect()
    }
}

/// The address's reverse DNS name when it's a qualified one (a bare host name isn't one other
/// machines can look up); None when there's none.
#[cfg(unix)]
fn dns_name(ip: Ipv4Addr) -> Option<String> {
    use std::ffi::CStr;
    let addr = libc::sockaddr_in {
        sin_family: libc::AF_INET as libc::sa_family_t,
        sin_port: 0,
        sin_addr: libc::in_addr {
            s_addr: u32::from_ne_bytes(ip.octets()),
        },
        sin_zero: [0; 8],
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
        sin_len: std::mem::size_of::<libc::sockaddr_in>() as u8,
    };
    let mut host = [0 as libc::c_char; 1025];
    // SAFETY: addr is a valid sockaddr_in of the size given, and host is a writable buffer of
    // the length given; getnameinfo writes a NUL-terminated string into it on success.
    let rc = unsafe {
        libc::getnameinfo(
            &addr as *const libc::sockaddr_in as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
            host.as_mut_ptr(),
            host.len() as libc::socklen_t,
            std::ptr::null_mut(),
            0,
            libc::NI_NAMEREQD,
        )
    };
    if rc != 0 {
        return None;
    }
    // SAFETY: getnameinfo succeeded, so host holds a NUL-terminated string.
    let name = unsafe { CStr::from_ptr(host.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    name.contains('.').then_some(name)
}

#[cfg(not(unix))]
fn dns_name(_ip: Ipv4Addr) -> Option<String> {
    None
}

/// One player that is playing something now (the API's `Playing`).
#[derive(Clone, Debug)]
pub struct Playing {
    /// Stays the same through seeks and track changes.
    pub id: String,
    pub user_id: i64,
    pub username: Option<String>,
    pub item: Item,
    pub show_title: Option<String>,
    pub file_id: i64,
    pub device: Option<String>,
    /// direct, remux, transcode.
    pub method: String,
    /// Why it isn't direct play, cheapest problem first.
    pub reasons: Vec<String>,
    /// The HLS session of a remux or transcode; None for direct play.
    pub session: Option<String>,
    /// playing or paused.
    pub state: String,
    pub started_at: DateTime<Utc>,
    /// Its last request or progress report.
    pub last_seen_at: DateTime<Utc>,
    /// The last position it reported; None before the first report.
    pub position_ms: Option<i64>,
    pub video: Option<Track>,
    pub audio: Option<Track>,
    /// How the chosen subtitle is delivered: external, convert, burn, none.
    pub subtitle: Option<String>,
}

/// Every player playing something now, the longest playing first. A player whose item or
/// account has gone since (a rescan removed it, an admin deleted it) is left out.
impl ServerInfo {
    pub async fn now_playing(&self, scope: &Scope) -> ApiResult<Vec<Playing>> {
        let mut out = vec![];
        for entry in self.now_playing.active() {
            let Some(info) = self.media.get_watch_info(scope, entry.item_id).await? else {
                continue;
            };
            let user: Option<User> = sqlx::query_as("SELECT * FROM users WHERE id = ?")
                .bind(entry.user_id)
                .fetch_optional(&self.db)
                .await?;
            let Some(user) = user else { continue };
            let ms = |t: i64| Utc.timestamp_millis_opt(t).single().unwrap_or_default();
            let paused = now_playing::paused(&entry);
            let d = entry.decision;
            out.push(Playing {
                id: entry.id,
                user_id: entry.user_id,
                username: Some(user.username),
                item: info.item,
                show_title: info.show.map(|s| s.title),
                file_id: d.file_id,
                device: entry.device,
                method: d.method,
                reasons: d.reasons,
                session: entry.session,
                state: if paused { "paused" } else { "playing" }.into(),
                started_at: ms(entry.started_at),
                last_seen_at: ms(entry.last_seen_at),
                position_ms: entry.position_ms,
                video: d.video,
                audio: d.audio,
                subtitle: d.subtitle,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_server_id_lasts() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::connect_memory().await.unwrap();
        let info = ServerInfo::new(
            &Config::for_test(dir.path()),
            db.clone(),
            SharedSettings::default(),
            Media::new(db),
            NowPlaying::new(),
        );
        let a = info.system_info().unwrap();
        let b = info.system_info().unwrap();
        assert!(!a.id.is_empty());
        assert_eq!(a.id, b.id);
        assert_eq!(a.endpoints[0], "http://localhost:4002");
        assert_eq!(a.name, "calliope");
    }
}
