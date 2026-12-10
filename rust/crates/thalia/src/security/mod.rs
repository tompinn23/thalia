//! Port of lib/thalia/security.ex, security/*.ex (signing keys, audit log).
//!
//! Signing keys and the audit log (admin). The contexts record what happens where it happens
//! ([`record`]): sign-ins, account and device changes, apps, key rotations, settings, reused
//! refresh tokens and replayed codes. Events are kept for 90 days; older ones are deleted as new
//! ones come.
//!
//! Audit event types (Thalia.Security.AuditEvent): setup, sign_in, sign_in_failed,
//! signed_out_everywhere, user_created, user_deleted, role_changed, user_disabled, user_enabled,
//! password_changed, device_approved, device_denied, device_revoked, refresh_token_reused,
//! code_replayed, client_created, client_deleted, keys_rotated, setting_changed. `user_id` is
//! whom it concerns, with their `username` as it was; `actor_id` who did it, when someone else
//! did (an admin). `ip` is the client's address, where the request had one.
//!
//! OWNER: wave-1 auth agent.

use chrono::{Duration, Utc};
use serde::Serialize;
use sqlx::SqliteConnection;

use crate::db::models::{AuditEvent, SigningKey, User};
use crate::db::{Pool, Ts};
use crate::oauth::keys;
use crate::scope::Scope;
use crate::web::params::Page;

const KEEP_DAYS: i64 = 90;

const ALARMING: &[&str] = &[
    "sign_in_failed",
    "sign_in_throttled",
    "refresh_token_reused",
    "code_replayed",
    "device_denied",
];

/// Audit event types worth highlighting.
pub fn alarming(event_type: &str) -> bool {
    ALARMING.contains(&event_type)
}

/// The options of `Security.record/2`.
#[derive(Clone, Debug, Default)]
pub struct Record<'a> {
    /// The account it concerns.
    pub user: Option<&'a User>,
    /// The name given, when there's no account (a failed sign-in).
    pub username: Option<&'a str>,
    /// The scope of the request it happened in: the client's address, and the actor when
    /// that's someone other than `user` (an admin).
    pub by: Option<&'a Scope>,
    /// The client's address, where there's no scope.
    pub ip: Option<&'a str>,
    /// Anything else worth knowing (cut to 500 characters).
    pub detail: Option<String>,
}

/// Records an audit event of `event_type`, and deletes those older than 90 days.
pub async fn record(
    conn: &mut SqliteConnection,
    event_type: &str,
    opts: Record<'_>,
) -> sqlx::Result<()> {
    let actor = opts.by.map(|s| &s.user);
    let ip = match (opts.by, opts.ip) {
        (Some(by), _) => by.ip.clone(),
        (None, Some(ip)) => Some(ip.to_string()),
        _ => None,
    };
    let actor_id = match (actor, opts.user) {
        (Some(a), None) => Some(a.id),
        (Some(a), Some(u)) if a.id != u.id => Some(a.id),
        _ => None,
    };
    let now = Ts::now();
    let username = opts
        .user
        .map(|u| u.username.clone())
        .or(opts.username.map(String::from));
    sqlx::query(
        "INSERT INTO audit_events (type, user_id, username, actor_id, ip, detail, inserted_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(event_type)
    .bind(opts.user.map(|u| u.id))
    .bind(username)
    .bind(actor_id)
    .bind(ip)
    .bind(opts.detail.map(|d| d.chars().take(500).collect::<String>()))
    .bind(now)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM audit_events WHERE inserted_at < ?")
        .bind(Ts::from(now.0 - Duration::days(KEEP_DAYS)))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// [`record`], logging instead of failing: for places where the event is a side note.
pub async fn record_or_log(db: &Pool, event_type: &str, opts: Record<'_>) {
    let result = match db.acquire().await {
        Ok(mut conn) => record(&mut conn, event_type, opts).await,
        Err(e) => Err(e),
    };
    if let Err(e) = result {
        tracing::error!(error = %e, event_type, "recording an audit event failed");
    }
}

/// A page of audit events, newest first (the API's `AuditPage`).
#[derive(Clone, Debug)]
pub struct AuditPage {
    pub items: Vec<AuditEvent>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

pub async fn list_audit_events(db: &Pool, _scope: &Scope, page: Page) -> sqlx::Result<AuditPage> {
    let items = sqlx::query_as::<_, AuditEvent>(
        "SELECT * FROM audit_events ORDER BY inserted_at DESC, id DESC LIMIT ? OFFSET ?",
    )
    .bind(page.limit)
    .bind(page.offset)
    .fetch_all(db)
    .await?;
    let (total,): (i64,) = sqlx::query_as("SELECT count(*) FROM audit_events")
        .fetch_one(db)
        .await?;
    Ok(AuditPage {
        items,
        total,
        limit: page.limit,
        offset: page.offset,
    })
}

/// A signing key (Thalia.Security.Key), the API's `KeyInfo`. Published at `created_at`, signs
/// from `activates_at`, verifies until `retired_at` (None while current).
#[derive(Clone, Debug, Serialize)]
pub struct Key {
    pub kid: String,
    /// "access_token" (media URLs are signed with a key derived from `secret_key_base`).
    pub key_use: String,
    pub created_at: Ts,
    pub activates_at: Ts,
    pub retired_at: Option<Ts>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyState {
    Signing,
    Pending,
    Retiring,
    Retired,
}

impl Key {
    /// Where a key is in its life, worked out from its times.
    pub fn state(&self, now: Ts) -> KeyState {
        match self.retired_at {
            Some(at) if at <= now => KeyState::Retired,
            Some(_) => KeyState::Retiring,
            None if self.activates_at > now => KeyState::Pending,
            None => KeyState::Signing,
        }
    }
}

impl From<SigningKey> for Key {
    fn from(k: SigningKey) -> Self {
        Key {
            kid: k.kid,
            key_use: "access_token".into(),
            created_at: k.inserted_at,
            activates_at: k.activates_at,
            retired_at: k.retired_at,
        }
    }
}

/// The signing keys, newest first: signing, pending and retiring ones.
pub async fn list_keys(db: &Pool, _scope: &Scope) -> sqlx::Result<Vec<Key>> {
    Ok(keys::list(db).await?.into_iter().map(Key::from).collect())
}

/// Makes a new signing key, published at once and signing ten minutes later; the old keys
/// verify what they signed until it expires. With `immediate` (for a key that got out) they
/// stop at once. Returns the new key's id.
pub async fn rotate_keys(db: &Pool, scope: &Scope, immediate: bool) -> anyhow::Result<String> {
    let kid = keys::rotate(db, immediate).await?;
    let detail = if immediate {
        format!("{kid}, old keys revoked at once")
    } else {
        kid.clone()
    };
    record(
        &mut *db.acquire().await?,
        "keys_rotated",
        Record {
            user: Some(&scope.user),
            by: Some(scope),
            detail: Some(detail),
            ..Default::default()
        },
    )
    .await?;
    Ok(kid)
}

/// The time `n` seconds from now, as stored.
pub(crate) fn seconds_from_now(n: i64) -> Ts {
    Ts::from(Utc::now() + Duration::seconds(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn records_who_and_from_where() {
        let t = crate::testing::app().await;
        let db = t.state.db();
        let admin = crate::testing::user(&t.state, "admin", "admin").await;
        let user = crate::testing::user(&t.state, "user", "user").await;
        let scope = Scope::for_user(admin.clone()).with_ip(Some("10.0.0.1".into()));
        record(
            &mut *db.acquire().await.unwrap(),
            "user_created",
            Record {
                user: Some(&user),
                by: Some(&scope),
                detail: Some("user".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        record(
            &mut *db.acquire().await.unwrap(),
            "sign_in_failed",
            Record {
                username: Some("nobody"),
                ip: Some("127.0.0.1"),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        // An admin acting on themselves isn't an actor.
        record(
            &mut *db.acquire().await.unwrap(),
            "keys_rotated",
            Record {
                user: Some(&admin),
                by: Some(&scope),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let page = list_audit_events(
            db,
            &scope,
            Page {
                limit: 10,
                offset: 0,
            },
        )
        .await
        .unwrap();
        assert_eq!(page.total, 3);
        let [rotated, failed, created] = page.items.as_slice() else {
            panic!()
        };
        assert_eq!(rotated.actor_id, None);
        assert_eq!(failed.username.as_deref(), Some("nobody"));
        assert_eq!(failed.user_id, None);
        assert_eq!(failed.ip.as_deref(), Some("127.0.0.1"));
        assert_eq!(created.user_id, Some(user.id));
        assert_eq!(created.actor_id, Some(admin.id));
        assert_eq!(created.ip.as_deref(), Some("10.0.0.1"));
        assert!(alarming("sign_in_failed"));
        assert!(!alarming("sign_in"));
    }
}
