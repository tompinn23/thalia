//! The pages that are plain HTML forms rather than LiveViews ([`crate::web::ui`]), as askama
//! templates in `templates/`: sign in / sign out (`/users/log-in`, `/users/log-out`), signing
//! up (`/users/register`), changing the password (`/users/update-password`), the OAuth consent
//! page, the device-code page (`/connect`) and first-run setup (`/setup`). They post and then
//! render or redirect, and their forms carry the session's CSRF token in `_csrf_token`.

use askama::Template;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Router, middleware};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::accounts::Accounts;
use crate::accounts::throttle::Guesser;
use crate::device_auth::{Asked, DeviceAuth};
use crate::oauth::DecideError;
use crate::security::{Record, Security};
use crate::setup::Setup;
use crate::state::AppState;
use crate::users::{NewAccount, UserChanges, Users, UsersError};
use crate::web::auth::Browser;
use crate::web::oauth::request_form;

pub fn routes(_state: AppState) -> Router<AppState> {
    Router::new()
        .route("/users/register", get(register_page).post(register))
        .route("/users/update-password", post(update_password))
        .route("/users/log-in", get(login_page).post(log_in))
        .route("/users/log-out", post(log_out).delete(log_out))
        .route("/connect", get(connect_page).post(connect))
        .route("/setup", get(setup_page).post(create_admin))
        .layer(middleware::map_response(secure_browser_headers))
}

// For the pages and the OAuth pages' redirects alike.
pub(crate) async fn secure_browser_headers(mut res: Response) -> Response {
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

/// A 302 to `to`.
pub fn redirect(to: &str) -> Response {
    let mut res = StatusCode::FOUND.into_response();
    if let Ok(v) = HeaderValue::from_str(to) {
        res.headers_mut().insert(header::LOCATION, v);
    }
    res
}

/// The answer to a form without this session's CSRF token.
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
#[template(path = "register.html")]
pub struct Register {
    layout: Layout,
    csrf: String,
    username: String,
    email: String,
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

into_response!(Login, Register, Consent, ErrorPage, Connect, SetupPage);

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

/// A form's fields and the CSRF token it came with.
#[derive(Default, Deserialize)]
struct CsrfForm<T> {
    #[serde(rename = "_csrf_token")]
    csrf_token: Option<String>,
    #[serde(flatten)]
    fields: T,
}

/// The form's fields, if it has the session's CSRF token (in `_csrf_token` or the
/// `x-csrf-token` header).
fn checked_form<T: DeserializeOwned + Default>(
    browser: &Browser,
    uri: &Uri,
    headers: &HeaderMap,
    body: &[u8],
) -> Option<T> {
    let form: CsrfForm<T> = request_form(uri, headers, body);
    let presented = form
        .csrf_token
        .as_deref()
        .or_else(|| headers.get("x-csrf-token").and_then(|v| v.to_str().ok()));
    browser.valid_csrf(presented).then_some(form.fields)
}

#[derive(Default, Deserialize)]
struct NoFields {}

#[derive(Default, Deserialize)]
struct LoginForm {
    #[serde(rename = "user[username]", default)]
    username: String,
    #[serde(rename = "user[password]", default)]
    password: String,
    #[serde(rename = "user[remember_me]")]
    remember_me: Option<String>,
    #[serde(rename = "_action")]
    action: Option<String>,
}

#[derive(Default, Deserialize)]
struct ConnectForm {
    #[serde(rename = "connect[user_code]", default)]
    user_code: String,
    /// "true" or "false" on the answer; absent on the code form.
    approve: Option<String>,
}

#[derive(Default, Deserialize)]
struct SetupForm {
    #[serde(rename = "setup[token]", default)]
    token: String,
    #[serde(rename = "setup[username]", default)]
    username: String,
    #[serde(rename = "setup[password]", default)]
    password: String,
}

// ---- pages ----

#[derive(Default, Deserialize)]
struct RegisterForm {
    #[serde(rename = "user[username]", default)]
    username: String,
    #[serde(rename = "user[password]", default)]
    password: String,
    #[serde(rename = "user[password_confirmation]", default)]
    password_confirmation: String,
    #[serde(rename = "user[email]", default)]
    email: String,
}

#[derive(Default, Deserialize)]
struct PasswordForm {
    #[serde(rename = "user[password]", default)]
    password: String,
    #[serde(rename = "user[password_confirmation]", default)]
    password_confirmation: String,
}

const MISMATCH: &str = "Password confirmation does not match password";

fn register_view(browser: &mut Browser, username: String, email: String) -> Register {
    let (layout, _) = Layout::new(browser, "Register");
    Register {
        layout,
        csrf: browser.csrf_token(),
        username,
        email,
    }
}

async fn register_page(mut browser: Browser) -> Response {
    if browser.user().is_some() {
        return browser.respond(redirect("/users/settings"));
    }
    let page = register_view(&mut browser, String::new(), String::new());
    browser.respond(page)
}

async fn register(
    State(users): State<Users>,
    mut browser: Browser,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(form) = checked_form::<RegisterForm>(&browser, &uri, &headers, &body) else {
        return browser.respond(invalid_csrf());
    };
    let account = NewAccount {
        username: form.username,
        password: form.password,
    };
    let refused = if account.password != form.password_confirmation {
        MISMATCH.to_string()
    } else {
        match users.register(&account, &form.email).await {
            Ok(_) => {
                browser.session_mut().flash.info = Some("Account created. Please log in.".into());
                return browser.respond(redirect("/users/log-in"));
            }
            Err(UsersError::Db(e)) => return browser.respond(server_error(e)),
            Err(e) => e.to_string(),
        }
    };
    browser.session_mut().flash.error = Some(refused);
    let page = register_view(&mut browser, account.username, form.email);
    browser.respond(page)
}

/// From the form on `/users/settings`, which needs a recent sign-in.
async fn update_password(
    State(users): State<Users>,
    mut browser: Browser,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(form) = checked_form::<PasswordForm>(&browser, &uri, &headers, &body) else {
        return browser.respond(invalid_csrf());
    };
    let recent = browser
        .authenticated_at()
        .is_some_and(|at| at.0 > chrono::Utc::now() - chrono::Duration::minutes(10));
    let Some(scope) = browser.scope().filter(|_| recent) else {
        return require_sign_in(browser, None);
    };
    let changes = UserChanges {
        password: Some(form.password.clone()),
        ..Default::default()
    };
    let refused = if form.password != form.password_confirmation {
        MISMATCH.to_string()
    } else {
        match users.update_user(&scope, scope.user.id, &changes).await {
            Ok(user) => {
                // Changing it signed every session out: sign this browser in again.
                browser.session_mut().flash.info = Some("Password updated successfully!".into());
                return match browser.log_in(&user, false).await {
                    Ok(_) => browser.respond(redirect("/users/settings")),
                    Err(e) => browser.respond(server_error(e)),
                };
            }
            Err(UsersError::Db(e)) => return browser.respond(server_error(e)),
            Err(e) => e.to_string(),
        }
    };
    browser.session_mut().flash.error = Some(refused);
    browser.respond(redirect("/users/settings"))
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

async fn log_in(
    State(accounts): State<Accounts>,
    State(security): State<Security>,
    mut browser: Browser,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(form) = checked_form::<LoginForm>(&browser, &uri, &headers, &body) else {
        return browser.respond(invalid_csrf());
    };
    let LoginForm {
        username,
        password,
        remember_me,
        action,
    } = form;
    let remember_me = remember_me.as_deref() == Some("true");
    let info = if action.as_deref() == Some("confirmed") {
        "User confirmed successfully."
    } else {
        "Welcome back!"
    };
    let ip = browser.ip.clone();
    let who = Guesser::new(&username, ip.as_deref());
    if !accounts.throttle.admit(&who) {
        let flash = &mut browser.session_mut().flash;
        flash.error = Some("Too many attempts. Wait a while and try again.".into());
        flash.username = Some(username.chars().take(30).collect());
        return browser.respond(redirect("/users/log-in"));
    }
    let user = match accounts
        .get_user_by_username_and_password(&username, &password)
        .await
    {
        Ok(user) => user,
        Err(e) => return browser.respond(server_error(e)),
    };
    match user {
        Some(user) => {
            accounts.throttle.succeeded(&who);
            security
                .record_or_log(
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
            security
                .record_or_log(
                    "sign_in_failed",
                    Record {
                        username: Some(&short),
                        ip: ip.as_deref(),
                        detail: Some("web".into()),
                        ..Default::default()
                    },
                )
                .await;
            if accounts.throttle.blocked(&who) {
                security
                    .record_or_log(
                        "sign_in_throttled",
                        Record {
                            username: Some(&short),
                            ip: ip.as_deref(),
                            detail: Some("web".into()),
                            ..Default::default()
                        },
                    )
                    .await;
            }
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

async fn log_out(mut browser: Browser, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    if checked_form::<NoFields>(&browser, &uri, &headers, &body).is_none() {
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
    State(device_auth): State<DeviceAuth>,
    mut browser: Browser,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(form) = checked_form::<ConnectForm>(&browser, &uri, &headers, &body) else {
        return browser.respond(invalid_csrf());
    };
    let Some(scope) = browser.scope() else {
        return require_sign_in(browser, None);
    };
    let code = form.user_code.trim().to_string();
    match form.approve {
        None => match device_auth.lookup(&scope.user, &code).await {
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
            match device_auth
                .decide(&scope, authenticated_at, &code, approve)
                .await
            {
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
    setup: &Setup,
    browser: &mut Browser,
    token: String,
    username: String,
) -> Result<SetupPage, sqlx::Error> {
    let open = setup.open().await?;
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
async fn setup_page(State(setup): State<Setup>, mut browser: Browser) -> Response {
    match setup_view(&setup, &mut browser, String::new(), String::new()).await {
        Ok(page) => browser.respond(page),
        Err(e) => browser.respond(server_error(e)),
    }
}

async fn create_admin(
    State(setup): State<Setup>,
    mut browser: Browser,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(form) = checked_form::<SetupForm>(&browser, &uri, &headers, &body) else {
        return browser.respond(invalid_csrf());
    };
    let account = NewAccount {
        username: form.username,
        password: form.password,
    };
    let ip = browser.ip.clone();
    match setup
        .create_admin(&form.token, &account, None, ip.as_deref())
        .await
    {
        Ok(_) => {
            browser.session_mut().flash.info =
                Some("Admin created. Sign in to add your first library.".into());
            browser.respond(redirect("/users/log-in"))
        }
        Err(e) => {
            browser.session_mut().flash.error = Some(e.to_string());
            match setup_view(&setup, &mut browser, form.token, account.username).await {
                Ok(page) => browser.respond(page),
                Err(e) => browser.respond(server_error(e)),
            }
        }
    }
}

#[cfg(test)]
mod tests;
