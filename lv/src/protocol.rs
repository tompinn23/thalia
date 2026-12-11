//! Phoenix channel frames, serializer version 2.0.0.
//!
//! Each text frame is a JSON array: `[join_ref, ref, topic, event, payload]`.

use serde::{Deserialize, Serialize};
use serde_json::{Value, value::RawValue};

use crate::{diff::Diff, event::EventValue};

/// A decoded frame from the client.
#[derive(Debug)]
pub struct ClientFrame {
    pub reply_to: ReplyTo,
    pub message: ClientMessage,
}

/// What a reply must echo so the client can match it to its frame.
#[derive(Clone, Debug)]
pub struct ReplyTo {
    /// Identifies the join this frame belongs to. Heartbeats have none.
    pub join_ref: Option<String>,
    pub reference: String,
    pub topic: String,
}

#[derive(Debug)]
pub enum ClientMessage {
    Heartbeat,
    Join(JoinPayload),
    View(ViewMessage),
}

/// A message for a joined view.
#[derive(Debug)]
pub enum ViewMessage {
    Event(EventPayload),
    /// The client followed a patch link to this URL.
    Patch {
        url: String,
    },
    Leave,
}

/// What a join asks for. A join carries the signed token of the page it belongs to.
#[derive(Debug, Deserialize)]
pub struct JoinPayload {
    #[serde(flatten)]
    target: JoinTarget,
    /// The session token from the container's `data-phx-session`.
    pub session: String,
}

/// A page load joins with its `url`, and live navigation with the `redirect` it follows.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum JoinTarget {
    Url { url: String },
    Redirect { redirect: String },
}

impl JoinPayload {
    /// The URL that decides the view.
    pub fn url(&self) -> &str {
        match &self.target {
            JoinTarget::Url { url } | JoinTarget::Redirect { redirect: url } => url,
        }
    }
}

#[derive(Deserialize)]
struct PatchPayload {
    url: String,
}

/// A user interaction, such as a click.
#[derive(Debug)]
pub struct EventPayload {
    /// The event's name, such as `add` or `comments.add`.
    pub event: String,
    pub value: EventData,
}

#[derive(Debug)]
pub enum EventData {
    Json(Box<RawValue>),
    /// URL-encoded form fields.
    Form(String),
}

impl EventData {
    pub fn as_value(&self) -> EventValue<'_> {
        match self {
            Self::Json(json) => EventValue::Json(json),
            Self::Form(form) => EventValue::Form(form),
        }
    }
}

/// An event payload as sent. `meta` and `cid` are not used.
#[derive(Deserialize)]
struct RawEventPayload {
    #[serde(rename = "type")]
    kind: String,
    event: String,
    value: Box<RawValue>,
}

#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("malformed frame {frame:?}: {source}")]
    Frame {
        frame: String,
        source: serde_json::Error,
    },
    #[error("malformed {event:?} payload {payload} on topic {topic:?}: {source}")]
    Payload {
        topic: String,
        event: String,
        payload: String,
        source: serde_json::Error,
    },
    #[error("unsupported event {event:?} on topic {topic:?}")]
    UnsupportedEvent { topic: String, event: String },
}

/// Decodes a text frame from the client.
pub fn decode(text: &str) -> Result<ClientFrame, DecodeError> {
    let (join_ref, reference, topic, event, payload): (
        Option<String>,
        String,
        String,
        String,
        &RawValue,
    ) = serde_json::from_str(text).map_err(|source| DecodeError::Frame {
        frame: text.to_owned(),
        source,
    })?;
    let payload_error = |source| DecodeError::Payload {
        topic: topic.clone(),
        event: event.clone(),
        payload: payload.get().to_owned(),
        source,
    };

    let message = match (topic.as_str(), event.as_str()) {
        ("phoenix", "heartbeat") => ClientMessage::Heartbeat,
        (_, "phx_join") => {
            ClientMessage::Join(serde_json::from_str(payload.get()).map_err(payload_error)?)
        }
        (_, "live_patch") => {
            let PatchPayload { url } =
                serde_json::from_str(payload.get()).map_err(payload_error)?;
            ClientMessage::View(ViewMessage::Patch { url })
        }
        (_, "phx_leave") => ClientMessage::View(ViewMessage::Leave),
        (_, "event") => {
            let raw: RawEventPayload =
                serde_json::from_str(payload.get()).map_err(payload_error)?;
            let value = if raw.kind == "form" {
                EventData::Form(serde_json::from_str(raw.value.get()).map_err(payload_error)?)
            } else {
                EventData::Json(raw.value)
            };
            ClientMessage::View(ViewMessage::Event(EventPayload {
                event: raw.event,
                value,
            }))
        }
        _ => return Err(DecodeError::UnsupportedEvent { topic, event }),
    };

    Ok(ClientFrame {
        reply_to: ReplyTo {
            join_ref,
            reference,
            topic,
        },
        message,
    })
}

/// The response to a successful `phx_join`.
#[derive(Debug, Serialize)]
pub struct JoinResponse<'a> {
    /// The full render, as statics and dynamics.
    pub rendered: Changes<'a>,
    pub liveview_version: &'static str,
}

/// The response to an event or patch: what changed, and where the client goes next.
/// Serializes to `{}` when neither applies.
#[derive(Debug, Serialize)]
pub struct EventResponse<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<Changes<'a>>,
    #[serde(flatten)]
    pub movement: Option<Move<'a>>,
}

/// An instruction to the client to change location.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Move<'a> {
    /// Change the URL and stay in this view.
    #[serde(rename = "live_patch")]
    Patch(Link<'a>),
    /// Switch to another live view.
    #[serde(rename = "live_redirect")]
    Navigate(Link<'a>),
    /// Do a full page load.
    #[serde(rename = "redirect")]
    Redirect(Target<'a>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Link<'a> {
    pub to: &'a str,
    /// `push` adds a history entry.
    pub kind: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Target<'a> {
    pub to: &'a str,
}

impl<'a> Move<'a> {
    pub fn patch(to: &'a str) -> Self {
        Self::Patch(Link { to, kind: "push" })
    }

    pub fn navigate(to: &'a str) -> Self {
        Self::Navigate(Link { to, kind: "push" })
    }

    pub fn redirect(to: &'a str) -> Self {
        Self::Redirect(Target { to })
    }
}

/// Encodes a movement that no client frame asked for.
pub fn encode_move_push(
    join_ref: Option<&str>,
    topic: &str,
    movement: Move<'_>,
) -> Result<String, serde_json::Error> {
    match movement {
        Move::Patch(link) => encode_push(join_ref, topic, "live_patch", link),
        Move::Navigate(link) => encode_push(join_ref, topic, "live_redirect", link),
        Move::Redirect(target) => encode_push(join_ref, topic, "redirect", target),
    }
}

/// A response with no content, `{}`.
#[derive(Debug, Serialize)]
pub struct EmptyResponse {}

/// A failed reply, such as `{"reason":"stale"}`.
#[derive(Debug, Serialize)]
pub struct ErrorResponse {
    pub reason: &'static str,
}

/// Everything that changed on the page: markup, title and events for hooks.
#[derive(Debug, Serialize)]
pub struct Changes<'a> {
    #[serde(flatten)]
    pub diff: Option<Diff<'a>>,
    #[serde(rename = "t", skip_serializing_if = "Option::is_none")]
    pub title: Option<&'a str>,
    #[serde(rename = "e", skip_serializing_if = "<[_]>::is_empty")]
    pub events: &'a [(String, Value)],
}

impl Changes<'_> {
    pub fn is_empty(&self) -> bool {
        self.diff.is_none() && self.title.is_none() && self.events.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Error,
}

#[derive(Serialize)]
struct Reply<R> {
    status: Status,
    response: R,
}

/// Encodes a reply to the frame that `to` describes.
pub fn encode_reply<R: Serialize>(
    to: &ReplyTo,
    status: Status,
    response: R,
) -> Result<String, serde_json::Error> {
    serde_json::to_string(&(
        &to.join_ref,
        &to.reference,
        &to.topic,
        "phx_reply",
        Reply { status, response },
    ))
}

/// Encodes a message that no client frame asked for.
pub fn encode_push<P: Serialize>(
    join_ref: Option<&str>,
    topic: &str,
    event: &str,
    payload: P,
) -> Result<String, serde_json::Error> {
    serde_json::to_string(&(join_ref, None::<&str>, topic, event, payload))
}
