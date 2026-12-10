//! The OAuth endpoints end to end, the way calliope's apps use them (oauth_flow_test.exs).

use axum::http::Method;
use serde_json::Value;

use crate::db::Ts;
use crate::db::models::User;
use crate::oauth::uri;
use crate::state::AppState;
use crate::testing::{self, TestResponse};
use crate::web::auth::test_support::{Client, location, user_fixture};

const IOS: &str = "3b0e6a8e-4c1f-4e5a-9a3d-1f2b7c9d0e11";
const TV: &str = "8d4c2b1a-7e6f-4a3b-8c2d-5e9f0a1b2c22";
const REDIRECT: &str = "org.yonside.calliope://oauth/callback";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const ISSUER: &str = "http://localhost:4002";
// RFC 7636 Appendix B.
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

/// A test app with the built-in clients, as the server makes them as it starts.
async fn app() -> testing::TestApp {
    let t = testing::app().await;
    crate::apps::ensure_built_in_clients(&t.state)
        .await
        .unwrap();
    t
}

fn authorize_params(extra: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut params: Vec<(String, String)> = [
        ("response_type", "code"),
        ("client_id", IOS),
        ("redirect_uri", REDIRECT),
        ("scope", "openid profile library:read playback"),
        ("state", "xyz"),
        ("nonce", "n-0S6"),
        ("code_challenge", CHALLENGE),
        ("code_challenge_method", "S256"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    for (k, v) in extra {
        params.retain(|(name, _)| name != k);
        params.push((k.to_string(), v.to_string()));
    }
    params
}

fn authorize_path(params: &[(String, String)]) -> String {
    let map = params.iter().cloned().collect();
    format!("/oauth/authorize?{}", uri::encode_query(&map))
}

fn query_of(res: &TestResponse, prefix: &str) -> std::collections::BTreeMap<String, String> {
    let loc = location(res);
    assert!(loc.starts_with(prefix), "{loc}");
    uri::decode_query(loc.split_once('?').unwrap().1)
}

fn redirect_query(res: &TestResponse) -> std::collections::BTreeMap<String, String> {
    query_of(res, REDIRECT)
}

async fn signed_in(state: &AppState, user: &User) -> Client {
    let mut c = Client::new();
    c.log_in(state, user).await;
    c
}

async fn code_for(state: &AppState, user: &User, extra: &[(&str, &str)]) -> String {
    let mut c = signed_in(state, user).await;
    let res = c
        .get(state, &authorize_path(&authorize_params(extra)))
        .await;
    redirect_query(&res)["code"].clone()
}

async fn post_form(state: &AppState, path: &str, fields: &[(&str, &str)]) -> TestResponse {
    Client::new().form(state, Method::POST, path, fields).await
}

async fn exchange(state: &AppState, code: &str, verifier: &str) -> TestResponse {
    post_form(
        state,
        "/oauth/token",
        &[
            ("grant_type", "authorization_code"),
            ("client_id", IOS),
            ("code", code),
            ("redirect_uri", REDIRECT),
            ("code_verifier", verifier),
        ],
    )
    .await
}

async fn sign_in(state: &AppState, user: &User, extra: &[(&str, &str)]) -> Value {
    let code = code_for(state, user, extra).await;
    let res = exchange(state, &code, VERIFIER).await;
    assert_eq!(res.status, 200, "{:?}", res.json());
    res.json()
}

async fn refresh(state: &AppState, token: &str) -> TestResponse {
    post_form(
        state,
        "/oauth/token",
        &[
            ("grant_type", "refresh_token"),
            ("client_id", IOS),
            ("refresh_token", token),
        ],
    )
    .await
}

async fn with_token(state: &AppState, token: &str, path: &str) -> TestResponse {
    Client::new()
        .header("authorization", &format!("Bearer {token}"))
        .get(state, path)
        .await
}

fn error_of(res: &TestResponse) -> String {
    res.json()["error"].as_str().unwrap_or_default().to_string()
}

// ---- discovery and keys ----

#[tokio::test]
async fn the_metadata_is_public_and_cached() {
    let t = app().await;
    for path in [
        "/.well-known/openid-configuration",
        "/.well-known/oauth-authorization-server",
    ] {
        let res = Client::new().get(&t.state, path).await;
        assert_eq!(res.status, 200);
        assert_eq!(res.headers["cache-control"], "public, max-age=300");
        let json = res.json();
        assert_eq!(json["issuer"], ISSUER);
        assert_eq!(json["token_endpoint"], format!("{ISSUER}/oauth/token"));
        assert_eq!(
            json["code_challenge_methods_supported"],
            serde_json::json!(["S256"])
        );
        assert_eq!(json["authorization_response_iss_parameter_supported"], true);
    }
}

#[tokio::test]
async fn jwks_publishes_the_key_that_verifies_issued_tokens() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let tokens = sign_in(&t.state, &user, &[]).await;
    let res = Client::new().get(&t.state, "/oauth/jwks").await;
    assert!(
        res.headers["content-type"]
            .to_str()
            .unwrap()
            .starts_with("application/jwk-set+json")
    );
    let set = res.json();
    let keys = set["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 1);
    let jwk = &keys[0];
    assert!(
        jwk.get("d").is_none(),
        "the private exponent must not be published"
    );
    let key = jsonwebtoken::DecodingKey::from_rsa_components(
        jwk["n"].as_str().unwrap(),
        jwk["e"].as_str().unwrap(),
    )
    .unwrap();
    let token = tokens["access_token"].as_str().unwrap();
    let header = jsonwebtoken::decode_header(token).unwrap();
    assert_eq!(header.kid.as_deref(), jwk["kid"].as_str());
    assert!(
        crate::oauth::jwt::verify(token, header.typ.as_deref().unwrap_or("JWT"), &key).is_some()
    );
}

// ---- GET /oauth/authorize ----

#[tokio::test]
async fn a_bad_client_or_redirect_uri_is_a_page_never_a_redirect() {
    let t = app().await;
    let mut c = Client::new();
    let res = c
        .get(
            &t.state,
            &authorize_path(&authorize_params(&[("client_id", "nope")])),
        )
        .await;
    assert_eq!(res.status, 400);
    assert!(String::from_utf8_lossy(&res.body).contains("oauth-error"));
    let res = c
        .get(
            &t.state,
            &authorize_path(&authorize_params(&[(
                "redirect_uri",
                "https://evil.example",
            )])),
        )
        .await;
    assert_eq!(res.status, 400);
}

#[tokio::test]
async fn other_errors_go_back_to_the_app_with_state_and_iss() {
    let t = app().await;
    let res = Client::new()
        .get(
            &t.state,
            &authorize_path(&authorize_params(&[("code_challenge_method", "plain")])),
        )
        .await;
    let q = redirect_query(&res);
    assert_eq!(q["error"], "invalid_request");
    assert_eq!(q["state"], "xyz");
    assert_eq!(q["iss"], ISSUER);
}

#[tokio::test]
async fn a_signed_out_browser_signs_in_and_comes_back() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    let path = authorize_path(&authorize_params(&[]));
    let res = c.get(&t.state, &path).await;
    assert_eq!(location(&res), "/users/log-in");
    // Signing in goes back to the request, which now gives a code.
    let csrf = c.csrf(&t.state).await;
    let res = c
        .form(
            &t.state,
            Method::POST,
            "/users/log-in",
            &[
                ("_csrf_token", &csrf),
                ("user[username]", "alice"),
                ("user[password]", crate::web::auth::test_support::PASSWORD),
            ],
        )
        .await;
    let back = location(&res);
    assert!(back.starts_with("/oauth/authorize?"), "{back}");
    let res = c.get(&t.state, &back).await;
    assert!(redirect_query(&res).contains_key("code"));
    let _ = user;
}

#[tokio::test]
async fn prompt_none_never_shows_the_sign_in_page() {
    let t = app().await;
    let res = Client::new()
        .get(
            &t.state,
            &authorize_path(&authorize_params(&[("prompt", "none")])),
        )
        .await;
    let q = redirect_query(&res);
    assert_eq!(q["error"], "login_required");
    assert_eq!(q["state"], "xyz");
}

#[tokio::test]
async fn prompt_login_asks_for_the_password_again() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = signed_in(&t.state, &user).await;
    let res = c
        .get(
            &t.state,
            &authorize_path(&authorize_params(&[("prompt", "login")])),
        )
        .await;
    assert_eq!(location(&res), "/users/log-in");
    // Back without prompt=login, it still wants a password typed after now.
    let without = authorize_path(&authorize_params(&[]));
    // Make "now" later than the sign-in's authenticated_at.
    sqlx::query("UPDATE users_tokens SET authenticated_at = ?")
        .bind(Ts::from(chrono::Utc::now() - chrono::Duration::seconds(10)))
        .execute(t.state.db())
        .await
        .unwrap();
    let res = c.get(&t.state, &without).await;
    assert_eq!(location(&res), "/users/log-in");
}

#[tokio::test]
async fn a_disabled_account_is_refused() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = signed_in(&t.state, &user).await;
    sqlx::query("UPDATE users SET disabled = 1")
        .execute(t.state.db())
        .await
        .unwrap();
    let res = c
        .get(&t.state, &authorize_path(&authorize_params(&[])))
        .await;
    assert_eq!(redirect_query(&res)["error"], "access_denied");
}

// ---- consent ----

async fn registered_app(t: &testing::TestApp) -> Vec<(String, String)> {
    let admin = testing::user(&t.state, "admin", "admin").await;
    let scope = crate::scope::Scope::for_user(admin);
    let attrs = serde_json::json!({
        "name": "Some app",
        "redirect_uris": ["https://app.example/cb"],
        "grant_types": ["authorization_code", "refresh_token"],
        "scopes": crate::apps::scopes(),
    });
    let mut conn = t.state.db().acquire().await.unwrap();
    let client = crate::apps::create_client(&mut conn, &scope, attrs.as_object().unwrap())
        .await
        .unwrap();
    authorize_params(&[
        ("client_id", &client.client_id),
        ("redirect_uri", "https://app.example/cb"),
        ("scope", "openid library:read admin"),
    ])
}

fn consent_fields(
    params: &[(String, String)],
    csrf: &str,
    decision: &str,
) -> Vec<(String, String)> {
    let mut fields = params.to_vec();
    fields.push(("_csrf_token".into(), csrf.into()));
    fields.push(("decision".into(), decision.into()));
    fields
}

async fn answer(
    t: &testing::TestApp,
    c: &mut Client,
    fields: Vec<(String, String)>,
) -> TestResponse {
    let refs: Vec<(&str, &str)> = fields
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    c.form(&t.state, Method::POST, "/oauth/authorize", &refs)
        .await
}

#[tokio::test]
async fn a_registered_app_asks_first_listing_what_the_role_allows() {
    let t = app().await;
    let params = registered_app(&t).await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = signed_in(&t.state, &user).await;
    let res = c.get(&t.state, &authorize_path(&params)).await;
    assert_eq!(res.status, 200);
    let html = String::from_utf8_lossy(&res.body);
    assert!(html.contains("id=\"oauth-consent\""));
    assert!(html.contains("Browse your libraries"));
    assert!(
        !html.contains("Administer"),
        "a user's role doesn't allow admin"
    );
    // The CSRF token on the page is the session's.
    let csrf = c.csrf(&t.state).await;
    assert!(html.contains(&csrf));

    let res = answer(&t, &mut c, consent_fields(&params, &csrf, "allow")).await;
    let q = query_of(&res, "https://app.example/cb?");
    assert!(q.contains_key("code"));
    assert_eq!(q["state"], "xyz");

    let res = answer(&t, &mut c, consent_fields(&params, &csrf, "deny")).await;
    let q = query_of(&res, "https://app.example/cb?");
    assert_eq!(q["error"], "access_denied");

    // The answer is checked like the request.
    let mut changed = params.clone();
    changed.retain(|(k, _)| k != "redirect_uri");
    changed.push(("redirect_uri".into(), "https://evil.example/cb".into()));
    let res = answer(&t, &mut c, consent_fields(&changed, &csrf, "allow")).await;
    assert_eq!(res.status, 400);

    // And it needs the session's CSRF token.
    let res = answer(&t, &mut c, consent_fields(&params, "forged", "allow")).await;
    assert_eq!(res.status, 403);
}

#[tokio::test]
async fn prompt_none_cant_ask_so_it_answers_consent_required() {
    let t = app().await;
    let mut params = registered_app(&t).await;
    params.push(("prompt".into(), "none".into()));
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = signed_in(&t.state, &user).await;
    let res = c.get(&t.state, &authorize_path(&params)).await;
    assert_eq!(
        query_of(&res, "https://app.example/cb?")["error"],
        "consent_required"
    );
}

#[tokio::test]
async fn built_in_apps_dont_ask_unless_prompt_consent() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = signed_in(&t.state, &user).await;
    let res = c
        .get(&t.state, &authorize_path(&authorize_params(&[])))
        .await;
    assert!(redirect_query(&res).contains_key("code"));
    let res = c
        .get(
            &t.state,
            &authorize_path(&authorize_params(&[("prompt", "consent")])),
        )
        .await;
    assert_eq!(res.status, 200);
    let html = String::from_utf8_lossy(&res.body);
    assert!(html.contains("oauth-consent"));
    // The hidden fields leave prompt=consent out.
    assert!(!html.contains("name=\"prompt\""));
}

#[tokio::test]
async fn signed_out_it_asks_for_the_password_before_asking() {
    let t = app().await;
    let params = registered_app(&t).await;
    let res = Client::new().get(&t.state, &authorize_path(&params)).await;
    assert_eq!(location(&res), "/users/log-in");
}

// ---- authorization_code grant ----

#[tokio::test]
async fn gives_tokens() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let json = sign_in(&t.state, &user, &[]).await;
    assert_eq!(json["scope"], "openid profile library:read playback");
    assert_eq!(json["token_type"], "Bearer");
    assert_eq!(json["expires_in"], 3600);
    assert!(json["refresh_token"].is_string());
    let id_token = json["id_token"].as_str().unwrap();
    let payload = id_token.split('.').nth(1).unwrap();
    let claims: Value =
        serde_json::from_slice(&crate::accounts::secret::b64url_decode(payload).unwrap()).unwrap();
    assert_eq!(claims["aud"], IOS);
    assert_eq!(claims["nonce"], "n-0S6");
    assert_eq!(claims["preferred_username"], "alice");
}

#[tokio::test]
async fn a_user_doesnt_get_admin_scopes_even_when_the_client_may_ask() {
    let t = app().await;
    sqlx::query("UPDATE oauth_clients SET scopes = ? WHERE client_id = ?")
        .bind(sqlx::types::Json(crate::apps::scopes()))
        .bind(IOS)
        .execute(t.state.db())
        .await
        .unwrap();
    let user = user_fixture(&t.state, "alice", "user").await;
    let json = sign_in(&t.state, &user, &[("scope", "openid admin")]).await;
    assert_eq!(json["scope"], "openid");
}

#[tokio::test]
async fn a_wrong_verifier_is_refused_and_burns_the_code() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let code = code_for(&t.state, &user, &[]).await;
    let res = exchange(&t.state, &code, &format!("x{VERIFIER}")).await;
    assert_eq!(
        (res.status.as_u16(), error_of(&res).as_str()),
        (400, "invalid_grant")
    );
    let res = exchange(&t.state, &code, VERIFIER).await;
    assert_eq!(
        (res.status.as_u16(), error_of(&res).as_str()),
        (400, "invalid_grant")
    );
}

#[tokio::test]
async fn a_replayed_code_revokes_the_refresh_token_it_gave() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let code = code_for(&t.state, &user, &[]).await;
    let rt = exchange(&t.state, &code, VERIFIER).await.json()["refresh_token"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        error_of(&exchange(&t.state, &code, VERIFIER).await),
        "invalid_grant"
    );
    assert_eq!(error_of(&refresh(&t.state, &rt).await), "invalid_grant");
    let ips: Vec<(Option<String>,)> =
        sqlx::query_as("SELECT ip FROM audit_events WHERE type = 'code_replayed'")
            .fetch_all(t.state.db())
            .await
            .unwrap();
    assert_eq!(ips, vec![(Some("127.0.0.1".to_string()),)]);
}

#[tokio::test]
async fn token_answers_are_no_store_and_an_unknown_client_is_a_401() {
    let t = app().await;
    let res = post_form(
        &t.state,
        "/oauth/token",
        &[("grant_type", "refresh_token"), ("client_id", IOS)],
    )
    .await;
    assert_eq!(res.headers["cache-control"], "no-store");
    let res = post_form(
        &t.state,
        "/oauth/token",
        &[("grant_type", "refresh_token"), ("client_id", "x")],
    )
    .await;
    assert_eq!(res.status, 401);
    assert_eq!(error_of(&res), "invalid_client");
}

#[tokio::test]
async fn remembers_the_devices_user_agent() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let code = code_for(&t.state, &user, &[]).await;
    Client::new()
        .header("user-agent", "calliope/1.0 iOS")
        .form(
            &t.state,
            Method::POST,
            "/oauth/token",
            &[
                ("grant_type", "authorization_code"),
                ("client_id", IOS),
                ("code", &code),
                ("redirect_uri", REDIRECT),
                ("code_verifier", VERIFIER),
            ],
        )
        .await;
    let (agent,): (Option<String>,) = sqlx::query_as("SELECT user_agent FROM oauth_refresh_tokens")
        .fetch_one(t.state.db())
        .await
        .unwrap();
    assert_eq!(agent.as_deref(), Some("calliope/1.0 iOS"));
}

// ---- refresh_token grant ----

#[tokio::test]
async fn refresh_rotates_and_reuse_signs_the_device_out() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let first = sign_in(&t.state, &user, &[]).await["refresh_token"]
        .as_str()
        .unwrap()
        .to_string();
    let res = refresh(&t.state, &first).await;
    assert_eq!(res.status, 200);
    let second = res.json()["refresh_token"].as_str().unwrap().to_string();
    assert_ne!(first, second);
    assert_eq!(error_of(&refresh(&t.state, &first).await), "invalid_grant");
    assert_eq!(error_of(&refresh(&t.state, &second).await), "invalid_grant");
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM audit_events WHERE type = 'refresh_token_reused' AND ip = '127.0.0.1'",
    )
    .fetch_one(t.state.db())
    .await
    .unwrap();
    assert!(n >= 1);
}

#[tokio::test]
async fn refresh_stops_once_the_account_is_disabled() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let rt = sign_in(&t.state, &user, &[]).await["refresh_token"]
        .as_str()
        .unwrap()
        .to_string();
    sqlx::query("UPDATE users SET disabled = 1")
        .execute(t.state.db())
        .await
        .unwrap();
    assert_eq!(error_of(&refresh(&t.state, &rt).await), "invalid_grant");
}

#[tokio::test]
async fn refresh_may_narrow_scopes_never_widen_them() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let rt = sign_in(&t.state, &user, &[]).await["refresh_token"]
        .as_str()
        .unwrap()
        .to_string();
    let res = post_form(
        &t.state,
        "/oauth/token",
        &[
            ("grant_type", "refresh_token"),
            ("client_id", IOS),
            ("refresh_token", &rt),
            ("scope", "openid admin"),
        ],
    )
    .await;
    assert_eq!(
        (res.status.as_u16(), error_of(&res).as_str()),
        (400, "invalid_scope")
    );
}

#[tokio::test]
async fn revoke_signs_the_device_out_and_is_fine_with_unknown_tokens() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let rt = sign_in(&t.state, &user, &[]).await["refresh_token"]
        .as_str()
        .unwrap()
        .to_string();
    for token in [rt.as_str(), "unknown"] {
        let res = post_form(
            &t.state,
            "/oauth/revoke",
            &[
                ("token", token),
                ("token_type_hint", "refresh_token"),
                ("client_id", IOS),
            ],
        )
        .await;
        assert_eq!(res.status, 200);
        assert!(res.body.is_empty());
    }
    assert_eq!(error_of(&refresh(&t.state, &rt).await), "invalid_grant");
}

// ---- device flow ----

async fn start_device(state: &AppState) -> Value {
    let res = post_form(
        state,
        "/oauth/device_authorization",
        &[
            ("client_id", TV),
            ("scope", "openid profile library:read playback"),
        ],
    )
    .await;
    assert_eq!(res.status, 200, "{:?}", res.json());
    res.json()
}

async fn poll(state: &AppState, device_code: &str) -> TestResponse {
    post_form(
        state,
        "/oauth/token",
        &[
            ("grant_type", DEVICE_GRANT),
            ("client_id", TV),
            ("device_code", device_code),
        ],
    )
    .await
}

async fn wait_interval(state: &AppState) {
    sqlx::query("UPDATE oauth_device_codes SET last_polled_at = '2000-01-01T00:00:00Z'")
        .execute(state.db())
        .await
        .unwrap();
}

#[tokio::test]
async fn device_flow_pending_slow_down_approved_then_tokens_once() {
    let t = app().await;
    let device = start_device(&t.state).await;
    let user_code = device["user_code"].as_str().unwrap().to_string();
    let device_code = device["device_code"].as_str().unwrap().to_string();
    assert!(
        regex::Regex::new(r"\A[B-Z0-9]{4}-[B-Z0-9]{4}\z")
            .unwrap()
            .is_match(&user_code)
    );
    assert_eq!(device["verification_uri"], format!("{ISSUER}/oauth/device"));
    assert_eq!(device["interval"], 5);

    assert_eq!(
        error_of(&poll(&t.state, &device_code).await),
        "authorization_pending"
    );
    assert_eq!(error_of(&poll(&t.state, &device_code).await), "slow_down");

    // Approved on /connect, by a signed-in browser.
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = signed_in(&t.state, &user).await;
    let page = c
        .get(&t.state, &format!("/connect?user_code={user_code}"))
        .await;
    assert_eq!(page.status, 200);
    let csrf = c.csrf(&t.state).await;
    let asked = c
        .form(
            &t.state,
            Method::POST,
            "/connect",
            &[
                ("_csrf_token", &csrf),
                ("connect[user_code]", &user_code.to_lowercase()),
            ],
        )
        .await;
    let html = String::from_utf8_lossy(&asked.body).to_string();
    assert!(html.contains("connect-asked"), "{html}");
    assert!(html.contains("<li>Play</li>"));
    let done = c
        .form(
            &t.state,
            Method::POST,
            "/connect",
            &[
                ("_csrf_token", &csrf),
                ("connect[user_code]", &user_code),
                ("approve", "true"),
            ],
        )
        .await;
    assert!(String::from_utf8_lossy(&done.body).contains("connect-allowed"));

    wait_interval(&t.state).await;
    let res = poll(&t.state, &device_code).await;
    assert_eq!(res.status, 200);
    assert!(res.json()["refresh_token"].is_string());
    wait_interval(&t.state).await;
    assert_eq!(
        error_of(&poll(&t.state, &device_code).await),
        "invalid_grant"
    );
}

#[tokio::test]
async fn device_flow_denied_and_expired() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let scope = crate::scope::Scope::for_user(user);
    let device = start_device(&t.state).await;
    let code = device["user_code"].as_str().unwrap();
    crate::device_auth::decide(t.state.db(), &scope, None, code, false)
        .await
        .unwrap();
    assert_eq!(
        error_of(&poll(&t.state, device["device_code"].as_str().unwrap()).await),
        "access_denied"
    );
    assert!(
        crate::device_auth::lookup(t.state.db(), &scope, code)
            .await
            .unwrap()
            .is_none()
    );

    let device = start_device(&t.state).await;
    sqlx::query("UPDATE oauth_device_codes SET expires_at = '2000-01-01T00:00:00Z'")
        .execute(t.state.db())
        .await
        .unwrap();
    assert_eq!(
        error_of(&poll(&t.state, device["device_code"].as_str().unwrap()).await),
        "expired_token"
    );
}

#[tokio::test]
async fn the_ios_client_may_not_use_the_device_flow() {
    let t = app().await;
    let res = post_form(
        &t.state,
        "/oauth/device_authorization",
        &[("client_id", IOS)],
    )
    .await;
    assert_eq!(
        (res.status.as_u16(), error_of(&res).as_str()),
        (400, "unauthorized_client")
    );
}

#[tokio::test]
async fn oauth_device_goes_on_to_connect_with_the_code() {
    let t = app().await;
    let res = Client::new()
        .get(&t.state, "/oauth/device?user_code=BCDF-GHJK")
        .await;
    assert_eq!(location(&res), "/connect?user_code=BCDF-GHJK");
    let res = Client::new().get(&t.state, "/oauth/device").await;
    assert_eq!(location(&res), "/connect");
}

// ---- bearer tokens ----

#[tokio::test]
async fn access_tokens_work_on_the_api() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let token = sign_in(&t.state, &user, &[]).await["access_token"]
        .as_str()
        .unwrap()
        .to_string();
    let me = with_token(&t.state, &token, "/api/v1/me").await;
    assert_eq!(me.status, 200);
    assert_eq!(
        me.json()["scopes"],
        serde_json::json!(["openid", "profile", "library:read", "playback"])
    );
    // A token isn't a cookie: no same-origin check for a POST.
    let res = Client::new()
        .header("authorization", &format!("Bearer {token}"))
        .json(
            &t.state,
            Method::POST,
            "/api/v1/me/sign-out",
            serde_json::json!({}),
        )
        .await;
    assert_eq!(res.status, 204);
}

#[tokio::test]
async fn an_id_token_isnt_an_access_token() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let id_token = sign_in(&t.state, &user, &[]).await["id_token"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        with_token(&t.state, &id_token, "/api/v1/me").await.status,
        401
    );
}

#[tokio::test]
async fn a_token_without_library_read_cant_list_history() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let token = sign_in(&t.state, &user, &[("scope", "openid")]).await["access_token"]
        .as_str()
        .unwrap()
        .to_string();
    let res = with_token(&t.state, &token, "/api/v1/me/history").await;
    assert_eq!(res.status, 403);
    // And /me has no image token without it.
    let me = with_token(&t.state, &token, "/api/v1/me").await.json();
    assert!(me["imageToken"].is_null());
}

#[tokio::test]
async fn userinfo_says_who_it_is_for() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let token = sign_in(&t.state, &user, &[]).await["access_token"]
        .as_str()
        .unwrap()
        .to_string();
    let res = with_token(&t.state, &token, "/oauth/userinfo").await;
    assert_eq!(
        res.json(),
        serde_json::json!({"sub": user.id.to_string(), "preferred_username": "alice", "role": "user"})
    );
    let res = Client::new()
        .header("authorization", &format!("Bearer {token}"))
        .send(&t.state, Method::POST, "/oauth/userinfo", None, None)
        .await;
    assert_eq!(res.status, 200);

    let token = sign_in(&t.state, &user, &[("scope", "library:read")]).await["access_token"]
        .as_str()
        .unwrap()
        .to_string();
    let res = with_token(&t.state, &token, "/oauth/userinfo").await;
    assert_eq!(res.status, 403);
    assert_eq!(error_of(&res), "insufficient_scope");
}

#[tokio::test]
async fn userinfo_needs_a_token_not_the_cookie() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = signed_in(&t.state, &user).await;
    let res = c.get(&t.state, "/oauth/userinfo").await;
    assert_eq!(res.status, 401);
    assert_eq!(error_of(&res), "invalid_token");
    assert_eq!(
        res.headers["www-authenticate"],
        r#"Bearer realm="calliope""#
    );
}
