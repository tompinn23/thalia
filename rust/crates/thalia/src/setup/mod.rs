//! Port of lib/thalia/setup.ex (the first-run setup token).
//!
//! First run: creating the first admin on a server that has no accounts yet.
//!
//! With no accounts there's no one to sign in as, so when the server starts without any it
//! makes a one-time setup token and prints it to the log. Whoever can read the log, whoever runs
//! the server, exchanges it for the first admin, from `/setup` or `POST /api/v1/setup`. After
//! that the token is gone and setup is closed for good. That stops a stranger on the network
//! from claiming a fresh server.
//!
//! The token lives only in this process, so a restart before setup prints a new one. While one
//! request uses it no other can (it's claimed until the admin is made or that fails), so two
//! can't both make an admin. 10 wrong tokens within 15 minutes close setup until the oldest of
//! them is 15 minutes old.
//!
//! **Validation follows thalia's sign-in rules, not calliope's spec**: the admin's username and
//! password must pass `accounts::registration_changeset` (3-30 of `a-z 0-9 _`, passwords of 10
//! or more).
//!
//! OWNER: wave-1 auth agent.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::accounts::changeset::{Attrs, Errors};
use crate::accounts::secret::{random_token, secure_compare};
use crate::accounts::{self, ChangeError};
use crate::apps::{self, AppsError, Client};
use crate::db::Pool;
use crate::db::models::User;
use crate::error::ApiError;
use crate::scope::Scope;
use crate::security::{self, Record};
use crate::state::AppState;

const ATTEMPTS: usize = 10;
const ATTEMPTS_WINDOW: Duration = Duration::from_secs(15 * 60);

/// Handle kept in `AppState::services`: the setup token, while there is one.
pub struct Setup {
    inner: Mutex<Inner>,
}

// token: the setup token, None once used or when there were accounts at start. claimed: a
// request is using it. failures: when wrong tokens came, newest last.
#[derive(Default)]
struct Inner {
    token: Option<String>,
    claimed: bool,
    failures: Vec<Instant>,
}

impl Setup {
    pub fn new() -> Self {
        Setup {
            inner: Mutex::new(Inner::default()),
        }
    }

    fn claim(&self, presented: Option<&str>) -> Result<(), SetupError> {
        let mut s = self.inner.lock().unwrap();
        let now = Instant::now();
        s.failures
            .retain(|t| now.duration_since(*t) < ATTEMPTS_WINDOW);
        let Some(token) = s.token.clone().filter(|_| !s.claimed) else {
            return Err(SetupError::AlreadySetUp);
        };
        if s.failures.len() >= ATTEMPTS {
            return Err(SetupError::TooManyAttempts);
        }
        match presented {
            Some(p) if secure_compare(p, &token) => {
                s.claimed = true;
                Ok(())
            }
            _ => {
                s.failures.push(now);
                Err(SetupError::WrongToken)
            }
        }
    }

    fn release(&self, done: bool) {
        let mut s = self.inner.lock().unwrap();
        if done {
            tracing::info!("Setup done: the first admin exists, and the setup token is gone");
            s.token = None;
        }
        s.claimed = false;
    }

    fn has_token(&self) -> bool {
        self.inner.lock().unwrap().token.is_some()
    }

    /// Tests: a known token, and no wrong ones so far.
    #[cfg(test)]
    pub fn set_token_for_test(&self, token: &str) {
        let mut s = self.inner.lock().unwrap();
        s.token = Some(token.to_string());
        s.claimed = false;
        s.failures.clear();
    }
}

impl Default for Setup {
    fn default() -> Self {
        Self::new()
    }
}

/// Releases the claimed token however making the admin ends (an error or a panic too), so the
/// token never stays claimed.
struct Claim<'a> {
    setup: &'a Setup,
    done: bool,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.setup.release(self.done);
    }
}

/// Makes the setup token when there are no accounts, and prints it to the log.
pub async fn start(state: &AppState) -> anyhow::Result<()> {
    if !any_users(state.db()).await? {
        let token = random_token(32);
        tracing::info!(
            "\n\n============================================================================\n \
             No accounts yet. Create the first admin with this one-time setup token:\n   \
             {token}\n \
             at /setup in a browser, or POST /api/v1/setup {{\"token\", \"username\", \"password\"}}\n\
             ============================================================================"
        );
        state.services.setup.inner.lock().unwrap().token = Some(token);
    }
    Ok(())
}

async fn any_users(db: &Pool) -> sqlx::Result<bool> {
    Ok(sqlx::query("SELECT 1 FROM users LIMIT 1")
        .fetch_optional(db)
        .await?
        .is_some())
}

/// Whether the server still needs its first admin: no accounts, and the token unused.
pub async fn open(state: &AppState) -> sqlx::Result<bool> {
    Ok(!any_users(state.db()).await? && state.services.setup.has_token())
}

#[derive(Debug)]
pub enum SetupError {
    AlreadySetUp,
    WrongToken,
    TooManyAttempts,
    Invalid(Errors),
    Db(sqlx::Error),
}

impl From<sqlx::Error> for SetupError {
    fn from(e: sqlx::Error) -> Self {
        SetupError::Db(e)
    }
}

impl From<SetupError> for ApiError {
    fn from(e: SetupError) -> Self {
        match e {
            SetupError::AlreadySetUp => ApiError::already_set_up(),
            SetupError::WrongToken => ApiError::wrong_token(),
            SetupError::TooManyAttempts => ApiError::too_many_attempts(),
            SetupError::Invalid(errors) => errors.into(),
            SetupError::Db(e) => e.into(),
        }
    }
}

impl SetupError {
    /// What the setup page says (ThaliaWeb.MediaHelpers.error_message/1).
    pub fn message(&self) -> String {
        match self {
            SetupError::AlreadySetUp => "This server is already set up.".into(),
            SetupError::WrongToken => "That setup token is wrong.".into(),
            SetupError::TooManyAttempts => "Too many attempts. Wait a while and try again.".into(),
            SetupError::Invalid(errors) => errors.to_sentence(),
            SetupError::Db(_) => "Something went wrong.".into(),
        }
    }
}

/// The first admin, and the app registered along with it.
#[derive(Debug)]
pub struct Created {
    pub admin: User,
    pub client: Option<Client>,
}

/// Creates the first admin if "token" is the setup token. `attrs` also has "username" and
/// "password", and optionally "client": an application to register along with the admin
/// (`apps::create_client`'s attrs), made or not together with it. After an invalid admin or
/// client the token still works. `ip` is the client's address, for the audit log.
pub async fn create_admin(
    state: &AppState,
    attrs: &Attrs,
    ip: Option<&str>,
) -> Result<Created, SetupError> {
    let db = state.db();
    if any_users(db).await? {
        return Err(SetupError::AlreadySetUp);
    }
    let setup = &state.services.setup;
    setup.claim(attrs.get("token").and_then(Value::as_str))?;
    let mut claim = Claim { setup, done: false };
    let created = make(db, attrs, ip).await?;
    claim.done = true;
    Ok(created)
}

async fn make(db: &Pool, attrs: &Attrs, ip: Option<&str>) -> Result<Created, SetupError> {
    let mut tx = db.begin().await?;
    let mut errors = Errors::default();
    let Some(new) = accounts::registration_changeset(&mut tx, attrs, &mut errors).await? else {
        return Err(SetupError::Invalid(errors));
    };
    let admin = accounts::insert_user(&mut tx, &new, "admin")
        .await
        .map_err(|e| match e {
            ChangeError::Invalid(e) => SetupError::Invalid(e),
            ChangeError::Db(e) => SetupError::Db(e),
        })?;
    let scope = Scope::for_user(admin.clone()).with_ip(ip.map(String::from));
    let client = match attrs.get("client").and_then(Value::as_object) {
        None => None,
        Some(client) => Some(apps::create_client(&mut tx, &scope, client).await.map_err(
            |e| match e {
                AppsError::Invalid(e) => SetupError::Invalid(e),
                AppsError::Db(e) => SetupError::Db(e),
                other => SetupError::Db(sqlx::Error::Protocol(format!("{other:?}"))),
            },
        )?),
    };
    security::record(
        &mut *tx,
        "setup",
        Record {
            user: Some(&admin),
            by: Some(&scope),
            ..Default::default()
        },
    )
    .await?;
    tx.commit().await?;
    Ok(Created { admin, client })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn the_setup_token_makes_the_first_admin_once() {
        let t = crate::testing::app().await;
        start(&t.state).await.unwrap();
        assert!(open(&t.state).await.unwrap());
        t.state.services.setup.set_token_for_test("tok");

        let body = |token: &str, username: &str, password: &str| {
            json!({"token": token, "username": username, "password": password})
                .as_object()
                .unwrap()
                .clone()
        };
        assert!(matches!(
            create_admin(&t.state, &body("guess", "zoe", "a long password"), None).await,
            Err(SetupError::WrongToken)
        ));
        assert!(matches!(
            create_admin(&t.state, &body("tok", "zoe", "short"), None).await,
            Err(SetupError::Invalid(_))
        ));
        let created = create_admin(
            &t.state,
            &body("tok", "zoe", "a long password"),
            Some("1.2.3.4"),
        )
        .await
        .unwrap();
        assert_eq!(created.admin.role, "admin");
        assert!(!open(&t.state).await.unwrap());
        assert!(matches!(
            create_admin(&t.state, &body("tok", "mal", "a long password"), None).await,
            Err(SetupError::AlreadySetUp)
        ));
    }

    #[tokio::test]
    async fn too_many_wrong_tokens_close_setup_for_a_while() {
        let t = crate::testing::app().await;
        t.state.services.setup.set_token_for_test("tok");
        let attrs = json!({"token": "guess"}).as_object().unwrap().clone();
        for _ in 0..10 {
            assert!(matches!(
                create_admin(&t.state, &attrs, None).await,
                Err(SetupError::WrongToken)
            ));
        }
        let ok = json!({"token": "tok", "username": "zoe", "password": "a long password"});
        assert!(matches!(
            create_admin(&t.state, ok.as_object().unwrap(), None).await,
            Err(SetupError::TooManyAttempts)
        ));
    }
}
