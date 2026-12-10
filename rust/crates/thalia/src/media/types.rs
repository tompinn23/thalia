//! The media context's structs: items with what's computed about them (Thalia.Media.Item,
//! WatchState), libraries with their folders (Library, LibraryRoot, LibraryNaming), media files
//! with their streams and chapters as stored (MediaFile, MediaStream, Chapter), subtitle files and
//! what a playback answers (Playback, SubtitleTrack).
//!
//! The embeds (`MediaStream`, `Chapter`, `LibraryNaming`) serialize with the Elixir field names,
//! exactly as Ecto wrote them into their JSON columns, nulls included.

use serde::{Deserialize, Serialize};
use sqlx::types::Json;

use crate::db::Ts;
use crate::db::models;

// ---- items ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemType {
    Movie,
    Show,
    Season,
    Episode,
}

impl ItemType {
    pub fn as_str(self) -> &'static str {
        match self {
            ItemType::Movie => "movie",
            ItemType::Show => "show",
            ItemType::Season => "season",
            ItemType::Episode => "episode",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "movie" => Some(ItemType::Movie),
            "show" => Some(ItemType::Show),
            "season" => Some(ItemType::Season),
            "episode" => Some(ItemType::Episode),
            _ => None,
        }
    }

    /// Shows and seasons hold episodes; movies and episodes are played.
    pub fn is_container(self) -> bool {
        matches!(self, ItemType::Show | ItemType::Season)
    }
}

/// One user's progress through an item; for shows and seasons, rolled up from their episodes.
/// Renders as the API's `WatchState`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WatchState {
    /// Where to resume; 0 = from the start (always 0 for shows and seasons).
    pub position_ms: i64,
    /// Finished at least once or marked played (movies/episodes); every episode played
    /// (shows/seasons).
    pub played: bool,
    /// Times finished; for shows and seasons the total over their episodes.
    pub play_count: i64,
    pub last_played_at: Option<Ts>,
    /// Shows and seasons only: episodes not yet played.
    pub unplayed_count: Option<i64>,
}

/// One site's score (Thalia.Metadata.Rating), as stored in `item_metadata.ratings`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rating {
    /// imdb, tmdb, trakt, metacritic, rotten_tomatoes.
    pub source: String,
    pub value: f64,
    #[serde(default)]
    pub votes: Option<i64>,
}

/// Someone in an item's cast or crew (Thalia.Metadata.Person), as stored in
/// `item_metadata.people`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Person {
    pub name: String,
    /// actor, director, writer, producer, composer.
    pub kind: String,
    #[serde(default)]
    pub role: Option<String>,
    /// A headshot's URL.
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub tmdb_id: Option<String>,
}

/// Something in a library: a movie, or a show with its seasons and episodes (Thalia.Media.Item),
/// with what Thalia.Media.ItemQuery computes: counts, duration, metadata and the caller's watch
/// state. Renders as the API's `Item`.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: i64,
    pub library_id: i64,
    pub parent_id: Option<i64>,
    /// Identity within the library, e.g. "show:imdb:tt0436992/season:1".
    pub key: String,
    pub item_type: ItemType,
    pub title: String,
    /// Lower case, accents folded, leading article dropped ("The Office" -> "office").
    pub sort_title: String,
    pub year: Option<i64>,
    pub season_number: Option<i64>,
    pub episode_number: Option<i64>,
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<String>,
    pub tvdb_id: Option<String>,
    /// When the first file was written (a show's: its earliest episode's).
    pub added_at: Ts,
    /// When the scanner last touched it.
    pub updated_at: Ts,
    /// When the newest file was written; "recently added" orders by it.
    pub content_updated_at: Option<Ts>,
    /// Seasons of a show, episodes of a season; 0 for movies and episodes.
    pub child_count: i64,
    /// Episodes of a show or season; None for movies and episodes.
    pub episode_count: Option<i64>,
    /// Movies and episodes: the longest of their files.
    pub duration_ms: Option<i64>,
    /// Which artwork kinds there are, alphabetically: backdrop, banner, logo, poster, thumb.
    pub images: Vec<String>,
    pub overview: Option<String>,
    pub genres: Vec<String>,
    /// 0.0..10.0.
    pub rating: Option<f64>,
    /// First aired, or released (movies).
    pub air_date: Option<chrono::NaiveDate>,
    /// TV network, or a movie's studio.
    pub network: Option<String>,
    pub content_rating: Option<String>,
    pub original_title: Option<String>,
    /// continuing, ended, upcoming.
    pub status: Option<String>,
    pub trailer_url: Option<String>,
    pub ratings: Vec<Rating>,
    /// The current user's progress; None when not loaded.
    pub watch: Option<WatchState>,
}

impl Item {
    /// An item as the row has it, nothing computed: for building items in tests and helpers.
    pub fn from_row(row: &models::Item) -> Self {
        Item {
            id: row.id,
            library_id: row.library_id,
            parent_id: row.parent_id,
            key: row.key.clone(),
            item_type: ItemType::parse(&row.item_type).unwrap_or(ItemType::Movie),
            title: row.title.clone(),
            sort_title: row.sort_title.clone(),
            year: row.year,
            season_number: row.season_number,
            episode_number: row.episode_number,
            imdb_id: row.imdb_id.clone(),
            tmdb_id: row.tmdb_id.clone(),
            tvdb_id: row.tvdb_id.clone(),
            added_at: row.added_at,
            updated_at: row.updated_at,
            content_updated_at: row.content_updated_at,
            child_count: 0,
            episode_count: None,
            duration_ms: None,
            images: vec![],
            overview: None,
            genres: vec![],
            rating: None,
            air_date: None,
            network: None,
            content_rating: None,
            original_title: None,
            status: None,
            trailer_url: None,
            ratings: vec![],
            watch: None,
        }
    }

    pub fn has_image(&self, kind: &str) -> bool {
        self.images.iter().any(|k| k == kind)
    }
}

/// A page of items: the API's `ItemPage`. `total` counts every match, not just this page.
#[derive(Clone, Debug)]
pub struct ItemPage {
    pub items: Vec<Item>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

// ---- libraries ----

/// Sonarr/Radarr-style templates tried before the built-in filename patterns
/// (Thalia.Media.LibraryNaming). Blank templates are None.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryNaming {
    #[serde(default)]
    pub show_folder: Option<String>,
    #[serde(default)]
    pub season_folder: Option<String>,
    #[serde(default)]
    pub episode: Option<String>,
    #[serde(default)]
    pub movie_folder: Option<String>,
    #[serde(default)]
    pub movie_file: Option<String>,
}

/// One folder a library is read from, as an absolute path on the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryRoot {
    pub id: i64,
    pub path: String,
}

/// A library: a named set of folders holding either movies or TV shows, with its folders
/// (oldest first). Renders as the API's `Library`.
#[derive(Clone, Debug, PartialEq)]
pub struct Library {
    pub id: i64,
    pub name: String,
    /// "movies" or "shows".
    pub library_type: String,
    pub roots: Vec<LibraryRoot>,
    pub naming: Option<LibraryNaming>,
    pub scan_interval_minutes: Option<i64>,
    pub auto_trickplay: bool,
    pub created_at: Ts,
    pub updated_at: Ts,
}

impl Library {
    pub fn from_row(row: models::Library, roots: Vec<LibraryRoot>) -> Self {
        Library {
            id: row.id,
            name: row.name,
            library_type: row.library_type,
            roots,
            naming: row
                .naming
                .and_then(|Json(v)| serde_json::from_value::<Option<LibraryNaming>>(v).ok())
                .flatten(),
            scan_interval_minutes: row.scan_interval_minutes,
            auto_trickplay: row.auto_trickplay,
            created_at: row.inserted_at,
            updated_at: row.updated_at,
        }
    }
}

// ---- media files and their embeds ----

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamType {
    Video,
    Audio,
    Subtitle,
    Data,
    Attachment,
    #[default]
    Unknown,
}

impl StreamType {
    pub fn as_str(self) -> &'static str {
        match self {
            StreamType::Video => "video",
            StreamType::Audio => "audio",
            StreamType::Subtitle => "subtitle",
            StreamType::Data => "data",
            StreamType::Attachment => "attachment",
            StreamType::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DynamicRange {
    Sdr,
    Hdr10,
    Hlg,
    DolbyVision,
    DolbyVisionHdr10,
    DolbyVisionHlg,
    DolbyVisionSdr,
}

impl DynamicRange {
    pub fn as_str(self) -> &'static str {
        match self {
            DynamicRange::Sdr => "sdr",
            DynamicRange::Hdr10 => "hdr10",
            DynamicRange::Hlg => "hlg",
            DynamicRange::DolbyVision => "dolby_vision",
            DynamicRange::DolbyVisionHdr10 => "dolby_vision_hdr10",
            DynamicRange::DolbyVisionHlg => "dolby_vision_hlg",
            DynamicRange::DolbyVisionSdr => "dolby_vision_sdr",
        }
    }

    pub fn is_dolby_vision(self) -> bool {
        matches!(
            self,
            DynamicRange::DolbyVision
                | DynamicRange::DolbyVisionHdr10
                | DynamicRange::DolbyVisionHlg
                | DynamicRange::DolbyVisionSdr
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldOrder {
    Progressive,
    Tt,
    Bb,
    Tb,
    Bt,
}

impl FieldOrder {
    pub fn as_str(self) -> &'static str {
        match self {
            FieldOrder::Progressive => "progressive",
            FieldOrder::Tt => "tt",
            FieldOrder::Bb => "bb",
            FieldOrder::Tb => "tb",
            FieldOrder::Bt => "bt",
        }
    }
}

/// How demanding a text subtitle is to draw (ASS/SSA only are measured).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Complexity {
    Plain,
    Styled,
    Typeset,
}

impl Complexity {
    pub fn as_str(self) -> &'static str {
        match self {
            Complexity::Plain => "plain",
            Complexity::Styled => "styled",
            Complexity::Typeset => "typeset",
        }
    }
}

/// One stream of a file (Thalia.Media.MediaStream): enough for badges and for deciding how to
/// play it. Fields that don't apply to the stream's type are None. Stored inside its media file's
/// `streams` JSON column with these field names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaStream {
    #[serde(default)]
    pub stream_index: i64,
    #[serde(rename = "type", default)]
    pub stream_type: StreamType,
    /// FFmpeg's name (h264, hevc, eac3, subrip, webvtt ...).
    #[serde(default)]
    pub codec: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    /// ISO 639-2 as tagged.
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub default: bool,
    #[serde(default)]
    pub forced: bool,
    /// Cover art stored as a one-picture "video" stream, not playable video.
    #[serde(default)]
    pub attached_pic: bool,
    /// A subtitle file next to the media rather than a stream inside it.
    #[serde(default)]
    pub external: bool,
    #[serde(default)]
    pub bit_rate: Option<i64>,
    #[serde(default)]
    pub width: Option<i64>,
    #[serde(default)]
    pub height: Option<i64>,
    #[serde(default)]
    pub frame_rate: Option<f64>,
    #[serde(default)]
    pub dynamic_range: Option<DynamicRange>,
    #[serde(default)]
    pub bit_depth: Option<i64>,
    /// FFmpeg's raw codec level (H.264 x10, HEVC x30).
    #[serde(default)]
    pub level: Option<i64>,
    #[serde(default)]
    pub field_order: Option<FieldOrder>,
    #[serde(default)]
    pub channels: Option<i64>,
    #[serde(default)]
    pub channel_layout: Option<String>,
    #[serde(default)]
    pub sample_rate: Option<i64>,
    #[serde(default)]
    pub complexity: Option<Complexity>,
}

impl Default for MediaStream {
    fn default() -> Self {
        MediaStream {
            stream_index: 0,
            stream_type: StreamType::Unknown,
            codec: None,
            profile: None,
            language: None,
            title: None,
            default: false,
            forced: false,
            attached_pic: false,
            external: false,
            bit_rate: None,
            width: None,
            height: None,
            frame_rate: None,
            dynamic_range: None,
            bit_depth: None,
            level: None,
            field_order: None,
            channels: None,
            channel_layout: None,
            sample_rate: None,
            complexity: None,
        }
    }
}

impl MediaStream {
    /// The main video: the default video stream that isn't cover art, else the first such.
    pub fn main_video(streams: &[MediaStream]) -> Option<&MediaStream> {
        let mut videos = streams
            .iter()
            .filter(|s| s.stream_type == StreamType::Video && !s.attached_pic);
        let first = videos.clone().next();
        videos.find(|s| s.default).or(first)
    }
}

/// A chapter of a file, as its container marks it (Thalia.Media.Chapter). Stored inside its
/// media file's `chapters` JSON column.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chapter {
    #[serde(default)]
    pub start_ms: i64,
    #[serde(default)]
    pub end_ms: i64,
    #[serde(default)]
    pub title: Option<String>,
}

/// A video file found by a scan, and what probing it found (Thalia.Media.MediaFile), with its
/// streams and chapters decoded. Renders as the API's `MediaFile`.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaFile {
    pub id: i64,
    pub library_id: i64,
    /// Absolute, on the server.
    pub path: String,
    pub size_bytes: i64,
    /// The file's modification time when probed.
    pub mtime: Ts,
    /// FFmpeg demuxer name(s), e.g. "matroska,webm".
    pub container: Option<String>,
    pub duration_ms: Option<i64>,
    /// Overall, bits/s.
    pub bit_rate: Option<i64>,
    /// Why it couldn't be probed (such files aren't linked to items).
    pub probe_error: Option<String>,
    /// The prober that read it; files read by an older one are probed again.
    pub probe_version: Option<i64>,
    pub probed_at: Option<Ts>,
    pub added_at: Ts,
    pub updated_at: Ts,
    pub streams: Vec<MediaStream>,
    pub chapters: Vec<Chapter>,
}

impl From<models::MediaFile> for MediaFile {
    fn from(row: models::MediaFile) -> Self {
        let streams = row
            .streams
            .0
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect();
        let chapters = row
            .chapters
            .0
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect();
        MediaFile {
            id: row.id,
            library_id: row.library_id,
            path: row.path,
            size_bytes: row.size_bytes,
            mtime: row.mtime,
            container: row.container,
            duration_ms: row.duration_ms,
            bit_rate: row.bit_rate,
            probe_error: row.probe_error,
            probe_version: row.probe_version,
            probed_at: row.probed_at,
            added_at: row.added_at,
            updated_at: row.updated_at,
            streams,
            chapters,
        }
    }
}

/// Streams as the JSON column stores them (what Ecto's `embeds_many` wrote).
pub fn streams_json(streams: &[MediaStream]) -> Json<Vec<serde_json::Value>> {
    Json(
        streams
            .iter()
            .map(|s| serde_json::to_value(s).expect("a stream serializes"))
            .collect(),
    )
}

/// Chapters as the JSON column stores them.
pub fn chapters_json(chapters: &[Chapter]) -> Json<Vec<serde_json::Value>> {
    Json(
        chapters
            .iter()
            .map(|c| serde_json::to_value(c).expect("a chapter serializes"))
            .collect(),
    )
}

// ---- playback answers ----

/// How a subtitle reaches the device (Thalia.Media.SubtitleTrack): `url` is set for
/// `external`/`convert`, in `format`; `fonts` are URLs of fonts an ASS track's file carries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SubtitleTrack {
    pub stream_index: i64,
    /// external, convert, burn, none.
    pub delivery: String,
    /// srt, ass, vtt.
    pub format: Option<String>,
    pub url: Option<String>,
    pub fonts: Vec<String>,
}

/// How an item will play on a device (Thalia.Media.Playback): the API's `PlaybackResponse`.
/// `method` is direct, remux, transcode or unplayable; for remux and transcode `url` is the HLS
/// master playlist and `session` the ffmpeg session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playback {
    pub method: String,
    pub file_id: Option<i64>,
    pub url: Option<String>,
    pub session: Option<String>,
    pub audio_stream: Option<i64>,
    pub subtitle: Option<SubtitleTrack>,
    /// Why it isn't direct play, cheapest problem first; empty for direct play.
    pub reasons: Vec<String>,
}

/// A movie or episode with the season and show an episode belongs to.
#[derive(Clone, Debug)]
pub struct WatchEntry {
    pub item: Item,
    pub season: Option<Item>,
    pub show: Option<Item>,
}

/// Everything the watch pages and playback need: a movie or episode, its parents and files.
#[derive(Clone, Debug)]
pub struct WatchInfo {
    pub item: Item,
    pub season: Option<Item>,
    pub show: Option<Item>,
    pub files: Vec<MediaFile>,
}

/// An item with the items above it, its cast and crew, and for a show or season what to play.
#[derive(Clone, Debug)]
pub struct ItemDetail {
    pub item: Item,
    /// Outermost first: an episode's show, then its season.
    pub ancestors: Vec<Item>,
    pub people: Vec<Person>,
    pub next_up: Option<Item>,
}

/// A show page: seasons in order (numbered, then specials), the one on screen and its episodes,
/// and what the big Play button plays.
#[derive(Clone, Debug)]
pub struct ShowPage {
    pub show: Item,
    pub seasons: Vec<Item>,
    pub season: Option<Item>,
    pub episodes: Vec<Item>,
    pub up_next: Option<UpNext>,
}

#[derive(Clone, Debug)]
pub struct UpNext {
    pub episode: Item,
    pub season: Option<Item>,
}

/// One row of the home page: a library's newest additions.
#[derive(Clone, Debug)]
pub struct LibraryRow {
    pub library: Library,
    pub recent: Vec<Item>,
    pub total: i64,
}

/// One slide of the home page banner: something being watched (`continue`) or a recent
/// addition (`new`). Slides need a backdrop.
#[derive(Clone, Debug)]
pub struct HeroSlide {
    pub kind: &'static str,
    pub entry: WatchEntry,
    pub library_name: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Dashboard {
    pub hero: Vec<HeroSlide>,
    pub rows: Vec<LibraryRow>,
    pub continue_watching: Vec<WatchEntry>,
}

/// Subtitle stream of a media file, embedded or a sidecar file next to it.
#[derive(Clone, Debug)]
pub struct SubtitleSource {
    pub file: MediaFile,
    pub stream: MediaStream,
    pub sidecar: Option<models::SubtitleFile>,
}
