//! Authentication for `/api/v1` and `/oauth/userinfo` (ThaliaWeb.API.Auth), and the browser's
//! session (ThaliaWeb.UserAuth).
//!
//! [`api_pipeline`] runs on every `/api/v1` request: it works out the caller from a bearer token,
//! a media token (`?t=`) or the browser's session cookie, refuses requests with no user (401) or
//! a cross-site cookie request (403), and puts the [`Scope`] in the request's extensions.
//! Handlers take it with the [`Auth`] extractor.
//!
//! A bearer token wins over the cookie when both are sent, and a bad one is refused rather than
//! falling back to the cookie. Cookie requests must come from Thalia's own pages.
//!
//! The browser side is [`Browser`]: a signed session cookie (our own format, keyed from
//! `secret_key_base`; Phoenix's cookies aren't read) holding the `users_tokens` session token,
//! valid 14 days and reissued after 7, plus the remember-me cookie, the page to go back to after
//! signing in, flash messages and the CSRF token of the server-rendered forms.
//!
//! OWNER: wave-1 auth agent.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, FromRequestParts, OriginalUri, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::{Cookie, Key, SameSite, SignedCookieJar};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Utc;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha512;

use crate::accounts::secret::{b64url, b64url_decode, random_token, secure_compare};
use crate::accounts::{self, SessionUser};
use crate::db::Ts;
use crate::db::models::User;
use crate::error::ApiError;
use crate::scope::Scope;
use crate::state::AppState;
use crate::{media_tokens, oauth};

/// The caller of an `/api/v1` handler: always a signed-in, enabled user.
#[derive(Clone, Debug)]
pub struct Auth(pub Scope);

impl<S: Send + Sync> FromRequestParts<S> for Auth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, ApiError> {
        parts
            .extensions
            .get::<Scope>()
            .cloned()
            .map(Auth)
            .ok_or_else(ApiError::unauthorized)
    }
}

impl std::ops::Deref for Auth {
    type Target = Scope;
    fn deref(&self) -> &Scope {
        &self.0
    }
}

/// The media token the request came with, if any: playlists put it on the URLs they list.
#[derive(Clone, Debug)]
pub struct MediaToken(pub String);

/// Tests (in-crate only): `x-test-user-id: <id>` signs that user in with their role's scopes.
#[cfg(test)]
pub const TEST_USER_HEADER: &str = "x-test-user-id";

/// The client's address (`conn.remote_ip`), as text, when the server was started with it.
pub fn client_ip(parts: &Parts) -> Option<String> {
    parts
        .extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip().to_string())
}

/// The path as the client sent it, before `nest` took the prefix off.
fn request_path(parts: &Parts) -> String {
    parts
        .extensions
        .get::<OriginalUri>()
        .map_or_else(|| parts.uri.path().to_string(), |u| u.0.path().to_string())
}

/// `Authorization: Bearer <token>`; the scheme is case-insensitive (RFC 9110 §11.1).
fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, rest) = value.split_once(|c: char| c.is_ascii_whitespace())?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = rest.trim();
    (!token.is_empty() && !token.contains(char::is_whitespace)).then(|| token.to_string())
}

/// The last `t=` of the query string.
fn media_token_param(parts: &Parts) -> Option<String> {
    let query = parts.uri.query()?;
    oauth::uri::decode_query(query).remove("t")
}

enum Bearer {
    /// No bearer or media token: the cookie decides.
    None,
    Valid(Box<Scope>, Option<String>),
    /// A token that didn't check out: refused, and the 401 says so.
    Invalid,
}

/// ThaliaWeb.API.Auth.fetch_bearer_scope: an access token, or a media token for GET and HEAD of
/// the one session, file or artwork it was issued for (with its grant's scope).
async fn fetch_bearer_scope(state: &AppState, parts: &Parts, ip: Option<String>) -> Bearer {
    if let Some(token) = bearer_token(&parts.headers) {
        return match oauth::verify_access_token(state, &token).await {
            Some(t) => Bearer::Valid(
                Box::new(Scope::for_token(t.user, t.scopes, t.client_id).with_ip(ip)),
                None,
            ),
            None => Bearer::Invalid,
        };
    }
    let Some(token) = media_token_param(parts) else {
        return Bearer::None;
    };
    let grant = media_tokens::grant_for_path(&request_path(parts));
    let readable = parts.method == Method::GET || parts.method == Method::HEAD;
    match grant {
        Some(grant) if readable => {
            match media_tokens::authenticate(
                state.db(),
                &state.config.secret_key_base,
                &token,
                &grant,
            )
            .await
            {
                Ok(user) => Bearer::Valid(
                    Box::new(
                        Scope::for_token(user, vec![grant.scope().to_string()], None).with_ip(ip),
                    ),
                    Some(token),
                ),
                Err(_) => Bearer::Invalid,
            }
        }
        _ => Bearer::Invalid,
    }
}

// RFC 6750 §3: say how to authenticate, and why a token was refused.
fn www_authenticate(bearer_error: bool) -> &'static str {
    if bearer_error {
        r#"Bearer realm="calliope", error="invalid_token""#
    } else {
        r#"Bearer realm="calliope""#
    }
}

/// The `/api/v1` pipeline: the cookie's user, then a bearer or media token over it, then
/// `require_api_user` (401) and `require_same_origin_cookie` (403).
pub async fn api_pipeline(State(state): State<AppState>, req: Request, next: Next) -> Response {
    #[cfg(test)]
    let req = {
        let mut req = req;
        let id = req
            .headers()
            .get(TEST_USER_HEADER)
            .and_then(|v| v.to_str().ok()?.parse::<i64>().ok());
        let user = match id {
            Some(id) => sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = ?")
                .bind(id)
                .fetch_optional(state.db())
                .await
                .ok()
                .flatten(),
            None => None,
        };
        if let Some(user) = user {
            req.extensions_mut().insert(Scope::for_user(user));
            return next.run(req).await;
        }
        req
    };

    let (mut parts, body) = req.into_parts();
    let ip = client_ip(&parts);
    let browser = Browser::load(&state, &parts).await;
    let mut scope = browser.scope();
    let mut bearer_error = false;
    let mut media_token = None;
    match fetch_bearer_scope(&state, &parts, ip).await {
        Bearer::None => {}
        Bearer::Valid(s, token) => {
            scope = Some(*s);
            media_token = token;
        }
        Bearer::Invalid => {
            scope = None;
            bearer_error = true;
        }
    }

    // require_api_user
    let scope = match scope {
        Some(s) if !s.user.disabled => s,
        _ => {
            let res = ApiError::unauthorized()
                .with_header(header::WWW_AUTHENTICATE, www_authenticate(bearer_error))
                .into_response();
            return browser.respond(res);
        }
    };

    // require_same_origin_cookie: calliope's CSRF defence for a browser signed in by its
    // cookie, which goes along with requests other sites start. 403 when the browser says
    // another site started it, or when anything but GET/HEAD/OPTIONS lacks `X-CSRF: 1`, a
    // header only same-origin scripts can add. A token never rides along like that.
    if scope.scopes.is_none() {
        let only = |name: &str, value: &str| {
            let values: Vec<&HeaderValue> = parts.headers.get_all(name).iter().collect();
            values.len() == 1 && values[0] == value
        };
        let cross_site = only("sec-fetch-site", "cross-site");
        let safe = matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS);
        if cross_site || !(safe || only("x-csrf", "1")) {
            let title = if safe {
                "Cookie sign-in needs a same-origin request".to_string()
            } else {
                "Cookie sign-in needs a same-origin request with an X-CSRF: 1 header".to_string()
            };
            let res = ApiError::new(StatusCode::FORBIDDEN, title).into_response();
            return browser.respond(res);
        }
    }

    parts.extensions.insert(scope);
    if let Some(token) = media_token {
        parts.extensions.insert(MediaToken(token));
    }
    let res = next.run(Request::from_parts(parts, body)).await;
    browser.respond(res)
}

/// The `/oauth/userinfo` pipeline: an access token, never the cookie. A 401 in the `OAuthError`
/// shape without one.
pub async fn bearer_pipeline(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let (mut parts, body) = req.into_parts();
    let ip = client_ip(&parts);
    let (scope, bearer_error) = match fetch_bearer_scope(&state, &parts, ip).await {
        Bearer::Valid(s, _) => (Some(*s), false),
        Bearer::Invalid => (None, true),
        Bearer::None => (None, false),
    };
    match scope {
        Some(scope) if scope.scopes.is_some() => {
            parts.extensions.insert(scope);
            next.run(Request::from_parts(parts, body)).await
        }
        _ => (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, www_authenticate(bearer_error))],
            axum::Json(serde_json::json!({
                "error": "invalid_token",
                "error_description": "An access token is required"
            })),
        )
            .into_response(),
    }
}

// ---- the browser's session (ThaliaWeb.UserAuth) ----

/// The session cookie (Phoenix's name; our own signed format).
pub const SESSION_COOKIE: &str = "_thalia_key";
pub const REMEMBER_ME_COOKIE: &str = "_thalia_web_user_remember_me";
/// The remember-me cookie lasts as long as a session token (14 days).
const MAX_COOKIE_AGE_DAYS: i64 = 14;
/// How old the session token should be before a new one is issued: a request with an older one
/// gets a new token, and the cookies are updated.
const SESSION_REISSUE_AGE_DAYS: i64 = 7;

/// What the session cookie holds.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Session {
    /// The `users_tokens` session token, base64url.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_token: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub user_remember_me: bool,
    /// Where to go after signing in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_return_to: Option<String>,
    /// For `prompt=login`: the password must be typed after this (unix seconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth_login_after: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub csrf_token: Option<String>,
    #[serde(default)]
    pub flash: Flash,
}

/// Messages for the next page shown.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Flash {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The username of a failed sign-in, to fill in again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
}

/// The key cookies are signed with: HMAC-SHA512 of a fixed label keyed by `secret_key_base`.
pub fn cookie_key(secret_key_base: &str) -> Key {
    let mut mac = <Hmac<Sha512> as KeyInit>::new_from_slice(secret_key_base.as_bytes())
        .expect("any key length");
    mac.update(b"thalia session cookie");
    Key::from(&mac.finalize().into_bytes())
}

/// The browser's session and who it's signed in as (`fetch_session` and
/// `fetch_current_scope_for_user`). Take it as an extractor; answer with [`Browser::respond`]
/// so the cookies get written.
pub struct Browser {
    state: AppState,
    jar: SignedCookieJar,
    pub session: Session,
    /// Who's signed in, and when they typed their password.
    pub current: Option<SessionUser>,
    pub ip: Option<String>,
    changed: bool,
}

impl FromRequestParts<AppState> for Browser {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        Ok(Browser::load(state, parts).await)
    }
}

impl Browser {
    /// Reads the cookies, and the user from the session token (or the remember-me cookie),
    /// reissuing the token when it's older than 7 days.
    pub async fn load(state: &AppState, parts: &Parts) -> Browser {
        let jar = SignedCookieJar::from_headers(
            &parts.headers,
            cookie_key(&state.config.secret_key_base),
        );
        let session = jar
            .get(SESSION_COOKIE)
            .and_then(|c| URL_SAFE_NO_PAD.decode(c.value()).ok())
            .and_then(|json| serde_json::from_slice::<Session>(&json).ok())
            .unwrap_or_default();
        let mut browser = Browser {
            state: state.clone(),
            jar,
            session,
            current: None,
            ip: client_ip(parts),
            changed: false,
        };
        browser.fetch_current_user().await;
        browser
    }

    async fn fetch_current_user(&mut self) {
        // ensure_user_token: the session's, else the remember-me cookie's.
        let token = match &self.session.user_token {
            Some(t) => Some(t.clone()),
            None => match self.jar.get(REMEMBER_ME_COOKIE) {
                Some(c) => {
                    let token = c.value().to_string();
                    self.session.user_token = Some(token.clone());
                    self.session.user_remember_me = true;
                    self.changed = true;
                    Some(token)
                }
                None => None,
            },
        };
        let Some(raw) = token.as_deref().and_then(b64url_decode) else {
            return;
        };
        let found = match accounts::get_user_by_session_token(self.state.db(), &raw).await {
            Ok(found) => found,
            Err(e) => {
                tracing::error!(error = %e, "reading the session failed");
                None
            }
        };
        let Some(found) = found else {
            return;
        };
        let age = (Utc::now() - found.token_inserted_at.0).num_days();
        let user = found.user.clone();
        let authenticated_at = found.authenticated_at;
        self.current = Some(found);
        if age >= SESSION_REISSUE_AGE_DAYS
            && let Err(e) = self
                .create_or_extend_session(&user, authenticated_at, false)
                .await
        {
            tracing::error!(error = %e, "reissuing the session token failed");
        }
    }

    /// The signed-in user's scope (whatever their role allows), with the client's address.
    pub fn scope(&self) -> Option<Scope> {
        self.current
            .as_ref()
            .map(|c| Scope::for_user(c.user.clone()).with_ip(self.ip.clone()))
    }

    pub fn user(&self) -> Option<&User> {
        self.current.as_ref().map(|c| &c.user)
    }

    pub fn authenticated_at(&self) -> Option<Ts> {
        self.current.as_ref().and_then(|c| c.authenticated_at)
    }

    /// Changes the session (it's written with the response).
    pub fn session_mut(&mut self) -> &mut Session {
        self.changed = true;
        &mut self.session
    }

    /// The flash messages, once: they're gone from the session after this.
    pub fn take_flash(&mut self) -> Flash {
        if self.session.flash != Flash::default() {
            self.changed = true;
        }
        std::mem::take(&mut self.session.flash)
    }

    /// The CSRF token for this session's forms, made the first time it's asked for.
    pub fn csrf_token(&mut self) -> String {
        if let Some(t) = &self.session.csrf_token {
            return t.clone();
        }
        let token = random_token(24);
        self.session_mut().csrf_token = Some(token.clone());
        token
    }

    /// Whether a form's `_csrf_token` is this session's.
    pub fn valid_csrf(&self, presented: Option<&str>) -> bool {
        match (&self.session.csrf_token, presented) {
            (Some(ours), Some(theirs)) => secure_compare(ours, theirs),
            _ => false,
        }
    }

    /// Signs `user` in: a new session token (in a fresh session unless it's the same user
    /// signing in again), and the remember-me cookie if asked for now or before. Returns where
    /// to go: the page that sent them here, or `/`.
    pub async fn log_in(&mut self, user: &User, remember_me: bool) -> sqlx::Result<String> {
        let return_to = self.session.user_return_to.take();
        self.create_or_extend_session(user, None, remember_me)
            .await?;
        self.session.user_return_to = None;
        Ok(return_to.unwrap_or_else(|| "/".to_string()))
    }

    // Creates a session token and stores it in the session and, when remembering, the
    // remember-me cookie. On a new sign-in (not the same user) the session is cleared first,
    // against fixation.
    async fn create_or_extend_session(
        &mut self,
        user: &User,
        authenticated_at: Option<Ts>,
        remember_me: bool,
    ) -> sqlx::Result<()> {
        let token =
            accounts::generate_user_session_token(self.state.db(), user.id, authenticated_at)
                .await?;
        let token = b64url(token);
        let remembered = self.session.user_remember_me;
        let same_user = self.user().is_some_and(|u| u.id == user.id);
        if !same_user {
            self.renew_session();
        }
        let session = self.session_mut();
        session.user_token = Some(token.clone());
        if remember_me || remembered {
            session.user_remember_me = true;
            self.write_remember_me_cookie(&token);
        }
        Ok(())
    }

    // Erases the whole session (except the flash for the next page), against fixation.
    fn renew_session(&mut self) {
        let flash = std::mem::take(&mut self.session.flash);
        self.session = Session {
            flash,
            ..Default::default()
        };
        self.changed = true;
    }

    fn write_remember_me_cookie(&mut self, token: &str) {
        // Built from text: the cookie crate's Duration type isn't a dependency of ours.
        let cookie = Cookie::parse(format!(
            "{REMEMBER_ME_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}",
            MAX_COOKIE_AGE_DAYS * 86_400
        ))
        .expect("a well-formed cookie")
        .into_owned();
        self.jar = self.jar.clone().add(cookie);
    }

    /// Signs out: deletes the session token, clears the session and the remember-me cookie.
    pub async fn log_out(&mut self) -> sqlx::Result<()> {
        if let Some(raw) = self.session.user_token.as_deref().and_then(b64url_decode) {
            accounts::delete_user_session_token(self.state.db(), &raw).await?;
        }
        self.renew_session();
        self.current = None;
        let removal = Cookie::build((REMEMBER_ME_COOKIE, "")).path("/").build();
        self.jar = self.jar.clone().remove(removal);
        Ok(())
    }

    /// The response, with the session cookie written if the session changed.
    pub fn respond(self, res: impl IntoResponse) -> Response {
        let mut jar = self.jar;
        if self.changed {
            let json = serde_json::to_vec(&self.session).unwrap_or_default();
            let cookie = Cookie::build((SESSION_COOKIE, URL_SAFE_NO_PAD.encode(json)))
                .path("/")
                .http_only(true)
                .same_site(SameSite::Lax)
                .build();
            jar = jar.add(cookie);
        }
        (jar, res).into_response()
    }
}

#[cfg(test)]
pub mod test_support {
    //! A cookie-keeping client for tests that go through the browser pages and the OAuth
    //! endpoints, signed in for real (no test header).

    use std::collections::BTreeMap;
    use std::net::SocketAddr;

    use axum::body::Body;
    use axum::extract::ConnectInfo;
    use axum::http::{Method, Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use crate::db::models::User;
    use crate::state::AppState;
    use crate::testing::TestResponse;

    pub const PASSWORD: &str = "hello world!";

    /// A user with a password (PASSWORD), as `user_fixture` makes them.
    pub async fn user_fixture(state: &AppState, username: &str, role: &str) -> User {
        let mut attrs = serde_json::Map::new();
        attrs.insert("username".into(), username.into());
        attrs.insert("password".into(), PASSWORD.into());
        let user = crate::accounts::register_user(state.db(), &attrs)
            .await
            .unwrap();
        sqlx::query_as::<_, User>("UPDATE users SET role = ? WHERE id = ? RETURNING *")
            .bind(role)
            .bind(user.id)
            .fetch_one(state.db())
            .await
            .unwrap()
    }

    /// A browser: keeps the cookies it's given, sends them back, comes from 127.0.0.1.
    #[derive(Clone, Default)]
    pub struct Client {
        pub cookies: BTreeMap<String, String>,
        pub headers: Vec<(String, String)>,
    }

    impl Client {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn header(mut self, name: &str, value: &str) -> Self {
            self.headers.push((name.into(), value.into()));
            self
        }

        pub async fn send(
            &mut self,
            state: &AppState,
            method: Method,
            path: &str,
            content_type: Option<&str>,
            body: Option<String>,
        ) -> TestResponse {
            let mut req = Request::builder().method(method).uri(path);
            if !self.cookies.is_empty() {
                let cookie = self
                    .cookies
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("; ");
                req = req.header("cookie", cookie);
            }
            for (k, v) in &self.headers {
                req = req.header(k.as_str(), v.as_str());
            }
            if let Some(ct) = content_type {
                req = req.header("content-type", ct);
            }
            let mut req = req.body(body.map(Body::from).unwrap_or_default()).unwrap();
            let addr: SocketAddr = "127.0.0.1:50000".parse().unwrap();
            req.extensions_mut().insert(ConnectInfo(addr));
            let res = crate::web::router(state.clone())
                .oneshot(req)
                .await
                .unwrap();
            let status = res.status();
            let headers = res.headers().clone();
            for set in headers.get_all("set-cookie") {
                let set = set.to_str().unwrap();
                let pair = set.split(';').next().unwrap();
                let (name, value) = pair.split_once('=').unwrap();
                let removed = value.is_empty() || set.contains("Max-Age=0");
                if removed {
                    self.cookies.remove(name);
                } else {
                    self.cookies.insert(name.into(), value.into());
                }
            }
            let body = res.into_body().collect().await.unwrap().to_bytes();
            TestResponse {
                status,
                headers,
                body,
            }
        }

        pub async fn get(&mut self, state: &AppState, path: &str) -> TestResponse {
            self.send(state, Method::GET, path, None, None).await
        }

        /// A form POST (or other method), www-form encoded.
        pub async fn form(
            &mut self,
            state: &AppState,
            method: Method,
            path: &str,
            fields: &[(&str, &str)],
        ) -> TestResponse {
            let body = fields
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{}={}",
                        crate::oauth::uri::encode_www_form(k),
                        crate::oauth::uri::encode_www_form(v)
                    )
                })
                .collect::<Vec<_>>()
                .join("&");
            self.send(
                state,
                method,
                path,
                Some("application/x-www-form-urlencoded"),
                Some(body),
            )
            .await
        }

        pub async fn json(
            &mut self,
            state: &AppState,
            method: Method,
            path: &str,
            body: serde_json::Value,
        ) -> TestResponse {
            self.send(
                state,
                method,
                path,
                Some("application/json"),
                Some(body.to_string()),
            )
            .await
        }

        /// The CSRF token of the session (from a page's hidden field).
        pub async fn csrf(&mut self, state: &AppState) -> String {
            let page = self.get(state, "/users/log-in").await;
            let html = String::from_utf8_lossy(&page.body).to_string();
            let marker = "name=\"_csrf_token\" value=\"";
            let start = html.find(marker).expect("a CSRF field") + marker.len();
            html[start..start + html[start..].find('"').unwrap()].to_string()
        }

        /// Signs in through the sign-in form.
        pub async fn log_in(&mut self, state: &AppState, user: &User) {
            let csrf = self.csrf(state).await;
            let res = self
                .form(
                    state,
                    Method::POST,
                    "/users/log-in",
                    &[
                        ("_csrf_token", &csrf),
                        ("user[username]", &user.username),
                        ("user[password]", PASSWORD),
                    ],
                )
                .await;
            assert_eq!(res.status, 302, "{:?}", String::from_utf8_lossy(&res.body));
        }
    }

    pub fn location(res: &TestResponse) -> String {
        res.headers
            .get("location")
            .expect("a redirect")
            .to_str()
            .unwrap()
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use crate::testing;
    use axum::http::Method;
    use serde_json::json;

    #[tokio::test]
    async fn signed_out_api_requests_are_401s() {
        let t = testing::app().await;
        let res = testing::request(&t.state, Method::GET, "/api/v1/me", None, None).await;
        assert_eq!(res.status, StatusCode::UNAUTHORIZED);
        // Key order is serde_json's (sorted), which is also what Jason gives for this map.
        assert_eq!(
            res.json(),
            json!({"status": 401, "title": "Not signed in", "details": {}})
        );
        assert_eq!(
            res.headers["www-authenticate"],
            r#"Bearer realm="calliope""#
        );
    }

    #[tokio::test]
    async fn a_bad_bearer_token_is_a_401_that_says_so() {
        let t = testing::app().await;
        let mut c = Client::new().header("authorization", "Bearer nonsense");
        let res = c.get(&t.state, "/api/v1/me").await;
        assert_eq!(res.status, StatusCode::UNAUTHORIZED);
        assert_eq!(
            res.headers["www-authenticate"],
            r#"Bearer realm="calliope", error="invalid_token""#
        );
        // And it doesn't fall back to the cookie.
        let user = user_fixture(&t.state, "alice", "user").await;
        let mut c = Client::new();
        c.log_in(&t.state, &user).await;
        let mut c = c.header("authorization", "Bearer nonsense");
        assert_eq!(c.get(&t.state, "/api/v1/me").await.status, 401);
    }

    #[tokio::test]
    async fn the_cookie_signs_api_requests_in_from_the_same_origin() {
        let t = testing::app().await;
        let user = user_fixture(&t.state, "alice", "user").await;
        let mut c = Client::new();
        c.log_in(&t.state, &user).await;
        let me = c.get(&t.state, "/api/v1/me").await;
        assert_eq!(me.status, 200);
        assert_eq!(me.json()["username"], "alice");

        let mut cross = c.clone().header("sec-fetch-site", "cross-site");
        let res = cross.get(&t.state, "/api/v1/me").await;
        assert_eq!(res.status, 403);
        assert_eq!(
            res.json()["title"],
            "Cookie sign-in needs a same-origin request"
        );

        let res = c
            .json(&t.state, Method::POST, "/api/v1/me/sign-out", json!({}))
            .await;
        assert_eq!(res.status, 403);
        assert_eq!(
            res.json()["title"],
            "Cookie sign-in needs a same-origin request with an X-CSRF: 1 header"
        );
        let mut csrf = c.clone().header("x-csrf", "1");
        let res = csrf
            .json(&t.state, Method::POST, "/api/v1/me/sign-out", json!({}))
            .await;
        assert_eq!(res.status, 204);
        // Signed out everywhere, this browser too.
        assert_eq!(c.get(&t.state, "/api/v1/me").await.status, 401);
    }

    #[tokio::test]
    async fn a_disabled_account_is_not_signed_in() {
        let t = testing::app().await;
        let user = user_fixture(&t.state, "alice", "user").await;
        let mut c = Client::new();
        c.log_in(&t.state, &user).await;
        sqlx::query("UPDATE users SET disabled = 1")
            .execute(t.state.db())
            .await
            .unwrap();
        assert_eq!(c.get(&t.state, "/api/v1/me").await.status, 401);
    }

    #[tokio::test]
    async fn remember_me_signs_in_without_the_session() {
        let t = testing::app().await;
        let user = user_fixture(&t.state, "alice", "user").await;
        let mut c = Client::new();
        let csrf = c.csrf(&t.state).await;
        c.form(
            &t.state,
            Method::POST,
            "/users/log-in",
            &[
                ("_csrf_token", &csrf),
                ("user[username]", "alice"),
                ("user[password]", PASSWORD),
                ("user[remember_me]", "true"),
            ],
        )
        .await;
        assert!(c.cookies.contains_key(REMEMBER_ME_COOKIE));
        c.cookies.remove(SESSION_COOKIE);
        let me = c.get(&t.state, "/api/v1/me").await;
        assert_eq!(me.status, 200);
        assert_eq!(me.json()["id"], user.id);
        // The remembered token went back into a session.
        assert!(c.cookies.contains_key(SESSION_COOKIE));
    }

    #[tokio::test]
    async fn reissues_a_token_after_a_few_days() {
        let t = testing::app().await;
        let _user = user_fixture(&t.state, "alice", "user").await;
        let mut c = Client::new();
        let csrf = c.csrf(&t.state).await;
        c.form(
            &t.state,
            Method::POST,
            "/users/log-in",
            &[
                ("_csrf_token", &csrf),
                ("user[username]", "alice"),
                ("user[password]", PASSWORD),
                ("user[remember_me]", "true"),
            ],
        )
        .await;
        let remembered = c.cookies[REMEMBER_ME_COOKIE].clone();
        let ten_days_ago = Ts::from(Utc::now() - chrono::Duration::days(10));
        sqlx::query("UPDATE users_tokens SET inserted_at = ?, authenticated_at = ?")
            .bind(ten_days_ago)
            .bind(ten_days_ago)
            .execute(t.state.db())
            .await
            .unwrap();
        let res = c.get(&t.state, "/api/v1/me").await;
        assert_eq!(res.status, 200);
        let set: Vec<_> = res.headers.get_all("set-cookie").iter().collect();
        let remember = set
            .iter()
            .find(|v| v.to_str().unwrap().starts_with(REMEMBER_ME_COOKIE))
            .expect("a new remember-me cookie");
        assert!(remember.to_str().unwrap().contains("Max-Age=1209600"));
        assert_ne!(c.cookies[REMEMBER_ME_COOKIE], remembered);
        // Two tokens now; the new one keeps the old authenticated_at.
        let rows: Vec<(Ts,)> = sqlx::query_as("SELECT authenticated_at FROM users_tokens")
            .fetch_all(t.state.db())
            .await
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|(at,)| *at == ten_days_ago));
    }

    #[test]
    fn bearer_tokens_are_read_case_insensitively() {
        let mut h = HeaderMap::new();
        h.insert(header::AUTHORIZATION, "bEaReR  abc ".parse().unwrap());
        assert_eq!(bearer_token(&h).as_deref(), Some("abc"));
        h.insert(header::AUTHORIZATION, "Basic abc".parse().unwrap());
        assert_eq!(bearer_token(&h), None);
        h.insert(header::AUTHORIZATION, "Bearer a b".parse().unwrap());
        assert_eq!(bearer_token(&h), None);
    }
}
