//! Helpers for tests that talk to a real server over a real WebSocket.

use std::{net::SocketAddr, time::Duration};

use axum::{Router, body::Body, http::Request};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{self, Message, client::IntoClientRequest},
};
use tower::ServiceExt;

/// The host that the tests' `Config` allows.
pub const ALLOWED_HOST: &str = "app.example";

/// A router served on a local port. It can also be called directly, without a socket.
pub struct Server {
    router: Router,
    address: SocketAddr,
}

/// Serves `router` on a free local port.
pub async fn serve(router: Router) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("binds");
    let address = listener.local_addr().expect("has an address");
    let served = router.clone();
    tokio::spawn(async move { axum::serve(listener, served).await.expect("serves") });
    Server { router, address }
}

/// The container id and token that a browser would join with.
pub struct Container {
    pub id: String,
    pub token: String,
}

impl Container {
    pub fn topic(&self) -> String {
        format!("lv:{}", self.id)
    }
}

pub fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let from = text.find(start).expect("the page has the container") + start.len();
    let length = text[from..].find(end).expect("the attribute is closed");
    &text[from..from + length]
}

impl Server {
    pub async fn get(&self, path: &str, user: Option<&str>) -> axum::response::Response {
        let mut request = Request::get(path);
        if let Some(user) = user {
            request = request.header("x-user", user);
        }
        self.router
            .clone()
            .oneshot(request.body(Body::empty()).expect("valid request"))
            .await
            .expect("the router is infallible")
    }

    pub async fn container(&self, path: &str, user: Option<&str>) -> Container {
        let response = self.get(path, user).await;
        assert_eq!(response.status(), 200, "page {path}");
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body reads");
        let html = String::from_utf8(bytes.to_vec()).expect("page is UTF-8");
        Container {
            id: between(&html, r#"<div id=""#, "\"").to_owned(),
            token: between(&html, r#"data-phx-session=""#, "\"").to_owned(),
        }
    }

    pub async fn connect(
        &self,
        origin: Option<&str>,
    ) -> Result<WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>, tungstenite::Error> {
        let mut request = format!("ws://{}/live/websocket?vsn=2.0.0", self.address)
            .into_client_request()
            .expect("valid URL");
        if let Some(origin) = origin {
            request
                .headers_mut()
                .insert("origin", origin.parse().expect("valid header"));
        }
        Ok(connect_async(request).await?.0)
    }
}

pub type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

/// Sends a frame and returns the next frame as `[join_ref, ref, topic, event, payload]`.
pub async fn exchange(socket: &mut Socket, frame: Value) -> Vec<Value> {
    socket
        .send(Message::text(frame.to_string()))
        .await
        .expect("sends");
    let message = tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .expect("the server replies")
        .expect("the socket is open")
        .expect("a frame arrives");
    let text = message.into_text().expect("a text frame");
    serde_json::from_str(text.as_str()).expect("a JSON array")
}

/// Joins `topic` and returns the reply's payload.
pub async fn join(socket: &mut Socket, topic: &str, payload: Value) -> Value {
    let mut reply = exchange(socket, json!(["1", "1", topic, "phx_join", payload])).await;
    assert_eq!(reply[3], "phx_reply");
    reply.remove(4)
}

/// The payload of a join from the page at `url`.
pub fn page_join(url: &str, container: &Container) -> Value {
    json!({ "url": url, "session": container.token })
}
