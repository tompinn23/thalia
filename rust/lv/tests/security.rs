//! Joins over a real WebSocket: what the server refuses, and what it lets through.

mod common;

use std::{convert::Infallible, time::Duration};

use common::{ALLOWED_HOST, Server, exchange, join, page_join, serve};
use lv::{Config, LiveRoutes, LiveView, Mount, Mounted, Rendered, Update, ViewResult, html};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio_tungstenite::tungstenite;

#[derive(Serialize, Deserialize)]
struct Session {
    user: Option<String>,
}

#[derive(Deserialize)]
struct Query {
    page: Option<u32>,
}

/// A view that only signed-in users can see, with a page number in the URL.
struct Protected {
    user: String,
    page: u32,
}

impl LiveView for Protected {
    type App = ();
    type Session = Session;
    type Params = Query;
    type Event = Infallible;
    type Info = Infallible;

    async fn mount(cx: Mount<'_, Self>) -> ViewResult<Mounted<Self>> {
        let Some(user) = cx.session.user else {
            return Ok(Mounted::Redirect("/login".to_owned()));
        };
        let page = cx.params.page.unwrap_or(1);
        Ok(Update::new(Self { user, page }).into())
    }

    async fn handle_params(self, params: Query, _app: &()) -> ViewResult<Update<Self>> {
        Ok(Update::new(Self {
            page: params.page.unwrap_or(1),
            ..self
        }))
    }

    async fn handle_event(self, event: Infallible, _app: &()) -> ViewResult<Update<Self>> {
        match event {}
    }

    async fn handle_info(self, info: Infallible, _app: &()) -> ViewResult<Update<Self>> {
        match info {}
    }

    fn render(&self) -> Rendered {
        html! { <p id="who">{&self.user} " on page " {self.page}</p> }
    }
}

/// A view that anyone can see, so that a signed-out visitor gets a token.
struct Open;

impl LiveView for Open {
    type App = ();
    type Session = Session;
    type Params = ();
    type Event = Infallible;
    type Info = Infallible;

    async fn mount(_cx: Mount<'_, Self>) -> ViewResult<Mounted<Self>> {
        Ok(Update::new(Self).into())
    }

    async fn handle_event(self, event: Infallible, _app: &()) -> ViewResult<Update<Self>> {
        match event {}
    }

    async fn handle_info(self, info: Infallible, _app: &()) -> ViewResult<Update<Self>> {
        match info {}
    }

    fn render(&self) -> Rendered {
        html! { <p id="open">"Open to all"</p> }
    }
}

async fn start(max_age: Duration) -> Server {
    let config = Config::new(vec![42; 32], [ALLOWED_HOST])
        .expect("the secret is long enough")
        .max_age(max_age);
    let router = LiveRoutes::with_session(config, (), |parts| Session {
        user: parts
            .headers
            .get("x-user")
            .map(|user| user.to_str().expect("test users are ASCII").to_owned()),
    })
    .live::<Protected>("/protected")
    .live::<Open>("/open")
    .into_router();
    serve(router).await
}

#[tokio::test]
async fn a_fresh_token_joins_and_renders() {
    let server = start(Duration::from_secs(60)).await;
    let container = server.container("/protected?page=3", Some("ann")).await;
    let mut socket = server
        .connect(Some("http://app.example"))
        .await
        .expect("connects");
    let reply = join(
        &mut socket,
        &container.topic(),
        page_join("/protected?page=3", &container),
    )
    .await;
    assert_eq!(reply["status"], "ok");
    assert!(reply["response"]["rendered"].to_string().contains("ann"));
}

#[tokio::test]
async fn a_modified_expired_or_mismatched_token_is_refused() {
    let server = start(Duration::from_millis(300)).await;
    let container = server.container("/protected", Some("ann")).await;
    let other = server.container("/protected", Some("bob")).await;
    let mut socket = server.connect(None).await.expect("connects");

    let (claims, signature) = container.token.split_once('.').expect("two parts");
    let flipped = if signature.starts_with('A') { 'B' } else { 'A' };
    let modified = format!("{claims}.{flipped}{}", &signature[1..]);
    let reply = join(
        &mut socket,
        &container.topic(),
        json!({ "url": "/protected", "session": modified }),
    )
    .await;
    assert_eq!(
        reply,
        json!({ "status": "error", "response": { "reason": "unauthorized" } })
    );

    // A token made for another page does not fit this page's container.
    let reply = join(
        &mut socket,
        &container.topic(),
        json!({ "url": "/protected", "session": other.token }),
    )
    .await;
    assert_eq!(
        reply,
        json!({ "status": "error", "response": { "reason": "unauthorized" } })
    );

    tokio::time::sleep(Duration::from_millis(400)).await;
    let reply = join(
        &mut socket,
        &container.topic(),
        page_join("/protected", &container),
    )
    .await;
    assert_eq!(
        reply,
        json!({ "status": "error", "response": { "reason": "stale" } })
    );
}

#[tokio::test]
async fn a_foreign_origin_is_refused() {
    let server = start(Duration::from_secs(60)).await;
    for origin in [
        "http://evil.example",
        "http://app.example.evil.example",
        "null",
    ] {
        match server.connect(Some(origin)).await {
            Err(tungstenite::Error::Http(response)) => {
                assert_eq!(response.status(), 403, "{origin}")
            }
            Err(error) => panic!("{origin} failed in an unexpected way: {error}"),
            Ok(_) => panic!("{origin} was allowed"),
        }
    }
    server
        .connect(Some("https://APP.example"))
        .await
        .expect("the allowed host connects, whatever its case or scheme");
}

#[tokio::test]
async fn navigating_to_a_route_outside_the_group_falls_back_to_a_page_load() {
    let server = start(Duration::from_secs(60)).await;
    let container = server.container("/open", None).await;
    let mut socket = server.connect(None).await.expect("connects");
    let payload = json!({ "redirect": "/nowhere", "session": container.token });
    let reply = join(&mut socket, &container.topic(), payload).await;
    assert_eq!(
        reply,
        json!({ "status": "error", "response": { "reason": "stale" } })
    );

    // Live navigation inside the group joins with the token of the page it started on.
    let payload = json!({ "redirect": "/open", "session": container.token });
    let reply = join(&mut socket, &container.topic(), payload).await;
    assert_eq!(reply["status"], "ok");
}

#[tokio::test]
async fn a_signed_out_user_cannot_mount_a_protected_view_by_joining_directly() {
    let server = start(Duration::from_secs(60)).await;
    let response = server.get("/protected", None).await;
    assert_eq!(response.status(), 302);
    assert_eq!(response.headers()["location"], "/login");

    let container = server.container("/open", None).await;
    let mut socket = server.connect(None).await.expect("connects");
    let reply = join(
        &mut socket,
        &container.topic(),
        page_join("/protected", &container),
    )
    .await;
    assert_eq!(
        reply,
        json!({ "status": "error", "response": { "redirect": { "to": "/login" } } })
    );
}

#[tokio::test]
async fn leaving_a_topic_that_never_joined_is_acknowledged() {
    let server = start(Duration::from_secs(60)).await;
    let container = server.container("/open", None).await;
    let mut socket = server.connect(None).await.expect("connects");
    let topic = container.topic();

    // A refused join, a redirected join and a leave with no join at all.
    let refused = json!({ "url": "/nowhere", "session": container.token });
    join(&mut socket, &topic, refused).await;
    let redirected = page_join("/protected", &container);
    join(&mut socket, &topic, redirected).await;
    let reply = exchange(&mut socket, json!(["1", "2", topic, "phx_leave", {}])).await;
    assert_eq!(reply[4], json!({ "status": "ok", "response": {} }));
    let reply = exchange(
        &mut socket,
        json!([null, "3", "lv:phx-never", "phx_leave", {}]),
    )
    .await;
    assert_eq!(reply[4], json!({ "status": "ok", "response": {} }));

    // The socket is still open.
    let heartbeat = exchange(&mut socket, json!([null, "4", "phoenix", "heartbeat", {}])).await;
    assert_eq!(heartbeat[4]["status"], "ok");
}

#[tokio::test]
async fn a_patch_is_applied_within_a_view_and_refused_across_views() {
    let server = start(Duration::from_secs(60)).await;
    let container = server.container("/protected", Some("ann")).await;
    let mut socket = server.connect(None).await.expect("connects");
    join(
        &mut socket,
        &container.topic(),
        page_join("/protected", &container),
    )
    .await;
    let topic = container.topic();

    let patch = |url: &str| json!(["1", "2", topic, "live_patch", { "url": url }]);
    let reply = exchange(&mut socket, patch("/protected?page=9")).await;
    assert_eq!(reply[4]["status"], "ok");
    assert!(reply[4]["response"]["diff"].to_string().contains('9'));

    let reply = exchange(&mut socket, patch("/open")).await;
    assert_eq!(
        reply[4],
        json!({ "status": "ok", "response": { "link_redirect": true } })
    );
}
