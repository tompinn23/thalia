//! Port of lib/thalia/users.ex: managing accounts (admin), and the devices any account is
//! signed in on.
//!
//! A "device" is one app's sign-in: a family of OAuth refresh tokens ([`Device`]). Browser
//! sessions aren't listed, but signing out everywhere ends them too.
//!
//! Usernames are 3-30 of `a-z 0-9 _` (saved in lower case) and passwords 10 to 72 characters.
//! The spec's `User.libraries` (which libraries an account may see; null for all) isn't
//! modelled yet.

use serde::Deserialize;
use sqlx::SqliteConnection;

use crate::accounts::throttle::Guesser;
use crate::accounts::{self, Accounts, password};
use crate::db::models::User;
use crate::db::{Pool, Ts};
use crate::error::ApiError;
use crate::scope::Scope;
use crate::security::{self, Record};
use crate::validation::FieldErrors;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    #[default]
    User,
    Admin,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Admin => "admin",
        }
    }
}

/// A new account's username and password. Left-out fields are blank, and fail [`validate`].
///
/// [`validate`]: NewAccount::validate
#[derive(Clone, Debug, Default, Deserialize)]
pub struct NewAccount {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}

impl NewAccount {
    pub fn validate(&self) -> Result<(), FieldErrors> {
        let mut errors = FieldErrors::new();
        let username = self.username.to_lowercase();
        errors.check(
            (3..=30).contains(&username.chars().count()),
            "username",
            "should be 3 to 30 characters",
        );
        errors.check(
            username
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
            "username",
            "only letters, numbers and underscores",
        );
        check_password(&mut errors, "password", &self.password);
        errors.into_result()
    }
}

/// Adds an error for `field` unless `password` is 10 to 72 characters.
pub fn check_password(errors: &mut FieldErrors, field: &str, password: &str) {
    errors.check(
        (10..=72).contains(&password.chars().count()),
        field,
        "should be 10 to 72 characters",
    );
}

/// What an admin may change about an account; None leaves it as it is.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct UserChanges {
    pub role: Option<Role>,
    pub disabled: Option<bool>,
    pub password: Option<String>,
}

impl UserChanges {
    pub fn validate(&self) -> Result<(), FieldErrors> {
        let mut errors = FieldErrors::new();
        if let Some(p) = &self.password {
            check_password(&mut errors, "password", p);
        }
        errors.into_result()
    }
}

/// Somewhere an account is signed in: an app's refresh token family. `device` is the
/// User-Agent it last refreshed with; `client_name` is the app's name, for display.
#[derive(Clone, Debug, sqlx::FromRow)]
pub struct Device {
    pub id: String,
    pub client_id: String,
    pub client_name: String,
    pub device: Option<String>,
    pub signed_in_at: Option<Ts>,
    pub last_used_at: Option<Ts>,
}

#[derive(Debug, thiserror::Error)]
pub enum UsersError {
    #[error("no such account or device")]
    NotFound,
    #[error("there has to be a working admin left")]
    LastAdmin,
    #[error("the current password is wrong")]
    WrongPassword,
    #[error("too many wrong passwords")]
    TooManyAttempts,
    #[error("the username is taken")]
    UsernameTaken,
    #[error("This server has no admin yet: create one at /setup first.")]
    NoAdmin,
    #[error("invalid: {0}")]
    Invalid(#[from] FieldErrors),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

impl From<UsersError> for ApiError {
    fn from(e: UsersError) -> Self {
        match e {
            UsersError::NotFound => ApiError::not_found(),
            UsersError::LastAdmin => ApiError::last_admin(),
            UsersError::WrongPassword => ApiError::wrong_password(),
            UsersError::TooManyAttempts => ApiError::too_many_passwords(),
            UsersError::UsernameTaken => ApiError::conflict("That username is taken"),
            UsersError::NoAdmin => ApiError::conflict(e.to_string()),
            UsersError::Invalid(errors) => errors.into(),
            UsersError::Db(e) => e.into(),
        }
    }
}

type UResult<T> = Result<T, UsersError>;

/// Managing accounts, and the devices they're signed in on.
#[derive(Clone)]
pub struct Users {
    db: Pool,
    accounts: Accounts,
}

impl Users {
    pub fn new(db: Pool, accounts: Accounts) -> Self {
        Users { db, accounts }
    }

    /// Every account, by username.
    pub async fn list_users(&self) -> sqlx::Result<Vec<User>> {
        sqlx::query_as::<_, User>("SELECT * FROM users ORDER BY username")
            .fetch_all(&self.db)
            .await
    }

    /// Creates an account, recording who made it.
    pub async fn create_user(
        &self,
        scope: &Scope,
        account: &NewAccount,
        role: Role,
    ) -> UResult<User> {
        let mut conn = self.db.acquire().await?;
        let user = insert_user(&mut conn, account, role).await?;
        record(
            &mut conn,
            "user_created",
            &user,
            scope,
            Some(user.role.clone()),
        )
        .await?;
        Ok(user)
    }

    /// Applies `changes`. Disabling an account or setting its password signs it out everywhere.
    /// Refuses to demote or disable the last working admin.
    pub async fn update_user(
        &self,
        scope: &Scope,
        user_id: i64,
        changes: &UserChanges,
    ) -> UResult<User> {
        changes.validate()?;
        let user = self
            .accounts
            .get_user(user_id)
            .await?
            .ok_or(UsersError::NotFound)?;
        // Setting what's there already is no change, and isn't recorded as one.
        let role = changes.role.map(Role::as_str).filter(|r| *r != user.role);
        let disabled = changes.disabled.filter(|d| *d != user.disabled);
        let hashed_password = match changes.password.clone() {
            Some(new) => Some(password::blocking(move || password::hash_pwd_salt(&new)).await),
            None => None,
        };

        let still_admin =
            role.unwrap_or(user.role.as_str()) == "admin" && !disabled.unwrap_or(user.disabled);
        self.keep_an_admin(&user, still_admin).await?;
        if role.is_none() && disabled.is_none() && hashed_password.is_none() {
            return Ok(user);
        }

        let mut tx = self.db.begin().await?;
        let updated = sqlx::query_as::<_, User>(
            "UPDATE users SET role = coalesce(?, role), disabled = coalesce(?, disabled), \
             hashed_password = coalesce(?, hashed_password), updated_at = ? WHERE id = ? RETURNING *",
        )
        .bind(role)
        .bind(disabled)
        .bind(&hashed_password)
        .bind(Ts::now())
        .bind(user.id)
        .fetch_one(&mut *tx)
        .await?;
        if disabled == Some(true) || hashed_password.is_some() {
            sign_out_user(&mut tx, updated.id).await?;
        }
        // One event per thing the update changed: role, switched off or on, password.
        if role.is_some() {
            let detail = format!("{} → {}", user.role, updated.role);
            record(&mut tx, "role_changed", &updated, scope, Some(detail)).await?;
        }
        match disabled {
            Some(true) => record(&mut tx, "user_disabled", &updated, scope, None).await?,
            Some(false) => record(&mut tx, "user_enabled", &updated, scope, None).await?,
            None => {}
        }
        if hashed_password.is_some() {
            record(&mut tx, "password_changed", &updated, scope, None).await?;
        }
        tx.commit().await?;
        Ok(updated)
    }

    /// Changes the caller's own password. Needs the current one when the account has one, so a
    /// token alone can't take the account over; signs the account out everywhere, like an admin
    /// setting it. Wrong current passwords count against the same limit as sign-ins.
    pub async fn change_own_password(
        &self,
        scope: &Scope,
        current: Option<&str>,
        new: &str,
    ) -> UResult<()> {
        let user = &scope.user;
        if user.hashed_password.is_some() {
            let who = Guesser::new(&user.username, scope.ip.as_deref());
            if !self.accounts.throttle.admit(&who) {
                return Err(UsersError::TooManyAttempts);
            }
            if !accounts::valid_password(Some(user), current.unwrap_or_default()).await {
                return Err(UsersError::WrongPassword);
            }
            self.accounts.throttle.succeeded(&who);
        }
        let changes = UserChanges {
            password: Some(new.to_string()),
            ..Default::default()
        };
        self.update_user(scope, user.id, &changes).await?;
        Ok(())
    }

    pub async fn delete_user(&self, scope: &Scope, user_id: i64) -> UResult<()> {
        let user = self
            .accounts
            .get_user(user_id)
            .await?
            .ok_or(UsersError::NotFound)?;
        self.keep_an_admin(&user, false).await?;
        // While the account exists: the event's user_id refers to it, and is nulled with it.
        let mut conn = self.db.acquire().await?;
        record(&mut conn, "user_deleted", &user, scope, None).await?;
        sqlx::query("DELETE FROM users WHERE id = ?")
            .bind(user.id)
            .execute(&mut *conn)
            .await?;
        Ok(())
    }

    /// Makes an ordinary account for someone signing up. A blank email is none. Refused while
    /// there are no accounts: the first one would close setup and leave the server without an
    /// admin.
    pub async fn register(&self, account: &NewAccount, email: &str) -> UResult<User> {
        let email = checked_email(email)?;
        let mut tx = self.db.begin().await?;
        if sqlx::query("SELECT 1 FROM users LIMIT 1")
            .fetch_optional(&mut *tx)
            .await?
            .is_none()
        {
            return Err(UsersError::NoAdmin);
        }
        let user = insert_user(&mut tx, account, Role::User).await?;
        write_email(&mut tx, user.id, email.as_deref()).await?;
        tx.commit().await?;
        Ok(user)
    }

    /// Sets the notification email of an account; blank removes it.
    pub async fn set_email(&self, user_id: i64, email: &str) -> UResult<()> {
        let email = checked_email(email)?;
        write_email(&mut *self.db.acquire().await?, user_id, email.as_deref()).await
    }

    /// Where an account is signed in, latest first.
    pub async fn list_devices(&self, user_id: i64) -> sqlx::Result<Vec<Device>> {
        sqlx::query_as::<_, Device>(
            "SELECT t.family_id AS id, t.client_id, c.name AS client_name, t.user_agent AS device, \
             t.auth_time AS signed_in_at, coalesce(t.last_used_at, t.inserted_at) AS last_used_at \
             FROM oauth_refresh_tokens t JOIN oauth_clients c ON c.client_id = t.client_id \
             WHERE t.user_id = ? AND t.revoked_at IS NULL AND t.expires_at > ? \
             AND t.id = (SELECT max(id) FROM oauth_refresh_tokens WHERE family_id = t.family_id) \
             ORDER BY coalesce(t.last_used_at, t.inserted_at) DESC",
        )
        .bind(user_id)
        .bind(Ts::now())
        .fetch_all(&self.db)
        .await
    }

    /// Signs out one device: the caller's own, or anyone's for an admin. Someone else's device is
    /// not found, so its id can't be probed.
    pub async fn sign_out_device(&self, scope: &Scope, device_id: &str) -> UResult<()> {
        let owners: Vec<(i64,)> =
            sqlx::query_as("SELECT DISTINCT user_id FROM oauth_refresh_tokens WHERE family_id = ?")
                .bind(device_id)
                .fetch_all(&self.db)
                .await?;
        let [(owner,)] = owners.as_slice() else {
            return Err(UsersError::NotFound);
        };
        if *owner != scope.user.id && !scope.is_admin() {
            return Err(UsersError::NotFound);
        }
        crate::oauth::revoke_family(&self.db, device_id).await?;
        let owner = self.accounts.get_user(*owner).await?;
        security::record(
            &mut *self.db.acquire().await?,
            "device_revoked",
            Record {
                user: owner.as_ref(),
                by: Some(scope),
                detail: Some(device_id.to_string()),
                ..Default::default()
            },
        )
        .await?;
        Ok(())
    }

    /// Signs an account out on every device and browser.
    pub async fn sign_out_everywhere(&self, scope: &Scope, user_id: i64) -> UResult<()> {
        let user = self
            .accounts
            .get_user(user_id)
            .await?
            .ok_or(UsersError::NotFound)?;
        let mut tx = self.db.begin().await?;
        record(&mut tx, "signed_out_everywhere", &user, scope, None).await?;
        sign_out_user(&mut tx, user.id).await?;
        tx.commit().await?;
        Ok(())
    }

    // Fails when `user` is the only working admin and wouldn't be one after the change.
    async fn keep_an_admin(&self, user: &User, still_admin: bool) -> UResult<()> {
        if !user.is_admin() || user.disabled || still_admin {
            return Ok(());
        }
        let (others,): (i64,) = sqlx::query_as(
            "SELECT count(*) FROM users WHERE role = 'admin' AND NOT disabled AND id != ?",
        )
        .bind(user.id)
        .fetch_one(&self.db)
        .await?;
        if others == 0 {
            Err(UsersError::LastAdmin)
        } else {
            Ok(())
        }
    }
}

/// A notification address, or None for a blank one.
fn checked_email(email: &str) -> Result<Option<String>, FieldErrors> {
    let email = email.trim();
    if email.is_empty() {
        return Ok(None);
    }
    let mut errors = FieldErrors::new();
    let plain = |part: &str| {
        !part.is_empty() && !part.contains(|c: char| c.is_whitespace() || ",;@".contains(c))
    };
    errors.check(
        email
            .split_once('@')
            .is_some_and(|(name, domain)| plain(name) && plain(domain)),
        "email",
        "must have the @ sign and no spaces",
    );
    errors.check(
        email.chars().count() <= 160,
        "email",
        "should be at most 160 characters",
    );
    errors.into_result()?;
    Ok(Some(email.to_string()))
}

async fn write_email(
    conn: &mut SqliteConnection,
    user_id: i64,
    email: Option<&str>,
) -> UResult<()> {
    let written = sqlx::query("UPDATE users SET email = ?, updated_at = ? WHERE id = ?")
        .bind(email)
        .bind(Ts::now())
        .bind(user_id)
        .execute(conn)
        .await;
    match written {
        Ok(_) => Ok(()),
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
            Err(FieldErrors::one("email", "has already been taken").into())
        }
        Err(e) => Err(e.into()),
    }
}

/// Validates and inserts an account, without an audit event (the caller records what made it).
pub async fn insert_user(
    conn: &mut SqliteConnection,
    account: &NewAccount,
    role: Role,
) -> UResult<User> {
    account.validate()?;
    let plain = account.password.clone();
    let hashed_password = password::blocking(move || password::hash_pwd_salt(&plain)).await;
    let now = Ts::now();
    let inserted = sqlx::query_as::<_, User>(
        "INSERT INTO users (username, hashed_password, role, disabled, inserted_at, updated_at) \
         VALUES (?, ?, ?, 0, ?, ?) RETURNING *",
    )
    .bind(account.username.to_lowercase())
    .bind(hashed_password)
    .bind(role.as_str())
    .bind(now)
    .bind(now)
    .fetch_one(conn)
    .await;
    match inserted {
        Ok(user) => Ok(user),
        // The username index is the only unique one an insert without an email can break.
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Err(UsersError::UsernameTaken),
        Err(e) => Err(e.into()),
    }
}

async fn record(
    conn: &mut SqliteConnection,
    event_type: &str,
    user: &User,
    scope: &Scope,
    detail: Option<String>,
) -> sqlx::Result<()> {
    security::record(
        conn,
        event_type,
        Record {
            user: Some(user),
            by: Some(scope),
            detail,
            ..Default::default()
        },
    )
    .await
}

async fn sign_out_user(conn: &mut SqliteConnection, user_id: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM users_tokens WHERE user_id = ?")
        .bind(user_id)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "UPDATE oauth_refresh_tokens SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL",
    )
    .bind(Ts::now())
    .bind(user_id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    async fn setup() -> (testing::TestApp, Users, User, Scope) {
        let t = testing::app().await;
        let users = Users::new(t.state.db.clone(), Accounts::new(t.state.db.clone()));
        let admin = testing::user(&t.state, "admin", "admin").await;
        let scope = Scope::for_user(admin.clone());
        (t, users, admin, scope)
    }

    fn account(username: &str, password: &str) -> NewAccount {
        NewAccount {
            username: username.into(),
            password: password.into(),
        }
    }

    fn change_role(role: Role) -> UserChanges {
        UserChanges {
            role: Some(role),
            ..Default::default()
        }
    }

    fn disable() -> UserChanges {
        UserChanges {
            disabled: Some(true),
            ..Default::default()
        }
    }

    async fn session(db: &Pool, user: &User) -> Vec<u8> {
        Accounts::new(db.clone())
            .generate_user_session_token(user.id, None)
            .await
            .unwrap()
    }

    async fn signed_in(db: &Pool, token: &[u8]) -> bool {
        Accounts::new(db.clone())
            .get_user_by_session_token(token)
            .await
            .unwrap()
            .is_some()
    }

    #[test]
    fn validates_usernames_and_passwords() {
        assert!(account("River_9", "a long password").validate().is_ok());
        for (username, password, field) in [
            ("ab", "a long password", "username"),
            (&"a".repeat(31), "a long password", "username"),
            ("a b", "a long password", "username"),
            ("", "a long password", "username"),
            ("river", "short", "password"),
            ("river", &"p".repeat(73), "password"),
        ] {
            let e = account(username, password).validate().unwrap_err();
            assert!(e.has(field), "{username}/{password}: {e}");
        }
    }

    #[tokio::test]
    async fn creates_accounts_with_the_role_given() {
        let (_t, users, _admin, scope) = setup().await;
        let user = users
            .create_user(&scope, &account("NewBie", "hello world!"), Role::Admin)
            .await
            .unwrap();
        assert_eq!(
            (user.username.as_str(), user.role.as_str()),
            ("newbie", "admin")
        );
        assert!(user.hashed_password.is_some());

        let Err(UsersError::Invalid(e)) = users
            .create_user(&scope, &account("x", "short"), Role::User)
            .await
        else {
            panic!()
        };
        assert!(e.has("username") && e.has("password"));

        // The index ignores case.
        let taken = users
            .create_user(&scope, &account("NEWBIE", "hello world!"), Role::User)
            .await;
        assert!(matches!(taken, Err(UsersError::UsernameTaken)));
    }

    #[tokio::test]
    async fn keeps_one_working_admin() {
        let (t, users, admin, scope) = setup().await;
        for changes in [change_role(Role::User), disable()] {
            assert!(matches!(
                users.update_user(&scope, admin.id, &changes).await,
                Err(UsersError::LastAdmin)
            ));
        }
        assert!(matches!(
            users.delete_user(&scope, admin.id).await,
            Err(UsersError::LastAdmin)
        ));

        let other = testing::user(&t.state, "other", "admin").await;
        let demoted = users
            .update_user(&scope, admin.id, &change_role(Role::User))
            .await
            .unwrap();
        assert_eq!(demoted.role, "user");
        assert!(matches!(
            users.delete_user(&scope, other.id).await,
            Err(UsersError::LastAdmin)
        ));
    }

    #[tokio::test]
    async fn disabling_an_account_or_setting_its_password_signs_it_out() {
        let (t, users, _admin, scope) = setup().await;
        let db = &t.state.db;
        let user = testing::user(&t.state, "someone", "user").await;
        let token = session(db, &user).await;
        let updated = users
            .update_user(&scope, user.id, &disable())
            .await
            .unwrap();
        assert!(updated.disabled);
        assert!(!signed_in(db, &token).await);
        let enable = UserChanges {
            disabled: Some(false),
            ..Default::default()
        };
        users.update_user(&scope, user.id, &enable).await.unwrap();

        let token = session(db, &user).await;
        let bad = UserChanges {
            password: Some("short".into()),
            ..Default::default()
        };
        let Err(UsersError::Invalid(e)) = users.update_user(&scope, user.id, &bad).await else {
            panic!()
        };
        assert!(e.has("password"));
        assert!(signed_in(db, &token).await);
        let good = UserChanges {
            password: Some("a new long password".into()),
            ..Default::default()
        };
        users.update_user(&scope, user.id, &good).await.unwrap();
        assert!(!signed_in(db, &token).await);
        let found = Accounts::new(db.clone())
            .get_user_by_username_and_password("someone", "a new long password")
            .await;
        assert!(found.unwrap().is_some());
    }

    #[tokio::test]
    async fn unchanged_values_are_no_change() {
        let (t, users, _admin, scope) = setup().await;
        let db = &t.state.db;
        let user = testing::user(&t.state, "someone", "user").await;
        users
            .update_user(&scope, user.id, &change_role(Role::User))
            .await
            .unwrap();
        let (events,): (i64,) = sqlx::query_as("SELECT count(*) FROM audit_events")
            .fetch_one(db)
            .await
            .unwrap();
        assert_eq!(events, 0);
    }
}
