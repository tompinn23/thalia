//! Port of lib/thalia/accounts.ex, accounts/*.ex (users, passwords, session tokens).
//!
//! Users log in with a username and password. An email address is optional and is only used to
//! send notifications.
//!
//! OWNER: wave-1 auth agent.

pub mod changeset;
pub mod password;
pub mod secret;

use chrono::{Duration, Utc};
use regex::Regex;
use sqlx::{Acquire, Sqlite, SqliteConnection};
use std::sync::LazyLock;

use crate::db::models::{User, UserToken};
use crate::db::{Pool, Ts};
use crate::error::ApiError;
use changeset::{Attrs, Cast, Errors, cast_string, validate_length};

/// Session tokens last 14 days (UserToken's `@session_validity_in_days`).
pub const SESSION_VALIDITY_DAYS: i64 = 14;
const SESSION_TOKEN_BYTES: usize = 32;

/// A changeset that didn't make it to the database: invalid input, or the database failed.
#[derive(Debug)]
pub enum ChangeError {
    Invalid(Errors),
    Db(sqlx::Error),
}

impl From<sqlx::Error> for ChangeError {
    fn from(e: sqlx::Error) -> Self {
        ChangeError::Db(e)
    }
}

impl From<Errors> for ChangeError {
    fn from(e: Errors) -> Self {
        ChangeError::Invalid(e)
    }
}

impl From<ChangeError> for ApiError {
    fn from(e: ChangeError) -> Self {
        match e {
            ChangeError::Invalid(errors) => errors.into(),
            ChangeError::Db(e) => e.into(),
        }
    }
}

impl ChangeError {
    pub fn errors(&self) -> Option<&Errors> {
        match self {
            ChangeError::Invalid(e) => Some(e),
            ChangeError::Db(_) => None,
        }
    }
}

// ---- getters ----

/// `Repo.get(User, id)`.
pub async fn get_user(db: &Pool, id: i64) -> sqlx::Result<Option<User>> {
    sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
}

/// A user by username (the column ignores case).
pub async fn get_user_by_username(db: &Pool, username: &str) -> sqlx::Result<Option<User>> {
    sqlx::query_as::<_, User>("SELECT * FROM users WHERE username = ?")
        .bind(username)
        .fetch_optional(db)
        .await
}

/// A user by username and password; None for a wrong password or unknown user, which takes as
/// long as a wrong password.
pub async fn get_user_by_username_and_password(
    db: &Pool,
    username: &str,
    password: &str,
) -> sqlx::Result<Option<User>> {
    let user = get_user_by_username(db, username).await?;
    Ok(user.filter(|u| valid_password(Some(u), password)))
}

/// User.valid_password?/2: with no user or no password, `no_user_verify` so a timing doesn't
/// tell which.
pub fn valid_password(user: Option<&User>, password: &str) -> bool {
    match user.and_then(|u| u.hashed_password.as_deref()) {
        Some(hash) if !password.is_empty() => password::verify_pass(password, hash),
        _ => password::no_user_verify(),
    }
}

/// Whether the user is in sudo mode: the last authentication was no further than `minutes`
/// ago (20 by default, as `-20`).
pub fn sudo_mode(authenticated_at: Option<Ts>, minutes: i64) -> bool {
    match authenticated_at {
        Some(at) => at.0 > Utc::now() + Duration::minutes(minutes),
        None => false,
    }
}

// ---- registration ----

/// A user that passed `registration_changeset`, with its password hashed.
#[derive(Clone, Debug)]
pub struct NewUser {
    pub username: String,
    pub email: Option<String>,
    pub hashed_password: String,
}

static USERNAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9_]+$").unwrap());
static EMAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[^@,;\s]+@[^@,;\s]+$").unwrap());

/// User.registration_changeset/3: username (3-30 of a-z 0-9 _, lowercased, unique), optional
/// email (unique), password (10-72, matching `password_confirmation` when given). Errors are
/// added to `errors`; the user comes back only when there were none (so far).
pub async fn registration_changeset(
    db: &mut SqliteConnection,
    attrs: &Attrs,
    errors: &mut Errors,
) -> sqlx::Result<Option<NewUser>> {
    // validate_username
    let username = match cast_string(attrs, "username") {
        Cast::Value(u) => Some(u.to_lowercase()),
        Cast::Invalid => {
            errors.add("username", "is invalid");
            None
        }
        _ => None,
    };
    match &username {
        None if !errors.has("username") => errors.add("username", "can't be blank"),
        None => {}
        Some(u) => {
            validate_length(errors, "username", u, Some(3), Some(30));
            if !USERNAME.is_match(u) {
                errors.add("username", "only letters, numbers and underscores");
            }
            if !errors.has("username") && username_taken(&mut *db, u).await? {
                errors.add("username", "has already been taken");
            }
        }
    }

    let email = validate_email(db, attrs, errors).await?;
    let password = validate_password(attrs, errors);

    Ok(match (username, password) {
        (Some(username), Some(password)) if errors.is_empty() => Some(NewUser {
            username,
            email: email.flatten(),
            hashed_password: password::hash_pwd_salt(&password),
        }),
        _ => None,
    })
}

async fn username_taken(db: &mut SqliteConnection, username: &str) -> sqlx::Result<bool> {
    Ok(sqlx::query("SELECT 1 FROM users WHERE username = ?")
        .bind(username)
        .fetch_optional(db)
        .await?
        .is_some())
}

/// validate_email: blank is nil; otherwise trimmed, with an @, at most 160, unique.
/// Some(None) is a change to no email; None no change.
async fn validate_email(
    db: &mut SqliteConnection,
    attrs: &Attrs,
    errors: &mut Errors,
) -> sqlx::Result<Option<Option<String>>> {
    match cast_string(attrs, "email") {
        Cast::Absent => Ok(None),
        Cast::Nil => Ok(Some(None)),
        Cast::Invalid => {
            errors.add("email", "is invalid");
            Ok(None)
        }
        Cast::Value(email) => {
            let email = email.trim().to_string();
            if !EMAIL.is_match(&email) {
                errors.add("email", "must have the @ sign and no spaces");
            }
            validate_length(errors, "email", &email, None, Some(160));
            if !errors.has("email") {
                let taken = sqlx::query("SELECT 1 FROM users WHERE email = ?")
                    .bind(&email)
                    .fetch_optional(&mut *db)
                    .await?
                    .is_some();
                if taken {
                    errors.add("email", "has already been taken");
                }
            }
            Ok(Some(Some(email)))
        }
    }
}

/// validate_confirmation + validate_password: required, 10 to 72 characters. The password, when
/// it passed.
fn validate_password(attrs: &Attrs, errors: &mut Errors) -> Option<String> {
    let password = match cast_string(attrs, "password") {
        Cast::Value(p) => Some(p),
        Cast::Invalid => {
            errors.add("password", "is invalid");
            None
        }
        _ => None,
    };
    // validate_confirmation: only when the confirmation was sent.
    if attrs.contains_key("password_confirmation") {
        let confirmation = cast_string(attrs, "password_confirmation").value();
        if confirmation != password {
            errors.add("password_confirmation", "does not match password");
        }
    }
    match password {
        None => {
            if !errors.has("password") {
                errors.add("password", "can't be blank");
            }
            None
        }
        Some(p) => {
            let before = errors.get("password").len();
            validate_length(errors, "password", &p, Some(10), Some(72));
            (errors.get("password").len() == before).then_some(p)
        }
    }
}

/// Inserts a user that passed the changeset, with `role`. A unique index that still fails (two
/// sign-ups racing) is the same "has already been taken".
pub async fn insert_user(
    db: &mut SqliteConnection,
    new: &NewUser,
    role: &str,
) -> Result<User, ChangeError> {
    let now = Ts::now();
    let result = sqlx::query_as::<_, User>(
        "INSERT INTO users (username, email, hashed_password, role, disabled, inserted_at, updated_at) \
         VALUES (?, ?, ?, ?, 0, ?, ?) RETURNING *",
    )
    .bind(&new.username)
    .bind(&new.email)
    .bind(&new.hashed_password)
    .bind(role)
    .bind(now)
    .bind(now)
    .fetch_one(db)
    .await;
    result.map_err(unique_violation)
}

/// A unique index failing on users is the field's "has already been taken".
fn unique_violation(e: sqlx::Error) -> ChangeError {
    if let sqlx::Error::Database(db) = &e {
        let message = db.message();
        for field in ["username", "email"] {
            if message.contains("UNIQUE") && message.contains(&format!("users.{field}")) {
                let mut errors = Errors::default();
                errors.add(field, "has already been taken");
                return ChangeError::Invalid(errors);
            }
        }
    }
    ChangeError::Db(e)
}

/// Registers a user (role "user").
pub async fn register_user(db: &Pool, attrs: &Attrs) -> Result<User, ChangeError> {
    let mut conn = db.acquire().await?;
    let mut errors = Errors::default();
    match registration_changeset(&mut conn, attrs, &mut errors).await? {
        Some(new) => insert_user(&mut conn, &new, "user").await,
        None => Err(errors.into()),
    }
}

// ---- settings ----

/// Sets, changes or removes (when blank) the user's notification email.
pub async fn update_user_email(db: &Pool, user: &User, attrs: &Attrs) -> Result<User, ChangeError> {
    let mut conn = db.acquire().await?;
    let mut errors = Errors::default();
    let email = validate_email(&mut conn, attrs, &mut errors).await?;
    if !errors.is_empty() {
        return Err(errors.into());
    }
    let Some(email) = email else {
        return Ok(user.clone());
    };
    sqlx::query_as::<_, User>("UPDATE users SET email = ?, updated_at = ? WHERE id = ? RETURNING *")
        .bind(email)
        .bind(Ts::now())
        .bind(user.id)
        .fetch_one(&mut *conn)
        .await
        .map_err(unique_violation)
}

/// User.password_changeset/3: the new password's hash, or the errors.
pub fn password_changeset(attrs: &Attrs) -> Result<String, Errors> {
    let mut errors = Errors::default();
    match validate_password(attrs, &mut errors) {
        Some(p) if errors.is_empty() => Ok(password::hash_pwd_salt(&p)),
        _ => Err(errors),
    }
}

/// Updates the password and deletes every token of the user (signing out every browser).
/// Returns the updated user and the tokens that were deleted.
pub async fn update_user_password(
    db: &Pool,
    user: &User,
    attrs: &Attrs,
) -> Result<(User, Vec<UserToken>), ChangeError> {
    let hash = password_changeset(attrs)?;
    let mut tx = db.begin().await?;
    let user = sqlx::query_as::<_, User>(
        "UPDATE users SET hashed_password = ?, updated_at = ? WHERE id = ? RETURNING *",
    )
    .bind(hash)
    .bind(Ts::now())
    .bind(user.id)
    .fetch_one(&mut *tx)
    .await?;
    let tokens = sqlx::query_as::<_, UserToken>("SELECT * FROM users_tokens WHERE user_id = ?")
        .bind(user.id)
        .fetch_all(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM users_tokens WHERE user_id = ?")
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((user, tokens))
}

// ---- session tokens ----

/// A user found by their session token: when they last typed their password, and when the
/// token was made.
#[derive(Clone, Debug)]
pub struct SessionUser {
    pub user: User,
    pub authenticated_at: Option<Ts>,
    pub token_inserted_at: Ts,
}

/// Generates a session token (32 random bytes, stored as they are: the cookie holding them is
/// signed). `authenticated_at` is when the password was typed, now when None.
pub async fn generate_user_session_token<'a, A>(
    db: A,
    user_id: i64,
    authenticated_at: Option<Ts>,
) -> sqlx::Result<Vec<u8>>
where
    A: Acquire<'a, Database = Sqlite>,
{
    let mut conn = db.acquire().await?;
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
    .execute(&mut *conn)
    .await?;
    Ok(token)
}

/// The user with this session token, while it's younger than 14 days.
pub async fn get_user_by_session_token(
    db: &Pool,
    token: &[u8],
) -> sqlx::Result<Option<SessionUser>> {
    let cutoff = Ts::from(Utc::now() - Duration::days(SESSION_VALIDITY_DAYS));
    let row: Option<(i64, Option<Ts>, Ts)> = sqlx::query_as(
        "SELECT user_id, authenticated_at, inserted_at FROM users_tokens \
         WHERE token = ? AND context = 'session' AND inserted_at > ?",
    )
    .bind(token)
    .bind(cutoff)
    .fetch_optional(db)
    .await?;
    let Some((user_id, authenticated_at, token_inserted_at)) = row else {
        return Ok(None);
    };
    Ok(get_user(db, user_id).await?.map(|user| SessionUser {
        user,
        authenticated_at,
        token_inserted_at,
    }))
}

/// Deletes a session token.
pub async fn delete_user_session_token(db: &Pool, token: &[u8]) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM users_tokens WHERE token = ? AND context = 'session'")
        .bind(token)
        .execute(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    pub fn attrs(v: serde_json::Value) -> Attrs {
        v.as_object().unwrap().clone()
    }

    async fn db() -> Pool {
        crate::db::connect_memory().await.unwrap()
    }

    async fn user_fixture(db: &Pool, username: &str) -> User {
        register_user(
            db,
            &attrs(json!({"username": username, "password": "hello world!"})),
        )
        .await
        .unwrap()
    }

    fn errors(e: ChangeError) -> Errors {
        match e {
            ChangeError::Invalid(e) => e,
            ChangeError::Db(e) => panic!("{e}"),
        }
    }

    #[tokio::test]
    async fn finds_users_by_username_and_password() {
        let db = db().await;
        assert!(
            get_user_by_username(&db, "unknown")
                .await
                .unwrap()
                .is_none()
        );
        let user = user_fixture(&db, "alice").await;
        assert_eq!(
            get_user_by_username(&db, "ALICE")
                .await
                .unwrap()
                .unwrap()
                .id,
            user.id
        );
        assert!(
            get_user_by_username_and_password(&db, "unknown", "hello world!")
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            get_user_by_username_and_password(&db, "alice", "invalid")
                .await
                .unwrap()
                .is_none()
        );
        let found = get_user_by_username_and_password(&db, "alice", "hello world!")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(found.id, user.id);
    }

    #[tokio::test]
    async fn register_user_validates() {
        let db = db().await;
        let e = errors(register_user(&db, &attrs(json!({}))).await.unwrap_err());
        assert_eq!(e.get("username"), ["can't be blank"]);
        assert_eq!(e.get("password"), ["can't be blank"]);
        assert!(!e.has("email"));

        let e = errors(
            register_user(&db, &attrs(json!({"username": "a b", "password": "short"})))
                .await
                .unwrap_err(),
        );
        assert!(
            e.get("username")
                .contains(&"only letters, numbers and underscores".to_string())
        );
        assert!(
            e.get("password")
                .contains(&"should be at least 10 character(s)".to_string())
        );

        user_fixture(&db, "bob").await;
        for name in ["bob", "BOB"] {
            let e = errors(
                register_user(
                    &db,
                    &attrs(json!({"username": name, "password": "hello world!"})),
                )
                .await
                .unwrap_err(),
            );
            assert_eq!(e.get("username"), ["has already been taken"]);
        }
    }

    #[tokio::test]
    async fn register_user_with_optional_email() {
        let db = db().await;
        let u = register_user(
            &db,
            &attrs(json!({"username": "a1x", "password": "hello world!", "email": ""})),
        )
        .await
        .unwrap();
        assert!(u.email.is_none());
        assert!(u.hashed_password.is_some());
        register_user(
            &db,
            &attrs(json!({"username": "a2x", "password": "hello world!"})),
        )
        .await
        .unwrap();

        let u = register_user(
            &db,
            &attrs(json!({"username": "a3x", "password": "hello world!", "email": "a@x.org"})),
        )
        .await
        .unwrap();
        assert_eq!(u.email.as_deref(), Some("a@x.org"));

        let e = errors(
            register_user(
                &db,
                &attrs(
                    json!({"username": "a4x", "password": "hello world!", "email": "not valid"}),
                ),
            )
            .await
            .unwrap_err(),
        );
        assert_eq!(e.get("email"), ["must have the @ sign and no spaces"]);
        let e = errors(
            register_user(
                &db,
                &attrs(json!({"username": "a5x", "password": "hello world!", "email": "a@x.org"})),
            )
            .await
            .unwrap_err(),
        );
        assert_eq!(e.get("email"), ["has already been taken"]);
    }

    #[test]
    fn sudo_mode_checks_authenticated_at() {
        let now = Utc::now();
        assert!(sudo_mode(Some(Ts::from(now)), -20));
        assert!(sudo_mode(Some(Ts::from(now - Duration::minutes(19))), -20));
        assert!(!sudo_mode(Some(Ts::from(now - Duration::minutes(21))), -20));
        assert!(!sudo_mode(Some(Ts::from(now - Duration::minutes(11))), -10));
        assert!(!sudo_mode(None, -20));
    }

    #[tokio::test]
    async fn update_user_email_sets_changes_and_removes() {
        let db = db().await;
        let user = user_fixture(&db, "carol").await;
        let user = update_user_email(&db, &user, &attrs(json!({"email": "c@x.org"})))
            .await
            .unwrap();
        assert_eq!(user.email.as_deref(), Some("c@x.org"));
        let user = update_user_email(&db, &user, &attrs(json!({"email": ""})))
            .await
            .unwrap();
        assert!(user.email.is_none());
        let e = errors(
            update_user_email(&db, &user, &attrs(json!({"email": "with spaces"})))
                .await
                .unwrap_err(),
        );
        assert_eq!(e.get("email"), ["must have the @ sign and no spaces"]);
    }

    #[tokio::test]
    async fn update_user_password_validates_and_signs_out() {
        let db = db().await;
        let user = user_fixture(&db, "dave").await;
        let e = errors(
            update_user_password(
                &db,
                &user,
                &attrs(json!({"password": "not valid", "password_confirmation": "another"})),
            )
            .await
            .unwrap_err(),
        );
        assert_eq!(e.get("password"), ["should be at least 10 character(s)"]);
        assert_eq!(e.get("password_confirmation"), ["does not match password"]);

        let e = errors(
            update_user_password(&db, &user, &attrs(json!({"password": "db".repeat(100)})))
                .await
                .unwrap_err(),
        );
        assert_eq!(e.get("password"), ["should be at most 72 character(s)"]);

        let token = generate_user_session_token(&db, user.id, None)
            .await
            .unwrap();
        let (user, expired) = update_user_password(
            &db,
            &user,
            &attrs(json!({"password": "new valid password"})),
        )
        .await
        .unwrap();
        assert_eq!(expired.len(), 1);
        assert!(
            get_user_by_session_token(&db, &token)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            get_user_by_username_and_password(&db, &user.username, "new valid password")
                .await
                .unwrap()
                .is_some()
        );
    }

    #[tokio::test]
    async fn session_tokens() {
        let db = db().await;
        let user = user_fixture(&db, "erin").await;
        let at = Ts::from(Utc::now() - Duration::hours(1));
        let token = generate_user_session_token(&db, user.id, Some(at))
            .await
            .unwrap();
        assert_eq!(token.len(), 32);
        let found = get_user_by_session_token(&db, &token)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(found.user.id, user.id);
        assert_eq!(found.authenticated_at, Some(at));
        assert!(found.token_inserted_at > at);

        // Another user can't have the same token.
        let other = user_fixture(&db, "frank").await;
        let dup = sqlx::query(
            "INSERT INTO users_tokens (user_id, token, context, inserted_at) VALUES (?, ?, 'session', ?)",
        )
        .bind(other.id)
        .bind(&token)
        .bind(Ts::now())
        .execute(&db)
        .await;
        assert!(dup.is_err());

        assert!(
            get_user_by_session_token(&db, b"oops")
                .await
                .unwrap()
                .is_none()
        );

        sqlx::query("UPDATE users_tokens SET inserted_at = '2020-01-01T00:00:00Z'")
            .execute(&db)
            .await
            .unwrap();
        assert!(
            get_user_by_session_token(&db, &token)
                .await
                .unwrap()
                .is_none()
        );

        let token = generate_user_session_token(&db, user.id, None)
            .await
            .unwrap();
        delete_user_session_token(&db, &token).await.unwrap();
        assert!(
            get_user_by_session_token(&db, &token)
                .await
                .unwrap()
                .is_none()
        );
    }
}
