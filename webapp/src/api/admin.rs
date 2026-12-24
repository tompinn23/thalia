//! What only the admin pages ask for.

use gloo_net::http::Method;
use serde::{Deserialize, Serialize};

use super::{ApiResult, Device, Item, LibraryType, Role, decode, fetch, items, send, to_json};

/// Sends `body` and reads the answer.
async fn exchange<T: serde::de::DeserializeOwned>(
    method: Method,
    path: &str,
    body: &impl Serialize,
) -> ApiResult<T> {
    let answer = send(method.clone(), path, Some(to_json(body))).await?;
    decode(method, path, &answer)
}

/// Sends `body`; what's answered doesn't matter.
async fn tell(method: Method, path: &str, body: &impl Serialize) -> ApiResult<()> {
    send(method, path, Some(to_json(body))).await?;
    Ok(())
}

async fn ask(method: Method, path: &str) -> ApiResult<()> {
    send(method, path, None).await?;
    Ok(())
}

// ---- libraries ----

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Root {
    pub id: i64,
    pub path: String,
}

/// Templates in Sonarr's and Radarr's token syntax.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Naming {
    pub show_folder: Option<String>,
    pub season_folder: Option<String>,
    pub episode: Option<String>,
    pub movie_folder: Option<String>,
    pub movie_file: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedLibrary {
    pub id: i64,
    pub name: String,
    #[serde(rename = "type")]
    pub library_type: LibraryType,
    pub roots: Vec<Root>,
    pub naming: Option<Naming>,
    pub scan_interval_minutes: Option<i64>,
    pub auto_trickplay: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Automation {
    pub scan_interval_minutes: Option<i64>,
    pub auto_trickplay: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewLibrary {
    pub name: String,
    #[serde(rename = "type")]
    pub library_type: LibraryType,
    pub roots: Vec<String>,
    pub naming: Option<Naming>,
    #[serde(flatten)]
    pub automation: Automation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScanStatus {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scan {
    pub id: i64,
    pub library_id: i64,
    pub status: ScanStatus,
    pub queued_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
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

#[derive(Serialize)]
struct Name<'a> {
    name: &'a str,
}

#[derive(Serialize)]
struct NewRoot<'a> {
    path: &'a str,
}

#[derive(Deserialize)]
struct Queued {
    queued: i64,
}

fn library(id: i64) -> String {
    format!("/api/v1/libraries/{id}")
}

pub async fn managed_libraries() -> ApiResult<Vec<ManagedLibrary>> {
    fetch(Method::GET, "/api/v1/libraries").await
}

/// How many shows or movies a library has.
pub async fn count_titles(id: i64) -> ApiResult<usize> {
    Ok(items(&format!("{}/items", library(id)), 0, 1).await?.total)
}

/// Newest first.
pub async fn scans(id: i64) -> ApiResult<Vec<Scan>> {
    fetch(Method::GET, &format!("{}/scans", library(id))).await
}

pub async fn create_library(new: &NewLibrary) -> ApiResult<ManagedLibrary> {
    exchange(Method::POST, "/api/v1/libraries", new).await
}

pub async fn rename_library(id: i64, name: &str) -> ApiResult<()> {
    tell(Method::PATCH, &library(id), &Name { name }).await
}

pub async fn delete_library(id: i64) -> ApiResult<()> {
    ask(Method::DELETE, &library(id)).await
}

pub async fn start_scan(id: i64) -> ApiResult<()> {
    ask(Method::POST, &format!("{}/scans", library(id))).await
}

/// Asks the metadata providers again.
pub async fn refresh_library(id: i64) -> ApiResult<()> {
    ask(Method::POST, &format!("{}/refresh", library(id))).await
}

/// How many files were queued.
pub async fn queue_trickplay(id: i64) -> ApiResult<i64> {
    let path = format!("{}/trickplay", library(id));
    let Queued { queued } = fetch(Method::POST, &path).await?;
    Ok(queued)
}

pub async fn add_root(id: i64, path: &str) -> ApiResult<()> {
    tell(
        Method::POST,
        &format!("{}/roots", library(id)),
        &NewRoot { path },
    )
    .await
}

pub async fn remove_root(id: i64, root: i64) -> ApiResult<()> {
    ask(Method::DELETE, &format!("{}/roots/{root}", library(id))).await
}

pub async fn save_automation(id: i64, automation: &Automation) -> ApiResult<()> {
    tell(
        Method::PUT,
        &format!("{}/settings", library(id)),
        automation,
    )
    .await
}

pub async fn save_naming(id: i64, naming: &Naming) -> ApiResult<()> {
    tell(Method::PUT, &format!("{}/naming", library(id)), naming).await
}

// ---- where metadata comes from ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    Local,
    Sonarr,
    Radarr,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Provider {
    pub id: i64,
    pub kind: ProviderKind,
    pub name: String,
    pub url: Option<String>,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Fanart {
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Webhook {
    pub url: String,
    pub username: String,
    pub password: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct MetadataSources {
    pub providers: Vec<Provider>,
    pub fanart: Option<Fanart>,
    pub webhook: Webhook,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewProvider {
    pub kind: ProviderKind,
    pub name: String,
    pub url: String,
    pub api_key: String,
}

/// What's None stays as it is.
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

#[derive(Serialize)]
struct Order {
    ids: Vec<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FanartKey<'a> {
    api_key: &'a str,
}

#[derive(Serialize)]
struct Switch {
    enabled: bool,
}

/// Why a provider didn't answer; None when it did.
#[derive(Deserialize)]
struct ProviderTest {
    error: Option<String>,
}

const PROVIDERS: &str = "/api/v1/metadata/providers";
const FANART: &str = "/api/v1/metadata/fanart";

pub async fn metadata_sources() -> ApiResult<MetadataSources> {
    fetch(Method::GET, "/api/v1/metadata").await
}

pub async fn create_provider(new: &NewProvider) -> ApiResult<()> {
    tell(Method::POST, PROVIDERS, new).await
}

pub async fn update_provider(id: i64, changes: &ProviderChanges) -> ApiResult<()> {
    tell(Method::PATCH, &format!("{PROVIDERS}/{id}"), changes).await
}

pub async fn delete_provider(id: i64) -> ApiResult<()> {
    ask(Method::DELETE, &format!("{PROVIDERS}/{id}")).await
}

pub async fn order_providers(ids: Vec<i64>) -> ApiResult<()> {
    tell(Method::PUT, &format!("{PROVIDERS}/order"), &Order { ids }).await
}

pub async fn test_provider(id: i64) -> ApiResult<Option<String>> {
    let path = format!("{PROVIDERS}/{id}/test");
    let ProviderTest { error } = fetch(Method::POST, &path).await?;
    Ok(error)
}

pub async fn save_fanart_key(api_key: &str) -> ApiResult<()> {
    tell(Method::PUT, FANART, &FanartKey { api_key }).await
}

pub async fn switch_fanart(enabled: bool) -> ApiResult<()> {
    tell(Method::PATCH, FANART, &Switch { enabled }).await
}

pub async fn remove_fanart() -> ApiResult<()> {
    ask(Method::DELETE, FANART).await
}

pub async fn test_fanart() -> ApiResult<Option<String>> {
    let ProviderTest { error } = fetch(Method::POST, &format!("{FANART}/test")).await?;
    Ok(error)
}

// ---- tasks ----

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Timer {
    pub library_id: i64,
    pub next_scan_at: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct QueuedFile {
    pub title: String,
    pub subtitle: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RunningFile {
    #[serde(flatten)]
    pub file: QueuedFile,
    pub done: i64,
    pub total: i64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct FailedFile {
    #[serde(flatten)]
    pub file: QueuedFile,
    pub message: String,
    pub at: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrickplayTasks {
    pub enabled: bool,
    pub queued: usize,
    pub next: Vec<QueuedFile>,
    pub running: Vec<RunningFile>,
    pub batch_done: i64,
    pub batch_total: i64,
    pub failed: Vec<FailedFile>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SegmentPhase {
    Chapters,
    Fingerprints,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentRun {
    pub library_id: i64,
    pub phase: SegmentPhase,
    pub done: i64,
    pub total: i64,
    pub current: Option<String>,
}

/// Something that failed for a library.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub library_id: i64,
    pub message: String,
    pub at: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SegmentTasks {
    pub queued: Vec<i64>,
    pub running: Option<SegmentRun>,
    pub failed: Vec<Failure>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Refresh {
    pub library_id: i64,
    pub done: i64,
    pub total: i64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RefreshTasks {
    pub running: Vec<Refresh>,
    pub failed: Vec<Failure>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Tasks {
    pub scans: Vec<Scan>,
    pub timers: Vec<Timer>,
    pub trickplay: TrickplayTasks,
    pub segments: SegmentTasks,
    pub metadata: RefreshTasks,
}

#[derive(Deserialize)]
struct Dropped {
    dropped: i64,
}

pub async fn tasks() -> ApiResult<Tasks> {
    fetch(Method::GET, "/api/v1/tasks").await
}

/// How many files were waiting.
pub async fn clear_trickplay() -> ApiResult<i64> {
    let Dropped { dropped } = fetch(Method::DELETE, "/api/v1/trickplay/queue").await?;
    Ok(dropped)
}

// ---- health ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HealthCategory {
    Unmatched,
    MissingFiles,
    NoArtwork,
    Duplicates,
    ProbeFailed,
    TrickplayFailed,
}

impl HealthCategory {
    pub fn id(self) -> &'static str {
        match self {
            HealthCategory::Unmatched => "unmatched",
            HealthCategory::MissingFiles => "missing-files",
            HealthCategory::NoArtwork => "no-artwork",
            HealthCategory::Duplicates => "duplicates",
            HealthCategory::ProbeFailed => "probe-failed",
            HealthCategory::TrickplayFailed => "trickplay-failed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct HealthCount {
    pub category: HealthCategory,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthSummary {
    pub library_id: i64,
    pub name: String,
    pub counts: Vec<HealthCount>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub item_id: Option<i64>,
    pub item_type: Option<super::ItemType>,
    pub title: String,
    pub subtitle: Option<String>,
    pub path: Option<String>,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ProblemPage {
    pub items: Vec<Problem>,
    pub total: usize,
}

pub async fn health() -> ApiResult<Vec<HealthSummary>> {
    fetch(Method::GET, "/api/v1/health").await
}

pub async fn problems(
    library_id: i64,
    category: HealthCategory,
    offset: usize,
    limit: usize,
) -> ApiResult<ProblemPage> {
    let category = category.id();
    let path = format!("/api/v1/health/{library_id}/{category}?offset={offset}&limit={limit}");
    fetch(Method::GET, &path).await
}

// ---- the server ----

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SystemInfo {
    pub name: String,
    pub version: String,
    pub endpoints: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedAddress {
    pub url: String,
    pub interface_name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingGroup {
    Server,
    Playback,
    Thumbnails,
    Security,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum SettingType {
    String,
    Int,
    Bool,
    Origins,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingSource {
    Default,
    File,
    /// Set when the server started.
    Locked,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
    pub key: String,
    pub group: SettingGroup,
    pub label: String,
    pub help: String,
    #[serde(rename = "type")]
    pub setting_type: SettingType,
    pub default_value: Option<String>,
    pub restart: bool,
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub value: Option<String>,
    pub source: SettingSource,
    pub pending_restart: bool,
}

#[derive(Serialize)]
struct SettingValue<'a> {
    /// Null for the default.
    value: Option<&'a str>,
}

pub async fn system_info() -> ApiResult<SystemInfo> {
    fetch(Method::GET, "/api/v1/system/info").await
}

pub async fn detect_addresses() -> ApiResult<Vec<DetectedAddress>> {
    fetch(Method::GET, "/api/v1/system/addresses").await
}

pub async fn settings() -> ApiResult<Vec<Setting>> {
    fetch(Method::GET, "/api/v1/settings").await
}

pub async fn save_setting(key: &str, value: Option<&str>) -> ApiResult<()> {
    let path = format!("/api/v1/settings/{key}");
    tell(Method::PUT, &path, &SettingValue { value }).await
}

// ---- playback ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum PlayMethod {
    Direct,
    Remux,
    Transcode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayState {
    Playing,
    Paused,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Playing {
    pub id: String,
    pub user_id: i64,
    pub username: Option<String>,
    pub item: Item,
    pub show_title: Option<String>,
    pub device: Option<String>,
    pub method: PlayMethod,
    pub reasons: Vec<String>,
    pub state: PlayState,
    pub position_ms: Option<i64>,
}

#[derive(Deserialize)]
struct NowPlaying {
    items: Vec<Playing>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Encoder {
    pub codec: String,
    pub encoder: String,
    pub hardware: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Load {
    pub transcodes: usize,
    pub remuxes: usize,
    pub direct_plays: usize,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub ffmpeg_version: String,
    pub hardware_enabled: bool,
    pub encoders: Vec<Encoder>,
    pub load: Load,
    pub notes: Vec<String>,
}

pub async fn now_playing() -> ApiResult<Vec<Playing>> {
    let NowPlaying { items } = fetch(Method::GET, "/api/v1/now-playing").await?;
    Ok(items)
}

/// None while the check the server makes when it starts still runs.
pub async fn hardware() -> ApiResult<Option<Hardware>> {
    fetch(Method::GET, "/api/v1/hardware").await
}

// ---- users ----

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: i64,
    pub username: String,
    pub role: Role,
    pub created_at: String,
    pub disabled: bool,
}

#[derive(Serialize)]
pub struct NewUser {
    pub username: String,
    pub password: String,
    pub role: Role,
}

/// What's None stays as it is.
#[derive(Default, Serialize)]
pub struct UserChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

const USERS: &str = "/api/v1/users";

pub async fn users() -> ApiResult<Vec<User>> {
    fetch(Method::GET, USERS).await
}

pub async fn create_user(new: &NewUser) -> ApiResult<()> {
    tell(Method::POST, USERS, new).await
}

pub async fn update_user(id: i64, changes: &UserChanges) -> ApiResult<()> {
    tell(Method::PATCH, &format!("{USERS}/{id}"), changes).await
}

pub async fn delete_user(id: i64) -> ApiResult<()> {
    ask(Method::DELETE, &format!("{USERS}/{id}")).await
}

pub async fn sign_out_user(id: i64) -> ApiResult<()> {
    ask(Method::POST, &format!("{USERS}/{id}/sign-out")).await
}

pub async fn user_devices(id: i64) -> ApiResult<Vec<Device>> {
    fetch(Method::GET, &format!("{USERS}/{id}/devices")).await
}

pub async fn sign_out_user_device(id: i64, device: &str) -> ApiResult<()> {
    let device = String::from(js_sys::encode_uri_component(device));
    ask(Method::DELETE, &format!("{USERS}/{id}/devices/{device}")).await
}

// ---- apps ----

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    pub client_id: String,
    pub name: String,
    pub redirect_uris: Vec<String>,
    pub scopes: Vec<String>,
    pub grant_types: Vec<String>,
    pub built_in: bool,
    pub created_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewApp {
    pub name: String,
    pub redirect_uris: Vec<String>,
    pub scopes: Vec<String>,
    pub grant_types: Vec<String>,
}

pub async fn apps() -> ApiResult<Vec<App>> {
    fetch(Method::GET, "/api/v1/clients").await
}

pub async fn create_app(new: &NewApp) -> ApiResult<()> {
    tell(Method::POST, "/api/v1/clients", new).await
}

pub async fn delete_app(client_id: &str) -> ApiResult<()> {
    ask(Method::DELETE, &format!("/api/v1/clients/{client_id}")).await
}

// ---- security and logs ----

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SigningKey {
    pub kid: String,
    pub created_at: String,
    pub activates_at: String,
    pub retired_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvent {
    pub id: i64,
    pub at: String,
    #[serde(rename = "type")]
    pub event_type: String,
    pub user_id: Option<i64>,
    pub username: Option<String>,
    pub actor_id: Option<i64>,
    pub ip: Option<String>,
    pub detail: Option<String>,
    pub alarming: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct AuditPage {
    pub items: Vec<AuditEvent>,
    pub total: usize,
}

#[derive(Serialize)]
struct Rotation {
    immediate: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warning,
    Error,
}

impl LogLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            LogLevel::Info => "info",
            LogLevel::Warning => "warning",
            LogLevel::Error => "error",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct LogEvent {
    pub at: String,
    pub level: String,
    pub message: String,
}

pub async fn keys() -> ApiResult<Vec<SigningKey>> {
    fetch(Method::GET, "/api/v1/keys").await
}

/// `immediate`: the old key stops at once, which signs everyone out.
pub async fn rotate_keys(immediate: bool) -> ApiResult<()> {
    tell(Method::POST, "/api/v1/keys/rotate", &Rotation { immediate }).await
}

/// Newest first.
pub async fn audit(offset: usize, limit: usize) -> ApiResult<AuditPage> {
    fetch(
        Method::GET,
        &format!("/api/v1/audit?offset={offset}&limit={limit}"),
    )
    .await
}

/// This level and the worse ones, newest first.
pub async fn logs(level: LogLevel) -> ApiResult<Vec<LogEvent>> {
    fetch(
        Method::GET,
        &format!("/api/v1/logs?level={}", level.as_str()),
    )
    .await
}
