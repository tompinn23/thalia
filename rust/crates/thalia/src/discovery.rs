//! Announces the server on the local network over mDNS / DNS-SD (Thalia.Discovery, with
//! mdns-sd), so apps find it without an address being typed: service `_calliope._tcp`, named
//! after the server's name, on the API's port. Its TXT records are `id`, `version` and `url` as
//! [`crate::server::system_info`] gives them, and `api` (`/api/v1`). A client asks that for the
//! server's other addresses (`endpoints`).
//!
//! `Settings::discovery_enabled` false turns it off (it is off on Windows by default).
//!
//! OWNER: wave-1 media-core agent.

use std::collections::HashMap;
use std::sync::OnceLock;

use mdns_sd::{ServiceDaemon, ServiceInfo};

use crate::state::AppState;

const SERVICE_TYPE: &str = "_calliope._tcp.local.";

/// The responder, kept for the life of the server once started.
static DAEMON: OnceLock<ServiceDaemon> = OnceLock::new();

/// Starts announcing the server, unless discovery is off. A failure is logged, not fatal.
pub fn announce(state: &AppState) {
    if !state.settings().discovery_enabled {
        tracing::info!("Not announcing the server on the local network: discovery is off");
        return;
    }
    if let Err(e) = try_announce(state) {
        tracing::error!("Announcing the server on the local network failed: {e:#}");
    }
}

fn try_announce(state: &AppState) -> anyhow::Result<()> {
    let info = crate::server::system_info(state)?;
    let mut txt = HashMap::new();
    txt.insert("id".to_string(), info.id);
    txt.insert("version".to_string(), info.version);
    if let Some(url) = info.url {
        txt.insert("url".to_string(), url);
    }
    txt.insert("api".to_string(), "/api/v1".to_string());

    let host = hostname();
    let service = ServiceInfo::new(
        SERVICE_TYPE,
        &info.name,
        &format!("{host}.local."),
        "",
        state.config.port,
        txt,
    )?
    .enable_addr_auto();

    let daemon = match DAEMON.get() {
        Some(d) => d,
        None => {
            let d = ServiceDaemon::new()?;
            DAEMON.get_or_init(|| d)
        }
    };
    daemon.register(service)?;
    Ok(())
}

/// This machine's host name, without a domain.
fn hostname() -> String {
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .or_else(|| std::env::var("HOSTNAME").ok())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .unwrap_or_else(|| "thalia".to_string());
    let name = name.trim();
    let name = name.split('.').next().unwrap_or(name);
    if name.is_empty() {
        "thalia".to_string()
    } else {
        name.to_string()
    }
}
