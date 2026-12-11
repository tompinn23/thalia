//! Memory per idle connection. Run with
//! `cargo test --test load -- --ignored --nocapture`, and set `LV_LOAD_CONNECTIONS` to change
//! the number of connections from the default 1,000.
//!
//! The server is the `counter` example in its own process, so that its memory is measured
//! without the clients'.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio_tungstenite::{connect_async, tungstenite::Message};

const DEFAULT_CONNECTIONS: usize = 1_000;

/// Stops the server when the test ends, even if it fails.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        if let Err(error) = self.0.kill() {
            eprintln!("could not stop the server: {error}");
        }
    }
}

/// Where cargo put the example binaries: `target/<profile>/examples`.
fn example(name: &str) -> PathBuf {
    let test = std::env::current_exe().expect("the test has a path");
    let profile = test
        .parent()
        .and_then(|deps| deps.parent())
        .expect("inside target/<profile>/deps");
    profile
        .join("examples")
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("binds")
        .local_addr()
        .expect("has an address")
        .port()
}

/// Loads `/` with a bare HTTP/1.0 request and returns the container id and token.
fn load_container(port: u16) -> (String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connects");
    stream
        .write_all(b"GET / HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .expect("sends");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("reads");
    let between = |start: &str| {
        let from = response.find(start).expect("the page has a container") + start.len();
        let length = response[from..].find('"').expect("the attribute is closed");
        response[from..from + length].to_owned()
    };
    (between(r#"<div id=""#), between(r#"data-phx-session=""#))
}

fn resident_bytes(system: &mut System, pid: Pid) -> u64 {
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
    system.process(pid).expect("the server is running").memory()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens many connections; run it on purpose"]
async fn memory_per_idle_connection() {
    let connections = std::env::var("LV_LOAD_CONNECTIONS")
        .map(|value| value.parse().expect("LV_LOAD_CONNECTIONS is a number"))
        .unwrap_or(DEFAULT_CONNECTIONS);
    let port = free_port();
    let mut child = Command::new(example("counter"))
        .arg(port.to_string())
        .stdout(Stdio::piped())
        .spawn()
        .expect("the counter example is built");
    let stdout = child.stdout.take().expect("stdout is piped");
    let server = Server(child);
    BufReader::new(stdout)
        .read_line(&mut String::new())
        .expect("the server says it is listening");
    let pid = Pid::from_u32(server.0.id());
    let mut system = System::new().expect("the system can be inspected");

    let (id, token) = load_container(port);
    let topic = format!("lv:{id}");
    let before = resident_bytes(&mut system, pid);

    let mut sockets = Vec::with_capacity(connections);
    for index in 0..connections {
        let (mut socket, _) =
            connect_async(format!("ws://127.0.0.1:{port}/live/websocket?vsn=2.0.0"))
                .await
                .expect("connects");
        let join = json!(["1", "1", topic, "phx_join", { "url": "/", "session": token }]);
        socket
            .send(Message::text(join.to_string()))
            .await
            .expect("sends");
        let reply = socket.next().await.expect("a reply").expect("a frame");
        assert!(
            reply
                .into_text()
                .expect("text")
                .contains(r#""status":"ok""#),
            "connection {index} was not joined"
        );
        sockets.push(socket);
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    let after = resident_bytes(&mut system, pid);

    let per_connection = after.saturating_sub(before) / connections as u64;
    println!("{connections} idle connections: {before} -> {after} bytes resident");
    println!("about {} KiB per connection", per_connection / 1024);
    drop(sockets);
}
