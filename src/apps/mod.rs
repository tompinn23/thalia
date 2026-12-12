//! Port of lib/thalia/apps.ex: the OAuth clients (apps) that may sign people in.
//!
//! Only public clients exist (no secrets): an app proves itself with PKCE or the device flow
//! instead. `client_id` is a UUID the server generates when the client is registered.
//!
//! ## Built-in clients
//!
//! calliope's iOS and TV apps are made by [`Apps::ensure_built_in_clients`] (run as the server
//! starts) with fixed UUIDs, so they're the same on every server. Released builds of those apps
//! send the old readable ids ("calliope-ios", "calliope-tv"); [`Apps::get_client`] accepts those as
//! aliases, so they keep working until the apps are updated to the UUIDs.

use sqlx::SqliteConnection;
use sqlx::types::Json;
use uuid::Uuid;

use crate::db::models::OAuthClient;
use crate::db::{Pool, Ts};
use crate::error::ApiError;
use crate::oauth::uri::Uri;
use crate::scope::{ALL_SCOPES, Scope};
use crate::security::{self, Record};
use crate::validation::FieldErrors;

/// A registered app. Renders as the API's `OAuthClient`.
pub type Client = OAuthClient;

pub const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// The grants there are.
pub const GRANT_TYPES: &[&str] = &["authorization_code", "refresh_token", DEVICE_GRANT];

/// Whether `client_id` is one of the built-in clients, calliope's own apps.
pub fn is_built_in(client_id: &str) -> bool {
    BUILT_IN.iter().any(|app| app.client_id == client_id)
}

/// Every scope there is.
pub fn scopes() -> Vec<String> {
    ALL_SCOPES.iter().map(|s| s.to_string()).collect()
}

const APP_SCOPES: &[&str] = &["openid", "profile", "library:read", "playback"];

struct BuiltIn {
    client_id: &'static str,
    alias: &'static str,
    name: &'static str,
    redirect_uris: &'static [&'static str],
    grant_types: &'static [&'static str],
}

const BUILT_IN: &[BuiltIn] = &[
    BuiltIn {
        client_id: "3b0e6a8e-4c1f-4e5a-9a3d-1f2b7c9d0e11",
        alias: "calliope-ios",
        name: "calliope for iOS",
        redirect_uris: &["org.yonside.calliope://oauth/callback"],
        grant_types: &["authorization_code", "refresh_token"],
    },
    BuiltIn {
        client_id: "8d4c2b1a-7e6f-4a3b-8c2d-5e9f0a1b2c22",
        alias: "calliope-tv",
        name: "calliope for tvOS",
        redirect_uris: &[],
        grant_types: &[DEVICE_GRANT, "refresh_token"],
    },
];

#[derive(Debug, thiserror::Error)]
pub enum AppsError {
    #[error("no such client")]
    NotFound,
    #[error("built-in clients can't be removed")]
    BuiltIn,
    #[error("invalid: {0}")]
    Invalid(#[from] FieldErrors),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

impl From<AppsError> for ApiError {
    fn from(e: AppsError) -> Self {
        match e {
            AppsError::NotFound => ApiError::not_found(),
            AppsError::BuiltIn => ApiError::built_in(),
            AppsError::Invalid(errors) => errors.into(),
            AppsError::Db(e) => e.into(),
        }
    }
}

/// A hyphenated UUID in lower case, or None.
fn hyphenated_uuid(s: &str) -> Option<String> {
    // 36 characters is the hyphenated form; `try_parse` also takes others.
    (s.len() == 36)
        .then(|| Uuid::try_parse(s).ok())
        .flatten()
        .map(|u| u.hyphenated().to_string())
}

/// https anywhere, http only to this machine (RFC 8252 §7.3), or an app's own scheme like
/// `org.yonside.calliope:` (§7.1). No fragments.
pub fn valid_redirect_uri(uri: &str) -> bool {
    match Uri::new(uri) {
        Some(u) if u.fragment.is_none() => match u.scheme.as_deref() {
            Some("https") => u.host.is_some_and(|h| !h.is_empty()),
            Some("http") => matches!(
                u.host.as_deref(),
                Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
            ),
            // A private-use scheme must contain a dot (reverse domain name).
            Some(scheme) => scheme.contains('.'),
            None => false,
        },
        _ => false,
    }
}

/// A client to register.
#[derive(Clone, Debug, Default)]
pub struct NewClient {
    pub name: String,
    pub redirect_uris: Vec<String>,
    pub scopes: Vec<String>,
    pub grant_types: Vec<String>,
}

impl NewClient {
    pub fn validate(&self) -> Result<(), FieldErrors> {
        let mut errors = FieldErrors::new();
        errors.check(!self.name.trim().is_empty(), "name", "can't be blank");
        errors.check(
            self.name.chars().count() <= 100,
            "name",
            "should be at most 100 characters",
        );
        errors.check(
            self.grant_types
                .iter()
                .all(|g| GRANT_TYPES.contains(&g.as_str())),
            "grant_types",
            "has an invalid entry",
        );
        errors.check(
            self.scopes.iter().all(|s| ALL_SCOPES.contains(&s.as_str())),
            "scopes",
            "has an invalid entry",
        );
        for uri in &self.redirect_uris {
            errors.check(
                valid_redirect_uri(uri),
                "redirect_uris",
                format!("{uri} isn't allowed"),
            );
        }
        // The authorization code flow ends at a redirect, so it needs one.
        errors.check(
            !(self.grant_types.iter().any(|g| g == "authorization_code")
                && self.redirect_uris.is_empty()),
            "redirect_uris",
            "is needed for the sign-in page grant",
        );
        errors.into_result()
    }
}

/// Registers a public client with a newly generated UUID `client_id`, recording who did, on
/// `db` (a transaction, or see [`Apps::create_client`]).
pub async fn insert_client(
    db: &mut SqliteConnection,
    scope: &Scope,
    new: &NewClient,
) -> Result<Client, AppsError> {
    new.validate()?;
    let now = Ts::now();
    let client = sqlx::query_as::<_, Client>(
        "INSERT INTO oauth_clients (client_id, name, redirect_uris, scopes, grant_types, built_in, inserted_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, 0, ?, ?) RETURNING *",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&new.name)
    .bind(Json(&new.redirect_uris))
    .bind(Json(&new.scopes))
    .bind(Json(&new.grant_types))
    .bind(now)
    .bind(now)
    .fetch_one(&mut *db)
    .await?;
    record(db, "client_created", scope, &client).await?;
    Ok(client)
}

async fn record(
    conn: &mut SqliteConnection,
    event_type: &str,
    scope: &Scope,
    client: &Client,
) -> sqlx::Result<()> {
    security::record(
        conn,
        event_type,
        Record {
            user: Some(&scope.user),
            by: Some(scope),
            detail: Some(format!("{} ({})", client.name, client.client_id)),
            ..Default::default()
        },
    )
    .await
}

/// The registered OAuth clients.
#[derive(Clone)]
pub struct Apps {
    db: Pool,
}

impl Apps {
    pub fn new(db: Pool) -> Self {
        Apps { db }
    }

    /// A client by its id (or a built-in client's old readable alias), or None. Anything that
    /// isn't a UUID is simply not found.
    pub async fn get_client(&self, client_id: Option<&str>) -> sqlx::Result<Option<Client>> {
        let Some(client_id) = client_id else {
            return Ok(None);
        };
        let id = BUILT_IN
            .iter()
            .find(|b| b.alias == client_id)
            .map_or(client_id, |b| b.client_id);
        let Some(uuid) = hyphenated_uuid(id) else {
            return Ok(None);
        };
        sqlx::query_as::<_, Client>("SELECT * FROM oauth_clients WHERE client_id = ?")
            .bind(uuid)
            .fetch_optional(&self.db)
            .await
    }

    /// Every client, built-in ones first.
    pub async fn list_clients(&self) -> sqlx::Result<Vec<Client>> {
        sqlx::query_as::<_, Client>("SELECT * FROM oauth_clients ORDER BY built_in DESC, name ASC")
            .fetch_all(&self.db)
            .await
    }

    /// Registers a public client with a newly generated UUID `client_id`, recording who did.
    pub async fn create_client(&self, scope: &Scope, new: &NewClient) -> Result<Client, AppsError> {
        let mut conn = self.db.acquire().await?;
        insert_client(&mut conn, scope, new).await
    }

    /// Removes a client, signing out everyone using it (its codes and tokens go with it).
    /// Built-in clients refuse.
    pub async fn delete_client(&self, scope: &Scope, client_id: &str) -> Result<(), AppsError> {
        let client = self
            .get_client(Some(client_id))
            .await?
            .ok_or(AppsError::NotFound)?;
        if client.built_in {
            return Err(AppsError::BuiltIn);
        }
        let mut conn = self.db.acquire().await?;
        sqlx::query("DELETE FROM oauth_clients WHERE client_id = ?")
            .bind(&client.client_id)
            .execute(&mut *conn)
            .await?;
        record(&mut conn, "client_deleted", scope, &client).await?;
        Ok(())
    }

    /// Creates (or updates) calliope's built-in clients. Safe to run again.
    pub async fn ensure_built_in_clients(&self) -> anyhow::Result<()> {
        let now = Ts::now();
        for app in BUILT_IN {
            let redirect_uris: Vec<&str> = app.redirect_uris.to_vec();
            let grant_types: Vec<&str> = app.grant_types.to_vec();
            sqlx::query(
                "INSERT INTO oauth_clients (client_id, name, redirect_uris, scopes, grant_types, built_in, inserted_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?6) \
                 ON CONFLICT (client_id) DO UPDATE SET name = excluded.name, \
                   redirect_uris = excluded.redirect_uris, scopes = excluded.scopes, \
                   grant_types = excluded.grant_types, built_in = 1, updated_at = excluded.updated_at \
                 WHERE name IS NOT excluded.name OR redirect_uris IS NOT excluded.redirect_uris \
                   OR scopes IS NOT excluded.scopes OR grant_types IS NOT excluded.grant_types \
                   OR built_in IS NOT 1",
            )
            .bind(app.client_id)
            .bind(app.name)
            .bind(Json(&redirect_uris))
            .bind(Json(APP_SCOPES))
            .bind(Json(&grant_types))
            .bind(now)
            .execute(&self.db)
            .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirect_uris() {
        assert!(valid_redirect_uri("https://app.example/cb"));
        assert!(valid_redirect_uri("http://127.0.0.1/callback"));
        assert!(valid_redirect_uri("http://localhost:3000/cb"));
        assert!(valid_redirect_uri("http://[::1]/cb"));
        assert!(valid_redirect_uri("tv.kodi://callback"));
        assert!(!valid_redirect_uri("http://app.example/cb"));
        assert!(!valid_redirect_uri("https://app.example/cb#x"));
        assert!(!valid_redirect_uri("myapp://cb"));
        assert!(!valid_redirect_uri("https:///cb"));
    }

    #[test]
    fn uuids() {
        assert_eq!(
            hyphenated_uuid("3B0E6A8E-4C1F-4E5A-9A3D-1F2B7C9D0E11").as_deref(),
            Some("3b0e6a8e-4c1f-4e5a-9a3d-1f2b7c9d0e11")
        );
        assert!(hyphenated_uuid("calliope-ios").is_none());
        assert!(hyphenated_uuid("3b0e6a8e4c1f4e5a9a3d1f2b7c9d0e11").is_none());
        assert!(hyphenated_uuid("{3b0e6a8e-4c1f-4e5a-9a3d-1f2b7c9d0e1}").is_none());
    }

    #[test]
    fn validates_new_clients() {
        let bad = NewClient {
            name: " ".into(),
            grant_types: vec!["authorization_code".into(), "password".into()],
            scopes: vec!["root".into()],
            redirect_uris: vec![],
        };
        let e = bad.validate().unwrap_err();
        for field in ["name", "grant_types", "scopes", "redirect_uris"] {
            assert!(e.has(field), "{field}: {e}");
        }
        let bad_uri = NewClient {
            name: "x".into(),
            redirect_uris: vec!["http://app.example/cb".into()],
            ..Default::default()
        };
        assert!(bad_uri.validate().unwrap_err().has("redirect_uris"));
        // No grants at all is allowed.
        let device = NewClient {
            name: "x".into(),
            ..Default::default()
        };
        assert!(device.validate().is_ok());
    }

    #[tokio::test]
    async fn clients() {
        let t = crate::testing::app().await;
        let db = &t.state.db;
        let apps = Apps::new(db.clone());
        apps.ensure_built_in_clients().await.unwrap();
        apps.ensure_built_in_clients().await.unwrap();
        let ios = apps
            .get_client(Some("calliope-ios"))
            .await
            .unwrap()
            .unwrap();
        assert!(ios.built_in);
        assert_eq!(ios.scopes.0, APP_SCOPES);

        let admin = crate::testing::user(&t.state, "admin", "admin").await;
        let scope = Scope::for_user(admin);
        let new = NewClient {
            name: "CLI".into(),
            redirect_uris: vec!["http://127.0.0.1/cb".into()],
            grant_types: vec!["authorization_code".into()],
            scopes: vec!["openid".into()],
        };
        let client = apps.create_client(&scope, &new).await.unwrap();
        let invalid = NewClient::default();
        let mut conn = db.acquire().await.unwrap();
        assert!(matches!(
            insert_client(&mut conn, &scope, &invalid).await,
            Err(AppsError::Invalid(_))
        ));
        drop(conn);

        assert_eq!(apps.list_clients().await.unwrap().len(), 3);
        assert!(matches!(
            apps.delete_client(&scope, &ios.client_id).await,
            Err(AppsError::BuiltIn)
        ));
        apps.delete_client(&scope, &client.client_id).await.unwrap();
        assert!(matches!(
            apps.delete_client(&scope, &client.client_id).await,
            Err(AppsError::NotFound)
        ));
    }
}
