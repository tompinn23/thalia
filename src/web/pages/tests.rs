//! Signing in, out and up, /connect and /setup.

use axum::http::Method;

use crate::testing::{self, TestResponse};
use crate::web::auth::test_support::{Client, PASSWORD, location, user_fixture};
use crate::web::auth::{REMEMBER_ME_COOKIE, SESSION_COOKIE};

/// Submits the sign-in form as `alice` (with the browser's CSRF token) plus `extra` fields.
async fn log_in_form(
    t: &testing::TestApp,
    c: &mut Client,
    password: &str,
    extra: &[(&str, &str)],
) -> TestResponse {
    let csrf = c.csrf(&t.state).await;
    let mut fields = vec![
        ("_csrf_token", csrf.as_str()),
        ("user[username]", "alice"),
        ("user[password]", password),
    ];
    fields.extend_from_slice(extra);
    c.form(&t.state, Method::POST, "/users/log-in", &fields)
        .await
}

async fn count(t: &testing::TestApp, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(&t.state.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn logs_the_user_in() {
    let t = testing::app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    let res = log_in_form(&t, &mut c, PASSWORD, &[]).await;
    assert_eq!(res.status, 302);
    assert_eq!(location(&res), "/");
    assert!(!c.cookies.contains_key(REMEMBER_ME_COOKIE));
    let home = c.get(&t.state, "/").await;
    assert_eq!(home.status, 200);
    let page = home.text();
    assert!(page.contains(&user.username));
    assert!(page.contains("Welcome back!"));
    assert!(page.contains("/users/log-out"));
    // The flash shows once.
    assert!(!c.get(&t.state, "/").await.text().contains("Welcome back!"));
    let signed_in = count(
        &t,
        "SELECT count(*) FROM audit_events WHERE type = 'sign_in' AND detail = 'web' AND ip = '127.0.0.1'",
    )
    .await;
    assert_eq!(signed_in, 1);
}

#[tokio::test]
async fn logs_the_user_in_with_remember_me() {
    let t = testing::app().await;
    user_fixture(&t.state, "alice", "user").await;
    let res = log_in_form(
        &t,
        &mut Client::new(),
        PASSWORD,
        &[("user[remember_me]", "true")],
    )
    .await;
    assert_eq!(location(&res), "/");
    let remember = res
        .headers
        .get_all("set-cookie")
        .iter()
        .map(|v| v.to_str().unwrap())
        .find(|c| c.starts_with(REMEMBER_ME_COOKIE))
        .expect("a remember-me cookie");
    assert!(remember.contains("Max-Age=1209600"));
    assert!(remember.contains("HttpOnly"));
    assert!(remember.contains("SameSite=Lax"));
}

#[tokio::test]
async fn goes_back_to_the_page_that_asked_for_sign_in() {
    let t = testing::app().await;
    user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    let res = c.get(&t.state, "/connect?user_code=BCDF-GHJK").await;
    assert_eq!(location(&res), "/users/log-in");
    let page = c.get(&t.state, "/users/log-in").await;
    assert!(page.text().contains("You must log in to access this page."));
    let res = log_in_form(&t, &mut c, PASSWORD, &[]).await;
    assert_eq!(location(&res), "/connect?user_code=BCDF-GHJK");
    let connect = c.get(&t.state, &location(&res)).await;
    assert!(connect.text().contains("value=\"BCDF-GHJK\""));
}

#[tokio::test]
async fn invalid_credentials_go_back_to_the_sign_in_page() {
    let t = testing::app().await;
    user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    let res = log_in_form(&t, &mut c, "wrong", &[]).await;
    assert_eq!(location(&res), "/users/log-in");
    let page = c.get(&t.state, "/users/log-in").await.text();
    assert!(page.contains("Invalid username or password"));
    assert!(
        page.contains("value=\"alice\""),
        "the username is filled in again"
    );
    let failed = count(
        &t,
        "SELECT count(*) FROM audit_events WHERE type = 'sign_in_failed' AND username = 'alice'",
    )
    .await;
    assert_eq!(failed, 1);
}

#[tokio::test]
async fn too_many_wrong_passwords_refuse_even_the_right_one() {
    let t = testing::app().await;
    user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    for _ in 0..10 {
        log_in_form(&t, &mut c, "wrong", &[]).await;
    }
    let res = log_in_form(&t, &mut c, PASSWORD, &[]).await;
    assert_eq!(location(&res), "/users/log-in");
    let throttled = count(
        &t,
        "SELECT count(*) FROM audit_events WHERE type = 'sign_in_throttled' AND username = 'alice'",
    )
    .await;
    assert_eq!(throttled, 1);
    assert_eq!(
        count(
            &t,
            "SELECT count(*) FROM users_tokens WHERE context = 'session'"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn a_form_without_the_sessions_csrf_token_is_refused() {
    let t = testing::app().await;
    user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    c.csrf(&t.state).await;
    let fields = [
        ("_csrf_token", "forged"),
        ("user[username]", "alice"),
        ("user[password]", PASSWORD),
    ];
    let res = c
        .form(&t.state, Method::POST, "/users/log-in", &fields)
        .await;
    assert_eq!(res.status, 403);
    assert!(!c.cookies.contains_key(REMEMBER_ME_COOKIE));
}

#[tokio::test]
async fn logs_the_user_out() {
    let t = testing::app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    // DELETE, POST (a plain form), and signed out already: all fine.
    for (method, sign_in) in [
        (Method::DELETE, true),
        (Method::POST, true),
        (Method::POST, false),
    ] {
        if sign_in {
            c.log_in(&t.state, &user).await;
        }
        let csrf = c.csrf(&t.state).await;
        let res = c
            .form(
                &t.state,
                method,
                "/users/log-out",
                &[("_csrf_token", &csrf)],
            )
            .await;
        assert_eq!(location(&res), "/");
        assert!(!c.cookies.contains_key(REMEMBER_ME_COOKIE));
        assert_eq!(count(&t, "SELECT count(*) FROM users_tokens").await, 0);
        // Signed out: "/" sends to the sign-in page, which says so.
        assert_eq!(location(&c.get(&t.state, "/").await), "/users/log-in");
        let page = c.get(&t.state, "/users/log-in").await.text();
        assert!(page.contains("Logged out successfully."));
    }
}

#[tokio::test]
async fn a_tampered_session_cookie_is_ignored() {
    let t = testing::app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    c.log_in(&t.state, &user).await;
    c.cookies.get_mut(SESSION_COOKIE).unwrap().push('x');
    assert_eq!(location(&c.get(&t.state, "/").await), "/users/log-in");
}

#[tokio::test]
async fn connect_with_an_unknown_code_says_so() {
    let t = testing::app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    c.log_in(&t.state, &user).await;
    let csrf = c.csrf(&t.state).await;
    let fields = [
        ("_csrf_token", csrf.as_str()),
        ("connect[user_code]", "BCDF-GHJK"),
    ];
    let res = c.form(&t.state, Method::POST, "/connect", &fields).await;
    assert_eq!(res.status, 200);
    let page = res.text();
    assert!(page.contains("That code isn"), "{page}");
    assert!(page.contains("t waiting to sign in. Check it and try again."));
}

#[tokio::test]
async fn signing_up_waits_for_the_first_admin() {
    let t = testing::app().await;
    let mut c = Client::new();
    let csrf = c.csrf(&t.state).await;
    let fields = [
        ("_csrf_token", csrf.as_str()),
        ("user[username]", "alice"),
        ("user[password]", PASSWORD),
        ("user[password_confirmation]", PASSWORD),
        ("user[email]", ""),
    ];

    let res = c
        .form(&t.state, Method::POST, "/users/register", &fields)
        .await;
    assert_eq!(res.status, 200);
    assert_eq!(count(&t, "SELECT count(*) FROM users").await, 0);

    testing::user(&t.state, "admin", "admin").await;
    let res = c
        .form(&t.state, Method::POST, "/users/register", &fields)
        .await;
    assert_eq!(location(&res), "/users/log-in");
    assert_eq!(count(&t, "SELECT count(*) FROM users").await, 2);
}

#[tokio::test]
async fn setup_makes_the_first_admin_once() {
    let t = testing::app().await;
    t.state.setup.set_token_for_test("the-token");
    let mut c = Client::new();
    assert!(
        c.get(&t.state, "/setup")
            .await
            .text()
            .contains("setup-form")
    );
    let csrf = c.csrf(&t.state).await;
    let mut setup = async |token: &str| {
        let fields = [
            ("_csrf_token", csrf.as_str()),
            ("setup[token]", token),
            ("setup[username]", "admin"),
            ("setup[password]", PASSWORD),
        ];
        c.form(&t.state, Method::POST, "/setup", &fields).await
    };

    let res = setup("wrong").await;
    assert_eq!(res.status, 200);
    let page = res.text();
    assert!(page.contains("That setup token is wrong."));
    assert!(page.contains("value=\"admin\""));

    assert_eq!(location(&setup("the-token").await), "/users/log-in");
    let page = c.get(&t.state, "/users/log-in").await.text();
    assert!(page.contains("Admin created. Sign in to add your first library."));
    assert!(c.get(&t.state, "/setup").await.text().contains("All set"));
}
