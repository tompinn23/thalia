//! Signing in and out (user_session_controller_test.exs, user_auth_test.exs), /connect and
//! /setup.

use axum::http::Method;

use crate::testing;
use crate::web::auth::test_support::{Client, PASSWORD, location, user_fixture};
use crate::web::auth::{REMEMBER_ME_COOKIE, SESSION_COOKIE};

fn html(res: &crate::testing::TestResponse) -> String {
    String::from_utf8_lossy(&res.body).to_string()
}

#[tokio::test]
async fn logs_the_user_in() {
    let t = testing::app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    let csrf = c.csrf(&t.state).await;
    let res = c
        .form(
            &t.state,
            Method::POST,
            "/users/log-in",
            &[
                ("_csrf_token", &csrf),
                ("user[username]", "alice"),
                ("user[password]", PASSWORD),
            ],
        )
        .await;
    assert_eq!(res.status, 302);
    assert_eq!(location(&res), "/");
    assert!(!c.cookies.contains_key(REMEMBER_ME_COOKIE));
    let home = c.get(&t.state, "/").await;
    assert_eq!(home.status, 200);
    let page = html(&home);
    assert!(page.contains(&user.username));
    assert!(page.contains("Welcome back!"));
    assert!(page.contains("/users/log-out"));
    // The flash shows once.
    assert!(!html(&c.get(&t.state, "/").await).contains("Welcome back!"));
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM audit_events WHERE type = 'sign_in' AND detail = 'web' AND ip = '127.0.0.1'",
    )
    .fetch_one(t.state.db())
    .await
    .unwrap();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn logs_the_user_in_with_remember_me() {
    let t = testing::app().await;
    user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    let csrf = c.csrf(&t.state).await;
    let res = c
        .form(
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
    assert_eq!(location(&res), "/");
    let set: Vec<String> = res
        .headers
        .get_all("set-cookie")
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect();
    let remember = set
        .iter()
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
    assert!(html(&page).contains("You must log in to access this page."));
    let csrf = c.csrf(&t.state).await;
    let res = c
        .form(
            &t.state,
            Method::POST,
            "/users/log-in",
            &[
                ("_csrf_token", &csrf),
                ("user[username]", "alice"),
                ("user[password]", PASSWORD),
            ],
        )
        .await;
    assert_eq!(location(&res), "/connect?user_code=BCDF-GHJK");
    let connect = c.get(&t.state, &location(&res)).await;
    assert!(html(&connect).contains("value=\"BCDF-GHJK\""));
}

#[tokio::test]
async fn invalid_credentials_go_back_to_the_sign_in_page() {
    let t = testing::app().await;
    user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    let csrf = c.csrf(&t.state).await;
    let res = c
        .form(
            &t.state,
            Method::POST,
            "/users/log-in",
            &[
                ("_csrf_token", &csrf),
                ("user[username]", "alice"),
                ("user[password]", "wrong"),
            ],
        )
        .await;
    assert_eq!(location(&res), "/users/log-in");
    let page = html(&c.get(&t.state, "/users/log-in").await);
    assert!(page.contains("Invalid username or password"));
    assert!(
        page.contains("value=\"alice\""),
        "the username is filled in again"
    );
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM audit_events WHERE type = 'sign_in_failed' AND username = 'alice'",
    )
    .fetch_one(t.state.db())
    .await
    .unwrap();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn a_form_without_the_sessions_csrf_token_is_refused() {
    let t = testing::app().await;
    user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    c.csrf(&t.state).await;
    let res = c
        .form(
            &t.state,
            Method::POST,
            "/users/log-in",
            &[
                ("_csrf_token", "forged"),
                ("user[username]", "alice"),
                ("user[password]", PASSWORD),
            ],
        )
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
        let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM users_tokens")
            .fetch_one(t.state.db())
            .await
            .unwrap();
        assert_eq!(n, 0);
        // Signed out: "/" sends to the sign-in page, which says so.
        let res = c.get(&t.state, "/").await;
        assert_eq!(location(&res), "/users/log-in");
        let page = html(&c.get(&t.state, "/users/log-in").await);
        assert!(page.contains("Logged out successfully."));
    }
}

#[tokio::test]
async fn a_tampered_session_cookie_is_ignored() {
    let t = testing::app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    c.log_in(&t.state, &user).await;
    let cookie = c.cookies.get_mut(SESSION_COOKIE).unwrap();
    cookie.push('x');
    assert_eq!(location(&c.get(&t.state, "/").await), "/users/log-in");
}

#[tokio::test]
async fn connect_with_an_unknown_code_says_so() {
    let t = testing::app().await;
    let user = user_fixture(&t.state, "alice", "user").await;
    let mut c = Client::new();
    c.log_in(&t.state, &user).await;
    let csrf = c.csrf(&t.state).await;
    let res = c
        .form(
            &t.state,
            Method::POST,
            "/connect",
            &[("_csrf_token", &csrf), ("connect[user_code]", "BCDF-GHJK")],
        )
        .await;
    assert_eq!(res.status, 200);
    assert!(html(&res).contains("That code isn"), "{}", html(&res));
    assert!(html(&res).contains("t waiting to sign in. Check it and try again."));
}

#[tokio::test]
async fn setup_makes_the_first_admin_once() {
    let t = testing::app().await;
    t.state.services.setup.set_token_for_test("the-token");
    let mut c = Client::new();
    let page = c.get(&t.state, "/setup").await;
    assert!(html(&page).contains("setup-form"));
    let csrf = c.csrf(&t.state).await;

    let res = c
        .form(
            &t.state,
            Method::POST,
            "/setup",
            &[
                ("_csrf_token", &csrf),
                ("setup[token]", "wrong"),
                ("setup[username]", "admin"),
                ("setup[password]", PASSWORD),
            ],
        )
        .await;
    assert_eq!(res.status, 200);
    let page = html(&res);
    assert!(page.contains("That setup token is wrong."));
    assert!(page.contains("value=\"admin\""));

    let res = c
        .form(
            &t.state,
            Method::POST,
            "/setup",
            &[
                ("_csrf_token", &csrf),
                ("setup[token]", "the-token"),
                ("setup[username]", "admin"),
                ("setup[password]", PASSWORD),
            ],
        )
        .await;
    assert_eq!(location(&res), "/users/log-in");
    let page = html(&c.get(&t.state, "/users/log-in").await);
    assert!(page.contains("Admin created. Sign in to add your first library."));
    assert!(html(&c.get(&t.state, "/setup").await).contains("All set"));
}
