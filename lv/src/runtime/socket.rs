//! The task that owns one WebSocket: it decodes frames and routes them to view tasks.

use std::{collections::HashMap, sync::Arc};

use axum::extract::ws::{CloseCode, CloseFrame, Message, WebSocket, close_code};
use futures_util::future::BoxFuture;
use tokio::{
    sync::mpsc::{self, error::TrySendError},
    task::{AbortHandle, JoinSet},
};

use crate::{
    protocol::{
        self, ClientFrame, ClientMessage, EmptyResponse, ErrorResponse, JoinPayload, ReplyTo,
        Status, ViewMessage,
    },
    routes::Shared,
    runtime::view::{Channels, Request},
    session::{self, TokenError, now_ms},
};

/// How many frames can wait to be written to the socket.
const OUTBOX_CAPACITY: usize = 64;

/// Starts the view task for a join. Type-erased so that the socket needs no view types.
pub(crate) type StartView = Box<dyn Fn(Channels) -> BoxFuture<'static, ()> + Send + Sync>;

#[derive(Debug, thiserror::Error)]
enum SocketError {
    #[error("connection failed: {0}")]
    Connection(#[from] axum::Error),
    #[error(transparent)]
    Decode(#[from] protocol::DecodeError),
    #[error("could not encode a reply: {0}")]
    Encode(#[from] serde_json::Error),
    #[error("binary frames are not supported, received {0} bytes")]
    BinaryFrame(usize),
    #[error("topic {0:?} is not a view topic")]
    UnknownTopic(String),
    #[error("received {0:?} before joining")]
    NotJoined(ViewMessage),
    #[error("the server is shutting down")]
    Shutdown,
}

impl SocketError {
    /// The code to close the socket with, or `None` if the connection is already lost.
    fn close_code(&self) -> Option<CloseCode> {
        match self {
            Self::Connection(_) => None,
            Self::Encode(_) => Some(close_code::ERROR),
            Self::Shutdown => Some(close_code::RESTART),
            Self::Decode(_) | Self::BinaryFrame(_) | Self::UnknownTopic(_) | Self::NotJoined(_) => {
                Some(close_code::PROTOCOL)
            }
        }
    }
}

/// A view task as the socket sees it.
struct Joined {
    view: &'static str,
    join_ref: Option<String>,
    inbox: mpsc::Sender<Request>,
    task: AbortHandle,
}

/// Serves one WebSocket until it closes, then stops its views.
pub(crate) async fn serve(mut socket: WebSocket, views: Arc<Shared>) {
    if let Err(error) = serve_frames(&mut socket, &views).await {
        if matches!(error, SocketError::Shutdown) {
            tracing::info!("closing socket for shutdown");
        } else {
            tracing::error!(%error, "closing socket");
        }
        if let Some(code) = error.close_code() {
            let frame = CloseFrame {
                code,
                reason: "".into(),
            };
            if let Err(error) = socket.send(Message::Close(Some(frame))).await {
                tracing::error!(%error, "could not send close frame");
            }
        }
    }
}

async fn serve_frames(socket: &mut WebSocket, views: &Arc<Shared>) -> Result<(), SocketError> {
    let (outbox, mut outgoing) = mpsc::channel::<String>(OUTBOX_CAPACITY);
    // Dropping the set when the socket closes aborts every view.
    let mut tasks = JoinSet::new();
    let mut joined: HashMap<String, Joined> = HashMap::new();
    let mut closing = views.closing();
    loop {
        tokio::select! {
            // Fails only if the `LiveRoutes` is gone, and then nothing can start a shutdown.
            Ok(()) = async { closing.wait_for(|closing| *closing).await.map(drop) } => return Err(SocketError::Shutdown),
            message = socket.recv() => {
                let text = match message {
                    None => return Ok(()),
                    Some(message) => match message? {
                        Message::Text(text) => text,
                        Message::Binary(bytes) => return Err(SocketError::BinaryFrame(bytes.len())),
                        Message::Ping(_) | Message::Pong(_) => continue,
                        Message::Close(_) => return Ok(()),
                    },
                };
                let frame = protocol::decode(&text)?;
                if let Some(reply) = route(frame, views, &mut joined, &mut tasks, &outbox)? {
                    socket.send(Message::Text(reply.into())).await?;
                }
            }
            // Never `None`, because `outbox` is held here.
            Some(frame) = outgoing.recv() => socket.send(Message::Text(frame.into())).await?,
            Some(finished) = tasks.join_next() => {
                if let Err(error) = finished
                    && error.is_panic()
                {
                    tracing::error!(%error, "a view task panicked outside its handlers");
                }
            }
        }
    }
}

/// Handles one frame, returning the reply the socket sends itself, if any.
fn route(
    frame: ClientFrame,
    views: &Arc<Shared>,
    joined: &mut HashMap<String, Joined>,
    tasks: &mut JoinSet<()>,
    outbox: &mpsc::Sender<String>,
) -> Result<Option<String>, SocketError> {
    let ClientFrame { reply_to, message } = frame;
    if let ClientMessage::Heartbeat = message {
        return Ok(Some(protocol::encode_reply(
            &reply_to,
            Status::Ok,
            EmptyResponse {},
        )?));
    }
    if !reply_to.topic.starts_with("lv:") {
        return Err(SocketError::UnknownTopic(reply_to.topic));
    }
    match message {
        ClientMessage::Heartbeat => Ok(None),
        ClientMessage::Join(payload) => join(reply_to, &payload, views, joined, tasks, outbox),
        ClientMessage::View(message) => forward(reply_to, message, views, joined),
    }
}

fn forward(
    reply_to: ReplyTo,
    message: ViewMessage,
    views: &Shared,
    joined: &mut HashMap<String, Joined>,
) -> Result<Option<String>, SocketError> {
    let Some(view) = joined.get(&reply_to.topic) else {
        // The client leaves a topic after a refused or redirected join, which never
        // started a view. There is nothing to stop, so the leave is simply acknowledged.
        if matches!(message, ViewMessage::Leave) {
            return Ok(Some(protocol::encode_reply(
                &reply_to,
                Status::Ok,
                EmptyResponse {},
            )?));
        }
        return Err(SocketError::NotJoined(message));
    };
    let leaving = matches!(message, ViewMessage::Leave);
    let topic = reply_to.topic.clone();
    let request = match message {
        ViewMessage::Event(payload) => Request::Event { reply_to, payload },
        ViewMessage::Leave => Request::Leave { reply_to },
        ViewMessage::Patch { url } => match views.find(&url) {
            Some((route, location)) if route.view == view.view => {
                Request::Patch { reply_to, location }
            }
            // Another view owns the URL, so the client navigates there instead.
            _ => {
                let response = serde_json::json!({ "link_redirect": true });
                return Ok(Some(protocol::encode_reply(
                    &reply_to,
                    Status::Ok,
                    response,
                )?));
            }
        },
    };
    match view.inbox.try_send(request) {
        Ok(()) => {
            if leaving {
                joined.remove(&topic);
            }
            Ok(None)
        }
        Err(TrySendError::Full(_)) => {
            let view = joined.remove(&topic).expect("the view was found above");
            view.task.abort();
            tracing::error!(view = view.view, topic, "inbox full, stopping view");
            let error = protocol::encode_push(
                view.join_ref.as_deref(),
                &topic,
                "phx_error",
                EmptyResponse {},
            )?;
            Ok(Some(error))
        }
        // The view has failed and told the client, which will join again.
        Err(TrySendError::Closed(request)) => {
            joined.remove(&topic);
            // A view that already ended, such as after a redirect from `mount`, has
            // nothing left to leave.
            if let Request::Leave { reply_to } = &request {
                return Ok(Some(protocol::encode_reply(
                    reply_to,
                    Status::Ok,
                    EmptyResponse {},
                )?));
            }
            let response = ErrorResponse {
                reason: "unmatched topic",
            };
            Ok(Some(protocol::encode_reply(
                request.reply_to(),
                Status::Error,
                response,
            )?))
        }
    }
}

fn join(
    reply_to: ReplyTo,
    payload: &JoinPayload,
    views: &Arc<Shared>,
    joined: &mut HashMap<String, Joined>,
    tasks: &mut JoinSet<()>,
    outbox: &mpsc::Sender<String>,
) -> Result<Option<String>, SocketError> {
    // A join replaces an earlier view on the same topic, such as one that failed.
    if let Some(previous) = joined.remove(&reply_to.topic) {
        previous.task.abort();
    }
    if joined.len() >= views.config().max_views_per_socket {
        tracing::warn!(
            limit = views.config().max_views_per_socket,
            topic = reply_to.topic,
            "refusing a join: too many views on this socket"
        );
        return refuse(&reply_to, "too many views");
    }
    let session = match session::verify(
        views.config(),
        &payload.session,
        reply_to
            .topic
            .strip_prefix("lv:")
            .unwrap_or(&reply_to.topic),
        now_ms(),
    ) {
        Ok(session) => session,
        Err(error) => {
            tracing::warn!(%error, topic = reply_to.topic, "refusing a join with a bad session token");
            let reason = match error {
                TokenError::Expired { .. } => "stale",
                _ => "unauthorized",
            };
            return refuse(&reply_to, reason);
        }
    };
    let Some((route, location)) = views.find(payload.url()) else {
        tracing::warn!(
            url = payload.url(),
            "no view serves this URL, asking the client to reload"
        );
        return refuse(&reply_to, "stale");
    };
    let (inbox, requests) = mpsc::channel(views.config().inbox_capacity);
    let topic = reply_to.topic.clone();
    let join_ref = reply_to.join_ref.clone();
    let task = tasks.spawn((route.start)(Channels {
        join: reply_to,
        location,
        session,
        routes: views.clone(),
        inbox: requests,
        outbox: outbox.clone(),
    }));
    joined.insert(
        topic,
        Joined {
            view: route.view,
            join_ref,
            inbox,
            task,
        },
    );
    Ok(None)
}

/// Replies to a join with an error reason that tells the client what to do next.
fn refuse(reply_to: &ReplyTo, reason: &'static str) -> Result<Option<String>, SocketError> {
    let response = ErrorResponse { reason };
    Ok(Some(protocol::encode_reply(
        reply_to,
        Status::Error,
        response,
    )?))
}
