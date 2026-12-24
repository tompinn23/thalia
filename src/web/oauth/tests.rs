//! The OAuth endpoints end to end, the way calliope's apps use them.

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
    t.state.apps.ensure_built_in_clients().await.unwrap();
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

/// GET /oauth/authorize with the usual params, `extra` overriding or adding to them.
async fn authorize(state: &AppState, c: &mut Client, extra: &[(&str, &str)]) -> TestResponse {
    c.get(state, &authorize_path(&authorize_params(extra)))
        .await
}

async fn code_for(state: &AppState, user: &User, extra: &[(&str, &str)]) -> String {
    let mut c = signed_in(state, user).await;
    redirect_query(&authorize(state, &mut c, extra).await)["code"].clone()
}

async fn post_form(state: &AppState, path: &str, fields: &[(&str, &str)]) -> TestResponse {
    Client::new().form(state, Method::POST, path, fields).await
}

/// `(status, error code)` of an error answer.
fn failure(res: &TestResponse) -> (u16, String) {
    (res.status.as_u16(), error_of(res))
}

/// One string field of a token answer after signing in.
async fn token_field(state: &AppState, user: &User, extra: &[(&str, &str)], key: &str) -> String {
    sign_in(state, user, extra).await[key]
        .as_str()
        .unwrap()
        .to_string()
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
        assert_eq!(res.header("cache-control"), "public, max-age=300");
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
    let token = token_field(&t.state, &user, &[], "access_token").await;
    let res = Client::new().get(&t.state, "/oauth/jwks").await;
    assert!(
        res.header("content-type")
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
    let header = jsonwebtoken::decode_header(&token).unwrap();
    assert_eq!(header.kid.as_deref(), jwk["kid"].as_str());
    assert!(
        crate::oauth::jwt::verify(&token, header.typ.as_deref().unwrap_or("JWT"), &key).is_some()
    );
}

// ---- GET /oauth/authorize ----

#[tokio::test]
async fn authorize_errors_are_a_page_for_a_bad_client_else_back_to_the_app() {
    let t = app().await;
    let mut c = Client::new();
    // A bad client or redirect URI is never redirected to.
    for bad in [
        ("client_id", "nope"),
        ("redirect_uri", "https://evil.example"),
    ] {
        let res = authorize(&t.state, &mut c, &[bad]).await;
        assert_eq!(res.status, 400);
        assert!(res.text().contains("oauth-error"));
    }
    let res = authorize(&t.state, &mut c, &[("code_challenge_method", "plain")]).await;
    let q = redirect_query(&res);
    assert_eq!(q["error"], "invalid_request");
    assert_eq!(q["state"], "xyz");
    assert_eq!(q["iss"], ISSUER);
}

#[tokio::test]
async fn a_signed_out_browser_signs_in_and_comes_back_but_prompt_none_never_asks() {
    let t = app().await;
    user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    let res = authorize(&t.state, &mut c, &[("prompt", "none")]).await;
    let q = redirect_query(&res);
    assert_eq!(
        (q["error"].as_str(), q["state"].as_str()),
        ("login_required", "xyz")
    );

    let res = authorize(&t.state, &mut c, &[]).await;
    assert_eq!(location(&res), "/users/log-in");
    // Signing in goes back to the request, which now gives a code.
    let csrf = c.csrf(&t.state).await;
    let fields = [
        ("_csrf_token", csrf.as_str()),
        ("user[username]", "alice"),
        ("user[password]", crate::web::auth::test_support::PASSWORD),
    ];
    let res = c
        .form(&t.state, Method::POST, "/users/log-in", &fields)
        .await;
    let back = location(&res);
    assert!(back.starts_with("/oauth/authorize?"), "{back}");
    assert!(redirect_query(&c.get(&t.state, &back).await).contains_key("code"));
}

#[tokio::test]
async fn prompt_login_asks_for_the_password_again_and_a_disabled_account_is_refused() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = signed_in(&t.state, &user).await;
    let res = authorize(&t.state, &mut c, &[("prompt", "login")]).await;
    assert_eq!(location(&res), "/users/log-in");
    // Back without prompt=login, it still wants a password typed after now.
    // Make "now" later than the sign-in's authenticated_at.
    sqlx::query("UPDATE users_tokens SET authenticated_at = ?")
        .bind(Ts::from(chrono::Utc::now() - chrono::Duration::seconds(10)))
        .execute(&t.state.db)
        .await
        .unwrap();
    assert_eq!(
        location(&authorize(&t.state, &mut c, &[]).await),
        "/users/log-in"
    );

    let mut c = signed_in(&t.state, &user).await;
    sqlx::query("UPDATE users SET disabled = 1")
        .execute(&t.state.db)
        .await
        .unwrap();
    let res = authorize(&t.state, &mut c, &[]).await;
    assert_eq!(location(&res), "/users/log-in");
}

// ---- consent ----

async fn registered_app(t: &testing::TestApp) -> Vec<(String, String)> {
    let admin = testing::user(&t.state, "admin", "admin").await;
    let scope = crate::scope::Scope::for_user(admin);
    let new = crate::apps::NewClient {
        name: "Some app".into(),
        redirect_uris: vec!["https://app.example/cb".into()],
        grant_types: vec!["authorization_code".into(), "refresh_token".into()],
        scopes: crate::apps::scopes(),
    };
    let client = t.state.apps.create_client(&scope, &new).await.unwrap();
    authorize_params(&[
        ("client_id", &client.client_id),
        ("redirect_uri", "https://app.example/cb"),
        ("scope", "openid library:read admin"),
    ])
}

/// POSTs the consent form: the authorize params plus the CSRF token and the decision.
async fn answer(
    t: &testing::TestApp,
    c: &mut Client,
    params: &[(String, String)],
    csrf: &str,
    decision: &str,
) -> TestResponse {
    let mut fields: Vec<(&str, &str)> = params
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    fields.push(("_csrf_token", csrf));
    fields.push(("decision", decision));
    c.form(&t.state, Method::POST, "/oauth/authorize", &fields)
        .await
}

#[tokio::test]
async fn a_registered_app_asks_first_listing_what_the_role_allows() {
    let t = app().await;
    let params = registered_app(&t).await;
    // Signed out, it asks for the password before asking.
    let res = Client::new().get(&t.state, &authorize_path(&params)).await;
    assert_eq!(location(&res), "/users/log-in");

    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = signed_in(&t.state, &user).await;
    let res = c.get(&t.state, &authorize_path(&params)).await;
    assert_eq!(res.status, 200);
    let html = res.text();
    assert!(html.contains("id=\"oauth-consent\""));
    assert!(html.contains("Browse your libraries"));
    assert!(
        !html.contains("Administer"),
        "a user's role doesn't allow admin"
    );
    // The CSRF token on the page is the session's.
    let csrf = c.csrf(&t.state).await;
    assert!(html.contains(&csrf));

    let res = answer(&t, &mut c, &params, &csrf, "allow").await;
    let q = query_of(&res, "https://app.example/cb?");
    assert!(q.contains_key("code"));
    assert_eq!(q["state"], "xyz");

    let res = answer(&t, &mut c, &params, &csrf, "deny").await;
    assert_eq!(
        query_of(&res, "https://app.example/cb?")["error"],
        "access_denied"
    );

    // The answer is checked like the request.
    let mut changed = params.clone();
    changed.retain(|(k, _)| k != "redirect_uri");
    changed.push(("redirect_uri".into(), "https://evil.example/cb".into()));
    assert_eq!(
        answer(&t, &mut c, &changed, &csrf, "allow").await.status,
        400
    );

    // And it needs the session's CSRF token.
    assert_eq!(
        answer(&t, &mut c, &params, "forged", "allow").await.status,
        403
    );

    // prompt=none can't ask, so it says so.
    let mut none = params.clone();
    none.push(("prompt".into(), "none".into()));
    let res = c.get(&t.state, &authorize_path(&none)).await;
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
    assert!(redirect_query(&authorize(&t.state, &mut c, &[]).await).contains_key("code"));
    let res = authorize(&t.state, &mut c, &[("prompt", "consent")]).await;
    assert_eq!(res.status, 200);
    let html = res.text();
    assert!(html.contains("oauth-consent"));
    // The hidden fields leave prompt=consent out.
    assert!(!html.contains("name=\"prompt\""));
}

// ---- authorization_code grant ----

#[tokio::test]
async fn gives_tokens_and_never_admin_scopes_to_a_user() {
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

    // Even when the client may ask for admin, a user's role doesn't allow it.
    sqlx::query("UPDATE oauth_clients SET scopes = ? WHERE client_id = ?")
        .bind(sqlx::types::Json(crate::apps::scopes()))
        .bind(IOS)
        .execute(&t.state.db)
        .await
        .unwrap();
    let json = sign_in(&t.state, &user, &[("scope", "openid admin")]).await;
    assert_eq!(json["scope"], "openid");
}

#[tokio::test]
async fn a_wrong_verifier_burns_the_code_and_a_replayed_one_revokes_its_refresh_token() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let invalid = (400, "invalid_grant".to_string());
    let code = code_for(&t.state, &user, &[]).await;
    let res = exchange(&t.state, &code, &format!("x{VERIFIER}")).await;
    assert_eq!(failure(&res), invalid);
    assert_eq!(failure(&exchange(&t.state, &code, VERIFIER).await), invalid);

    let code = code_for(&t.state, &user, &[]).await;
    let rt = exchange(&t.state, &code, VERIFIER).await.json()["refresh_token"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(failure(&exchange(&t.state, &code, VERIFIER).await), invalid);
    assert_eq!(failure(&refresh(&t.state, &rt).await), invalid);
    let ips: Vec<(Option<String>,)> =
        sqlx::query_as("SELECT ip FROM audit_events WHERE type = 'code_replayed'")
            .fetch_all(&t.state.db)
            .await
            .unwrap();
    // One for each burned code that was presented again.
    assert_eq!(ips, vec![(Some("127.0.0.1".to_string()),); 2]);
}

#[tokio::test]
async fn token_answers_are_no_store_and_an_unknown_client_is_a_401() {
    let t = app().await;
    let no_token = async |client: &str| {
        let fields = [("grant_type", "refresh_token"), ("client_id", client)];
        post_form(&t.state, "/oauth/token", &fields).await
    };
    assert_eq!(no_token(IOS).await.header("cache-control"), "no-store");
    let res = no_token("x").await;
    assert_eq!(failure(&res), (401, "invalid_client".to_string()));
}

#[tokio::test]
async fn remembers_the_devices_user_agent() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let code = code_for(&t.state, &user, &[]).await;
    let fields = [
        ("grant_type", "authorization_code"),
        ("client_id", IOS),
        ("code", &code),
        ("redirect_uri", REDIRECT),
        ("code_verifier", VERIFIER),
    ];
    let client = Client::new().header("user-agent", "calliope/1.0 iOS");
    client
        .clone()
        .form(&t.state, Method::POST, "/oauth/token", &fields)
        .await;
    let (agent,): (Option<String>,) = sqlx::query_as("SELECT user_agent FROM oauth_refresh_tokens")
        .fetch_one(&t.state.db)
        .await
        .unwrap();
    assert_eq!(agent.as_deref(), Some("calliope/1.0 iOS"));
}

// ---- refresh_token grant ----

/// The refresh token that `token` is replaced with.
async fn replacement(state: &AppState, token: &str) -> String {
    let res = refresh(state, token).await;
    assert_eq!(res.status, 200, "{:?}", res.json());
    res.json()["refresh_token"].as_str().unwrap().to_string()
}

async fn reuses(state: &AppState) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE type = 'refresh_token_reused' AND ip = '127.0.0.1'",
    )
    .fetch_one(&state.db)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_refresh_token_works_again_until_its_replacement_is_used() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let first = token_field(&t.state, &user, &[], "refresh_token").await;
    // Its answer never arrives.
    let lost = replacement(&t.state, &first).await;
    let second = replacement(&t.state, &first).await;
    assert_ne!(lost, second);
    let devices = t.state.users.list_devices(user.id).await.unwrap();
    assert_eq!(devices.len(), 1);

    let third = replacement(&t.state, &second).await;
    assert_eq!(reuses(&t.state).await, 0);
    // The replacement arrived, so this is a copy: the device is signed out.
    assert_eq!(error_of(&refresh(&t.state, &first).await), "invalid_grant");
    assert_eq!(error_of(&refresh(&t.state, &third).await), "invalid_grant");
    assert_eq!(reuses(&t.state).await, 1);
}

#[tokio::test]
async fn another_replacement_cancels_the_one_before() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let first = token_field(&t.state, &user, &[], "refresh_token").await;
    let cancelled = replacement(&t.state, &first).await;
    let newest = replacement(&t.state, &first).await;
    let refused = refresh(&t.state, &cancelled).await;
    assert_eq!(error_of(&refused), "invalid_grant");
    // Someone had a copy, so the device is signed out.
    assert_eq!(error_of(&refresh(&t.state, &newest).await), "invalid_grant");
    assert_eq!(reuses(&t.state).await, 1);
}

#[tokio::test]
async fn refresh_may_narrow_scopes_never_widen_them_and_stops_for_a_disabled_account() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let rt = token_field(&t.state, &user, &[], "refresh_token").await;
    let fields = [
        ("grant_type", "refresh_token"),
        ("client_id", IOS),
        ("refresh_token", &rt),
        ("scope", "openid admin"),
    ];
    let res = post_form(&t.state, "/oauth/token", &fields).await;
    assert_eq!(failure(&res), (400, "invalid_scope".to_string()));

    sqlx::query("UPDATE users SET disabled = 1")
        .execute(&t.state.db)
        .await
        .unwrap();
    assert_eq!(error_of(&refresh(&t.state, &rt).await), "invalid_grant");
}

#[tokio::test]
async fn a_narrower_refresh_does_not_shrink_what_the_next_one_gets() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let rt = token_field(&t.state, &user, &[], "refresh_token").await;
    let fields = [
        ("grant_type", "refresh_token"),
        ("client_id", IOS),
        ("refresh_token", &rt),
        ("scope", "library:read"),
    ];
    let narrow = post_form(&t.state, "/oauth/token", &fields).await.json();
    assert_eq!(narrow["scope"], "library:read");
    let next = narrow["refresh_token"].as_str().unwrap();
    let full = refresh(&t.state, next).await.json();
    assert_eq!(full["scope"], "openid profile library:read playback");
}

#[tokio::test]
async fn another_apps_token_cannot_manage_the_account() {
    let t = app().await;
    let params = registered_app(&t).await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = signed_in(&t.state, &user).await;
    let csrf = c.csrf(&t.state).await;
    let allowed = answer(&t, &mut c, &params, &csrf, "allow").await;
    let code = query_of(&allowed, "https://app.example/cb?")["code"].clone();
    let client_id = &params.iter().find(|(k, _)| k == "client_id").unwrap().1;
    let fields = [
        ("grant_type", "authorization_code"),
        ("client_id", client_id.as_str()),
        ("code", code.as_str()),
        ("redirect_uri", "https://app.example/cb"),
        ("code_verifier", VERIFIER),
    ];
    let tokens = post_form(&t.state, "/oauth/token", &fields).await.json();
    let other = tokens["access_token"].as_str().unwrap();
    assert_eq!(
        with_token(&t.state, other, "/api/v1/me/devices")
            .await
            .status,
        403
    );
    // The browser session and calliope's own apps may.
    assert_eq!(c.get(&t.state, "/api/v1/me/devices").await.status, 200);
    let token = token_field(&t.state, &user, &[], "access_token").await;
    assert_eq!(
        with_token(&t.state, &token, "/api/v1/me/devices")
            .await
            .status,
        200
    );
}

#[tokio::test]
async fn revoke_signs_the_device_out_and_is_fine_with_unknown_tokens() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let rt = token_field(&t.state, &user, &[], "refresh_token").await;
    for token in [rt.as_str(), "unknown"] {
        let fields = [
            ("token", token),
            ("token_type_hint", "refresh_token"),
            ("client_id", IOS),
        ];
        let res = post_form(&t.state, "/oauth/revoke", &fields).await;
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
        .execute(&state.db)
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
    let html = asked.text();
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
    assert!(done.text().contains("connect-allowed"));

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
    t.state
        .device_auth
        .decide(&scope, None, code, false)
        .await
        .unwrap();
    assert_eq!(
        error_of(&poll(&t.state, device["device_code"].as_str().unwrap()).await),
        "access_denied"
    );
    assert!(
        t.state
            .device_auth
            .lookup(&scope.user, code)
            .await
            .unwrap()
            .is_none()
    );

    let device = start_device(&t.state).await;
    sqlx::query("UPDATE oauth_device_codes SET expires_at = '2000-01-01T00:00:00Z'")
        .execute(&t.state.db)
        .await
        .unwrap();
    assert_eq!(
        error_of(&poll(&t.state, device["device_code"].as_str().unwrap()).await),
        "expired_token"
    );
}

#[tokio::test]
async fn the_ios_client_may_not_use_the_device_flow_and_oauth_device_goes_to_connect() {
    let t = app().await;
    let res = post_form(
        &t.state,
        "/oauth/device_authorization",
        &[("client_id", IOS)],
    )
    .await;
    assert_eq!(failure(&res), (400, "unauthorized_client".to_string()));

    for (from, to) in [
        (
            "/oauth/device?user_code=BCDF-GHJK",
            "/connect?user_code=BCDF-GHJK",
        ),
        ("/oauth/device", "/connect"),
    ] {
        let res = Client::new().get(&t.state, from).await;
        assert_eq!(location(&res), to);
    }
}

// ---- bearer tokens ----

#[tokio::test]
async fn access_tokens_work_on_the_api_within_their_scopes() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let tokens = sign_in(&t.state, &user, &[]).await;
    let token = tokens["access_token"].as_str().unwrap();
    let me = with_token(&t.state, token, "/api/v1/me").await;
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

    // An id token isn't an access token.
    let id_token = tokens["id_token"].as_str().unwrap();
    assert_eq!(
        with_token(&t.state, id_token, "/api/v1/me").await.status,
        401
    );

    // Without library:read: no history, and no image token on /me.
    let token = token_field(&t.state, &user, &[("scope", "openid")], "access_token").await;
    assert_eq!(
        with_token(&t.state, &token, "/api/v1/me/history")
            .await
            .status,
        403
    );
    let me = with_token(&t.state, &token, "/api/v1/me").await.json();
    assert!(me["imageToken"].is_null());
}

#[tokio::test]
async fn userinfo_says_who_it_is_for_and_needs_a_token_not_the_cookie() {
    let t = app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let token = token_field(&t.state, &user, &[], "access_token").await;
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

    let token = token_field(
        &t.state,
        &user,
        &[("scope", "library:read")],
        "access_token",
    )
    .await;
    let res = with_token(&t.state, &token, "/oauth/userinfo").await;
    assert_eq!(failure(&res), (403, "insufficient_scope".to_string()));

    let mut c = signed_in(&t.state, &user).await;
    let res = c.get(&t.state, "/oauth/userinfo").await;
    assert_eq!(failure(&res), (401, "invalid_token".to_string()));
    assert_eq!(res.header("www-authenticate"), r#"Bearer realm="calliope""#);
}
