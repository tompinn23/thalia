//! Port of lib/thalia/apps.ex, apps/client.ex (OAuth clients, built-in apps).
//!
//! The OAuth applications that may sign people in (the iOS app, a TV app ...). Only public
//! clients exist (no secrets): an app proves itself with PKCE or the device flow instead.
//! `client_id` is a UUID the server generates when the client is registered.
//!
//! ## Built-in clients
//!
//! calliope's iOS and TV apps are made by [`ensure_built_in_clients`] (run as the server
//! starts) with fixed UUIDs, so they're the same on every server. Released builds of those apps
//! send the old readable ids ("calliope-ios", "calliope-tv"); [`get_client`] accepts those as
//! aliases, so they keep working until the apps are updated to the UUIDs.
//!
//! OWNER: wave-1 auth agent.

use sqlx::SqliteConnection;
use sqlx::types::Json;

use crate::accounts::changeset::{Attrs, Cast, Errors, cast_string, cast_strings, length};
use crate::db::models::OAuthClient;
use crate::db::{Pool, Ts};
use crate::error::ApiError;
use crate::oauth::uri::Uri;
use crate::scope::{ALL_SCOPES, Scope};
use crate::security::{self, Record};
use crate::state::AppState;

/// A registered app. Renders as the API's `OAuthClient`.
pub type Client = OAuthClient;

pub const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// The grants there are, with what they mean for people.
pub const GRANTS: &[(&str, &str)] = &[
    ("authorization_code", "Sign-in page (authorization code)"),
    ("refresh_token", "Stay signed in (refresh tokens)"),
    (DEVICE_GRANT, "TV / device code"),
];

/// Every scope there is.
pub fn scopes() -> Vec<String> {
    ALL_SCOPES.iter().map(|s| s.to_string()).collect()
}

/// The OAuth names of every grant, for discovery.
pub fn grant_types() -> Vec<&'static str> {
    GRANTS.iter().map(|(g, _)| *g).collect()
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

/// What can go wrong with clients, as the FallbackController answers it.
#[derive(Debug)]
pub enum AppsError {
    Forbidden,
    NotFound,
    BuiltIn,
    Invalid(Errors),
    Db(sqlx::Error),
}

impl From<sqlx::Error> for AppsError {
    fn from(e: sqlx::Error) -> Self {
        AppsError::Db(e)
    }
}

impl From<AppsError> for ApiError {
    fn from(e: AppsError) -> Self {
        match e {
            AppsError::Forbidden => ApiError::forbidden(),
            AppsError::NotFound => ApiError::not_found(),
            AppsError::BuiltIn => ApiError::built_in(),
            AppsError::Invalid(errors) => errors.into(),
            AppsError::Db(e) => e.into(),
        }
    }
}

/// `Ecto.UUID.cast/1` of a hyphenated UUID: lower case, or None.
pub fn cast_uuid(s: &str) -> Option<String> {
    let b = s.as_bytes();
    if b.len() != 36 {
        return None;
    }
    for (i, c) in b.iter().enumerate() {
        let ok = match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        };
        if !ok {
            return None;
        }
    }
    Some(s.to_ascii_lowercase())
}

/// A client by its id (or a built-in client's old readable alias), or None. Anything that
/// isn't a UUID is simply not found.
pub async fn get_client(db: &Pool, client_id: Option<&str>) -> sqlx::Result<Option<Client>> {
    let Some(client_id) = client_id else {
        return Ok(None);
    };
    let id = BUILT_IN
        .iter()
        .find(|b| b.alias == client_id)
        .map_or(client_id, |b| b.client_id);
    let Some(uuid) = cast_uuid(id) else {
        return Ok(None);
    };
    sqlx::query_as::<_, Client>("SELECT * FROM oauth_clients WHERE client_id = ?")
        .bind(uuid)
        .fetch_optional(db)
        .await
}

/// Every client, built-in ones first, for an admin; nothing for anyone else.
pub async fn list_clients(db: &Pool, scope: &Scope) -> sqlx::Result<Vec<Client>> {
    if !scope.is_admin() {
        return Ok(vec![]);
    }
    sqlx::query_as::<_, Client>("SELECT * FROM oauth_clients ORDER BY built_in DESC, name ASC")
        .fetch_all(db)
        .await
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

/// What Client.changeset/3 accepts: name, redirect_uris, scopes, grant_types.
struct NewClient {
    name: String,
    redirect_uris: Vec<String>,
    scopes: Vec<String>,
    grant_types: Vec<String>,
}

/// Client.changeset/3 for a new client.
fn client_changeset(attrs: &Attrs) -> Result<NewClient, Errors> {
    let mut errors = Errors::default();
    let name = match cast_string(attrs, "name") {
        Cast::Value(n) => Some(n),
        Cast::Invalid => {
            errors.add("name", "is invalid");
            None
        }
        _ => None,
    };
    let mut list = |field: &str| match cast_strings(attrs, field) {
        Cast::Value(v) => v,
        Cast::Invalid => {
            errors.add(field, "is invalid");
            vec![]
        }
        _ => vec![],
    };
    let redirect_uris = list("redirect_uris");
    let scopes = list("scopes");
    let grant_types = list("grant_types");

    match &name {
        None if !errors.has("name") => errors.add("name", "can't be blank"),
        Some(n) if length(n) > 100 => errors.add("name", "should be at most 100 character(s)"),
        _ => {}
    }
    let known_grants = grant_types_list();
    if grant_types.iter().any(|g| !known_grants.contains(g)) {
        errors.add("grant_types", "has an invalid entry");
    }
    if scopes.iter().any(|s| !ALL_SCOPES.contains(&s.as_str())) {
        errors.add("scopes", "has an invalid entry");
    }
    // validate_length(:grant_types, min: 1) only sees a change, and [] is the default, so an
    // empty list was never refused; kept that way.
    for uri in &redirect_uris {
        if !valid_redirect_uri(uri) {
            errors.add("redirect_uris", format!("{uri} isn't allowed"));
        }
    }
    // The authorization code flow ends at a redirect, so it needs one.
    if grant_types.iter().any(|g| g == "authorization_code") && redirect_uris.is_empty() {
        errors.add("redirect_uris", "is needed for the sign-in page grant");
    }
    match name {
        Some(name) if errors.is_empty() => Ok(NewClient {
            name,
            redirect_uris,
            scopes,
            grant_types,
        }),
        _ => Err(errors),
    }
}

fn grant_types_list() -> Vec<String> {
    grant_types().into_iter().map(String::from).collect()
}

/// Registers a public client with a newly generated UUID `client_id`. `attrs` has "name",
/// "redirect_uris", "grant_types" and "scopes". Admins only.
pub async fn create_client(
    db: &mut SqliteConnection,
    scope: &Scope,
    attrs: &Attrs,
) -> Result<Client, AppsError> {
    if !scope.is_admin() {
        return Err(AppsError::Forbidden);
    }
    let new = client_changeset(attrs).map_err(AppsError::Invalid)?;
    let now = Ts::now();
    let client = sqlx::query_as::<_, Client>(
        "INSERT INTO oauth_clients (client_id, name, redirect_uris, scopes, grant_types, built_in, inserted_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, 0, ?, ?) RETURNING *",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(&new.name)
    .bind(Json(&new.redirect_uris))
    .bind(Json(&new.scopes))
    .bind(Json(&new.grant_types))
    .bind(now)
    .bind(now)
    .fetch_one(&mut *db)
    .await?;
    security::record(
        &mut *db,
        "client_created",
        Record {
            user: Some(&scope.user),
            by: Some(scope),
            detail: Some(format!("{} ({})", client.name, client.client_id)),
            ..Default::default()
        },
    )
    .await?;
    Ok(client)
}

/// Removes a client, signing out everyone using it (its codes and tokens go with it).
/// Built-in clients refuse.
pub async fn delete_client(db: &Pool, scope: &Scope, client_id: &str) -> Result<(), AppsError> {
    if !scope.is_admin() {
        return Err(AppsError::Forbidden);
    }
    let client = get_client(db, Some(client_id))
        .await?
        .ok_or(AppsError::NotFound)?;
    if client.built_in {
        return Err(AppsError::BuiltIn);
    }
    sqlx::query("DELETE FROM oauth_clients WHERE client_id = ?")
        .bind(&client.client_id)
        .execute(db)
        .await?;
    security::record(
        &mut *db.acquire().await?,
        "client_deleted",
        Record {
            user: Some(&scope.user),
            by: Some(scope),
            detail: Some(format!("{} ({})", client.name, client.client_id)),
            ..Default::default()
        },
    )
    .await?;
    Ok(())
}

/// Creates (or updates) calliope's built-in clients. Safe to run again.
pub async fn ensure_built_in_clients(state: &AppState) -> anyhow::Result<()> {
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
        .execute(state.db())
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
            cast_uuid("3B0E6A8E-4C1F-4E5A-9A3D-1F2B7C9D0E11").as_deref(),
            Some("3b0e6a8e-4c1f-4e5a-9a3d-1f2b7c9d0e11")
        );
        assert!(cast_uuid("calliope-ios").is_none());
        assert!(cast_uuid("3b0e6a8e4c1f4e5a9a3d1f2b7c9d0e11").is_none());
    }

    #[tokio::test]
    async fn clients() {
        let t = crate::testing::app().await;
        ensure_built_in_clients(&t.state).await.unwrap();
        ensure_built_in_clients(&t.state).await.unwrap();
        let db = t.state.db();
        let ios = get_client(db, Some("calliope-ios")).await.unwrap().unwrap();
        assert!(ios.built_in);
        assert_eq!(ios.scopes.0, APP_SCOPES);

        let admin = crate::testing::user(&t.state, "admin", "admin").await;
        let user = crate::testing::user(&t.state, "user", "user").await;
        let admin_scope = Scope::for_user(admin);
        let user_scope = Scope::for_user(user);
        let attrs = json!({"name": "CLI", "redirect_uris": ["http://127.0.0.1/cb"],
                           "grant_types": ["authorization_code"], "scopes": ["openid"]});
        let attrs = attrs.as_object().unwrap();
        let mut conn = db.acquire().await.unwrap();
        assert!(matches!(
            create_client(&mut conn, &user_scope, attrs).await,
            Err(AppsError::Forbidden)
        ));
        let client = create_client(&mut conn, &admin_scope, attrs).await.unwrap();
        let bad = json!({"name": "", "grant_types": ["authorization_code", "password"], "scopes": ["root"]});
        let Err(AppsError::Invalid(e)) =
            create_client(&mut conn, &admin_scope, bad.as_object().unwrap()).await
        else {
            panic!()
        };
        drop(conn);
        assert_eq!(e.get("name"), ["can't be blank"]);
        assert_eq!(e.get("grant_types"), ["has an invalid entry"]);
        assert_eq!(e.get("scopes"), ["has an invalid entry"]);
        assert_eq!(
            e.get("redirect_uris"),
            ["is needed for the sign-in page grant"]
        );

        assert_eq!(list_clients(db, &admin_scope).await.unwrap().len(), 3);
        assert!(list_clients(db, &user_scope).await.unwrap().is_empty());
        assert!(matches!(
            delete_client(db, &admin_scope, &ios.client_id).await,
            Err(AppsError::BuiltIn)
        ));
        delete_client(db, &admin_scope, &client.client_id)
            .await
            .unwrap();
        assert!(matches!(
            delete_client(db, &admin_scope, &client.client_id).await,
            Err(AppsError::NotFound)
        ));
    }
}
