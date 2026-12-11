//! Port of lib/thalia/metadata.ex, metadata/*.ex (NFO, Sonarr/Radarr, fanart, refresh).
//!
//! Metadata (admin): the chain of providers asked about each show, season and movie, in order.
//! Earlier providers win; later ones only fill the gaps ([`info::Info::fill`]). See [`provider`]
//! and the `metadata_providers` rows ([`MetadataProvider`]).

pub mod arr;
pub mod fanart;
pub mod http;
pub mod images;
pub mod info;
pub mod local;
pub mod nfo;
pub mod provider;
pub mod radarr;
pub mod refresh;
pub mod refresher;
pub mod sonarr;

use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;
use sqlx::types::Json;

use crate::db::Ts;
use crate::db::models::MetadataProvider;
use crate::error::ApiError;
use crate::state::AppState;
use crate::validation::FieldErrors;

pub use info::Person;
pub use provider::Kind;
pub use refresher::Refresher;

static URL_FORMAT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^https?://[^\s/]+(/\S*)?$").unwrap());

/// The kinds of provider that can be added; the local one is always there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NewKind {
    Sonarr,
    Radarr,
    Fanart,
}

/// A provider to add at the end of the chain.
#[derive(Clone, Debug, Deserialize)]
pub struct NewProvider {
    pub kind: NewKind,
    pub name: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// Changes to a provider; `None` leaves a field as it is, a blank string clears it. The kind
/// stays what it was.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ProviderUpdate {
    pub name: Option<String>,
    pub url: Option<String>,
    pub api_key: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("not found")]
    NotFound,
    /// The local provider can't be removed.
    #[error("the local provider can't be removed")]
    LocalProvider,
    #[error("invalid: {0}")]
    Invalid(FieldErrors),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

impl From<FieldErrors> for ProviderError {
    fn from(e: FieldErrors) -> Self {
        ProviderError::Invalid(e)
    }
}

impl From<ProviderError> for ApiError {
    fn from(e: ProviderError) -> Self {
        match e {
            ProviderError::NotFound => ApiError::not_found(),
            ProviderError::LocalProvider => ApiError::forbidden(),
            ProviderError::Invalid(fields) => fields.into(),
            ProviderError::Db(e) => e.into(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RefreshError {
    #[error("not found")]
    NotFound,
    #[error("already refreshing")]
    AlreadyRefreshing,
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

/// Every provider, in chain order.
pub async fn list_providers(state: &AppState) -> sqlx::Result<Vec<MetadataProvider>> {
    sqlx::query_as("SELECT * FROM metadata_providers ORDER BY position, id")
        .fetch_all(state.db())
        .await
}

/// A pasted value often brings a space or newline along, which would end up in the request;
/// blank is nothing.
fn clean(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(String::from)
}

/// The name, URL and key a provider of `kind` would have, or what's wrong with them. Fanart
/// takes no URL; the local provider needs neither it nor a key.
fn checked(
    kind: &str,
    name: Option<String>,
    url: Option<String>,
    api_key: Option<String>,
) -> Result<(String, Option<String>, Option<String>), FieldErrors> {
    let mut errors = FieldErrors::new();
    errors.check(name.is_some(), "name", "can't be blank");
    let url = if kind == "fanart" { None } else { url };
    if kind != "local" {
        errors.check(api_key.is_some(), "api_key", "can't be blank");
        if kind != "fanart" {
            match &url {
                None => errors.add("url", "can't be blank"),
                Some(u) if !URL_FORMAT.is_match(u) => errors.add(
                    "url",
                    "must be an http:// or https:// address, without spaces",
                ),
                Some(_) => {}
            }
        }
    }
    errors.into_result()?;
    Ok((name.unwrap_or_default(), url, api_key))
}

/// Adds a Sonarr, Radarr or fanart.tv at the end of the chain.
pub async fn create_provider(
    state: &AppState,
    new: NewProvider,
) -> Result<MetadataProvider, ProviderError> {
    let kind = match new.kind {
        NewKind::Sonarr => Kind::Sonarr,
        NewKind::Radarr => Kind::Radarr,
        NewKind::Fanart => Kind::Fanart,
    };
    let (name, url, api_key) = checked(
        kind.as_str(),
        clean(Some(&new.name)),
        clean(new.url.as_deref()),
        clean(new.api_key.as_deref()),
    )?;

    let position: Option<i64> = sqlx::query_scalar("SELECT MAX(position) FROM metadata_providers")
        .fetch_one(state.db())
        .await?;
    let now = Ts::now();
    let row = sqlx::query_as(
        "INSERT INTO metadata_providers (kind, name, url, api_key, position, enabled, \
         inserted_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING *",
    )
    .bind(kind.as_str())
    .bind(name)
    .bind(url)
    .bind(api_key)
    .bind(position.unwrap_or(-1) + 1)
    .bind(new.enabled.unwrap_or(true))
    .bind(now)
    .bind(now)
    .fetch_one(state.db())
    .await?;
    Ok(row)
}

async fn fetch_provider(state: &AppState, id: i64) -> Result<MetadataProvider, ProviderError> {
    sqlx::query_as("SELECT * FROM metadata_providers WHERE id = ?")
        .bind(id)
        .fetch_optional(state.db())
        .await?
        .ok_or(ProviderError::NotFound)
}

/// Changes a provider's name, URL, key or whether it's used.
pub async fn update_provider(
    state: &AppState,
    id: i64,
    update: ProviderUpdate,
) -> Result<MetadataProvider, ProviderError> {
    let current = fetch_provider(state, id).await?;
    let pick = |new: &Option<String>, old: &Option<String>| match new {
        Some(v) => clean(Some(v)),
        None => old.clone(),
    };
    let (name, url, api_key) = checked(
        &current.kind,
        pick(&update.name, &Some(current.name.clone())),
        pick(&update.url, &current.url),
        pick(&update.api_key, &current.api_key),
    )?;
    let enabled = update.enabled.unwrap_or(current.enabled);

    if name == current.name
        && url == current.url
        && api_key == current.api_key
        && enabled == current.enabled
    {
        return Ok(current);
    }

    let row = sqlx::query_as(
        "UPDATE metadata_providers SET name = ?, url = ?, api_key = ?, enabled = ?, \
         updated_at = ? WHERE id = ? RETURNING *",
    )
    .bind(name)
    .bind(url)
    .bind(api_key)
    .bind(enabled)
    .bind(Ts::now())
    .bind(id)
    .fetch_one(state.db())
    .await?;
    Ok(row)
}

/// Removes a Sonarr, Radarr or fanart.tv. The local provider stays: switch it off instead.
pub async fn delete_provider(state: &AppState, id: i64) -> Result<MetadataProvider, ProviderError> {
    let config = fetch_provider(state, id).await?;
    if config.kind == "local" {
        return Err(ProviderError::LocalProvider);
    }
    sqlx::query("DELETE FROM metadata_providers WHERE id = ?")
        .bind(id)
        .execute(state.db())
        .await?;
    Ok(config)
}

/// Puts the providers in this order. `ids` must be every provider's id, once; otherwise
/// `Err(NotFound)`.
pub async fn reorder_providers(state: &AppState, ids: &[i64]) -> Result<(), ProviderError> {
    let mut existing: Vec<i64> = sqlx::query_scalar("SELECT id FROM metadata_providers")
        .fetch_all(state.db())
        .await?;
    let mut wanted = ids.to_vec();
    existing.sort_unstable();
    wanted.sort_unstable();
    if wanted != existing {
        return Err(ProviderError::NotFound);
    }

    let mut tx = state.db().begin().await?;
    for (position, id) in ids.iter().enumerate() {
        sqlx::query("UPDATE metadata_providers SET position = ? WHERE id = ?")
            .bind(position as i64)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Asks the provider for everything it lists, as a refresh would first: an error when it can't be
/// reached or rejects the key.
pub async fn test_provider(config: &MetadataProvider) -> Result<(), String> {
    let kind =
        Kind::parse(&config.kind).ok_or_else(|| format!("unknown kind {:?}", config.kind))?;
    provider::load(kind, provider::Config::of(config))
        .await
        .map(|_| ())
}

/// Starts refreshing every show and movie of the library in the background, however fresh (see
/// [`Refresher`] for how to follow it).
pub async fn refresh_library(state: &AppState, library_id: i64) -> Result<(), RefreshError> {
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM libraries WHERE id = ?")
        .bind(library_id)
        .fetch_optional(state.db())
        .await?;
    if exists.is_none() {
        return Err(RefreshError::NotFound);
    }
    state
        .services
        .metadata_refresher
        .start(state, library_id)
        .map_err(|_| RefreshError::AlreadyRefreshing)
}

/// The libraries whose metadata is being refreshed.
pub fn refreshing_libraries(state: &AppState) -> Vec<i64> {
    state.services.metadata_refresher.running()
}

/// An item's cast and crew, as its last refresh found them; empty when none is known.
pub async fn people(state: &AppState, item_id: i64) -> sqlx::Result<Vec<Person>> {
    let row: Option<(Json<Vec<Person>>,)> =
        sqlx::query_as("SELECT people FROM item_metadata WHERE item_id = ?")
            .bind(item_id)
            .fetch_optional(state.db())
            .await?;
    Ok(row.map(|(p,)| p.0).unwrap_or_default())
}

/// Starts the background work (from `AppState::start`). The refresher runs its tasks on demand,
/// so there is nothing to start.
pub async fn start(_state: &AppState) -> anyhow::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests;
