//! Port of lib/thalia/accounts.ex: signing in with a username and password, and browser
//! session tokens. Managing accounts is in `users`.

pub mod password;
pub mod secret;
pub mod throttle;

use chrono::{Duration, Utc};
use sha2::{Digest, Sha256};

use crate::db::models::User;
use crate::db::{Pool, Ts};
use throttle::Throttle;

/// Session tokens last 14 days.
pub const SESSION_VALIDITY_DAYS: i64 = 14;
const SESSION_TOKEN_BYTES: usize = 32;

/// Accounts and their browser sessions.
#[derive(Clone)]
pub struct Accounts {
    db: Pool,
    /// Wrong password guesses, for who checks passwords.
    pub throttle: Throttle,
}

impl Accounts {
    pub fn new(db: Pool) -> Self {
        Accounts {
            db,
            throttle: Throttle::default(),
        }
    }

    pub async fn get_user(&self, id: i64) -> sqlx::Result<Option<User>> {
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await
    }

    /// A user by username (the column ignores case) and password; None for a wrong password, an
    /// unknown user, which takes as long as a wrong password, or a disabled account.
    pub async fn get_user_by_username_and_password(
        &self,
        username: &str,
        password: &str,
    ) -> sqlx::Result<Option<User>> {
        let user = sqlx::query_as::<_, User>("SELECT * FROM users WHERE username = ?")
            .bind(username)
            .fetch_optional(&self.db)
            .await?;
        let valid = valid_password(user.as_ref(), password).await;
        Ok(user.filter(|u| valid && !u.disabled))
    }

    /// Generates a session token (32 random bytes, stored as they are: the cookie holding them
    /// is signed). `authenticated_at` is when the password was typed, now when None.
    pub async fn generate_user_session_token(
        &self,
        user_id: i64,
        authenticated_at: Option<Ts>,
    ) -> sqlx::Result<Vec<u8>> {
        let token = secret::random_bytes(SESSION_TOKEN_BYTES);
        let now = Ts::now();
        sqlx::query(
            "INSERT INTO users_tokens (user_id, token, context, authenticated_at, inserted_at) \
             VALUES (?, ?, 'session', ?, ?)",
        )
        .bind(user_id)
        .bind(&token)
        .bind(authenticated_at.unwrap_or(now))
        .bind(now)
        .execute(&self.db)
        .await?;
        Ok(token)
    }

    /// The user with this session token, while it's younger than 14 days and the account isn't
    /// disabled.
    pub async fn get_user_by_session_token(
        &self,
        token: &[u8],
    ) -> sqlx::Result<Option<SessionUser>> {
        let cutoff = Ts::from(Utc::now() - Duration::days(SESSION_VALIDITY_DAYS));
        let row: Option<(i64, Option<Ts>, Ts)> = sqlx::query_as(
            "SELECT user_id, authenticated_at, inserted_at FROM users_tokens \
             WHERE token = ? AND context = 'session' AND inserted_at > ?",
        )
        .bind(token)
        .bind(cutoff)
        .fetch_optional(&self.db)
        .await?;
        let Some((user_id, authenticated_at, token_inserted_at)) = row else {
            return Ok(None);
        };
        let user = self.get_user(user_id).await?.filter(|u| !u.disabled);
        Ok(user.map(|user| SessionUser {
            user,
            authenticated_at,
            token_inserted_at,
        }))
    }

    /// The signed-in user whose session token has this [`token_digest`]: what a LiveView
    /// carries instead of the token.
    pub async fn get_user_by_session_digest(
        &self,
        user_id: i64,
        digest: &str,
    ) -> sqlx::Result<Option<SessionUser>> {
        let tokens: Vec<(Vec<u8>,)> = sqlx::query_as(
            "SELECT token FROM users_tokens WHERE user_id = ? AND context = 'session'",
        )
        .bind(user_id)
        .fetch_all(&self.db)
        .await?;
        let token = tokens
            .into_iter()
            .map(|(token,)| token)
            .find(|token| token_digest(token) == digest);
        match token {
            Some(token) => self.get_user_by_session_token(&token).await,
            None => Ok(None),
        }
    }

    pub async fn delete_user_session_token(&self, token: &[u8]) -> sqlx::Result<()> {
        sqlx::query("DELETE FROM users_tokens WHERE token = ? AND context = 'session'")
            .bind(token)
            .execute(&self.db)
            .await?;
        Ok(())
    }
}

/// Whether `password` is the user's. With no user or no password a hash is still computed, so
/// the time taken doesn't tell which.
pub async fn valid_password(user: Option<&User>, password: &str) -> bool {
    let hash = user.and_then(|u| u.hashed_password.clone());
    let password = password.to_string();
    password::blocking(move || match hash {
        Some(hash) if !password.is_empty() => password::verify_pass(&password, &hash),
        _ => password::no_user_verify(),
    })
    .await
}

// ---- session tokens ----

/// The SHA-256 of a session token, in hex.
pub fn token_digest(token: &[u8]) -> String {
    hex::encode(Sha256::digest(token))
}

/// A user found by their session token: when they last typed their password, and when the
/// token was made.
#[derive(Clone, Debug)]
pub struct SessionUser {
    pub user: User,
    pub authenticated_at: Option<Ts>,
    pub token_inserted_at: Ts,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    async fn session_user(accounts: &Accounts, token: &[u8]) -> Option<SessionUser> {
        accounts.get_user_by_session_token(token).await.unwrap()
    }

    #[tokio::test]
    async fn finds_users_by_username_and_password() {
        let t = testing::app().await;
        let accounts = Accounts::new(t.state.db.clone());
        let user = testing::user_with_password(&t.state, "alice", "user").await;
        for (name, password) in [
            ("unknown", testing::PASSWORD),
            ("alice", "invalid"),
            ("alice", ""),
        ] {
            let found = accounts
                .get_user_by_username_and_password(name, password)
                .await
                .unwrap();
            assert!(found.is_none(), "{name}/{password}");
        }
        let found = accounts
            .get_user_by_username_and_password("ALICE", testing::PASSWORD)
            .await;
        assert_eq!(found.unwrap().unwrap().id, user.id);
        // An account without a password can't sign in with one.
        testing::user(&t.state, "nopass", "user").await;
        let found = accounts
            .get_user_by_username_and_password("nopass", "anything")
            .await;
        assert!(found.unwrap().is_none());
        // Nor can a disabled one, with the right password or a session it already has.
        let token = accounts
            .generate_user_session_token(user.id, None)
            .await
            .unwrap();
        sqlx::query("UPDATE users SET disabled = 1")
            .execute(&t.state.db)
            .await
            .unwrap();
        let found = accounts
            .get_user_by_username_and_password("alice", testing::PASSWORD)
            .await;
        assert!(found.unwrap().is_none());
        assert!(session_user(&accounts, &token).await.is_none());
    }

    #[tokio::test]
    async fn session_tokens() {
        let t = testing::app().await;
        let db = &t.state.db;
        let accounts = Accounts::new(db.clone());
        let user = testing::user(&t.state, "erin", "user").await;
        let at = Ts::from(Utc::now() - Duration::hours(1));
        let token = accounts
            .generate_user_session_token(user.id, Some(at))
            .await
            .unwrap();
        assert_eq!(token.len(), 32);
        let found = session_user(&accounts, &token).await.unwrap();
        assert_eq!(found.user.id, user.id);
        assert_eq!(found.authenticated_at, Some(at));
        assert!(found.token_inserted_at > at);

        // Another user can't have the same token.
        let other = testing::user(&t.state, "frank", "user").await;
        let dup = sqlx::query(
            "INSERT INTO users_tokens (user_id, token, context, inserted_at) VALUES (?, ?, 'session', ?)",
        )
        .bind(other.id)
        .bind(&token)
        .bind(Ts::now())
        .execute(db)
        .await;
        assert!(dup.is_err());

        assert!(session_user(&accounts, b"oops").await.is_none());

        sqlx::query("UPDATE users_tokens SET inserted_at = '2020-01-01T00:00:00Z'")
            .execute(db)
            .await
            .unwrap();
        assert!(session_user(&accounts, &token).await.is_none());

        let token = accounts
            .generate_user_session_token(user.id, None)
            .await
            .unwrap();
        accounts.delete_user_session_token(&token).await.unwrap();
        assert!(session_user(&accounts, &token).await.is_none());
    }
}
