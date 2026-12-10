//! The few server-rendered pages that remain without the LiveView UI (askama templates in
//! `templates/`): sign in / sign out (`/users/log-in`, `/users/log-out`), the OAuth consent page,
//! the device-code page (`/connect`), first-run setup (`/setup`), and a minimal home page (`/`).
//! Plain HTML forms, no JavaScript. Forms carry the session's CSRF token in `_csrf_token`, as
//! Phoenix's `protect_from_forgery` wants.
//!
//! Where the LiveViews (ThaliaWeb.UserLive.Login, ConnectLive, SetupLive) updated the page in
//! place, these post the form and render or redirect.
//! OWNER: wave-1 auth agent.

use askama::Template;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Router, middleware};

use crate::accounts;
use crate::device_auth::{self, Asked};
use crate::oauth::{DecideError, Params};
use crate::security::{self, Record};
use crate::setup;
use crate::state::AppState;
use crate::web::auth::Browser;
use crate::web::oauth::request_params;

pub fn routes(_state: AppState) -> Router<AppState> {
    Router::new()
        .route("/", get(home))
        .route("/users/log-in", get(login_page).post(log_in))
        .route("/users/log-out", post(log_out).delete(log_out))
        .route("/connect", get(connect_page).post(connect))
        .route("/setup", get(setup_page).post(create_admin))
        .layer(middleware::map_response(secure_browser_headers))
}

// put_secure_browser_headers, for the pages and the OAuth pages' redirects alike.
async fn secure_browser_headers(mut res: Response) -> Response {
    let h = res.headers_mut();
    for (name, value) in [
        ("x-frame-options", "SAMEORIGIN"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "strict-origin-when-cross-origin"),
        ("x-permitted-cross-domain-policies", "none"),
    ] {
        h.entry(name).or_insert(HeaderValue::from_static(value));
    }
    res
}

/// A 302 to `to` (Phoenix's `redirect/2`).
pub fn redirect(to: &str) -> Response {
    let mut res = StatusCode::FOUND.into_response();
    if let Ok(v) = HeaderValue::from_str(to) {
        res.headers_mut().insert(header::LOCATION, v);
    }
    res
}

/// Phoenix answers a bad CSRF token with 403 (Plug.CSRFProtection.InvalidCSRFTokenError).
pub fn invalid_csrf() -> Response {
    (StatusCode::FORBIDDEN, "Invalid CSRF token").into_response()
}

fn render(page: &impl Template) -> Response {
    match page.render() {
        Ok(html) => {
            let mut res = Html(html).into_response();
            res.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            res
        }
        Err(e) => {
            tracing::error!(error = %e, "rendering a page failed");
            (StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong").into_response()
        }
    }
}

/// What every page has: its title and the flash messages.
pub struct Layout {
    pub title: String,
    pub info: Option<String>,
    pub error: Option<String>,
}

impl Layout {
    fn new(browser: &mut Browser, title: impl Into<String>) -> (Layout, Option<String>) {
        let flash = browser.take_flash();
        (
            Layout {
                title: title.into(),
                info: flash.info,
                error: flash.error,
            },
            flash.username,
        )
    }
}

macro_rules! into_response {
    ($($t:ty),*) => {$(
        impl IntoResponse for $t {
            fn into_response(self) -> Response {
                render(&self)
            }
        }
    )*};
}

#[derive(Template)]
#[template(path = "login.html")]
pub struct Login {
    layout: Layout,
    csrf: String,
    username: String,
    reauth: bool,
}

#[derive(Template)]
#[template(path = "home.html")]
pub struct Home {
    layout: Layout,
    csrf: String,
    username: String,
}

/// The OAuth consent page.
#[derive(Template)]
#[template(path = "consent.html")]
pub struct Consent {
    layout: Layout,
    csrf: String,
    client: String,
    username: String,
    returns_to: String,
    grants: Vec<&'static str>,
    params: Vec<(String, String)>,
}

impl Consent {
    pub fn new(
        browser: &mut Browser,
        client: &str,
        username: &str,
        returns_to: String,
        grants: Vec<&'static str>,
        params: Vec<(String, String)>,
    ) -> Consent {
        let (layout, _) = Layout::new(browser, format!("Allow {client}?"));
        Consent {
            layout,
            csrf: browser.csrf_token(),
            client: client.into(),
            username: username.into(),
            returns_to,
            grants,
            params,
        }
    }
}

/// An error page ("Can't sign in").
#[derive(Template)]
#[template(path = "error.html")]
pub struct ErrorPage {
    layout: Layout,
    description: String,
}

impl ErrorPage {
    pub fn new(browser: &mut Browser, title: &str, description: String) -> ErrorPage {
        let (layout, _) = Layout::new(browser, title);
        ErrorPage {
            layout,
            description,
        }
    }
}

#[derive(Template)]
#[template(path = "connect.html")]
pub struct Connect {
    layout: Layout,
    csrf: String,
    username: String,
    user_code: String,
    asked: Option<Asked>,
    /// Allowed (true) or denied (false), once decided.
    outcome: Option<bool>,
}

#[derive(Template)]
#[template(path = "setup.html")]
pub struct SetupPage {
    layout: Layout,
    csrf: String,
    open: bool,
    token: String,
    username: String,
}

into_response!(Login, Home, Consent, ErrorPage, Connect, SetupPage);

// ---- require_authenticated_user ----

/// Sends a signed-out browser to the sign-in page, remembering where it was going (for a GET).
fn require_sign_in(mut browser: Browser, return_to: Option<&Uri>) -> Response {
    let session = browser.session_mut();
    session.flash.error = Some("You must log in to access this page.".into());
    if let Some(uri) = return_to {
        session.user_return_to = Some(
            uri.path_and_query()
                .map_or_else(|| uri.path().to_string(), |p| p.as_str().to_string()),
        );
    }
    browser.respond(redirect("/users/log-in"))
}

/// The form fields, after the CSRF check.
fn checked_form(browser: &Browser, uri: &Uri, headers: &HeaderMap, body: &[u8]) -> Option<Params> {
    let params = request_params(uri, headers, body);
    let presented = params
        .get("_csrf_token")
        .map(String::as_str)
        .or_else(|| headers.get("x-csrf-token").and_then(|v| v.to_str().ok()));
    browser.valid_csrf(presented).then_some(params)
}

// ---- pages ----

async fn home(mut browser: Browser, uri: Uri) -> Response {
    let Some(user) = browser.user().cloned() else {
        return require_sign_in(browser, Some(&uri));
    };
    let (layout, _) = Layout::new(&mut browser, "Home");
    let page = Home {
        layout,
        csrf: browser.csrf_token(),
        username: user.username,
    };
    browser.respond(page)
}

async fn login_page(mut browser: Browser) -> Response {
    let (layout, flashed) = Layout::new(&mut browser, "Sign in");
    let current = browser.user().map(|u| u.username.clone());
    let page = Login {
        layout,
        csrf: browser.csrf_token(),
        reauth: current.is_some(),
        username: flashed.or(current).unwrap_or_default(),
    };
    browser.respond(page)
}

/// UserSessionController.create: username and password.
async fn log_in(
    State(state): State<AppState>,
    mut browser: Browser,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(params) = checked_form(&browser, &uri, &headers, &body) else {
        return browser.respond(invalid_csrf());
    };
    let username = params.get("user[username]").cloned().unwrap_or_default();
    let password = params.get("user[password]").cloned().unwrap_or_default();
    let remember_me = params.get("user[remember_me]").map(String::as_str) == Some("true");
    let info = if params.get("_action").map(String::as_str) == Some("confirmed") {
        "User confirmed successfully."
    } else {
        "Welcome back!"
    };
    let ip = browser.ip.clone();
    let user =
        match accounts::get_user_by_username_and_password(state.db(), &username, &password).await {
            Ok(user) => user,
            Err(e) => return browser.respond(server_error(e)),
        };
    match user {
        Some(user) => {
            security::record_or_log(
                state.db(),
                "sign_in",
                Record {
                    user: Some(&user),
                    ip: ip.as_deref(),
                    detail: Some("web".into()),
                    ..Default::default()
                },
            )
            .await;
            browser.session_mut().flash.info = Some(info.into());
            match browser.log_in(&user, remember_me).await {
                Ok(to) => browser.respond(redirect(&to)),
                Err(e) => browser.respond(server_error(e)),
            }
        }
        None => {
            let short: String = username.chars().take(64).collect();
            security::record_or_log(
                state.db(),
                "sign_in_failed",
                Record {
                    username: Some(&short),
                    ip: ip.as_deref(),
                    detail: Some("web".into()),
                    ..Default::default()
                },
            )
            .await;
            let flash = &mut browser.session_mut().flash;
            flash.error = Some("Invalid username or password".into());
            flash.username = Some(username.chars().take(30).collect());
            browser.respond(redirect("/users/log-in"))
        }
    }
}

fn server_error(e: impl std::fmt::Display) -> Response {
    tracing::error!(error = %e, "a page failed");
    (StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong").into_response()
}

/// UserSessionController.delete.
async fn log_out(mut browser: Browser, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    if checked_form(&browser, &uri, &headers, &body).is_none() {
        return browser.respond(invalid_csrf());
    }
    browser.session_mut().flash.info = Some("Logged out successfully.".into());
    if let Err(e) = browser.log_out().await {
        return browser.respond(server_error(e));
    }
    browser.respond(redirect("/"))
}

fn connect_view(browser: &mut Browser, user_code: String) -> Connect {
    let (layout, _) = Layout::new(browser, "Connect a device");
    Connect {
        layout,
        csrf: browser.csrf_token(),
        username: browser
            .user()
            .map(|u| u.username.clone())
            .unwrap_or_default(),
        user_code,
        asked: None,
        outcome: None,
    }
}

/// `/connect`: type the code a TV shows (or come with `?user_code=`, from its QR code).
async fn connect_page(mut browser: Browser, uri: Uri) -> Response {
    if browser.user().is_none() {
        return require_sign_in(browser, Some(&uri));
    }
    let params = uri
        .query()
        .map(crate::oauth::uri::decode_query)
        .unwrap_or_default();
    let code = params.get("user_code").cloned().unwrap_or_default();
    let page = connect_view(&mut browser, code);
    browser.respond(page)
}

/// The code form (look it up and ask), or the answer (`approve` true or false).
async fn connect(
    State(state): State<AppState>,
    mut browser: Browser,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(params) = checked_form(&browser, &uri, &headers, &body) else {
        return browser.respond(invalid_csrf());
    };
    let Some(scope) = browser.scope() else {
        return require_sign_in(browser, None);
    };
    let code = params
        .get("connect[user_code]")
        .map(|c| c.trim().to_string())
        .unwrap_or_default();
    match params.get("approve") {
        None => match device_auth::lookup(state.db(), &scope, &code).await {
            Ok(Some(asked)) => {
                let mut page = connect_view(&mut browser, code);
                page.asked = Some(asked);
                browser.respond(page)
            }
            Ok(None) => {
                browser.session_mut().flash.error =
                    Some("That code isn't waiting to sign in. Check it and try again.".into());
                let page = connect_view(&mut browser, code);
                browser.respond(page)
            }
            Err(e) => browser.respond(server_error(e)),
        },
        Some(approve) => {
            let approve = approve == "true";
            let authenticated_at = browser.authenticated_at();
            match device_auth::decide(state.db(), &scope, authenticated_at, &code, approve).await {
                Ok(()) => {
                    let mut page = connect_view(&mut browser, String::new());
                    page.outcome = Some(approve);
                    browser.respond(page)
                }
                Err(DecideError::Db(e)) => browser.respond(server_error(e)),
                Err(reason) => {
                    browser.session_mut().flash.error = Some(match reason {
                        DecideError::Disabled => "This account is switched off.".into(),
                        _ => "That code isn't waiting to sign in. Check it and try again.".into(),
                    });
                    let page = connect_view(&mut browser, code);
                    browser.respond(page)
                }
            }
        }
    }
}

async fn setup_view(
    state: &AppState,
    browser: &mut Browser,
    token: String,
    username: String,
) -> Result<SetupPage, sqlx::Error> {
    let open = setup::open(state).await?;
    let (layout, _) = Layout::new(browser, "Set up");
    Ok(SetupPage {
        layout,
        csrf: browser.csrf_token(),
        open,
        token,
        username,
    })
}

/// `/setup`: the first admin, with the one-time token the server printed to its log.
async fn setup_page(State(state): State<AppState>, mut browser: Browser) -> Response {
    match setup_view(&state, &mut browser, String::new(), String::new()).await {
        Ok(page) => browser.respond(page),
        Err(e) => browser.respond(server_error(e)),
    }
}

async fn create_admin(
    State(state): State<AppState>,
    mut browser: Browser,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(params) = checked_form(&browser, &uri, &headers, &body) else {
        return browser.respond(invalid_csrf());
    };
    let field = |name: &str| params.get(&format!("setup[{name}]")).cloned();
    let mut attrs = serde_json::Map::new();
    for name in ["token", "username", "password"] {
        if let Some(v) = field(name) {
            attrs.insert(name.into(), v.into());
        }
    }
    let ip = browser.ip.clone();
    match setup::create_admin(&state, &attrs, ip.as_deref()).await {
        Ok(_) => {
            browser.session_mut().flash.info =
                Some("Admin created. Sign in to add your first library.".into());
            browser.respond(redirect("/users/log-in"))
        }
        Err(e) => {
            browser.session_mut().flash.error = Some(e.message());
            let token = field("token").unwrap_or_default();
            let username = field("username").unwrap_or_default();
            match setup_view(&state, &mut browser, token, username).await {
                Ok(page) => browser.respond(page),
                Err(e) => browser.respond(server_error(e)),
            }
        }
    }
}

#[cfg(test)]
mod tests;
