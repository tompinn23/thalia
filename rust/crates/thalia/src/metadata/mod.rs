//! Port of lib/thalia/metadata.ex, metadata/*.ex (NFO, Sonarr/Radarr, fanart, refresh).
//! OWNER: wave-2 scanner/metadata agent.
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
use sqlx::types::Json;

use crate::accounts::changeset::Errors;
use crate::db::Ts;
use crate::db::models::MetadataProvider;
use crate::scope::Scope;
use crate::state::AppState;

pub use info::Person;
pub use provider::Kind;
pub use refresher::Refresher;

static URL_FORMAT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^https?://[^\s/]+(/\S*)?$").unwrap());

/// The fields of a provider form. `None` leaves a field unset (a create) or unchanged (an
/// update); an empty or blank string clears it, as Ecto's `cast` does.
#[derive(Clone, Debug, Default)]
pub struct ProviderAttrs {
    pub kind: Option<String>,
    pub name: Option<String>,
    pub url: Option<String>,
    pub api_key: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug)]
pub enum ProviderError {
    NotFound,
    /// The local provider can't be removed.
    LocalProvider,
    Invalid(Errors),
    Db(sqlx::Error),
}

impl From<sqlx::Error> for ProviderError {
    fn from(e: sqlx::Error) -> Self {
        ProviderError::Db(e)
    }
}

#[derive(Debug)]
pub enum RefreshError {
    NotFound,
    AlreadyRefreshing,
    Db(sqlx::Error),
}

impl From<sqlx::Error> for RefreshError {
    fn from(e: sqlx::Error) -> Self {
        RefreshError::Db(e)
    }
}

/// Every provider, in chain order.
pub async fn list_providers(
    state: &AppState,
    _scope: &Scope,
) -> sqlx::Result<Vec<MetadataProvider>> {
    sqlx::query_as("SELECT * FROM metadata_providers ORDER BY position, id")
        .fetch_all(state.db())
        .await
}

/// Ecto's `cast` of a string: blank means nothing.
fn cast(value: &Option<String>) -> Option<Option<String>> {
    value.as_ref().map(|v| {
        if v.trim().is_empty() {
            None
        } else {
            Some(v.clone())
        }
    })
}

fn blank(value: &Option<String>) -> bool {
    value.as_deref().is_none_or(|v| v.trim().is_empty())
}

/// `ProviderConfig`'s shared validations on the values the row would have.
fn validate(
    errors: &mut Errors,
    kind: &Option<String>,
    name: &Option<String>,
    url: &mut Option<String>,
    api_key: &mut Option<String>,
    url_changed: bool,
    key_changed: bool,
) {
    if blank(kind) {
        errors.add("kind", "can't be blank");
    }
    if blank(name) {
        errors.add("name", "can't be blank");
    }

    // Pasted values often bring a space or newline along, which would end up in the request.
    let trim = |v: &mut Option<String>| {
        if let Some(t) = v {
            *v = Some(t.trim().to_string());
        }
    };
    match kind.as_deref() {
        Some("local") | None => {}
        Some("fanart") => {
            *url = None;
            if key_changed {
                trim(api_key);
            }
            if blank(api_key) {
                errors.add("api_key", "can't be blank");
            }
        }
        Some(_) => {
            if url_changed {
                trim(url);
            }
            if key_changed {
                trim(api_key);
            }
            if blank(url) {
                errors.add("url", "can't be blank");
            }
            if blank(api_key) {
                errors.add("api_key", "can't be blank");
            }
            if let Some(u) = url
                && !u.is_empty()
                && !URL_FORMAT.is_match(u)
            {
                errors.add(
                    "url",
                    "must be an http:// or https:// address, without spaces",
                );
            }
        }
    }
}

/// Adds a Sonarr, Radarr or fanart.tv at the end of the chain.
pub async fn create_provider(
    state: &AppState,
    _scope: &Scope,
    attrs: ProviderAttrs,
) -> Result<MetadataProvider, ProviderError> {
    let mut errors = Errors::default();
    let mut kind = cast(&attrs.kind).flatten();
    match kind.as_deref() {
        None | Some("sonarr" | "radarr" | "fanart") => {}
        Some("local") => errors.add("kind", "must be Sonarr, Radarr or fanart.tv"),
        Some(_) => {
            errors.add("kind", "is invalid");
            kind = None;
        }
    }
    let name = cast(&attrs.name).flatten();
    let mut url = cast(&attrs.url).flatten();
    let mut api_key = cast(&attrs.api_key).flatten();
    validate(
        &mut errors,
        &kind,
        &name,
        &mut url,
        &mut api_key,
        true,
        true,
    );
    if !errors.is_empty() {
        return Err(ProviderError::Invalid(errors));
    }

    let position: Option<i64> = sqlx::query_scalar("SELECT MAX(position) FROM metadata_providers")
        .fetch_one(state.db())
        .await?;
    let now = Ts::now();
    let row = sqlx::query_as(
        "INSERT INTO metadata_providers (kind, name, url, api_key, position, enabled, \
         inserted_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING *",
    )
    .bind(kind)
    .bind(name)
    .bind(url)
    .bind(api_key)
    .bind(position.unwrap_or(-1) + 1)
    .bind(attrs.enabled.unwrap_or(true))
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

/// Changes a provider's name, URL, key or whether it's used. The kind stays what it was.
pub async fn update_provider(
    state: &AppState,
    _scope: &Scope,
    id: i64,
    attrs: ProviderAttrs,
) -> Result<MetadataProvider, ProviderError> {
    let current = fetch_provider(state, id).await?;

    let name_change = cast(&attrs.name);
    let url_change = cast(&attrs.url).filter(|v| *v != current.url);
    let key_change = cast(&attrs.api_key).filter(|v| *v != current.api_key);
    let mut name = name_change.clone().unwrap_or(Some(current.name.clone()));
    let mut url = url_change.clone().unwrap_or(current.url.clone());
    let mut api_key = key_change.clone().unwrap_or(current.api_key.clone());

    let mut errors = Errors::default();
    validate(
        &mut errors,
        &Some(current.kind.clone()),
        &name,
        &mut url,
        &mut api_key,
        url_change.is_some(),
        key_change.is_some(),
    );
    if !errors.is_empty() {
        return Err(ProviderError::Invalid(errors));
    }
    let name = name.take().unwrap_or_default();
    let enabled = attrs.enabled.unwrap_or(current.enabled);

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
pub async fn delete_provider(
    state: &AppState,
    _scope: &Scope,
    id: i64,
) -> Result<MetadataProvider, ProviderError> {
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
pub async fn reorder_providers(
    state: &AppState,
    _scope: &Scope,
    ids: &[i64],
) -> Result<(), ProviderError> {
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
pub async fn refresh_library(
    state: &AppState,
    _scope: &Scope,
    library_id: i64,
) -> Result<(), RefreshError> {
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
pub fn refreshing_libraries(state: &AppState, _scope: &Scope) -> Vec<i64> {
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
