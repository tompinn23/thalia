//! One struct per table, field for field (see `migrations/`). Enum-like columns are kept as the
//! strings stored; JSON columns as `Json<_>` of the shape the Elixir schemas wrote. Domain
//! modules add their own types and queries on top; these are only the rows.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::FromRow;
use sqlx::types::Json;

use super::{Numeric, Ts, TsUsec};

// ---- accounts ----

#[derive(Clone, Debug, FromRow, Serialize)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub email: Option<String>,
    #[serde(skip)]
    pub hashed_password: Option<String>,
    /// "user" or "admin".
    pub role: String,
    pub disabled: bool,
    pub confirmed_at: Option<Ts>,
    pub inserted_at: Ts,
    pub updated_at: Ts,
}

impl User {
    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }
}

#[derive(Clone, Debug, FromRow)]
pub struct UserToken {
    pub id: i64,
    pub user_id: i64,
    pub token: Vec<u8>,
    pub context: String,
    pub sent_to: Option<String>,
    pub authenticated_at: Option<Ts>,
    pub inserted_at: Ts,
}

// ---- oauth / security ----

#[derive(Clone, Debug, FromRow)]
pub struct OAuthClient {
    /// A UUID, as text.
    pub client_id: String,
    pub name: String,
    pub redirect_uris: Json<Vec<String>>,
    pub scopes: Json<Vec<String>>,
    pub grant_types: Json<Vec<String>>,
    pub built_in: bool,
    pub inserted_at: Ts,
    pub updated_at: Ts,
}

#[derive(Clone, Debug, FromRow)]
pub struct OAuthAuthorizationCode {
    pub id: i64,
    pub code_hash: Vec<u8>,
    pub client_id: String,
    pub user_id: i64,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub scopes: Json<Vec<String>>,
    pub nonce: Option<String>,
    pub auth_time: Ts,
    pub expires_at: Ts,
    pub used_at: Option<Ts>,
    pub family_id: Option<String>,
    pub inserted_at: Ts,
}

#[derive(Clone, Debug, FromRow)]
pub struct OAuthDeviceCode {
    pub id: i64,
    pub device_code_hash: Vec<u8>,
    pub user_code: String,
    pub client_id: String,
    pub scopes: Json<Vec<String>>,
    /// "pending", "approved", "denied".
    pub status: String,
    pub user_id: Option<i64>,
    pub auth_time: Option<Ts>,
    pub interval: i64,
    pub last_polled_at: Option<Ts>,
    pub expires_at: Ts,
    pub used_at: Option<Ts>,
    pub inserted_at: Ts,
    pub updated_at: Ts,
}

#[derive(Clone, Debug, FromRow)]
pub struct OAuthRefreshToken {
    pub id: i64,
    pub token_hash: Vec<u8>,
    pub family_id: String,
    pub client_id: String,
    pub user_id: i64,
    pub scopes: Json<Vec<String>>,
    pub auth_time: Ts,
    pub user_agent: Option<String>,
    pub last_used_at: Option<Ts>,
    pub expires_at: Ts,
    /// When it was first used.
    pub replaced_at: Option<Ts>,
    pub revoked_at: Option<Ts>,
    pub inserted_at: Ts,
    /// The token this one was given for; None for a sign-in's first.
    pub parent_id: Option<i64>,
}

#[derive(Clone, Debug, FromRow)]
pub struct SigningKey {
    pub kid: String,
    /// "access_token" or "media_url".
    #[sqlx(rename = "use")]
    pub key_use: String,
    pub alg: String,
    /// The private key as a JWK (JSON, as JOSE wrote it).
    pub private_jwk: String,
    pub activates_at: Ts,
    pub retired_at: Option<Ts>,
    pub inserted_at: Ts,
}

#[derive(Clone, Debug, FromRow)]
pub struct AuditEvent {
    pub id: i64,
    #[sqlx(rename = "type")]
    pub event_type: String,
    pub user_id: Option<i64>,
    pub username: Option<String>,
    pub actor_id: Option<i64>,
    pub client_id: Option<String>,
    pub ip: Option<String>,
    pub detail: Option<String>,
    pub inserted_at: Ts,
}

// ---- libraries ----

#[derive(Clone, Debug, FromRow)]
pub struct Library {
    pub id: i64,
    pub name: String,
    /// "movies" or "shows" (see Thalia.Media.Library).
    #[sqlx(rename = "type")]
    pub library_type: String,
    /// Thalia.Media.LibraryNaming, as a map; None for the defaults.
    pub naming: Option<Json<Value>>,
    pub scan_interval_minutes: Option<i64>,
    pub auto_trickplay: bool,
    pub inserted_at: Ts,
    pub updated_at: Ts,
}

#[derive(Clone, Debug, FromRow)]
pub struct LibraryRoot {
    pub id: i64,
    pub library_id: i64,
    pub path: String,
    pub inserted_at: Ts,
}

#[derive(Clone, Debug, FromRow)]
pub struct MediaFile {
    pub id: i64,
    pub library_id: i64,
    pub path: String,
    pub size_bytes: i64,
    pub mtime: Ts,
    pub container: Option<String>,
    pub duration_ms: Option<i64>,
    pub bit_rate: Option<i64>,
    pub probe_error: Option<String>,
    pub probe_version: Option<i64>,
    pub probed_at: Option<Ts>,
    /// Thalia.Media.MediaStream embeds, as Ecto wrote them.
    pub streams: Json<Vec<Value>>,
    /// Thalia.Media.Chapter embeds.
    pub chapters: Json<Vec<Value>>,
    pub added_at: Ts,
    pub updated_at: Ts,
}

#[derive(Clone, Debug, FromRow)]
pub struct Scan {
    pub id: i64,
    pub library_id: i64,
    /// "queued", "running", "completed", "failed", "cancelled" (see Thalia.Libraries.Scan).
    pub status: String,
    pub queued_at: TsUsec,
    pub started_at: Option<TsUsec>,
    pub finished_at: Option<TsUsec>,
    pub files_found: i64,
    pub files_added: i64,
    pub files_updated: i64,
    pub files_unchanged: i64,
    pub files_removed: i64,
    pub files_failed: i64,
    pub keyframes_total: i64,
    pub keyframes_done: i64,
    pub error: Option<String>,
}

#[derive(Clone, Debug, FromRow)]
pub struct Item {
    pub id: i64,
    pub library_id: i64,
    pub parent_id: Option<i64>,
    pub key: String,
    /// "movie", "show", "season", "episode".
    #[sqlx(rename = "type")]
    pub item_type: String,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i64>,
    pub season_number: Option<i64>,
    pub episode_number: Option<i64>,
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<String>,
    pub tvdb_id: Option<String>,
    pub content_updated_at: Option<Ts>,
    pub added_at: Ts,
    pub updated_at: Ts,
}

#[derive(Clone, Debug, FromRow)]
pub struct ItemFile {
    pub item_id: i64,
    pub file_id: i64,
}

#[derive(Clone, Debug, FromRow)]
pub struct WatchState {
    pub user_id: i64,
    pub item_id: i64,
    pub position_ms: i64,
    pub played: bool,
    pub play_count: i64,
    pub last_played_at: Option<Ts>,
    pub updated_at: Ts,
}

#[derive(Clone, Debug, FromRow)]
pub struct ItemList {
    pub id: i64,
    /// "collection" or "playlist".
    pub kind: String,
    pub owner_id: Option<i64>,
    pub name: String,
    pub overview: Option<String>,
    /// "manual" or "tmdb".
    pub source: String,
    pub external_id: Option<String>,
    pub created_at: Ts,
    pub updated_at: Ts,
}

#[derive(Clone, Debug, FromRow)]
pub struct ItemListItem {
    pub list_id: i64,
    pub item_id: i64,
    pub position: i64,
    pub added_at: Ts,
}

#[derive(Clone, Debug, FromRow)]
pub struct UserPreferences {
    pub user_id: i64,
    pub audio_languages: Json<Vec<String>>,
    pub subtitle_languages: Json<Vec<String>>,
    /// "off", "forced", "always", ... (see Thalia.Preferences.Playback).
    pub subtitle_mode: String,
}

// ---- metadata ----

#[derive(Clone, Debug, FromRow)]
pub struct MetadataProvider {
    pub id: i64,
    /// "local", "sonarr", "radarr", "fanart".
    pub kind: String,
    pub name: String,
    pub url: Option<String>,
    pub api_key: Option<String>,
    pub position: i64,
    pub enabled: bool,
    pub inserted_at: Ts,
    pub updated_at: Ts,
}

#[derive(Clone, Debug, FromRow)]
pub struct ItemMetadata {
    pub item_id: i64,
    pub title: Option<String>,
    pub overview: Option<String>,
    pub genres: Json<Vec<String>>,
    /// NUMERIC column: SQLite may hand back an integer for a whole number.
    pub rating: Option<Numeric>,
    pub air_date: Option<chrono::NaiveDate>,
    pub network: Option<String>,
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<String>,
    pub tvdb_id: Option<String>,
    pub collection_id: Option<String>,
    pub collection_name: Option<String>,
    /// kind ("poster", "backdrop", ...) to image info, as Thalia.Metadata.ItemMetadata wrote it.
    pub images: Json<Value>,
    pub sources: Json<Vec<String>>,
    pub asked: Json<Vec<String>>,
    pub fetched_at: Ts,
    pub content_rating: Option<String>,
    pub original_title: Option<String>,
    pub status: Option<String>,
    pub trailer_url: Option<String>,
    pub ratings: Json<Vec<Value>>,
    pub people: Json<Vec<Value>>,
}

// ---- media extras ----

#[derive(Clone, Debug, FromRow)]
pub struct SubtitleFile {
    pub id: i64,
    pub file_id: i64,
    pub path: String,
    pub size_bytes: i64,
    pub mtime: Ts,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub default: bool,
    pub forced: bool,
}

#[derive(Clone, Debug, FromRow)]
pub struct TrickplayFailure {
    pub file_id: i64,
    pub size_bytes: i64,
    pub mtime: Ts,
    pub message: String,
    pub failed_at: Ts,
}

#[derive(Clone, Debug, FromRow)]
pub struct MediaSegment {
    pub id: i64,
    pub file_id: i64,
    /// "intro", "credits", ...
    #[sqlx(rename = "type")]
    pub segment_type: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub source: String,
    pub confidence: Numeric,
    pub created_at: Ts,
}

#[derive(Clone, Debug, FromRow)]
pub struct SegmentAnalysis {
    pub file_id: i64,
    pub size_bytes: i64,
    pub mtime: Ts,
    pub version: i64,
    pub analyzed_at: Ts,
}

#[derive(Clone, Debug, FromRow)]
pub struct FileKeyframes {
    pub file_id: i64,
    pub stream_index: i64,
    pub size_bytes: i64,
    pub mtime: Ts,
    pub keyframes_ms: Json<Vec<i64>>,
    /// "packets" or "index".
    pub source: String,
}

#[derive(Clone, Debug, FromRow, Serialize, Deserialize)]
pub struct ServerSetting {
    pub key: String,
    pub value: String,
    pub updated_at: Ts,
}
