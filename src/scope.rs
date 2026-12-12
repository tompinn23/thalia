//! Who is calling (Thalia.Accounts.Scope): a user, and for an OAuth access token or media token
//! what it grants. Passed to domain functions as their first argument, as in the Elixir code.

use crate::apps;
use crate::db::models::User;
use crate::error::{ApiError, ApiResult};

/// Every scope there is (Thalia.Apps `@scopes`).
pub const ALL_SCOPES: &[&str] = &[
    "openid",
    "profile",
    "library:read",
    "playback",
    "library:manage",
    "admin",
];
/// What a user who isn't an admin may have (Thalia.OAuth `@user_scopes`).
pub const USER_SCOPES: &[&str] = &["openid", "profile", "library:read", "playback"];

#[derive(Clone, Debug)]
pub struct Scope {
    pub user: User,
    /// What the access token grants; None for the browser session (whatever the role allows).
    pub scopes: Option<Vec<String>>,
    /// The app the token was issued to.
    pub client_id: Option<String>,
    /// The client's address, for the audit log.
    pub ip: Option<String>,
}

/// Thalia.OAuth.role_scopes/1.
pub fn role_scopes(user: &User) -> &'static [&'static str] {
    if user.is_admin() {
        ALL_SCOPES
    } else {
        USER_SCOPES
    }
}

impl Scope {
    pub fn for_user(user: User) -> Self {
        Scope {
            user,
            scopes: None,
            client_id: None,
            ip: None,
        }
    }

    pub fn for_token(user: User, scopes: Vec<String>, client_id: Option<String>) -> Self {
        Scope {
            user,
            scopes: Some(scopes),
            client_id,
            ip: None,
        }
    }

    pub fn with_ip(mut self, ip: Option<String>) -> Self {
        self.ip = ip;
        self
    }

    pub fn user_id(&self) -> i64 {
        self.user.id
    }

    /// Whether the caller may use `oauth_scope` ("library:read", ...).
    pub fn allows(&self, oauth_scope: &str) -> bool {
        match &self.scopes {
            None => role_scopes(&self.user).contains(&oauth_scope),
            Some(scopes) => scopes.iter().any(|s| s == oauth_scope),
        }
    }

    /// An admin, and for a token, the admin scope.
    pub fn is_admin(&self) -> bool {
        self.user.is_admin() && self.allows("admin")
    }

    /// `plug :require_scope, "..."`: 403 with `insufficient_scope` unless allowed.
    pub fn require(&self, oauth_scope: &str) -> ApiResult<()> {
        if self.allows(oauth_scope) {
            Ok(())
        } else {
            Err(ApiError::insufficient_scope(oauth_scope))
        }
    }

    /// 403 for a token issued to another app: managing the account itself is for the browser
    /// session and calliope's own apps.
    pub fn require_first_party(&self) -> ApiResult<()> {
        match (&self.scopes, &self.client_id) {
            (None, _) => Ok(()),
            (Some(_), Some(client_id)) if apps::is_built_in(client_id) => Ok(()),
            _ => Err(ApiError::first_party_only()),
        }
    }

    /// `plug :require_admin`: 403 unless an admin (with the admin scope, for a token).
    pub fn require_admin(&self) -> ApiResult<()> {
        if self.is_admin() {
            Ok(())
        } else {
            Err(ApiError::admin_only())
        }
    }
}
