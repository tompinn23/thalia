//! The browser half of OAuth (ThaliaWeb.OAuth.AuthorizeController): `/oauth/authorize` and
//! `/oauth/device`.
//!
//! These read the session cookie but don't require signing in: `/oauth/authorize` decides
//! itself what to do when nobody is signed in (`prompt=none` must go back to the app with
//! `login_required`, not to the sign-in page). Signing in reuses the sign-in page: the request's
//! URL is saved as the page to return to.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use chrono::Utc;

use crate::oauth::{self, AuthorizeError, AuthorizeRequest, Params, uri};
use crate::state::AppState;
use crate::web::auth::Browser;
use crate::web::pages::{self, Consent, ErrorPage, redirect};

#[derive(PartialEq, Eq)]
enum Decision {
    Ask,
    Allowed,
    Denied,
}

pub async fn authorize(State(state): State<AppState>, browser: Browser, uri: Uri) -> Response {
    let params = uri.query().map(uri::decode_query).unwrap_or_default();
    handle(&state, browser, params, Decision::Ask).await
}

/// The consent page's answer. Its hidden fields repeat the original request, which is checked
/// again from scratch: nothing in the form is trusted. The CSRF check means only thalia's own
/// page can send it.
pub async fn consent(
    State(state): State<AppState>,
    browser: Browser,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let mut params = super::request_params(&uri, &headers, &body);
    if !browser.valid_csrf(params.get("_csrf_token").map(String::as_str)) {
        return browser.respond(pages::invalid_csrf());
    }
    let decision = if params.get("decision").map(String::as_str) == Some("allow") {
        Decision::Allowed
    } else {
        Decision::Denied
    };
    params.remove("decision");
    params.remove("_csrf_token");
    handle(&state, browser, params, decision).await
}

async fn handle(
    state: &AppState,
    browser: Browser,
    params: Params,
    decision: Decision,
) -> Response {
    match oauth::check_authorize_request(state.db(), &params).await {
        Ok(request) => continue_with(state, browser, request, params, decision).await,
        Err(AuthorizeError::Page(description)) => {
            let mut browser = browser;
            let page = ErrorPage::new(&mut browser, "Can't sign in", description);
            browser.respond((StatusCode::BAD_REQUEST, page))
        }
        Err(AuthorizeError::Redirect {
            redirect_uri,
            error,
            state: client_state,
        }) => {
            let mut answer = vec![
                ("error", Some(error.error)),
                ("error_description", Some(error.description)),
                ("state", client_state),
            ];
            let res = back_to_client(state, &redirect_uri, &mut answer);
            browser.respond(res)
        }
    }
}

async fn continue_with(
    state: &AppState,
    mut browser: Browser,
    request: AuthorizeRequest,
    mut params: Params,
    decision: Decision,
) -> Response {
    let user = browser.user().cloned();
    let authenticated_at = browser.authenticated_at();
    let login_after = browser.session.oauth_login_after;
    let login_needed = oauth::login_needed(
        user.as_ref().map(|u| (u, authenticated_at)),
        &request,
        login_after,
    );
    let ask = decision == Decision::Ask && oauth::consent_needed(&request);
    let prompt = request.prompt.as_deref();

    // Ask for the password even if signed in: remember "after now", and come back without
    // prompt=login so this doesn't loop.
    if prompt == Some("login") {
        browser.session_mut().oauth_login_after = Some(Utc::now().timestamp());
        params.remove("prompt");
        return to_login(browser, &params);
    }
    if login_needed && prompt == Some("none") {
        return error_to_client(state, browser, &request, "login_required", "Not signed in");
    }
    let Some(user) = user.filter(|_| !login_needed) else {
        return to_login(browser, &params);
    };
    if ask && prompt == Some("none") {
        return error_to_client(
            state,
            browser,
            &request,
            "consent_required",
            "The user hasn't allowed this app",
        );
    }
    if ask {
        // Hidden fields: the request again, minus prompt=consent so the answer isn't taken for
        // another question.
        params.remove("prompt");
        let page = Consent::new(
            &mut browser,
            &request.client.name,
            &user.username,
            returns_to(&request.redirect_uri),
            oauth::describe_scopes(&request.scopes, &user),
            params.into_iter().collect(),
        );
        return browser.respond(page);
    }
    if decision == Decision::Denied {
        return error_to_client(
            state,
            browser,
            &request,
            "access_denied",
            "The user didn't allow this app",
        );
    }
    if browser.session.oauth_login_after.is_some() {
        browser.session_mut().oauth_login_after = None;
    }
    match oauth::issue_code(state.db(), &request, &user, authenticated_at).await {
        Ok(code) => {
            let mut answer = vec![("code", Some(code)), ("state", request.state.clone())];
            let res = back_to_client(state, &request.redirect_uri, &mut answer);
            browser.respond(res)
        }
        Err(e) => error_to_client(state, browser, &request, &e.error, &e.description),
    }
}

fn error_to_client(
    state: &AppState,
    browser: Browser,
    request: &AuthorizeRequest,
    error: &str,
    description: &str,
) -> Response {
    let mut answer = vec![
        ("error", Some(error.to_string())),
        ("error_description", Some(description.to_string())),
        ("state", request.state.clone()),
    ];
    let res = back_to_client(state, &request.redirect_uri, &mut answer);
    browser.respond(res)
}

// Shown on the consent page, so someone can spot an app returning somewhere odd: the host, or
// an app's own scheme.
fn returns_to(redirect_uri: &str) -> String {
    match uri::Uri::new(redirect_uri) {
        Some(u) => match u.host.filter(|h| !h.is_empty()) {
            Some(host) => host,
            None => format!("{}:", u.scheme.unwrap_or_default()),
        },
        None => redirect_uri.to_string(),
    }
}

fn to_login(mut browser: Browser, params: &Params) -> Response {
    let mut path = "/oauth/authorize".to_string();
    if !params.is_empty() {
        path.push('?');
        path.push_str(&uri::encode_query(params));
    }
    browser.session_mut().user_return_to = Some(path);
    browser.respond(redirect("/users/log-in"))
}

/// Adds the answer to the redirect URI's own query (it may have one), plus `iss` (RFC 9207) so
/// the app can tell which server answered.
fn back_to_client(
    state: &AppState,
    redirect_uri: &str,
    answer: &mut Vec<(&str, Option<String>)>,
) -> Response {
    let (rest, fragment) = match redirect_uri.split_once('#') {
        Some((r, f)) => (r, Some(f)),
        None => (redirect_uri, None),
    };
    let (base, query) = match rest.split_once('?') {
        Some((b, q)) => (b, q),
        None => (rest, ""),
    };
    let mut merged = uri::decode_query(query);
    for (k, v) in answer.drain(..) {
        if let Some(v) = v {
            merged.insert(k.to_string(), v);
        }
    }
    merged.insert("iss".into(), oauth::issuer(state));
    let mut location = format!("{base}?{}", uri::encode_query(&merged));
    if let Some(f) = fragment {
        location.push('#');
        location.push_str(f);
    }
    redirect(&location)
}

/// `/oauth/device`, the `verification_uri`: on to `/connect`, keeping the code.
pub async fn device(uri: Uri) -> Response {
    let params = uri.query().map(uri::decode_query).unwrap_or_default();
    match params.get("user_code") {
        Some(code) => {
            let mut q = Params::new();
            q.insert("user_code".into(), code.clone());
            redirect(&format!("/connect?{}", uri::encode_query(&q)))
        }
        None => redirect("/connect"),
    }
    .into_response()
}
