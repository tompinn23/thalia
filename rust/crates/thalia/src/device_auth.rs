//! Port of lib/thalia/device_auth.ex: signing in a TV or other device with a code (the OAuth
//! device flow, RFC 8628). The device shows a code; the user types it on `/connect`, sees which
//! app is asking for what, and allows or denies it. The protocol side (making codes, polling)
//! is in `oauth`; this is the person's side.
//!
//! Not done yet: counting wrong codes per account (RFC 8628 §5.1). Codes are 8 of 20 letters
//! and last 10 minutes, and guessing needs a signed-in account.

use crate::db::models::User;
use crate::db::{Pool, Ts};
use crate::oauth::{self, DecideError, OAuth};
use crate::scope::Scope;
use crate::security::{self, Record};

/// What a code is asking for: `BCDF-GHJK`, "calliope for tvOS", ["Browse your libraries",
/// "Play"]. Only lists what the user's role would actually grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub user_code: String,
    pub client: String,
    pub grants: Vec<&'static str>,
}

/// The person's side of the device flow: looking a code up, and allowing or denying it.
#[derive(Clone)]
pub struct DeviceAuth {
    db: Pool,
    oauth: OAuth,
}

impl DeviceAuth {
    pub fn new(db: Pool, oauth: OAuth) -> Self {
        DeviceAuth { db, oauth }
    }

    /// The pending request for a typed code; None when there's none.
    pub async fn lookup(&self, user: &User, user_code: &str) -> sqlx::Result<Option<Asked>> {
        Ok(self
            .oauth
            .get_pending_device(user_code)
            .await?
            .map(|(device, client)| Asked {
                grants: oauth::describe_scopes(&device.scopes.0, user),
                user_code: device.user_code,
                client: client.name,
            }))
    }

    /// Allows or denies a code, and records it. `authenticated_at` is when the user typed their
    /// password (the tokens' auth_time).
    pub async fn decide(
        &self,
        scope: &Scope,
        authenticated_at: Option<Ts>,
        user_code: &str,
        approve: bool,
    ) -> Result<(), DecideError> {
        self.oauth
            .decide_device(&scope.user, authenticated_at, user_code, approve)
            .await?;
        let event_type = if approve {
            "device_approved"
        } else {
            "device_denied"
        };
        security::record(
            &mut *self.db.acquire().await?,
            event_type,
            Record {
                user: Some(&scope.user),
                by: Some(scope),
                detail: Some(format!("code {user_code}")),
                ..Default::default()
            },
        )
        .await?;
        Ok(())
    }
}
