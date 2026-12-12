//! The server settings admins can change (the API's `SettingEntry`), over the server's own
//! defaults ([`config::Settings`]).
//!
//! [`ServerSettings`] owns them: it is the only writer of the live [`SharedSettings`]. An admin's
//! change is saved in `server_settings` and put over the defaults when the server starts
//! ([`ServerSettings::apply_saved`], before anything reads them). A setting that's read as it's used takes
//! effect at once too; one that's read when something starts says `restart: true`, and
//! `pending_restart` until the server restarts.
//!
//! A setting named in `config.locked_settings` (`THALIA_LOCKED_SETTINGS`) shows its config value
//! and can't be changed.
//!
//! Only what thalia has a setting for is here: calliope's transcode limits, idle timeouts, probe
//! threads, CORS origins and token lifetimes have nothing behind them yet. The one `ORIGINS`
//! setting is `server.endpoints`, the addresses `server::endpoints` lists.

use std::collections::HashMap;
use std::sync::Arc;

use crate::config::{Settings, SharedSettings};
use crate::db::models::ServerSetting;
use crate::db::{Pool, Ts};
use crate::error::ApiError;
use crate::scope::Scope;
use crate::validation::FieldErrors;

/// The settings admins change: reads and saves them, and keeps the live [`SharedSettings`] up
/// to date. Cheap to clone.
#[derive(Clone)]
pub struct ServerSettings {
    db: Pool,
    settings: SharedSettings,
    /// `config.locked_settings`.
    locked: Arc<[String]>,
}

#[derive(Debug, thiserror::Error)]
pub enum SettingError {
    /// Not a setting thalia has.
    #[error("no such setting")]
    NotFound,
    /// The config fixes it.
    #[error("locked by the config")]
    Locked,
    #[error("invalid: {0}")]
    Invalid(FieldErrors),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

impl From<SettingError> for ApiError {
    fn from(e: SettingError) -> Self {
        match e {
            SettingError::NotFound => ApiError::not_found(),
            SettingError::Locked => ApiError::locked(),
            SettingError::Invalid(fields) => fields.into(),
            SettingError::Db(e) => e.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    String,
    Int,
    Bool,
    /// A comma-separated list of addresses.
    Origins,
}

impl Type {
    /// As the API spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            Type::String => "STRING",
            Type::Int => "INT",
            Type::Bool => "BOOL",
            Type::Origins => "ORIGINS",
        }
    }
}

/// One setting thalia has.
pub struct Definition {
    pub key: &'static str,
    /// server, playback, thumbnails, security.
    pub group: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub setting_type: Type,
    pub min: Option<i64>,
    pub max: Option<i64>,
    /// Read when something starts: changes wait for a restart.
    pub restart: bool,
}

const fn def(
    key: &'static str,
    group: &'static str,
    label: &'static str,
    help: &'static str,
    setting_type: Type,
    range: Option<(i64, i64)>,
    restart: bool,
) -> Definition {
    let (min, max) = match range {
        Some((a, b)) => (Some(a), Some(b)),
        None => (None, None),
    };
    Definition {
        key,
        group,
        label,
        help,
        setting_type,
        min,
        max,
        restart,
    }
}

pub const DEFINITIONS: &[Definition] = &[
    def(
        "server.name",
        "server",
        "Server name",
        "Shown to apps looking for servers and signing in",
        Type::String,
        None,
        false,
    ),
    def(
        "server.endpoints",
        "server",
        "Addresses apps can use",
        "Apps try each and use the fastest; when not set, every address this machine has",
        Type::Origins,
        None,
        false,
    ),
    def(
        "discovery.enabled",
        "server",
        "Announce on the local network",
        "Apps on this network find the server by themselves (mDNS)",
        Type::Bool,
        None,
        true,
    ),
    def(
        "transcode.hardware",
        "playback",
        "Hardware acceleration",
        "Use NVENC, Quick Sync, AMF or VA-API where the server has them",
        Type::Bool,
        None,
        true,
    ),
    def(
        "segments.enabled",
        "playback",
        "Detect intros and credits",
        "Nightly, in the detection window",
        Type::Bool,
        None,
        false,
    ),
    def(
        "segments.threads",
        "playback",
        "Intro detection threads",
        "Fingerprints ffmpeg makes at once",
        Type::Int,
        Some((1, 32)),
        false,
    ),
    def(
        "trickplay.enabled",
        "thumbnails",
        "Make trickplay thumbnails",
        "Seek-bar previews",
        Type::Bool,
        None,
        true,
    ),
    def(
        "trickplay.width",
        "thumbnails",
        "Trickplay width (px)",
        "For files made from now on",
        Type::Int,
        Some((64, 1920)),
        false,
    ),
    def(
        "trickplay.interval-seconds",
        "thumbnails",
        "Trickplay interval (seconds)",
        "For files made from now on",
        Type::Int,
        Some((1, 600)),
        false,
    ),
    def(
        "trickplay.columns",
        "thumbnails",
        "Trickplay sheet columns",
        "",
        Type::Int,
        Some((1, 50)),
        false,
    ),
    def(
        "trickplay.rows",
        "thumbnails",
        "Trickplay sheet rows",
        "",
        Type::Int,
        Some((1, 50)),
        false,
    ),
    def(
        "trickplay.keyframes-only",
        "thumbnails",
        "Trickplay keyframes only",
        "Much faster, but frames repeat where keyframes are far apart",
        Type::Bool,
        None,
        false,
    ),
    def(
        "trickplay.max-concurrent",
        "thumbnails",
        "Trickplay workers",
        "Files made at once; half the cores, at most 4, when not set",
        Type::Int,
        Some((1, 16)),
        true,
    ),
    def(
        "chapters.images",
        "thumbnails",
        "Make chapter pictures",
        "",
        Type::Bool,
        None,
        false,
    ),
    def(
        "chapters.width",
        "thumbnails",
        "Chapter picture width (px)",
        "For files made from now on",
        Type::Int,
        Some((64, 1920)),
        false,
    ),
    def(
        "ffmpeg.nice",
        "thumbnails",
        "ffmpeg priority",
        "Niceness of every ffmpeg run (thumbnails, intros, transcodes): 0 normal, 19 lowest",
        Type::Int,
        Some((0, 19)),
        false,
    ),
];

/// Every setting group there is, in the order the API lists them.
pub const GROUPS: &[&str] = &["server", "playback", "thumbnails", "security"];

/// A setting's value, typed.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Str(String),
    Int(Option<i64>),
    Bool(bool),
    Origins(Vec<String>),
}

impl Value {
    /// As text, None staying None: `false` is a value here; an empty list is none.
    fn text(&self) -> Option<String> {
        match self {
            Value::Str(s) => Some(s.clone()),
            Value::Int(n) => n.map(|n| n.to_string()),
            Value::Bool(b) => Some(b.to_string()),
            Value::Origins(l) if l.is_empty() => None,
            Value::Origins(l) => Some(l.join(",")),
        }
    }
}

/// A setting's value in `settings`.
fn get(settings: &Settings, key: &str) -> Value {
    match key {
        "server.name" => Value::Str(settings.server_name.clone()),
        "server.endpoints" => Value::Origins(settings.server_endpoints.clone()),
        "discovery.enabled" => Value::Bool(settings.discovery_enabled),
        "transcode.hardware" => Value::Bool(settings.transcode_hardware),
        "segments.enabled" => Value::Bool(settings.segments_enabled),
        "segments.threads" => Value::Int(Some(settings.segments_threads.into())),
        "trickplay.enabled" => Value::Bool(settings.trickplay_enabled),
        "trickplay.width" => Value::Int(Some(settings.trickplay_width.into())),
        "trickplay.interval-seconds" => {
            Value::Int(Some(settings.trickplay_interval_seconds.into()))
        }
        "trickplay.columns" => Value::Int(Some(settings.trickplay_columns.into())),
        "trickplay.rows" => Value::Int(Some(settings.trickplay_rows.into())),
        "trickplay.keyframes-only" => Value::Bool(settings.trickplay_keyframes_only),
        "trickplay.max-concurrent" => Value::Int(settings.trickplay_workers.map(i64::from)),
        "chapters.images" => Value::Bool(settings.chapter_images_enabled),
        "chapters.width" => Value::Int(Some(settings.chapter_images_width.into())),
        "ffmpeg.nice" => Value::Int(Some(settings.ffmpeg_nice.into())),
        other => unreachable!("no setting {other}"),
    }
}

/// Puts a value into `settings`; ints are in range (checked by [`parse`]).
fn put(settings: &mut Settings, key: &str, value: Value) {
    let int = |v: &Value| match v {
        Value::Int(n) => n.map(|n| u32::try_from(n).unwrap_or(0)),
        _ => None,
    };
    let bool_of = |v: &Value| matches!(v, Value::Bool(true));
    match key {
        "server.name" => {
            if let Value::Str(s) = value {
                settings.server_name = s
            }
        }
        "server.endpoints" => {
            if let Value::Origins(l) = value {
                settings.server_endpoints = l
            }
        }
        "discovery.enabled" => settings.discovery_enabled = bool_of(&value),
        "transcode.hardware" => settings.transcode_hardware = bool_of(&value),
        "segments.enabled" => settings.segments_enabled = bool_of(&value),
        "segments.threads" => settings.segments_threads = int(&value).unwrap_or(4),
        "trickplay.enabled" => settings.trickplay_enabled = bool_of(&value),
        "trickplay.width" => settings.trickplay_width = int(&value).unwrap_or(320),
        "trickplay.interval-seconds" => {
            settings.trickplay_interval_seconds = int(&value).unwrap_or(10)
        }
        "trickplay.columns" => settings.trickplay_columns = int(&value).unwrap_or(10),
        "trickplay.rows" => settings.trickplay_rows = int(&value).unwrap_or(10),
        "trickplay.keyframes-only" => settings.trickplay_keyframes_only = bool_of(&value),
        "trickplay.max-concurrent" => settings.trickplay_workers = int(&value),
        "chapters.images" => settings.chapter_images_enabled = bool_of(&value),
        "chapters.width" => settings.chapter_images_width = int(&value).unwrap_or(320),
        "ffmpeg.nice" => settings.ffmpeg_nice = int(&value).unwrap_or(10),
        _ => {}
    }
}

fn definition(key: &str) -> Option<&'static Definition> {
    DEFINITIONS.iter().find(|d| d.key == key)
}

/// The defaults: the server's own values, before saved ones go over them.
fn defaults() -> Settings {
    Settings::default()
}

impl ServerSettings {
    pub fn new(db: Pool, settings: SharedSettings, locked_settings: Vec<String>) -> Self {
        ServerSettings {
            db,
            settings,
            locked: locked_settings.into(),
        }
    }

    fn locked(&self, key: &str) -> bool {
        self.locked.iter().any(|k| k == key)
    }
}

/// Parses a value as the API sends it (text); why it can't be used, if it can't.
pub fn parse(definition: &Definition, value: &str) -> Result<Value, String> {
    match definition.setting_type {
        Type::String => match value.trim() {
            "" => Err("can't be blank".into()),
            trimmed => Ok(Value::Str(trimmed.to_string())),
        },
        Type::Bool => match value {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err("must be true or false".into()),
        },
        Type::Int => {
            let (min, max) = (definition.min.unwrap_or(0), definition.max.unwrap_or(0));
            match value.trim().parse::<i64>() {
                Ok(n) if n >= min && n <= max => Ok(Value::Int(Some(n))),
                _ => Err(format!("must be a whole number from {min} to {max}")),
            }
        }
        Type::Origins => {
            let mut urls: Vec<String> = vec![];
            for url in value.split(',') {
                let url = url.trim().trim_end_matches('/').to_string();
                if !url.is_empty() && !urls.contains(&url) {
                    urls.push(url);
                }
            }
            let bad: Vec<&str> = urls
                .iter()
                .filter(|u| !address(u))
                .map(String::as_str)
                .collect();
            if urls.is_empty() {
                Err("can't be blank".into())
            } else if !bad.is_empty() {
                Err(format!(
                    "must be http:// or https:// addresses with no path: {}",
                    bad.join(", ")
                ))
            } else {
                Ok(Value::Origins(urls))
            }
        }
    }
}

/// An address a client can be pointed at: scheme, host and maybe a port, nothing more.
fn address(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if scheme != "http" && scheme != "https" {
        return false;
    }
    if rest.is_empty() || rest.contains(['/', '?', '#', '@']) {
        return false;
    }
    // host[:port], [v6]:port
    let host = if let Some(v6) = rest.strip_prefix('[') {
        match v6.split_once(']') {
            Some((h, after)) if after.is_empty() || after.strip_prefix(':').is_some_and(port) => h,
            _ => return false,
        }
    } else {
        match rest.rsplit_once(':') {
            Some((h, p)) if port(p) => h,
            Some(_) => return false,
            None => rest,
        }
    };
    !host.is_empty() && !host.contains(char::is_whitespace)
}

fn port(p: &str) -> bool {
    !p.is_empty()
        && p.chars().all(|c| c.is_ascii_digit())
        && p.parse::<u32>().is_ok_and(|n| n <= 65535)
}

impl ServerSettings {
    /// Admins' saved values over the defaults, into the live settings. For the server's start,
    /// after the migrations.
    pub async fn apply_saved(&self) -> anyhow::Result<()> {
        let saved: Vec<ServerSetting> = sqlx::query_as("SELECT * FROM server_settings")
            .fetch_all(&self.db)
            .await?;
        let mut settings = self.settings.get();
        for s in saved {
            match definition(&s.key) {
                None => tracing::warn!(
                    "Ignoring saved setting {}: thalia has no such setting any more",
                    s.key
                ),
                Some(_) if self.locked(&s.key) => tracing::warn!(
                    "Ignoring saved setting {}: it's locked by the config",
                    s.key
                ),
                Some(d) => match parse(d, &s.value) {
                    Ok(v) => put(&mut settings, d.key, v),
                    Err(e) => tracing::warn!("Ignoring saved setting {}: {e}", s.key),
                },
            }
        }
        self.settings.set(settings);
        Ok(())
    }
}

/// One server setting, as the admin forms show it (the API's `SettingEntry`).
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub key: String,
    pub group: String,
    pub label: String,
    pub help: String,
    pub setting_type: Type,
    pub default_value: Option<String>,
    pub restart: bool,
    pub min: Option<i64>,
    pub max: Option<i64>,
    /// What an admin saved; None when nothing was (the default applies), or when locked.
    pub value: Option<String>,
    /// default, file, or locked.
    pub source: String,
    /// A value is saved that the running server isn't using yet.
    pub pending_restart: bool,
}

impl ServerSettings {
    async fn saved(&self) -> sqlx::Result<HashMap<String, String>> {
        let rows: Vec<ServerSetting> = sqlx::query_as("SELECT * FROM server_settings")
            .fetch_all(&self.db)
            .await?;
        Ok(rows.into_iter().map(|s| (s.key, s.value)).collect())
    }

    fn setting(&self, d: &Definition, saved: &HashMap<String, String>) -> Setting {
        let value = saved.get(d.key).cloned();
        let is_locked = self.locked(d.key);
        let default = get(&defaults(), d.key).text();
        let running = get(&self.settings.get(), d.key).text();
        Setting {
            key: d.key.into(),
            group: d.group.into(),
            label: d.label.into(),
            help: d.help.into(),
            setting_type: d.setting_type,
            default_value: default.clone(),
            restart: d.restart,
            min: d.min,
            max: d.max,
            value: if is_locked { None } else { value.clone() },
            source: if is_locked {
                "locked"
            } else if value.is_some() {
                "file"
            } else {
                "default"
            }
            .into(),
            pending_restart: d.restart && !is_locked && value.or(default) != running,
        }
    }

    /// Every setting in `groups`, as the server has it now.
    pub async fn list(&self, groups: &[&str]) -> sqlx::Result<Vec<Setting>> {
        let saved = self.saved().await?;
        Ok(DEFINITIONS
            .iter()
            .filter(|d| groups.contains(&d.group))
            .map(|d| self.setting(d, &saved))
            .collect())
    }

    /// Saves `key`'s value (text, as the API sends it); None goes back to the default. A setting
    /// read as it's used takes effect at once.
    pub async fn save(&self, key: &str, value: Option<&str>) -> Result<Setting, SettingError> {
        let d = definition(key).ok_or(SettingError::NotFound)?;
        if self.locked(key) {
            return Err(SettingError::Locked);
        }
        let parsed = value
            .map(|v| parse(d, v).map_err(|e| SettingError::Invalid(FieldErrors::one("value", e))))
            .transpose()?;
        match &parsed {
            None => {
                sqlx::query("DELETE FROM server_settings WHERE key = ?")
                    .bind(key)
                    .execute(&self.db)
                    .await?;
            }
            Some(v) => {
                let text = v.text().unwrap_or_default();
                sqlx::query(
                "INSERT INTO server_settings (key, value, updated_at) VALUES (?, ?, ?) \
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            )
            .bind(key)
            .bind(text)
            .bind(Ts::now())
            .execute(&self.db)
            .await?;
            }
        }
        if !d.restart {
            let value = parsed.unwrap_or_else(|| get(&defaults(), key));
            self.settings.update(|s| put(s, key, value));
        }
        let saved = self.saved().await?;
        Ok(self.setting(d, &saved))
    }

    /// Saves a setting's value; None goes back to the default. Recorded in the audit log.
    pub async fn save_setting(
        &self,
        scope: &Scope,
        key: &str,
        value: Option<&str>,
    ) -> Result<Setting, SettingError> {
        let setting = self.save(key, value).await?;
        let detail = match value {
            Some(v) => format!("{key} = {v}"),
            None => format!("{key} back to its default"),
        };
        self.record_setting_changed(scope, &detail).await?;
        Ok(setting)
    }

    /// The audit log is the security module's; this writes the same row.
    async fn record_setting_changed(&self, scope: &Scope, detail: &str) -> sqlx::Result<()> {
        let detail: String = detail.chars().take(500).collect();
        sqlx::query(
            "INSERT INTO audit_events (type, user_id, username, ip, detail, inserted_at) \
         VALUES ('setting_changed', ?, ?, ?, ?, ?)",
        )
        .bind(scope.user.id)
        .bind(&scope.user.username)
        .bind(&scope.ip)
        .bind(detail)
        .bind(Ts::now())
        .execute(&self.db)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn saved_values_go_over_the_defaults_unless_locked() {
        let db = crate::db::connect_memory().await.unwrap();
        let live = SharedSettings::default();
        let settings = ServerSettings::new(db.clone(), live.clone(), vec!["ffmpeg.nice".into()]);
        settings.save("server.name", Some("hestia")).await.unwrap();
        assert_eq!(live.get().server_name, "hestia");
        assert!(matches!(
            settings.save("ffmpeg.nice", Some("3")).await,
            Err(SettingError::Locked)
        ));
        let restarted = SharedSettings::default();
        ServerSettings::new(db, restarted.clone(), vec![])
            .apply_saved()
            .await
            .unwrap();
        assert_eq!(restarted.get().server_name, "hestia");
    }

    #[test]
    fn addresses_have_no_path() {
        assert!(address("https://media.example.com"));
        assert!(address("http://100.101.102.103:4000"));
        assert!(address("http://[::1]:4000"));
        assert!(!address("media.example.com"));
        assert!(!address("https://media.example.com/thalia"));
        assert!(!address("ftp://media.example.com"));
        assert!(!address("http://host:port"));
    }

    #[test]
    fn origins_are_trimmed_and_deduplicated() {
        let d = definition("server.endpoints").unwrap();
        assert_eq!(
            parse(
                d,
                "https://media.example.com/, http://100.101.102.103:4000,https://media.example.com"
            ),
            Ok(Value::Origins(vec![
                "https://media.example.com".into(),
                "http://100.101.102.103:4000".into()
            ]))
        );
        assert_eq!(parse(d, " , "), Err("can't be blank".into()));
    }
}
