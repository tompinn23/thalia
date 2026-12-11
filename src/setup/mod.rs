//! Port of lib/thalia/setup.ex: creating the first admin on a server that has no accounts yet.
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

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::accounts::secret::{random_token, secure_compare};
use crate::apps::{self, AppsError, Client, NewClient};
use crate::db::Pool;
use crate::db::models::User;
use crate::error::ApiError;
use crate::scope::Scope;
use crate::security::{self, Record};
use crate::users::{self, NewAccount, Role, UsersError};
use crate::validation::FieldErrors;

const ATTEMPTS: usize = 10;
const ATTEMPTS_WINDOW: Duration = Duration::from_secs(15 * 60);

/// First-run setup: the setup token, while there is one, and making the first admin.
#[derive(Clone)]
pub struct Setup {
    db: Pool,
    inner: Arc<Mutex<Inner>>,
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
    pub fn new(db: Pool) -> Self {
        Setup {
            db,
            inner: Arc::new(Mutex::new(Inner::default())),
        }
    }

    fn claim(&self, presented: &str) -> Result<(), SetupError> {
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
        if secure_compare(presented, &token) {
            s.claimed = true;
            Ok(())
        } else {
            s.failures.push(now);
            Err(SetupError::WrongToken)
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

impl Setup {
    /// Makes the setup token when there are no accounts, and prints it to the log.
    pub async fn start(&self) -> anyhow::Result<()> {
        if !any_users(&self.db).await? {
            let token = random_token(32);
            tracing::info!(
                "\n\n============================================================================\n \
                 No accounts yet. Create the first admin with this one-time setup token:\n   \
                 {token}\n \
                 at /setup in a browser, or POST /api/v1/setup {{\"token\", \"username\", \"password\"}}\n\
                 ============================================================================"
            );
            self.inner.lock().unwrap().token = Some(token);
        }
        Ok(())
    }
}

async fn any_users(db: &Pool) -> sqlx::Result<bool> {
    Ok(sqlx::query("SELECT 1 FROM users LIMIT 1")
        .fetch_optional(db)
        .await?
        .is_some())
}

impl Setup {
    /// Whether the server still needs its first admin: no accounts, and the token unused.
    pub async fn open(&self) -> sqlx::Result<bool> {
        Ok(!any_users(&self.db).await? && self.has_token())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error("This server is already set up.")]
    AlreadySetUp,
    #[error("That setup token is wrong.")]
    WrongToken,
    #[error("Too many attempts. Wait a while and try again.")]
    TooManyAttempts,
    #[error("{0}")]
    Invalid(#[from] FieldErrors),
    #[error("Something went wrong.")]
    Db(#[from] sqlx::Error),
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

impl From<UsersError> for SetupError {
    fn from(e: UsersError) -> Self {
        match e {
            UsersError::Invalid(errors) => SetupError::Invalid(errors),
            UsersError::Db(e) => SetupError::Db(e),
            // Only an insert can fail here, and a taken username means there's an account.
            _ => SetupError::AlreadySetUp,
        }
    }
}

impl From<AppsError> for SetupError {
    fn from(e: AppsError) -> Self {
        match e {
            AppsError::Invalid(errors) => SetupError::Invalid(errors),
            AppsError::Db(e) => SetupError::Db(e),
            AppsError::NotFound | AppsError::BuiltIn => {
                unreachable!("creating a client doesn't look one up")
            }
        }
    }
}

/// The first admin, and the app registered along with it.
#[derive(Debug)]
pub struct Created {
    pub admin: User,
    pub client: Option<Client>,
}

impl Setup {
    /// Creates the first admin if `token` is the setup token, and `client`, an app to register
    /// along with it, both or neither. After an invalid admin or client the token still works.
    /// `ip` is the client's address, for the audit log.
    pub async fn create_admin(
        &self,
        token: &str,
        account: &NewAccount,
        client: Option<&NewClient>,
        ip: Option<&str>,
    ) -> Result<Created, SetupError> {
        if any_users(&self.db).await? {
            return Err(SetupError::AlreadySetUp);
        }
        self.claim(token)?;
        let mut claim = Claim {
            setup: self,
            done: false,
        };
        let created = make(&self.db, account, client, ip).await?;
        claim.done = true;
        Ok(created)
    }
}

async fn make(
    db: &Pool,
    account: &NewAccount,
    client: Option<&NewClient>,
    ip: Option<&str>,
) -> Result<Created, SetupError> {
    // Both checked first, so the answer lists everything wrong.
    let mut errors = account.validate().err().unwrap_or_default();
    if let Some(Err(e)) = client.map(NewClient::validate) {
        errors.extend(e);
    }
    errors.into_result()?;

    let mut tx = db.begin().await?;
    let admin = users::insert_user(&mut tx, account, Role::Admin).await?;
    let scope = Scope::for_user(admin.clone()).with_ip(ip.map(String::from));
    let client = match client {
        Some(new) => Some(apps::insert_client(&mut tx, &scope, new).await?),
        None => None,
    };
    security::record(
        &mut tx,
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

    fn account(username: &str, password: &str) -> NewAccount {
        NewAccount {
            username: username.into(),
            password: password.into(),
        }
    }

    #[tokio::test]
    async fn the_setup_token_makes_the_first_admin_once() {
        let setup = Setup::new(crate::db::connect_memory().await.unwrap());
        setup.start().await.unwrap();
        assert!(setup.open().await.unwrap());
        setup.set_token_for_test("tok");

        let good = account("zoe", "a long password");
        assert!(matches!(
            setup.create_admin("guess", &good, None, None).await,
            Err(SetupError::WrongToken)
        ));
        let bad_client = NewClient::default();
        let Err(SetupError::Invalid(e)) = setup
            .create_admin("tok", &account("zoe", "short"), Some(&bad_client), None)
            .await
        else {
            panic!()
        };
        assert!(e.has("password") && e.has("name"));
        let created = setup
            .create_admin("tok", &good, None, Some("1.2.3.4"))
            .await
            .unwrap();
        assert_eq!(created.admin.role, "admin");
        assert!(!setup.open().await.unwrap());
        assert!(matches!(
            setup
                .create_admin("tok", &account("mal", "a long password"), None, None)
                .await,
            Err(SetupError::AlreadySetUp)
        ));
    }

    #[tokio::test]
    async fn too_many_wrong_tokens_close_setup_for_a_while() {
        let setup = Setup::new(crate::db::connect_memory().await.unwrap());
        setup.set_token_for_test("tok");
        let blank = NewAccount::default();
        for _ in 0..10 {
            assert!(matches!(
                setup.create_admin("guess", &blank, None, None).await,
                Err(SetupError::WrongToken)
            ));
        }
        let good = account("zoe", "a long password");
        assert!(matches!(
            setup.create_admin("tok", &good, None, None).await,
            Err(SetupError::TooManyAttempts)
        ));
    }
}
