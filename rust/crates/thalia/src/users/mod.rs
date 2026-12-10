//! Port of lib/thalia/users.ex, users/device.ex (admin user management, devices).
//!
//! Managing accounts (admin), and the devices any account is signed in on. A "device" is one
//! app's sign-in: a family of OAuth refresh tokens ([`Device`]). Browser sessions aren't
//! listed, but signing out everywhere ends them too.
//!
//! **Validation follows thalia's sign-in rules, not calliope's spec**: usernames are 3-30 of
//! `a-z 0-9 _` (lowercased) and passwords at least 10 characters, as in
//! `accounts::registration_changeset`. Clients that send something the spec allows but thalia
//! doesn't get a validation error.
//!
//! The spec's `User.libraries` (which libraries an account may see; null for all) isn't
//! modelled yet.
//!
//! OWNER: wave-1 auth agent.

use serde_json::Value;
use sqlx::SqliteConnection;

use crate::accounts::changeset::{Attrs, Errors};
use crate::accounts::{self, ChangeError};
use crate::db::models::User;
use crate::db::{Pool, Ts};
use crate::error::ApiError;
use crate::scope::Scope;
use crate::security::{self, Record};

const ROLES: &[&str] = &["user", "admin"];

/// Somewhere an account is signed in: an app's refresh token family. Renders as the API's
/// `Device` under `/me/devices` and `/users/{id}/devices`. `device` is the User-Agent it last
/// refreshed with; `client_name` is the app's name, for display.
#[derive(Clone, Debug, sqlx::FromRow)]
pub struct Device {
    pub id: String,
    pub client_id: String,
    pub client_name: String,
    pub device: Option<String>,
    pub signed_in_at: Option<Ts>,
    pub last_used_at: Option<Ts>,
}

#[derive(Debug)]
pub enum UsersError {
    NotFound,
    LastAdmin,
    WrongPassword,
    Invalid(Errors),
    Db(sqlx::Error),
}

impl From<sqlx::Error> for UsersError {
    fn from(e: sqlx::Error) -> Self {
        UsersError::Db(e)
    }
}

impl From<ChangeError> for UsersError {
    fn from(e: ChangeError) -> Self {
        match e {
            ChangeError::Invalid(errors) => UsersError::Invalid(errors),
            ChangeError::Db(e) => UsersError::Db(e),
        }
    }
}

impl From<UsersError> for ApiError {
    fn from(e: UsersError) -> Self {
        match e {
            UsersError::NotFound => ApiError::not_found(),
            UsersError::LastAdmin => ApiError::last_admin(),
            UsersError::WrongPassword => ApiError::wrong_password(),
            UsersError::Invalid(errors) => errors.into(),
            UsersError::Db(e) => e.into(),
        }
    }
}

type UResult<T> = Result<T, UsersError>;

/// Every account, by username.
pub async fn list_users(db: &Pool, _scope: &Scope) -> sqlx::Result<Vec<User>> {
    sqlx::query_as::<_, User>("SELECT * FROM users ORDER BY username")
        .fetch_all(db)
        .await
}

/// One account, or None.
pub async fn get_user(db: &Pool, _scope: &Scope, user_id: i64) -> sqlx::Result<Option<User>> {
    accounts::get_user(db, user_id).await
}

/// The role is set in code from "role", never cast with the rest.
fn put_role(attrs: &Attrs, errors: &mut Errors) -> Option<String> {
    let role = attrs.get("role")?;
    match role.as_str() {
        Some(r) if ROLES.contains(&r) => Some(r.to_string()),
        _ => {
            errors.add("role", "is invalid");
            Some(role.as_str().unwrap_or_default().to_string())
        }
    }
}

/// Creates an account: `attrs` has "username", "password" and optionally "role" ("user" or
/// "admin").
pub async fn create_user(db: &Pool, scope: &Scope, attrs: &Attrs) -> UResult<User> {
    let mut conn = db.acquire().await?;
    let mut errors = Errors::default();
    let new = accounts::registration_changeset(&mut conn, attrs, &mut errors).await?;
    let role = put_role(attrs, &mut errors);
    let (Some(new), true) = (new, errors.is_empty()) else {
        return Err(UsersError::Invalid(errors));
    };
    let user = accounts::insert_user(&mut conn, &new, role.as_deref().unwrap_or("user")).await?;
    security::record(
        &mut *conn,
        "user_created",
        Record {
            user: Some(&user),
            by: Some(scope),
            detail: Some(user.role.clone()),
            ..Default::default()
        },
    )
    .await?;
    Ok(user)
}

/// Whether a create failed for a taken username (409 rather than 400).
pub fn username_taken(e: &UsersError) -> bool {
    matches!(e, UsersError::Invalid(errors)
        if errors.get("username").iter().any(|m| m == "has already been taken"))
}

/// Changes "role", "disabled" and/or "password" (only those given). Disabling an account or
/// setting its password signs it out everywhere. Refuses to demote or disable the last working
/// admin.
pub async fn update_user(db: &Pool, scope: &Scope, user_id: i64, attrs: &Attrs) -> UResult<User> {
    let user = accounts::get_user(db, user_id)
        .await?
        .ok_or(UsersError::NotFound)?;
    let mut errors = Errors::default();

    // password_changeset hashes the password.
    let hashed_password = if attrs.contains_key("password") {
        let mut only = Attrs::new();
        only.insert("password".into(), attrs["password"].clone());
        match accounts::password_changeset(&only) {
            Ok(hash) => Some(hash),
            Err(e) => {
                errors.merge(e);
                None
            }
        }
    } else {
        None
    };
    // put_change with the value it has already is no change.
    let role = put_role(attrs, &mut errors).filter(|r| *r != user.role);
    let disabled = match attrs.get("disabled") {
        None => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::String(s)) if s == "true" || s == "false" => Some(s == "true"),
        Some(_) => {
            errors.add("disabled", "must be true or false");
            None
        }
    }
    .filter(|d| *d != user.disabled);

    let still_admin =
        role.as_deref().unwrap_or(&user.role) == "admin" && !disabled.unwrap_or(user.disabled);
    keep_an_admin(db, &user, still_admin).await?;
    if !errors.is_empty() {
        return Err(UsersError::Invalid(errors));
    }
    if role.is_none() && disabled.is_none() && hashed_password.is_none() {
        return Ok(user);
    }

    let mut tx = db.begin().await?;
    let updated = sqlx::query_as::<_, User>(
        "UPDATE users SET role = coalesce(?, role), disabled = coalesce(?, disabled), \
         hashed_password = coalesce(?, hashed_password), updated_at = ? WHERE id = ? RETURNING *",
    )
    .bind(&role)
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
        record(
            &mut tx,
            "role_changed",
            &updated,
            scope,
            Some(format!("{} → {}", user.role, updated.role)),
        )
        .await?;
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

/// Changes the caller's own password. Needs the current one when the account has one, so a
/// token alone can't take the account over; signs the account out everywhere, like an admin
/// setting it. There's no throttling of wrong current passwords yet.
pub async fn change_own_password(
    db: &Pool,
    scope: &Scope,
    current: Option<&str>,
    new: &str,
) -> UResult<()> {
    let user = &scope.user;
    if user.hashed_password.is_none()
        || accounts::valid_password(Some(user), current.unwrap_or_default())
    {
        let mut attrs = Attrs::new();
        attrs.insert("password".into(), new.into());
        update_user(db, scope, user.id, &attrs).await?;
        Ok(())
    } else {
        Err(UsersError::WrongPassword)
    }
}

pub async fn delete_user(db: &Pool, scope: &Scope, user_id: i64) -> UResult<()> {
    let user = accounts::get_user(db, user_id)
        .await?
        .ok_or(UsersError::NotFound)?;
    keep_an_admin(db, &user, false).await?;
    // While the account exists: the event's user_id refers to it, and is nulled with it.
    let mut conn = db.acquire().await?;
    record(&mut conn, "user_deleted", &user, scope, None).await?;
    sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(user.id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Where an account is signed in, latest first. `user_id` None means the caller's own.
pub async fn list_devices(
    db: &Pool,
    scope: &Scope,
    user_id: Option<i64>,
) -> sqlx::Result<Vec<Device>> {
    sqlx::query_as::<_, Device>(
        "SELECT t.family_id AS id, t.client_id, c.name AS client_name, t.user_agent AS device, \
         t.auth_time AS signed_in_at, coalesce(t.last_used_at, t.inserted_at) AS last_used_at \
         FROM oauth_refresh_tokens t JOIN oauth_clients c ON c.client_id = t.client_id \
         WHERE t.user_id = ? AND t.revoked_at IS NULL AND t.replaced_at IS NULL AND t.expires_at > ? \
         ORDER BY coalesce(t.last_used_at, t.inserted_at) DESC",
    )
    .bind(user_id.unwrap_or(scope.user.id))
    .bind(Ts::now())
    .fetch_all(db)
    .await
}

/// Signs out one device: the caller's own, or anyone's for an admin.
pub async fn sign_out_device(db: &Pool, scope: &Scope, device_id: &str) -> UResult<()> {
    let owners: Vec<(i64,)> =
        sqlx::query_as("SELECT DISTINCT user_id FROM oauth_refresh_tokens WHERE family_id = ?")
            .bind(device_id)
            .fetch_all(db)
            .await?;
    match owners.as_slice() {
        [(owner,)] if *owner == scope.user.id || scope.is_admin() => {
            crate::oauth::revoke_family(db, device_id).await?;
            let owner = accounts::get_user(db, *owner).await?;
            security::record(
                &mut *db.acquire().await?,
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
        _ => Err(UsersError::NotFound),
    }
}

/// Signs an account out on every device and browser. `user_id` None means the caller's own.
pub async fn sign_out_everywhere(db: &Pool, scope: &Scope, user_id: Option<i64>) -> UResult<()> {
    let user = accounts::get_user(db, user_id.unwrap_or(scope.user.id))
        .await?
        .ok_or(UsersError::NotFound)?;
    let mut tx = db.begin().await?;
    record(&mut tx, "signed_out_everywhere", &user, scope, None).await?;
    sign_out_user(&mut tx, user.id).await?;
    tx.commit().await?;
    Ok(())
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

// Fails when `user` is the only working admin and wouldn't be one after the change.
async fn keep_an_admin(db: &Pool, user: &User, still_admin: bool) -> UResult<()> {
    if user.role != "admin" || user.disabled || still_admin {
        return Ok(());
    }
    let (others,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM users WHERE role = 'admin' AND NOT disabled AND id != ?",
    )
    .bind(user.id)
    .fetch_one(db)
    .await?;
    if others == 0 {
        Err(UsersError::LastAdmin)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn attrs(v: Value) -> Attrs {
        v.as_object().unwrap().clone()
    }

    async fn setup() -> (crate::testing::TestApp, User, Scope) {
        let t = crate::testing::app().await;
        let admin = crate::testing::user(&t.state, "admin", "admin").await;
        let scope = Scope::for_user(admin.clone());
        (t, admin, scope)
    }

    #[tokio::test]
    async fn creates_accounts_with_the_role_given() {
        let (t, _admin, scope) = setup().await;
        let db = t.state.db();
        let user = create_user(
            db,
            &scope,
            &attrs(json!({"username": "newbie", "password": "hello world!", "role": "admin"})),
        )
        .await
        .unwrap();
        assert_eq!(user.role, "admin");

        let Err(UsersError::Invalid(e)) = create_user(
            db,
            &scope,
            &attrs(json!({"username": "x", "password": "short", "role": "owner"})),
        )
        .await
        else {
            panic!()
        };
        assert!(e.has("username") && e.has("password") && e.has("role"));

        let taken = create_user(
            db,
            &scope,
            &attrs(json!({"username": "newbie", "password": "hello world!"})),
        )
        .await
        .unwrap_err();
        assert!(username_taken(&taken));
    }

    #[tokio::test]
    async fn keeps_one_working_admin() {
        let (t, admin, scope) = setup().await;
        let db = t.state.db();
        assert!(matches!(
            update_user(db, &scope, admin.id, &attrs(json!({"role": "user"}))).await,
            Err(UsersError::LastAdmin)
        ));
        assert!(matches!(
            update_user(db, &scope, admin.id, &attrs(json!({"disabled": true}))).await,
            Err(UsersError::LastAdmin)
        ));
        assert!(matches!(
            delete_user(db, &scope, admin.id).await,
            Err(UsersError::LastAdmin)
        ));

        let other = crate::testing::user(&t.state, "other", "admin").await;
        let demoted = update_user(db, &scope, admin.id, &attrs(json!({"role": "user"})))
            .await
            .unwrap();
        assert_eq!(demoted.role, "user");
        assert!(matches!(
            delete_user(db, &scope, other.id).await,
            Err(UsersError::LastAdmin)
        ));
    }

    #[tokio::test]
    async fn disabling_an_account_signs_it_out() {
        let (t, _admin, scope) = setup().await;
        let db = t.state.db();
        let user = crate::testing::user(&t.state, "someone", "user").await;
        let token = accounts::generate_user_session_token(db, user.id, None)
            .await
            .unwrap();
        let updated = update_user(db, &scope, user.id, &attrs(json!({"disabled": true})))
            .await
            .unwrap();
        assert!(updated.disabled);
        assert!(
            accounts::get_user_by_session_token(db, &token)
                .await
                .unwrap()
                .is_none()
        );
        let Err(UsersError::Invalid(e)) =
            update_user(db, &scope, user.id, &attrs(json!({"disabled": "maybe"}))).await
        else {
            panic!()
        };
        assert_eq!(e.get("disabled"), ["must be true or false"]);
    }
}
