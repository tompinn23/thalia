//! Each configurable limit at its boundary, and shutdown.

mod common;

use std::{convert::Infallible, num::NonZeroUsize, sync::Arc, time::Duration};

use common::{ALLOWED_HOST, Server, join, page_join, serve};
use futures_util::{SinkExt, StreamExt};
use lv::{Config, Event, LiveRoutes, LiveView, Mount, Mounted, Rendered, Update, ViewResult, html};
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio_tungstenite::tungstenite::{Message, protocol::frame::coding::CloseCode};

/// How long the gate's slow event takes.
const SLOW: Duration = Duration::from_millis(600);

#[derive(Event)]
enum GateEvent {
    Slow,
}

/// A view with one event that tells the test it has started, then takes a while.
struct Gate;

impl LiveView for Gate {
    type App = Arc<Notify>;
    type Session = ();
    type Params = ();
    type Event = GateEvent;
    type Info = Infallible;

    async fn mount(_cx: Mount<'_, Self>) -> ViewResult<Mounted<Self>> {
        Ok(Update::new(Self).into())
    }

    async fn handle_event(
        self,
        event: GateEvent,
        started: &Arc<Notify>,
    ) -> ViewResult<Update<Self>> {
        match event {
            GateEvent::Slow => {
                started.notify_one();
                tokio::time::sleep(SLOW).await;
                Ok(Update::new(self))
            }
        }
    }

    async fn handle_info(
        self,
        info: Infallible,
        _started: &Arc<Notify>,
    ) -> ViewResult<Update<Self>> {
        match info {}
    }

    fn render(&self) -> Rendered {
        html! { <p id="gate">"Gate"</p> }
    }
}

fn limit(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).expect("limits in tests are not zero")
}

fn config() -> Config {
    Config::new(vec![1; 32], [ALLOWED_HOST]).expect("the secret is long enough")
}

async fn start(config: Config) -> (Server, Arc<Notify>) {
    let started = Arc::new(Notify::new());
    let router = LiveRoutes::new(config, started.clone())
        .live::<Gate>("/gate")
        .into_router();
    (serve(router).await, started)
}

/// The heartbeat frame with padding so that it is exactly `length` bytes.
fn heartbeat_of_length(length: usize) -> String {
    let bare = r#"[null,"1","phoenix","heartbeat",{"pad":""}]"#;
    let padding = "x".repeat(length - bare.len());
    format!(r#"[null,"1","phoenix","heartbeat",{{"pad":"{padding}"}}]"#)
}

#[tokio::test]
async fn a_frame_over_the_size_limit_closes_the_socket() {
    let (server, _) = start(config().max_frame_bytes(limit(200))).await;
    let mut socket = server.connect(None).await.expect("connects");

    let exact = heartbeat_of_length(200);
    assert_eq!(exact.len(), 200);
    socket.send(Message::text(exact)).await.expect("sends");
    let reply = socket.next().await.expect("a reply").expect("a frame");
    assert!(
        reply
            .into_text()
            .expect("text")
            .contains(r#""status":"ok""#)
    );

    socket
        .send(Message::text(heartbeat_of_length(201)))
        .await
        .expect("sends");
    match socket.next().await {
        None | Some(Err(_) | Ok(Message::Close(_))) => {}
        Some(Ok(other)) => panic!("an oversized frame got {other:?}"),
    }
}

#[tokio::test]
async fn views_beyond_the_per_socket_limit_are_refused() {
    let (server, _) = start(config().max_views_per_socket(limit(2))).await;
    let mut socket = server.connect(None).await.expect("connects");
    let mut containers = Vec::new();
    for _ in 0..3 {
        containers.push(server.container("/gate", None).await);
    }
    let mut join_status = async |index: usize| -> Value {
        let container = &containers[index];
        join(
            &mut socket,
            &container.topic(),
            page_join("/gate", container),
        )
        .await
    };
    assert_eq!(join_status(0).await["status"], "ok");
    assert_eq!(join_status(1).await["status"], "ok");
    assert_eq!(
        join_status(2).await,
        json!({ "status": "error", "response": { "reason": "too many views" } })
    );
    // Joining a topic again replaces its view, so it is not a third one.
    assert_eq!(join_status(1).await["status"], "ok");
}

/// Sends a slow event and waits until its handler is running.
async fn start_slow_event(socket: &mut common::Socket, topic: &str, started: &Notify) {
    send_slow_event(socket, topic, "2").await;
    started.notified().await;
}

async fn send_slow_event(socket: &mut common::Socket, topic: &str, reference: &str) {
    let frame =
        json!(["1", reference, topic, "event", { "type": "click", "event": "slow", "value": {} }]);
    socket
        .send(Message::text(frame.to_string()))
        .await
        .expect("sends");
}

async fn next_frame(socket: &mut common::Socket) -> Vec<Value> {
    let message = tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .expect("a frame arrives")
        .expect("the socket is open")
        .expect("a frame");
    serde_json::from_str(message.into_text().expect("text").as_str()).expect("a JSON array")
}

#[tokio::test]
async fn a_full_inbox_is_still_served_at_its_limit() {
    let (server, started) = start(config().inbox_capacity(limit(2))).await;
    let container = server.container("/gate", None).await;
    let mut socket = server.connect(None).await.expect("connects");
    let topic = container.topic();
    join(&mut socket, &topic, page_join("/gate", &container)).await;

    start_slow_event(&mut socket, &topic, &started).await;
    send_slow_event(&mut socket, &topic, "3").await;
    send_slow_event(&mut socket, &topic, "4").await;
    for reference in ["2", "3", "4"] {
        let frame = next_frame(&mut socket).await;
        assert_eq!(
            (&frame[1], &frame[3]),
            (&json!(reference), &json!("phx_reply"))
        );
    }
}

#[tokio::test]
async fn an_event_beyond_the_inbox_limit_stops_the_view() {
    let (server, started) = start(config().inbox_capacity(limit(2))).await;
    let container = server.container("/gate", None).await;
    let mut socket = server.connect(None).await.expect("connects");
    let topic = container.topic();
    join(&mut socket, &topic, page_join("/gate", &container)).await;

    start_slow_event(&mut socket, &topic, &started).await;
    for reference in ["3", "4", "5"] {
        send_slow_event(&mut socket, &topic, reference).await;
    }
    // The error arrives at once, long before the first slow event could finish.
    let frame = next_frame(&mut socket).await;
    assert_eq!(frame[3], "phx_error");
}

#[tokio::test]
async fn shutdown_closes_sockets_so_that_clients_reconnect() {
    let routes = LiveRoutes::new(config(), Arc::new(Notify::new())).live::<Gate>("/gate");
    let shutdown = routes.shutdown();
    let server = serve(routes.into_router()).await;
    let container = server.container("/gate", None).await;
    let mut socket = server.connect(None).await.expect("connects");
    join(
        &mut socket,
        &container.topic(),
        page_join("/gate", &container),
    )
    .await;

    shutdown.start();
    match socket.next().await {
        Some(Ok(Message::Close(Some(frame)))) => assert_eq!(frame.code, CloseCode::Restart),
        other => panic!("expected a restart close frame, got {other:?}"),
    }
    assert!(
        server.connect(None).await.is_err(),
        "new sockets are refused"
    );
}
