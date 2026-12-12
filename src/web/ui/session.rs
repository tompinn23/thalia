//! Who is looking at a page. The HTTP request of a page load goes through [`guard`], which
//! reads the session cookie and puts a [`WebSession`] where lv picks it up; the LiveView then
//! looks the viewer up again from it, on mount and on every event.
//!
//! lv signs the session into the page but doesn't encrypt it, so it carries the SHA-256 of the
//! session token, never the token.

use axum::extract::{Request, State};
use axum::http::{HeaderValue, header};
use axum::middleware::Next;
use axum::response::Response;
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::accounts::token_digest;
use crate::db::Ts;
use crate::db::models::User;
use crate::scope::Scope;
use crate::state::AppState;
use crate::web::auth::Browser;
use crate::web::pages::redirect;

/// How recent the password must have been typed for admin pages and the account's email and
/// password ("sudo mode").
const SUDO_MINUTES: i64 = 10;

/// What a page load hands its LiveView.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WebSession {
    pub user_id: i64,
    pub token_digest: String,
    pub csrf: String,
    pub ip: Option<String>,
    /// The flash messages of this page load, shown by the root layout.
    pub info: Option<String>,
    pub error: Option<String>,
}

/// What a page asks of its viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    User,
    /// Signed in with the password typed recently.
    Recent,
    /// An admin, with the password typed recently.
    Admin,
}

/// Why a viewer can't have a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    SignIn,
    SignInAgain,
    NotAdmin,
}

impl Refusal {
    fn flash(self) -> &'static str {
        match self {
            Refusal::SignIn => "You must log in to access this page.",
            Refusal::SignInAgain => "You must re-authenticate to access this page.",
            Refusal::NotAdmin => "Only admins can open that page.",
        }
    }

    pub fn path(self) -> &'static str {
        match self {
            Refusal::SignIn | Refusal::SignInAgain => "/users/log-in",
            Refusal::NotAdmin => "/",
        }
    }
}

/// Whether `user` may have a page asking `access`.
fn check(access: Access, user: &User, authenticated_at: Option<Ts>) -> Result<(), Refusal> {
    if access == Access::Admin && !user.is_admin() {
        return Err(Refusal::NotAdmin);
    }
    let recent =
        authenticated_at.is_some_and(|at| at.0 > Utc::now() - Duration::minutes(SUDO_MINUTES));
    if access != Access::User && !recent {
        return Err(Refusal::SignInAgain);
    }
    Ok(())
}

/// The signed-in user behind a LiveView.
#[derive(Clone, Debug)]
pub struct Viewer {
    pub user: User,
    pub authenticated_at: Option<Ts>,
    pub csrf: String,
    pub ip: Option<String>,
}

impl Viewer {
    pub fn scope(&self) -> Scope {
        Scope::for_user(self.user.clone()).with_ip(self.ip.clone())
    }

    /// The viewer of `session`, if it's still signed in.
    pub async fn load(app: &AppState, session: &WebSession) -> sqlx::Result<Option<Viewer>> {
        let found = app
            .accounts
            .get_user_by_session_digest(session.user_id, &session.token_digest)
            .await?;
        Ok(found.map(|found| Viewer {
            user: found.user,
            authenticated_at: found.authenticated_at,
            csrf: session.csrf.clone(),
            ip: session.ip.clone(),
        }))
    }

    pub fn check(&self, access: Access) -> Result<(), Refusal> {
        check(access, &self.user, self.authenticated_at)
    }
}

fn access_of(path: &str) -> Access {
    if path == "/admin" || path.starts_with("/admin/") {
        Access::Admin
    } else if path == "/users/settings" {
        Access::Recent
    } else {
        Access::User
    }
}

/// [`guard`] for a router that also serves lv's socket and client files, which it leaves be.
pub async fn guard_pages(state: State<AppState>, request: Request, next: Next) -> Response {
    let path = request.uri().path();
    if path.starts_with("/live/") || path.starts_with("/_lv/") {
        return next.run(request).await;
    }
    guard(state, request, next).await
}

/// For the LiveView pages: sends away who may not have them, and writes the cookies.
async fn guard(State(app): State<AppState>, request: Request, next: Next) -> Response {
    let (mut parts, body) = request.into_parts();
    let mut browser = Browser::load(&app.auth, &parts).await;
    let access = access_of(parts.uri.path());

    let allowed = match browser.user() {
        None => Err(Refusal::SignIn),
        Some(user) => check(access, user, browser.authenticated_at()),
    };
    if let Err(refusal) = allowed {
        let session = browser.session_mut();
        session.flash.error = Some(refusal.flash().into());
        if refusal != Refusal::NotAdmin {
            session.user_return_to = parts.uri.path_and_query().map(|p| p.as_str().to_string());
        }
        return browser.respond(redirect(refusal.path()));
    }

    let csrf = browser.csrf_token();
    let flash = browser.take_flash();
    let (Some(user_id), Some(token)) = (browser.user().map(|u| u.id), browser.session_token())
    else {
        return browser.respond(redirect(Refusal::SignIn.path()));
    };
    parts.extensions.insert(WebSession {
        user_id,
        token_digest: token_digest(&token),
        csrf,
        ip: browser.ip.clone(),
        info: flash.info,
        error: flash.error,
    });

    let mut response = next.run(Request::from_parts(parts, body)).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    browser.respond(response)
}
