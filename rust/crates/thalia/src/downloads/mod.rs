//! Offline copies (Thalia.Downloads): the server transcodes a movie or episode to a smaller file
//! the user can save. Stubs in Thalia too: reads return empty data; changes are "not
//! implemented".
//!
//! OWNER: wave-1 media-core agent.

use chrono::{DateTime, Utc};

use crate::error::{ApiError, ApiResult};
use crate::scope::Scope;

/// A size a download can be made in (the API's `DownloadProfile`). The video is scaled down to
/// fit `max_width` x `max_height`, never up. Bitrates are caps, in bits/s; `bytes_per_hour` is
/// about how big an hour of it is, at most.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    /// high, medium, low.
    pub id: String,
    /// What to call it ("1080p").
    pub label: String,
    pub max_width: u32,
    pub max_height: u32,
    pub video_bitrate: u64,
    pub audio_bitrate: u64,
    pub bytes_per_hour: u64,
}

/// An offline copy of a movie or episode (the API's `Download`).
#[derive(Clone, Debug, PartialEq)]
pub struct Download {
    /// A UUID.
    pub id: String,
    pub item_id: i64,
    /// The file it's made from.
    pub file_id: i64,
    /// high, medium, low.
    pub profile: String,
    /// queued, running, ready, failed.
    pub status: String,
    /// 0.0..1.0.
    pub progress: f64,
    /// Once ready.
    pub size_bytes: Option<u64>,
    /// Once failed.
    pub error: Option<String>,
    /// Once ready.
    pub url: Option<String>,
    /// movie, episode.
    pub item_type: String,
    pub title: String,
    /// Episodes only.
    pub show_title: Option<String>,
    pub season_number: Option<i64>,
    pub episode_number: Option<i64>,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
}

/// The sizes a download can be made in.
pub fn list_profiles(_scope: &Scope) -> Vec<Profile> {
    vec![]
}

/// The user's downloads, newest first.
pub fn list_downloads(_scope: &Scope) -> Vec<Download> {
    vec![]
}

/// Starts making a download of a movie or episode in a profile (high, medium, low).
pub fn request_download(_scope: &Scope, _item_id: i64, _profile: &str) -> ApiResult<Download> {
    Err(ApiError::not_implemented())
}

/// Cancels a download being made, or deletes a finished one.
pub fn delete_download(_scope: &Scope, _id: &str) -> ApiResult<()> {
    Err(ApiError::not_implemented())
}
