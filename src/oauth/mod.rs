//! Port of lib/thalia/oauth.ex: thalia's OAuth 2.0 / OpenID Connect server: the authorization code flow with PKCE (RFC
//! 7636), refresh tokens that rotate, and the device flow (RFC 8628). Public clients only: no
//! client secrets.
//!
//! The web layer (`web::oauth`) parses requests and renders responses; everything that decides
//! goes through here.
//!
//! ## Errors
//!
//! Functions that answer a client return an [`OAuthError`]: an OAuth error code (RFC 6749
//! §5.2), like "invalid_grant", and a description. "invalid_client" is the only one sent as a
//! 401; the rest are 400s.
//!
//! ## Tokens
//!
//! * **access token**: an RS256 JWT (RFC 9068, `typ: at+jwt`) for the API, valid for an hour.
//!   Checked without the database apart from its key and its user: see
//!   [`OAuth::verify_access_token`].
//! * **refresh token**: random and opaque; only its hash is stored. Replaced on every use,
//!   and good until the replacement is used, in case that never arrived.
//!   Seeing one again after that means it was copied, so the whole family (that device's
//!   sign-in) is revoked.
//! * **id_token**: with the `openid` scope, a JWT (`typ: JWT`) saying who signed in, for the
//!   client (`aud` is its client_id).

pub mod jwt;
pub mod keys;
pub mod uri;

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::types::Json;

use crate::accounts::Accounts;
use crate::accounts::secret::{b64url, random_bytes, random_token, secure_compare, sha256};
use crate::apps::{self, Apps, Client, DEVICE_GRANT};
use crate::db::models::{OAuthAuthorizationCode, OAuthDeviceCode, OAuthRefreshToken, User};
use crate::db::{Pool, Ts};
use crate::scope::role_scopes;
use crate::security::{Record, Security};
use keys::Keys;
use uri::Uri;

// Protocol rules, not settings, so they live here rather than in config.
pub const CODE_TTL: i64 = 60;
pub const DEVICE_CODE_TTL: i64 = 600;
pub const DEVICE_INTERVAL: i64 = 5;
pub const ACCESS_TOKEN_TTL: i64 = 3600;
pub const REFRESH_TOKEN_TTL: i64 = 60 * 60 * 24 * 90;

// Device codes leave out vowels, so they can't spell words, and letters that look like digits
// (RFC 8628 §6.1).
const USER_CODE_ALPHABET: &[u8] = b"BCDFGHJKLMNPQRSTVWXZ0123456789";

/// An `/oauth/authorize` request's params, kept whole: the sign-in and consent pages pass them
/// on.
pub type Params = BTreeMap<String, String>;

/// A `/oauth/token` request. What each grant needs is checked by that grant.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct TokenRequest {
    pub grant_type: Option<String>,
    pub client_id: Option<String>,
    pub code: Option<String>,
    pub redirect_uri: Option<String>,
    pub code_verifier: Option<String>,
    pub refresh_token: Option<String>,
    pub device_code: Option<String>,
    pub scope: Option<String>,
}

/// A `/oauth/device_authorization` request.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct DeviceRequest {
    pub client_id: Option<String>,
    pub scope: Option<String>,
}

/// A `/oauth/revoke` request.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct RevokeRequest {
    pub client_id: Option<String>,
    pub token: Option<String>,
}

/// An error for the client: an RFC 6749 §5.2 code and a description.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OAuthError {
    pub error: String,
    #[serde(rename = "error_description")]
    pub description: String,
}

impl OAuthError {
    pub fn new(error: &str, description: impl Into<String>) -> Self {
        OAuthError {
            error: error.into(),
            description: description.into(),
        }
    }
}

type OResult<T> = Result<T, OAuthError>;

/// Database failures inside the OAuth flows can't be told to a client as an OAuth error; they
/// are logged and answered as `server_error`.
fn db_error(e: impl std::fmt::Display) -> OAuthError {
    tracing::error!(error = %e, "OAuth: database error");
    OAuthError::new("server_error", "Something went wrong on the server")
}

/// The OAuth server: clients, codes, tokens and the device flow.
#[derive(Clone)]
pub struct OAuth {
    db: Pool,
    issuer: Arc<str>,
    keys: Keys,
    apps: Apps,
    accounts: Accounts,
    security: Security,
}

impl OAuth {
    /// `issuer` is this server's public URL (`Config::issuer`).
    pub fn new(
        db: Pool,
        issuer: String,
        keys: Keys,
        apps: Apps,
        accounts: Accounts,
        security: Security,
    ) -> Self {
        OAuth {
            db,
            issuer: issuer.into(),
            keys,
            apps,
            accounts,
            security,
        }
    }

    /// The issuer: this server's public URL, as it goes in `iss`.
    pub fn issuer(&self) -> String {
        self.issuer.to_string()
    }

    /// Every key that isn't retired, as a JWK Set for `/oauth/jwks`.
    pub async fn jwks(&self) -> anyhow::Result<Value> {
        self.keys.jwks().await
    }
}

// ---- /oauth/authorize ----

/// A checked `/oauth/authorize` request.
#[derive(Clone, Debug)]
pub struct AuthorizeRequest {
    pub client: Client,
    pub redirect_uri: String,
    pub scopes: Vec<String>,
    pub state: Option<String>,
    pub nonce: Option<String>,
    pub code_challenge: String,
    pub prompt: Option<String>,
    pub max_age: Option<i64>,
}

/// What's wrong with an `/oauth/authorize` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthorizeError {
    /// The client or redirect URI is wrong. Show a page: redirecting to an unchecked address
    /// would make thalia an open redirector, and could hand errors to an attacker's site.
    Page(String),
    /// Anything else wrong is sent back to the (checked) redirect URI.
    Redirect {
        redirect_uri: String,
        error: OAuthError,
        state: Option<String>,
    },
}

impl OAuth {
    /// Checks the query of an `/oauth/authorize` request.
    pub async fn check_authorize_request(
        &self,
        params: &Params,
    ) -> Result<AuthorizeRequest, AuthorizeError> {
        let client = self
            .apps
            .get_client(params.get("client_id").map(String::as_str))
            .await
            .map_err(|e| AuthorizeError::Page(db_error(e).description))?
            .ok_or_else(|| {
                AuthorizeError::Page("This app isn't registered with this server.".into())
            })?;
        let redirect_uri = pick_redirect_uri(&client, params.get("redirect_uri"))?;
        match check_authorize_params(&client, params) {
            Ok(scopes) => Ok(AuthorizeRequest {
                client,
                redirect_uri,
                scopes,
                state: params.get("state").cloned(),
                nonce: params.get("nonce").cloned(),
                code_challenge: params.get("code_challenge").cloned().unwrap_or_default(),
                prompt: params.get("prompt").cloned(),
                max_age: params.get("max_age").and_then(|s| parse_max_age(s)),
            }),
            Err(error) => Err(AuthorizeError::Redirect {
                redirect_uri,
                error,
                state: params.get("state").cloned(),
            }),
        }
    }
}

// Exactly one of the client's, character for character, except that a loopback URI may use any
// port (see redirect_uri_matches). Left out, the client's only one (if it has exactly one).
fn pick_redirect_uri(client: &Client, uri: Option<&String>) -> Result<String, AuthorizeError> {
    match (client.redirect_uris.0.as_slice(), uri) {
        ([only], None) => Ok(only.clone()),
        (uris, Some(uri)) => {
            if uris.iter().any(|r| redirect_uri_matches(r, uri)) {
                Ok(uri.clone())
            } else {
                Err(AuthorizeError::Page(
                    "This app asked to return to an address it didn't register.".into(),
                ))
            }
        }
        _ => Err(AuthorizeError::Page(
            "This app didn't say where to return to.".into(),
        )),
    }
}

const LOOPBACK_HOSTS: &[&str] = &["localhost", "127.0.0.1", "::1"];

/// Whether `requested` is allowed by the `registered` redirect URI: the same string, or, for
/// `http` to this machine, the same apart from the port.
///
/// Native apps catch the redirect with a listener on a port the OS picks when they start, so
/// the port can't be registered in advance (RFC 8252 §7.3). Everything else (scheme, host,
/// path, query) must still match, so `127.0.0.1` and `localhost` aren't interchangeable.
pub fn redirect_uri_matches(registered: &str, requested: &str) -> bool {
    if registered == requested {
        return true;
    }
    let (Some(reg), Some(req)) = (Uri::new(registered), Uri::new(requested)) else {
        return false;
    };
    if reg.scheme.as_deref() != Some("http")
        || !reg
            .host
            .as_deref()
            .is_some_and(|h| LOOPBACK_HOSTS.contains(&h))
    {
        return false;
    }
    Uri { port: None, ..reg } == Uri { port: None, ..req }
}

fn check_authorize_params(client: &Client, params: &Params) -> OResult<Vec<String>> {
    let get = |k: &str| params.get(k).map(String::as_str);
    if !client
        .grant_types
        .0
        .iter()
        .any(|g| g == "authorization_code")
    {
        return Err(OAuthError::new(
            "unauthorized_client",
            "This client may not use the sign-in page",
        ));
    }
    if get("response_type") != Some("code") {
        return Err(OAuthError::new(
            "unsupported_response_type",
            "response_type must be code",
        ));
    }
    if get("code_challenge_method") != Some("S256") {
        return Err(OAuthError::new(
            "invalid_request",
            "PKCE is required, with code_challenge_method S256",
        ));
    }
    // base64url of a SHA-256 hash is always 43 characters.
    let challenge_ok = get("code_challenge").is_some_and(|c| {
        c.len() == 43
            && c.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    });
    if !challenge_ok {
        return Err(OAuthError::new(
            "invalid_request",
            "code_challenge must be base64url(SHA-256(code_verifier))",
        ));
    }
    requested_scopes(client, get("scope"))
}

fn parse_max_age(value: &str) -> Option<i64> {
    value.parse::<i64>().ok().filter(|n| *n >= 0)
}

/// Whether the browser must sign in (again) before a code is issued: nobody is signed in, the
/// password was typed longer ago than `max_age`, or before `login_after` (unix seconds; set for
/// `prompt=login`). `user` is the signed-in user and when they typed their password.
pub fn login_needed(
    user: Option<(&User, Option<Ts>)>,
    request: &AuthorizeRequest,
    login_after: Option<i64>,
) -> bool {
    let Some((_user, authenticated_at)) = user else {
        return true;
    };
    let authenticated = authenticated_at.map_or(0, |t| t.timestamp());
    let now = Utc::now().timestamp();
    request.max_age.is_some_and(|max| now - authenticated > max)
        || login_after.is_some_and(|after| authenticated < after)
}

/// Whether to ask the user before issuing a code. Apps registered by an admin always ask;
/// calliope's own built-in apps don't (they're part of this server), unless the request has
/// `prompt=consent`.
///
/// Nothing is remembered between sign-ins yet: an app that asks, asks every time.
pub fn consent_needed(request: &AuthorizeRequest) -> bool {
    !request.client.built_in || request.prompt.as_deref() == Some("consent")
}

fn scope_description(scope: &str) -> Option<&'static str> {
    Some(match scope {
        "openid" => "Know it's you",
        "profile" => "See your username and role",
        "library:read" => "Browse your libraries",
        "playback" => "Play",
        "library:manage" => "Manage libraries",
        "admin" => "Administer this server",
        _ => return None,
    })
}

/// What `scopes` will let an app do, in words, for the consent page and `/connect`. Only the
/// ones `user`'s role allows, since those are all they'll get.
pub fn describe_scopes(scopes: &[String], user: &User) -> Vec<&'static str> {
    let allowed = role_scopes(user);
    scopes
        .iter()
        .filter(|s| allowed.contains(&s.as_str()))
        .filter_map(|s| scope_description(s))
        .collect()
}

impl OAuth {
    /// Issues a code for a checked request and the signed-in user. The user gets the scopes asked
    /// for that both the client and their role allow. `authenticated_at` is when they typed their
    /// password.
    pub async fn issue_code(
        &self,
        request: &AuthorizeRequest,
        user: &User,
        authenticated_at: Option<Ts>,
    ) -> OResult<String> {
        let allowed = role_scopes(user);
        let scopes: Vec<String> = request
            .scopes
            .iter()
            .filter(|s| allowed.contains(&s.as_str()))
            .cloned()
            .collect();
        if user.disabled {
            return Err(OAuthError::new(
                "access_denied",
                "This account is switched off",
            ));
        }
        if scopes.is_empty() {
            return Err(OAuthError::new(
                "access_denied",
                "This account may not have any of the scopes asked for",
            ));
        }
        let (code, hash) = new_secret();
        let now = Ts::now();
        sqlx::query(
            "INSERT INTO oauth_authorization_codes (code_hash, client_id, user_id, redirect_uri, \
             code_challenge, scopes, nonce, auth_time, expires_at, inserted_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(hash)
        .bind(&request.client.client_id)
        .bind(user.id)
        .bind(&request.redirect_uri)
        .bind(&request.code_challenge)
        .bind(Json(&scopes))
        .bind(&request.nonce)
        .bind(auth_time(authenticated_at))
        .bind(Ts::from(now.0 + Duration::seconds(CODE_TTL)))
        .bind(now)
        .execute(&self.db)
        .await
        .map_err(db_error)?;
        Ok(code)
    }
}

// ---- /oauth/token ----

/// What `/oauth/token` answers (`TokenResponse`).
#[derive(Clone, Debug, Serialize)]
pub struct Tokens {
    pub access_token: String,
    pub token_type: &'static str,
    pub expires_in: i64,
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
}

impl OAuth {
    /// Answers a `/oauth/token` request with tokens or an error. `user_agent` is
    /// remembered with refresh tokens, for the Devices pages; `ip`, the client's address, goes in
    /// the audit log with a replayed code or a reused refresh token.
    pub async fn token(
        &self,
        req: &TokenRequest,
        user_agent: Option<&str>,
        ip: Option<&str>,
    ) -> OResult<Tokens> {
        let grant_type = req.grant_type.as_deref();
        let client = self.token_client(req.client_id.as_deref()).await?;
        check_grant(&client, grant_type)?;
        let ctx = Ctx {
            oauth: self,
            client: &client,
            req,
            user_agent,
            ip,
        };
        match grant_type {
            Some("authorization_code") => grant_code(ctx).await,
            Some("refresh_token") => grant_refresh(ctx).await,
            Some(DEVICE_GRANT) => grant_device(ctx).await,
            _ => Err(OAuthError::new(
                "unsupported_grant_type",
                "Unknown grant_type",
            )),
        }
    }
}

struct Ctx<'a> {
    oauth: &'a OAuth,
    client: &'a Client,
    req: &'a TokenRequest,
    user_agent: Option<&'a str>,
    ip: Option<&'a str>,
}

impl OAuth {
    async fn token_client(&self, client_id: Option<&str>) -> OResult<Client> {
        self.apps
            .get_client(client_id)
            .await
            .map_err(db_error)?
            .ok_or_else(|| OAuthError::new("invalid_client", "Unknown client_id"))
    }
}

fn check_grant(client: &Client, grant_type: Option<&str>) -> OResult<()> {
    let grant_type = grant_type.unwrap_or_default();
    if !apps::GRANT_TYPES.contains(&grant_type) {
        return Err(OAuthError::new(
            "unsupported_grant_type",
            "Unknown grant_type",
        ));
    }
    if !client.grant_types.0.iter().any(|g| g == grant_type) {
        return Err(OAuthError::new(
            "unauthorized_client",
            format!("This client may not use {grant_type}"),
        ));
    }
    Ok(())
}

// The code is claimed (used_at set) before anything else is checked, in one UPDATE ... WHERE
// used_at IS NULL, so two requests racing with the same code can't both win. The loser, or
// anyone using it later, is a replay: RFC 6749 §4.1.2 says to revoke what the code gave out.
async fn grant_code(ctx: Ctx<'_>) -> OResult<Tokens> {
    let db = &ctx.oauth.db;
    let family_id = new_id();
    let code: OAuthAuthorizationCode = find_by_hash(
        db,
        "SELECT * FROM oauth_authorization_codes WHERE code_hash = ?",
        ctx.req.code.as_deref(),
    )
    .await?;
    same_client(&code.client_id, ctx.client)?;
    claim_code(&ctx, &code, &family_id).await?;
    not_expired(code.expires_at, "invalid_grant", "The code has expired")?;
    check_redirect_uri(&code, ctx.client, ctx.req.redirect_uri.as_deref())?;
    check_pkce(ctx.req.code_verifier.as_deref(), &code.code_challenge)?;
    let user = ctx.oauth.active_user(Some(code.user_id), None).await?;
    issue_tokens(
        &ctx,
        &user,
        &code.scopes.0,
        Issue {
            granted: code.scopes.0.clone(),
            auth_time: code.auth_time,
            nonce: code.nonce.clone(),
            family_id,
            parent_id: None,
            user_agent: ctx.user_agent.map(String::from),
        },
    )
    .await
}

async fn claim_code(ctx: &Ctx<'_>, code: &OAuthAuthorizationCode, family_id: &str) -> OResult<()> {
    let db = &ctx.oauth.db;
    let claimed = sqlx::query(
        "UPDATE oauth_authorization_codes SET used_at = ?, family_id = ? \
         WHERE id = ? AND used_at IS NULL",
    )
    .bind(Ts::now())
    .bind(family_id)
    .bind(code.id)
    .execute(db)
    .await
    .map_err(db_error)?
    .rows_affected();
    if claimed == 1 {
        return Ok(());
    }
    tracing::warn!("OAuth: authorization code replayed (user {})", code.user_id);
    if let Some(family) = &code.family_id {
        revoke_family(db, family).await.map_err(db_error)?;
    }
    let user = ctx
        .oauth
        .accounts
        .get_user(code.user_id)
        .await
        .map_err(db_error)?;
    ctx.oauth
        .security
        .record_or_log(
            "code_replayed",
            Record {
                user: user.as_ref(),
                ip: ctx.ip,
                detail: Some(format!("client {}", code.client_id)),
                ..Default::default()
            },
        )
        .await;
    Err(OAuthError::new(
        "invalid_grant",
        "The code has been used already",
    ))
}

// When the client gave redirect_uri at /oauth/authorize it must repeat it. We don't record
// whether it did, so leaving it out is allowed only when the client has just one (the one
// /authorize would have picked).
fn check_redirect_uri(
    code: &OAuthAuthorizationCode,
    client: &Client,
    uri: Option<&str>,
) -> OResult<()> {
    match uri {
        Some(u) if u == code.redirect_uri => Ok(()),
        None if client.redirect_uris.0 == [code.redirect_uri.clone()] => Ok(()),
        _ => Err(OAuthError::new(
            "invalid_grant",
            "redirect_uri doesn't match",
        )),
    }
}

/// PKCE (RFC 7636): the verifier hashed must equal the challenge the client sent to
/// `/oauth/authorize`. Only S256, never `plain`.
pub fn check_pkce(verifier: Option<&str>, challenge: &str) -> OResult<()> {
    let Some(verifier) = verifier else {
        return Err(OAuthError::new(
            "invalid_request",
            "code_verifier is required",
        ));
    };
    let computed = b64url(sha256(verifier));
    let shape_ok = (43..=128).contains(&verifier.len())
        && verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._~-".contains(&b));
    if shape_ok && secure_compare(computed, challenge) {
        Ok(())
    } else {
        Err(OAuthError::new(
            "invalid_grant",
            "code_verifier doesn't match the code_challenge",
        ))
    }
}

async fn grant_refresh(ctx: Ctx<'_>) -> OResult<Tokens> {
    let db = &ctx.oauth.db;
    let token: OAuthRefreshToken = find_by_hash(
        db,
        "SELECT * FROM oauth_refresh_tokens WHERE token_hash = ?",
        ctx.req.refresh_token.as_deref(),
    )
    .await?;
    same_client(&token.client_id, ctx.client)?;
    usable_refresh_token(&token)?;
    let user = ctx
        .oauth
        .active_user(Some(token.user_id), Some(&token.family_id))
        .await?;
    let scopes = narrow_scopes(&token.scopes.0, ctx.req.scope.as_deref())?;
    claim_refresh_token(&ctx, &token).await?;
    // Re-check against the role: an admin made a user since the sign-in loses admin scopes at
    // the next refresh.
    let allowed = role_scopes(&user);
    let scopes: Vec<String> = scopes
        .into_iter()
        .filter(|s| allowed.contains(&s.as_str()))
        .collect();
    issue_tokens(
        &ctx,
        &user,
        &scopes,
        Issue {
            granted: token.scopes.0.clone(),
            auth_time: token.auth_time,
            nonce: None,
            family_id: token.family_id.clone(),
            parent_id: Some(token.id),
            user_agent: ctx
                .user_agent
                .map(String::from)
                .or(token.user_agent.clone()),
        },
    )
    .await
}

fn usable_refresh_token(token: &OAuthRefreshToken) -> OResult<()> {
    if token.revoked_at.is_some() {
        return Err(OAuthError::new(
            "invalid_grant",
            "The refresh token has been revoked",
        ));
    }
    not_expired(
        token.expires_at,
        "invalid_grant",
        "The refresh token has expired",
    )
}

// Marks the token used. One used before may be used again while no replacement of it has been: the
// answer never reached the client. That gives another replacement, which cancels the one before,
// so a device has one that's good. A cancelled one counts as reused, as does a token whose
// replacement was used. One statement, so two used at once can't both win.
async fn claim_refresh_token(ctx: &Ctx<'_>, token: &OAuthRefreshToken) -> OResult<()> {
    let claimed = sqlx::query(
        "UPDATE oauth_refresh_tokens AS token SET replaced_at = coalesce(replaced_at, ?) \
         WHERE id = ? AND NOT EXISTS (\
           SELECT 1 FROM oauth_refresh_tokens other WHERE other.family_id = token.family_id \
             AND ((other.parent_id = token.id AND other.replaced_at IS NOT NULL) \
               OR (other.parent_id = token.parent_id AND other.id <> token.id \
                 AND (other.id > token.id OR other.replaced_at IS NOT NULL))))",
    )
    .bind(Ts::now())
    .bind(token.id)
    .execute(&ctx.oauth.db)
    .await
    .map_err(db_error)?
    .rows_affected();
    if claimed == 1 {
        Ok(())
    } else {
        Err(reused(ctx, token).await)
    }
}

// A refresh token that isn't good any more: a copy got out. Its device is signed out.
async fn reused(ctx: &Ctx<'_>, token: &OAuthRefreshToken) -> OAuthError {
    tracing::warn!(
        "OAuth: refresh token reused, revoking family {}",
        token.family_id
    );
    let db = &ctx.oauth.db;
    if let Err(e) = revoke_family(db, &token.family_id).await {
        return db_error(e);
    }
    let user = ctx
        .oauth
        .accounts
        .get_user(token.user_id)
        .await
        .ok()
        .flatten();
    ctx.oauth
        .security
        .record_or_log(
            "refresh_token_reused",
            Record {
                user: user.as_ref(),
                ip: ctx.ip,
                detail: Some(format!("client {}, device signed out", token.client_id)),
                ..Default::default()
            },
        )
        .await;
    OAuthError::new("invalid_grant", "The refresh token has been used already")
}

// On a refresh a client may ask for less than it has, never more.
fn narrow_scopes(granted: &[String], scope: Option<&str>) -> OResult<Vec<String>> {
    let Some(scope) = scope else {
        return Ok(granted.to_vec());
    };
    let requested: Vec<String> = scope.split_whitespace().map(String::from).collect();
    if !requested.is_empty() && requested.iter().all(|s| granted.contains(s)) {
        Ok(requested)
    } else {
        Err(OAuthError::new(
            "invalid_scope",
            "Can only ask for scopes already granted",
        ))
    }
}

async fn grant_device(ctx: Ctx<'_>) -> OResult<Tokens> {
    let db = &ctx.oauth.db;
    let device: OAuthDeviceCode = find_by_hash(
        db,
        "SELECT * FROM oauth_device_codes WHERE device_code_hash = ?",
        ctx.req.device_code.as_deref(),
    )
    .await?;
    same_client(&device.client_id, ctx.client)?;
    if device.used_at.is_some() {
        return Err(OAuthError::new("invalid_grant", "Already used"));
    }
    not_expired(device.expires_at, "expired_token", "The code has expired")?;
    check_poll_rate(db, &device).await?;
    match device.status.as_str() {
        "approved" => {}
        "denied" => return Err(OAuthError::new("access_denied", "Denied")),
        _ => {
            return Err(OAuthError::new(
                "authorization_pending",
                "Waiting for someone to enter the code",
            ));
        }
    }
    let claimed =
        sqlx::query("UPDATE oauth_device_codes SET used_at = ? WHERE id = ? AND used_at IS NULL")
            .bind(Ts::now())
            .bind(device.id)
            .execute(db)
            .await
            .map_err(db_error)?
            .rows_affected();
    if claimed != 1 {
        return Err(OAuthError::new("invalid_grant", "Already used"));
    }
    let user = ctx.oauth.active_user(device.user_id, None).await?;
    issue_tokens(
        &ctx,
        &user,
        &device.scopes.0,
        Issue {
            granted: device.scopes.0.clone(),
            auth_time: device.auth_time.unwrap_or_else(Ts::now),
            nonce: None,
            family_id: new_id(),
            parent_id: None,
            user_agent: ctx.user_agent.map(String::from),
        },
    )
    .await
}

// RFC 8628 §3.5: a device polling faster than its interval is told to slow down, and the
// interval grows by 5 seconds.
async fn check_poll_rate(db: &Pool, device: &OAuthDeviceCode) -> OResult<()> {
    let now = Ts::now();
    let too_fast = device
        .last_polled_at
        .is_some_and(|last| (now.0 - last.0).num_seconds() < device.interval);
    let interval = if too_fast {
        device.interval + 5
    } else {
        device.interval
    };
    sqlx::query("UPDATE oauth_device_codes SET last_polled_at = ?, interval = ? WHERE id = ?")
        .bind(now)
        .bind(interval)
        .bind(device.id)
        .execute(db)
        .await
        .map_err(db_error)?;
    if too_fast {
        Err(OAuthError::new(
            "slow_down",
            format!("Polling too fast; wait {interval} seconds"),
        ))
    } else {
        Ok(())
    }
}

fn same_client(row_client_id: &str, client: &Client) -> OResult<()> {
    if row_client_id == client.client_id {
        Ok(())
    } else {
        Err(OAuthError::new("invalid_grant", "Issued to another client"))
    }
}

impl OAuth {
    // A user switched off since signing in gets nothing more; with a family, that device's sign-in
    // is revoked too.
    async fn active_user(&self, user_id: Option<i64>, family_id: Option<&str>) -> OResult<User> {
        let db = &self.db;
        let user = match user_id {
            Some(id) => self.accounts.get_user(id).await.map_err(db_error)?,
            None => None,
        };
        match user {
            Some(u) if !u.disabled => Ok(u),
            _ => {
                if let Some(family) = family_id {
                    revoke_family(db, family).await.map_err(db_error)?;
                }
                Err(OAuthError::new(
                    "invalid_grant",
                    "This account is switched off",
                ))
            }
        }
    }
}

struct Issue {
    /// What was granted at sign-in, which the refresh token keeps (RFC 6749 §6): a narrower
    /// request or role only limits the access token.
    granted: Vec<String>,
    auth_time: Ts,
    nonce: Option<String>,
    family_id: String,
    /// The refresh token these are given for.
    parent_id: Option<i64>,
    user_agent: Option<String>,
}

async fn issue_tokens(
    ctx: &Ctx<'_>,
    user: &User,
    scopes: &[String],
    opts: Issue,
) -> OResult<Tokens> {
    let oauth = ctx.oauth;
    let db = &oauth.db;
    let client = ctx.client;
    let now = Utc::now().timestamp();
    let iss = oauth.issuer();
    let (kid, key) = oauth.keys.signing_key().await.map_err(db_error)?;
    let scope = scopes.join(" ");

    let access_claims = object(json!({
        "iss": iss,
        "sub": user.id.to_string(),
        // RFC 9068: the audience is the API (this server), and client_id says which app the
        // token was issued to.
        "aud": iss,
        "client_id": client.client_id,
        "scope": scope,
        "iat": now,
        "exp": now + ACCESS_TOKEN_TTL,
        "jti": new_id(),
    }));
    let access_token = jwt::sign(&access_claims, "at+jwt", &kid, &key).map_err(db_error)?;

    let refresh_token = if client.grant_types.0.iter().any(|g| g == "refresh_token") {
        let (token, hash) = new_secret();
        let now_ts = Ts::now();
        sqlx::query(
            "INSERT INTO oauth_refresh_tokens (token_hash, family_id, client_id, user_id, scopes, \
             auth_time, user_agent, last_used_at, expires_at, inserted_at, parent_id) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(hash)
        .bind(&opts.family_id)
        .bind(&client.client_id)
        .bind(user.id)
        .bind(Json(&opts.granted))
        .bind(opts.auth_time)
        .bind(
            opts.user_agent
                .as_ref()
                .map(|ua| ua.chars().take(255).collect::<String>()),
        )
        .bind(now_ts)
        .bind(Ts::from(now_ts.0 + Duration::seconds(REFRESH_TOKEN_TTL)))
        .bind(now_ts)
        .bind(opts.parent_id)
        .execute(db)
        .await
        .map_err(db_error)?;
        Some(token)
    } else {
        None
    };

    let id_token = if scopes.iter().any(|s| s == "openid") {
        let mut claims = object(json!({
            "iss": iss,
            "sub": user.id.to_string(),
            "aud": client.client_id,
            "iat": now,
            "exp": now + ACCESS_TOKEN_TTL,
            "auth_time": opts.auth_time.timestamp(),
        }));
        if let Some(nonce) = &opts.nonce {
            claims.insert("nonce".into(), nonce.clone().into());
        }
        if scopes.iter().any(|s| s == "profile") {
            claims.insert("preferred_username".into(), user.username.clone().into());
            claims.insert("role".into(), user.role.clone().into());
        }
        Some(jwt::sign(&claims, "JWT", &kid, &key).map_err(db_error)?)
    } else {
        None
    };

    Ok(Tokens {
        access_token,
        token_type: "Bearer",
        expires_in: ACCESS_TOKEN_TTL,
        scope,
        refresh_token,
        id_token,
    })
}

fn object(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

// ---- device flow: /oauth/device_authorization and /connect ----

/// What a device shows (`DeviceAuthorization`).
#[derive(Clone, Debug, Serialize)]
pub struct DeviceStart {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub expires_in: i64,
    pub interval: i64,
}

impl OAuth {
    /// Starts the device flow for a client (RFC 8628 §3.1). Returns what the device shows: the
    /// device code (to poll with), the user code (to type) and how long it lasts.
    ///
    /// The page to type the code at is on the address the device asked at (`host`, the request's),
    /// when that's one of the server's `endpoints` (`server::endpoints`): a phone beside it can
    /// likely reach it too. Otherwise, or when the Host header names somewhere else, it's on the
    /// issuer.
    pub async fn start_device(
        &self,
        req: &DeviceRequest,
        host: Option<&str>,
        endpoints: &[String],
    ) -> OResult<DeviceStart> {
        let db = &self.db;
        let client = self.token_client(req.client_id.as_deref()).await?;
        check_grant(&client, Some(DEVICE_GRANT))?;
        let scopes = requested_scopes(&client, req.scope.as_deref())?;
        let (device_code, hash) = new_secret();
        let user_code = insert_device_code(db, &client, &scopes, &hash).await?;
        let base = endpoints
            .iter()
            .find(|e| host.is_some() && Uri::new(e).and_then(|u| u.host).as_deref() == host)
            .cloned()
            .unwrap_or_else(|| self.issuer());
        let verification_uri = format!("{base}/oauth/device");
        let mut q = BTreeMap::new();
        q.insert("user_code".to_string(), user_code.clone());
        Ok(DeviceStart {
            device_code,
            verification_uri_complete: format!("{verification_uri}?{}", uri::encode_query(&q)),
            verification_uri,
            user_code,
            expires_in: DEVICE_CODE_TTL,
            interval: DEVICE_INTERVAL,
        })
    }
}

// User codes are short, so two could collide: try again with a new one.
async fn insert_device_code(
    db: &Pool,
    client: &Client,
    scopes: &[String],
    hash: &[u8],
) -> OResult<String> {
    let mut attempts = 3;
    loop {
        let user_code = new_user_code();
        let now = Ts::now();
        let result = sqlx::query(
            "INSERT INTO oauth_device_codes (device_code_hash, user_code, client_id, scopes, \
             status, interval, expires_at, inserted_at, updated_at) \
             VALUES (?, ?, ?, ?, 'pending', ?, ?, ?, ?)",
        )
        .bind(hash)
        .bind(&user_code)
        .bind(&client.client_id)
        .bind(Json(scopes))
        .bind(DEVICE_INTERVAL)
        .bind(Ts::from(now.0 + Duration::seconds(DEVICE_CODE_TTL)))
        .bind(now)
        .bind(now)
        .execute(db)
        .await;
        match result {
            Ok(_) => return Ok(user_code),
            Err(e) if attempts > 1 => {
                tracing::debug!(error = %e, "device code collided; trying another");
                attempts -= 1;
            }
            Err(e) => return Err(db_error(e)),
        }
    }
}

impl OAuth {
    /// The pending, unexpired request for a typed code (any case, with or without the dash), with
    /// its client; or None.
    pub async fn get_pending_device(
        &self,
        user_code: &str,
    ) -> sqlx::Result<Option<(OAuthDeviceCode, Client)>> {
        let db = &self.db;
        let Some(code) = normalize_user_code(user_code) else {
            return Ok(None);
        };
        let device = sqlx::query_as::<_, OAuthDeviceCode>(
            "SELECT * FROM oauth_device_codes WHERE user_code = ? AND status = 'pending' AND expires_at > ?",
        )
        .bind(code)
        .bind(Ts::now())
        .fetch_optional(db)
        .await?;
        let Some(device) = device else {
            return Ok(None);
        };
        let client = sqlx::query_as::<_, Client>("SELECT * FROM oauth_clients WHERE client_id = ?")
            .bind(&device.client_id)
            .fetch_optional(db)
            .await?;
        Ok(client.map(|c| (device, c)))
    }
}

/// Why a device code couldn't be decided.
#[derive(Debug)]
pub enum DecideError {
    NotFound,
    Disabled,
    Db(sqlx::Error),
}

impl From<sqlx::Error> for DecideError {
    fn from(e: sqlx::Error) -> Self {
        DecideError::Db(e)
    }
}

impl OAuth {
    /// Approves or denies a pending device code for `user`. Approving grants the scopes asked for
    /// that the user's role allows.
    pub async fn decide_device(
        &self,
        user: &User,
        authenticated_at: Option<Ts>,
        user_code: &str,
        approve: bool,
    ) -> Result<(), DecideError> {
        let db = &self.db;
        let (device, _client) = self
            .get_pending_device(user_code)
            .await?
            .ok_or(DecideError::NotFound)?;
        if user.disabled {
            return Err(DecideError::Disabled);
        }
        // WHERE status = pending: if two people approve at once, one wins.
        let changed = if approve {
            let allowed = role_scopes(user);
            let scopes: Vec<&String> = device
                .scopes
                .0
                .iter()
                .filter(|s| allowed.contains(&s.as_str()))
                .collect();
            sqlx::query(
                "UPDATE oauth_device_codes SET status = 'approved', user_id = ?, auth_time = ?, scopes = ? \
                 WHERE id = ? AND status = 'pending'",
            )
            .bind(user.id)
            .bind(auth_time(authenticated_at))
            .bind(Json(scopes))
            .bind(device.id)
            .execute(db)
            .await?
        } else {
            sqlx::query(
                "UPDATE oauth_device_codes SET status = 'denied', user_id = ? WHERE id = ? AND status = 'pending'",
            )
            .bind(user.id)
            .bind(device.id)
            .execute(db)
            .await?
        };
        if changed.rows_affected() == 1 {
            Ok(())
        } else {
            Err(DecideError::NotFound)
        }
    }
}

/// Tidies a typed code: "bcdf ghjk" becomes "BCDF-GHJK". None if it can't be one.
pub fn normalize_user_code(input: &str) -> Option<String> {
    let letters: Vec<char> = input
        .to_uppercase()
        .chars()
        .filter(|c| c.is_ascii() && USER_CODE_ALPHABET.contains(&(*c as u8)))
        .collect();
    if letters.len() != 8 {
        return None;
    }
    let first: String = letters[..4].iter().collect();
    let second: String = letters[4..].iter().collect();
    Some(format!("{first}-{second}"))
}

// 8 letters from 20: about 2.6e10 codes. Bytes of 240 and up are thrown away so each letter is
// equally likely (256 isn't a multiple of 20).
fn new_user_code() -> String {
    let mut letters = Vec::with_capacity(8);
    while letters.len() < 8 {
        for byte in random_bytes(16) {
            if byte < 240 && letters.len() < 8 {
                letters.push(USER_CODE_ALPHABET[(byte % 20) as usize] as char);
            }
        }
    }
    let first: String = letters[..4].iter().collect();
    let second: String = letters[4..].iter().collect();
    format!("{first}-{second}")
}

// ---- /oauth/revoke ----

impl OAuth {
    /// Revokes a refresh token and the rest of its family (RFC 7009). Unknown tokens are fine: the
    /// answer is the same, so it can't be used to test whether a token exists. Access tokens can't
    /// be recalled; they expire.
    pub async fn revoke(&self, req: &RevokeRequest) -> OResult<()> {
        let db = &self.db;
        let client = self.token_client(req.client_id.as_deref()).await?;
        let token: OResult<OAuthRefreshToken> = find_by_hash(
            db,
            "SELECT * FROM oauth_refresh_tokens WHERE token_hash = ?",
            req.token.as_deref(),
        )
        .await;
        if let Ok(token) = token
            && token.client_id == client.client_id
        {
            revoke_family(db, &token.family_id)
                .await
                .map_err(db_error)?;
        }
        Ok(())
    }
}

/// Revokes every refresh token in a family: signs that device out.
pub async fn revoke_family<'e, E>(db: E, family_id: &str) -> sqlx::Result<()>
where
    E: sqlx::SqliteExecutor<'e>,
{
    sqlx::query(
        "UPDATE oauth_refresh_tokens SET revoked_at = ? WHERE family_id = ? AND revoked_at IS NULL",
    )
    .bind(Ts::now())
    .bind(family_id)
    .execute(db)
    .await?;
    Ok(())
}

// ---- access tokens ----

/// What a valid access token says.
#[derive(Clone, Debug)]
pub struct AccessToken {
    pub user: User,
    pub scopes: Vec<String>,
    pub client_id: Option<String>,
}

impl OAuth {
    /// Checks a bearer access token: signature (by its `kid`), `typ` at+jwt (so an id_token can't
    /// be used as one), issuer, audience and expiry; then that its user exists and isn't switched
    /// off. Returns the user, the token's scopes and the client it was issued to.
    pub async fn verify_access_token(&self, token: &str) -> Option<AccessToken> {
        let kid = jwt::peek_kid(token)?;
        let key = self.keys.public_key(&kid).await.ok()??;
        let claims = jwt::verify(token, "at+jwt", &key)?;
        let iss = self.issuer();
        if claims.get("iss").and_then(Value::as_str) != Some(iss.as_str())
            || claims.get("aud").and_then(Value::as_str) != Some(iss.as_str())
        {
            return None;
        }
        let exp = claims.get("exp")?.as_i64()?;
        if exp <= Utc::now().timestamp() {
            return None;
        }
        let user_id: i64 = claims.get("sub")?.as_str()?.parse().ok()?;
        let user = self.accounts.get_user(user_id).await.ok()??;
        if user.disabled {
            return None;
        }
        let scopes = claims
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or("")
            .split_whitespace()
            .map(String::from)
            .collect();
        let client_id = claims
            .get("client_id")
            .and_then(Value::as_str)
            .map(String::from);
        Some(AccessToken {
            user,
            scopes,
            client_id,
        })
    }
}

// ---- helpers ----

// Space-separated scopes, all of which the client may have. Left out: everything the client may
// have.
fn requested_scopes(client: &Client, scope: Option<&str>) -> OResult<Vec<String>> {
    let Some(scope) = scope else {
        return Ok(client.scopes.0.clone());
    };
    let scopes: Vec<&str> = scope.split_whitespace().collect();
    if scopes.is_empty() {
        return Ok(client.scopes.0.clone());
    }
    if scopes
        .iter()
        .all(|s| client.scopes.0.iter().any(|c| c == s))
    {
        let mut uniq: Vec<String> = vec![];
        for s in scopes {
            if !uniq.iter().any(|u| u == s) {
                uniq.push(s.to_string());
            }
        }
        Ok(uniq)
    } else {
        Err(OAuthError::new(
            "invalid_scope",
            "This client may not ask for some of those scopes",
        ))
    }
}

// A random secret to hand out and the hash to store, like UserToken: a leaked database can't be
// used to sign in.
fn new_secret() -> (String, Vec<u8>) {
    let secret = random_token(32);
    let hash = sha256(&secret);
    (secret, hash)
}

fn new_id() -> String {
    random_token(16)
}

async fn find_by_hash<T>(db: &Pool, sql: &'static str, secret: Option<&str>) -> OResult<T>
where
    T: for<'r> sqlx::FromRow<'r, sqlx::sqlite::SqliteRow> + Send + Unpin,
{
    let Some(secret) = secret.filter(|s| !s.is_empty()) else {
        return Err(OAuthError::new(
            "invalid_request",
            "A required parameter is missing",
        ));
    };
    sqlx::query_as::<_, T>(sql)
        .bind(sha256(secret))
        .fetch_optional(db)
        .await
        .map_err(db_error)?
        .ok_or_else(|| OAuthError::new("invalid_grant", "Unknown or invalid"))
}

fn not_expired(expires_at: Ts, error: &str, description: &str) -> OResult<()> {
    if expires_at.0 > Utc::now() {
        Ok(())
    } else {
        Err(OAuthError::new(error, description))
    }
}

// When the user last typed their password (for the id_token's auth_time).
fn auth_time(authenticated_at: Option<Ts>) -> Ts {
    authenticated_at.unwrap_or_else(Ts::now)
}

#[cfg(test)]
mod tests {
    use super::*;

    // RFC 7636 Appendix B.
    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

    #[test]
    fn pkce_accepts_the_rfcs_example() {
        assert_eq!(check_pkce(Some(VERIFIER), CHALLENGE), Ok(()));
    }

    #[test]
    fn pkce_refuses_wrong_short_or_missing_verifiers() {
        let v = format!("{VERIFIER}x");
        assert_eq!(
            check_pkce(Some(&v), CHALLENGE).unwrap_err().error,
            "invalid_grant"
        );
        assert_eq!(
            check_pkce(Some("short"), CHALLENGE).unwrap_err().error,
            "invalid_grant"
        );
        assert_eq!(
            check_pkce(None, CHALLENGE).unwrap_err().error,
            "invalid_request"
        );
    }

    #[test]
    fn loopback_uris_may_use_any_port() {
        assert!(redirect_uri_matches(
            "http://127.0.0.1/callback",
            "http://127.0.0.1:51234/callback"
        ));
        assert!(redirect_uri_matches(
            "http://127.0.0.1:8765/callback",
            "http://127.0.0.1:9/callback"
        ));
        assert!(redirect_uri_matches(
            "http://localhost/cb",
            "http://localhost:3000/cb"
        ));
        assert!(redirect_uri_matches(
            "http://[::1]/cb",
            "http://[::1]:3000/cb"
        ));
    }

    #[test]
    fn but_everything_else_about_them_must_match() {
        assert!(!redirect_uri_matches(
            "http://127.0.0.1/callback",
            "http://localhost:5000/callback"
        ));
        assert!(!redirect_uri_matches(
            "http://127.0.0.1/callback",
            "http://127.0.0.1:5000/other"
        ));
        assert!(!redirect_uri_matches(
            "http://127.0.0.1/cb",
            "http://127.0.0.1:5000/cb?x=1"
        ));
        assert!(!redirect_uri_matches(
            "http://127.0.0.1/cb",
            "https://127.0.0.1:5000/cb"
        ));
        assert!(!redirect_uri_matches(
            "http://127.0.0.1/cb",
            "http://evil@127.0.0.1:5000/cb"
        ));
        assert!(!redirect_uri_matches(
            "http://127.0.0.1/cb",
            "http://127.0.0.1.evil.example/cb"
        ));
    }

    #[test]
    fn other_uris_must_match_exactly() {
        assert!(redirect_uri_matches(
            "https://app.example/cb",
            "https://app.example/cb"
        ));
        assert!(!redirect_uri_matches(
            "https://app.example/cb",
            "https://app.example:8443/cb"
        ));
        assert!(!redirect_uri_matches(
            "org.yonside.calliope://oauth/callback",
            "org.yonside.calliope://oauth/other"
        ));
    }

    #[test]
    fn normalizes_user_codes() {
        assert_eq!(
            normalize_user_code("bcdf-ghjk").as_deref(),
            Some("BCDF-GHJK")
        );
        assert_eq!(
            normalize_user_code(" BCDF GHJK ").as_deref(),
            Some("BCDF-GHJK")
        );
        assert_eq!(
            normalize_user_code("BCDFGHJK").as_deref(),
            Some("BCDF-GHJK")
        );
        assert_eq!(normalize_user_code("BCDF"), None);
        assert_eq!(normalize_user_code("AEIO-UAEI"), None);
        for _ in 0..20 {
            let code = new_user_code();
            assert_eq!(normalize_user_code(&code).as_deref(), Some(code.as_str()));
            assert!(code.bytes().all(|b| b == b'-' || b.is_ascii_uppercase()));
        }
    }
}
