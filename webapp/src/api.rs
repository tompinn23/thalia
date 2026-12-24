//! `/api/v1` (docs/openapi.yaml), called as the signed-in browser: the session cookie goes
//! along by itself, and `x-csrf` lets writes through.
//!
//! The types hold the fields this app uses.

pub mod admin;

use std::collections::BTreeMap;

use gloo_net::http::{Method, RequestBuilder};
use leptos::prelude::window;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{method} {path} got no answer: {reason}")]
    Network {
        method: Method,
        path: String,
        reason: String,
    },
    #[error("{method} {path} failed ({status}): {body}")]
    Status {
        method: Method,
        path: String,
        status: u16,
        body: String,
    },
    #[error("{method} {path} answered something else than expected: {reason}")]
    Decode {
        method: Method,
        path: String,
        reason: String,
    },
}

impl ApiError {
    pub fn is_not_found(&self) -> bool {
        matches!(self, ApiError::Status { status: 404, .. })
    }

    /// What to tell someone whose action failed: the server's own words when it answered.
    pub fn explanation(&self) -> String {
        let ApiError::Status { body, .. } = self else {
            return self.to_string();
        };
        if let Ok(FieldErrors { details }) = serde_json::from_str(body)
            && !details.is_empty()
        {
            let fields = details
                .into_iter()
                .map(|(field, messages)| format!("{field} {}", messages.join(", ")));
            return fields.collect::<Vec<_>>().join("; ");
        }
        match serde_json::from_str(body) {
            Ok(ErrorBody { title }) => title,
            Err(_) => self.to_string(),
        }
    }
}

#[derive(Deserialize)]
struct ErrorBody {
    title: String,
}

/// The answer to a request with invalid fields: what's wrong with each.
#[derive(Deserialize)]
struct FieldErrors {
    details: BTreeMap<String, Vec<String>>,
}

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LibraryType {
    Movies,
    Shows,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Library {
    pub id: i64,
    pub name: String,
    #[serde(rename = "type")]
    pub library_type: LibraryType,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Me {
    pub id: i64,
    pub username: String,
    pub role: Role,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    User,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemType {
    Movie,
    Show,
    Season,
    Episode,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchState {
    pub position_ms: i64,
    pub played: bool,
    pub last_played_at: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RatingSource {
    Imdb,
    Tmdb,
    Trakt,
    Metacritic,
    RottenTomatoes,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Rating {
    pub source: RatingSource,
    pub value: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: i64,
    pub parent_id: Option<i64>,
    #[serde(rename = "type")]
    pub item_type: ItemType,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i64>,
    pub season_number: Option<i64>,
    pub episode_number: Option<i64>,
    /// `2019-05-01`
    pub air_date: Option<String>,
    pub child_count: i64,
    pub episode_count: Option<i64>,
    pub duration_ms: Option<i64>,
    pub images: Vec<String>,
    pub overview: Option<String>,
    pub genres: Vec<String>,
    pub rating: Option<f64>,
    pub ratings: Vec<Rating>,
    pub network: Option<String>,
    pub content_rating: Option<String>,
    pub status: Option<String>,
    pub trailer_url: Option<String>,
    pub watch: WatchState,
    pub watchlisted: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ItemPage {
    pub items: Vec<Item>,
    pub total: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PersonKind {
    Actor,
    Director,
    Writer,
    Producer,
    Composer,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    pub name: String,
    pub kind: PersonKind,
    pub role: Option<String>,
    pub has_image: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Ancestor {
    pub id: i64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemDetail {
    #[serde(flatten)]
    pub item: Item,
    /// Outermost first: an episode's show, then its season.
    pub ancestors: Vec<Ancestor>,
    pub people: Vec<Person>,
    /// A show's episode to play.
    pub next_up: Option<Item>,
    /// The episode after this one.
    pub next_episode: Option<Item>,
}

/// A movie, or an episode with its show.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct HomeEntry {
    pub item: Item,
    pub show: Option<Item>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SlideKind {
    Continue,
    New,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Slide {
    pub kind: SlideKind,
    pub entry: HomeEntry,
    pub library_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct HomeLibrary {
    pub id: i64,
    pub name: String,
    pub recent: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Home {
    pub hero: Vec<Slide>,
    pub continue_watching: Vec<HomeEntry>,
    pub libraries: Vec<HomeLibrary>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamType {
    Video,
    Audio,
    Subtitle,
    Data,
    Attachment,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DynamicRange {
    Sdr,
    Hdr10,
    Hlg,
    DolbyVision,
    #[serde(rename = "DOLBY_VISION_HDR10")]
    DolbyVisionHdr10,
    DolbyVisionHlg,
    DolbyVisionSdr,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaStream {
    #[serde(rename = "type")]
    pub stream_type: StreamType,
    pub codec: Option<String>,
    pub is_default: bool,
    pub is_attached_pic: bool,
    pub height: Option<i64>,
    pub dynamic_range: Option<DynamicRange>,
    pub channel_layout: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaFile {
    pub size_bytes: i64,
    pub streams: Vec<MediaStream>,
}

/// Collections are everybody's and curated by admins; playlists are one's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKind {
    Collection,
    Playlist,
}

impl ListKind {
    pub fn word(self) -> &'static str {
        match self {
            ListKind::Collection => "collection",
            ListKind::Playlist => "playlist",
        }
    }

    fn path(self) -> String {
        format!("/api/v1/{}s", self.word())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ListSource {
    Manual,
    Tmdb,
}

/// A collection or playlist.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemList {
    pub id: i64,
    pub name: String,
    pub overview: Option<String>,
    pub source: ListSource,
    pub item_count: i64,
    pub cover_item_ids: Vec<i64>,
}

#[derive(Serialize)]
pub struct ListDetails {
    pub name: String,
    pub overview: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleMode {
    Off,
    Forced,
    Foreign,
    Always,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    pub audio_languages: Vec<String>,
    pub subtitle_languages: Vec<String>,
    pub subtitle_mode: SubtitleMode,
}

/// Somewhere the account is signed in.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub client_name: String,
    pub device: Option<String>,
    pub signed_in: String,
    pub last_used: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ListMembers {
    item_ids: Vec<i64>,
}

/// The answer's body. A 401 means the browser is signed out: the page loads again, and the
/// server sends it to the sign-in page and back.
async fn send(method: Method, path: &str, body: Option<String>) -> ApiResult<String> {
    let network = |e: gloo_net::Error| ApiError::Network {
        method: method.clone(),
        path: path.to_string(),
        reason: e.to_string(),
    };
    let request = RequestBuilder::new(path)
        .method(method.clone())
        .header("x-csrf", "1");
    let response = match body {
        Some(json) => request
            .header("content-type", "application/json")
            .body(json)
            .map_err(network)?
            .send()
            .await
            .map_err(network)?,
        None => request.send().await.map_err(network)?,
    };
    let status = response.status();
    let body = response.text().await.map_err(network)?;
    if response.ok() {
        return Ok(body);
    }
    if status == 401 {
        window()
            .location()
            .reload()
            .expect("a page can load itself again");
    }
    Err(ApiError::Status {
        method,
        path: path.to_string(),
        status,
        body,
    })
}

fn decode<T: DeserializeOwned>(method: Method, path: &str, body: &str) -> ApiResult<T> {
    serde_json::from_str(body).map_err(|e| ApiError::Decode {
        method,
        path: path.to_string(),
        reason: e.to_string(),
    })
}

async fn fetch<T: DeserializeOwned>(method: Method, path: &str) -> ApiResult<T> {
    let body = send(method.clone(), path, None).await?;
    decode(method, path, &body)
}

fn to_json(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("the request types always serialize")
}

/// The most items the API gives at once.
const MAX_LIMIT: usize = 500;

/// `count` items from `offset` of a list of items (fewer at its end), and how many it has.
async fn items(path: &str, offset: usize, count: usize) -> ApiResult<ItemPage> {
    let mut items: Vec<Item> = vec![];
    loop {
        let limit = (count - items.len()).min(MAX_LIMIT);
        let from = offset + items.len();
        let page: ItemPage =
            fetch(Method::GET, &format!("{path}?offset={from}&limit={limit}")).await?;
        let last = page.items.len() < limit;
        items.extend(page.items);
        if last || items.len() >= count {
            return Ok(ItemPage {
                items,
                total: page.total,
            });
        }
    }
}

async fn all_items(path: &str) -> ApiResult<Vec<Item>> {
    Ok(items(path, 0, usize::MAX).await?.items)
}

fn put_or_delete(put: bool) -> Method {
    if put { Method::PUT } else { Method::DELETE }
}

pub async fn me() -> ApiResult<Me> {
    fetch(Method::GET, "/api/v1/me").await
}

pub async fn libraries() -> ApiResult<Vec<Library>> {
    fetch(Method::GET, "/api/v1/libraries").await
}

pub async fn library(id: i64) -> ApiResult<Library> {
    fetch(Method::GET, &format!("/api/v1/libraries/{id}")).await
}

/// `count` of a library's shows and movies by title.
pub async fn library_items(id: i64, offset: usize, count: usize) -> ApiResult<ItemPage> {
    items(&format!("/api/v1/libraries/{id}/items"), offset, count).await
}

/// The first `count` shows and movies with `query` in their title.
pub async fn search(query: &str, count: usize) -> ApiResult<ItemPage> {
    let query = String::from(js_sys::encode_uri_component(query));
    items(&format!("/api/v1/search/{query}"), 0, count).await
}

pub async fn home() -> ApiResult<Home> {
    fetch(Method::GET, "/api/v1/me/home").await
}

pub async fn watchlist() -> ApiResult<Vec<Item>> {
    all_items("/api/v1/me/watchlist").await
}

/// A show's seasons or a season's episodes, in number order.
pub async fn children(id: i64) -> ApiResult<Vec<Item>> {
    all_items(&format!("/api/v1/items/{id}/children")).await
}

pub async fn item(id: i64) -> ApiResult<ItemDetail> {
    fetch(Method::GET, &format!("/api/v1/items/{id}")).await
}

pub async fn item_files(id: i64) -> ApiResult<Vec<MediaFile>> {
    fetch(Method::GET, &format!("/api/v1/items/{id}/files")).await
}

/// Marks an item as watched or not; the item as it is then.
pub async fn set_watched(id: i64, watched: bool) -> ApiResult<Item> {
    let path = format!("/api/v1/items/{id}/played");
    fetch(put_or_delete(watched), &path).await
}

pub async fn set_watchlisted(id: i64, listed: bool) -> ApiResult<()> {
    let path = format!("/api/v1/items/{id}/watchlist");
    send(put_or_delete(listed), &path, None).await?;
    Ok(())
}

pub async fn lists(kind: ListKind) -> ApiResult<Vec<ItemList>> {
    fetch(Method::GET, &kind.path()).await
}

pub async fn list(kind: ListKind, id: i64) -> ApiResult<ItemList> {
    fetch(Method::GET, &format!("{}/{id}", kind.path())).await
}

pub async fn list_items(kind: ListKind, id: i64) -> ApiResult<Vec<Item>> {
    all_items(&format!("{}/{id}/items", kind.path())).await
}

pub async fn create_list(kind: ListKind, details: &ListDetails) -> ApiResult<()> {
    send(Method::POST, &kind.path(), Some(to_json(details))).await?;
    Ok(())
}

pub async fn update_list(kind: ListKind, id: i64, details: &ListDetails) -> ApiResult<()> {
    let path = format!("{}/{id}", kind.path());
    send(Method::PATCH, &path, Some(to_json(details))).await?;
    Ok(())
}

pub async fn delete_list(kind: ListKind, id: i64) -> ApiResult<()> {
    send(Method::DELETE, &format!("{}/{id}", kind.path()), None).await?;
    Ok(())
}

pub async fn remove_from_list(kind: ListKind, id: i64, item_id: i64) -> ApiResult<()> {
    let path = format!("{}/{id}/items/{item_id}", kind.path());
    send(Method::DELETE, &path, None).await?;
    Ok(())
}

pub async fn add_to_playlist(id: i64, item_id: i64) -> ApiResult<()> {
    let members = ListMembers {
        item_ids: vec![item_id],
    };
    let path = format!("{}/{id}/items", ListKind::Playlist.path());
    send(Method::POST, &path, Some(to_json(&members))).await?;
    Ok(())
}

/// Makes `item_ids` what's in a playlist, in that order.
pub async fn order_playlist(id: i64, item_ids: Vec<i64>) -> ApiResult<()> {
    let path = format!("{}/{id}/items", ListKind::Playlist.path());
    send(Method::PUT, &path, Some(to_json(&ListMembers { item_ids }))).await?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Email {
    /// Null for none.
    pub email: Option<String>,
}

const EMAIL: &str = "/api/v1/me/email";

pub async fn email() -> ApiResult<Email> {
    fetch(Method::GET, EMAIL).await
}

pub async fn save_email(email: &Email) -> ApiResult<()> {
    send(Method::PUT, EMAIL, Some(to_json(email))).await?;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordChange {
    pub current_password: String,
    pub new_password: String,
}

/// Signs out everywhere, this browser too.
pub async fn change_password(change: &PasswordChange) -> ApiResult<()> {
    send(Method::POST, "/api/v1/me/password", Some(to_json(change))).await?;
    Ok(())
}

const PREFERENCES: &str = "/api/v1/me/preferences";

pub async fn preferences() -> ApiResult<Preferences> {
    fetch(Method::GET, PREFERENCES).await
}

pub async fn save_preferences(preferences: &Preferences) -> ApiResult<Preferences> {
    let body = send(Method::PUT, PREFERENCES, Some(to_json(preferences))).await?;
    decode(Method::PUT, PREFERENCES, &body)
}

pub async fn devices() -> ApiResult<Vec<Device>> {
    fetch(Method::GET, "/api/v1/me/devices").await
}

pub async fn sign_out_device(id: &str) -> ApiResult<()> {
    let id = String::from(js_sys::encode_uri_component(id));
    send(Method::DELETE, &format!("/api/v1/me/devices/{id}"), None).await?;
    Ok(())
}

pub async fn sign_out_everywhere() -> ApiResult<()> {
    send(Method::POST, "/api/v1/me/sign-out", None).await?;
    Ok(())
}
