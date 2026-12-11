//! Typed events: decoding what the client sends, and naming events in templates.
//!
//! `#[derive(Event)]` implements [`Event`] and [`EventBinding`] for an enum. Each variant
//! becomes an event named in snake_case:
//!
//! - A unit variant, or one with named fields, is a payload event. Its fields are the JSON
//!   value, and the variant itself is used in templates: `phx-click={Event::Add { by: 1 }}`.
//! - `#[event(form)] Save(TodoForm)` is a form event, decoded from the form's fields. The
//!   derive adds a [`FormEvent`] constant named after it for templates: `phx-submit={Event::SAVE}`.
//! - `#[event(nested)] Comments(CommentEvent)` passes the events of a feature on. Its events
//!   are named `comments.<name>`, and the derive adds a [`Scope`] constant for the feature's markup.

use serde::Serialize;
use serde_json::{Value, value::RawValue};

use crate::rendered::Rendered;

/// Events that a view accepts. Implement it with `#[derive(Event)]`.
pub trait Event: Sized + Send + 'static {
    /// Decodes an event from its name and value as the client sends them.
    fn decode(name: &str, value: EventValue<'_>) -> Result<Self, EventError>;
}

/// A view with no events uses [`std::convert::Infallible`], which decodes nothing.
impl Event for std::convert::Infallible {
    fn decode(name: &str, _value: EventValue<'_>) -> Result<Self, EventError> {
        Err(EventError::Unknown {
            name: name.to_owned(),
        })
    }
}

/// The value sent with an event.
#[derive(Clone, Copy, Debug)]
pub enum EventValue<'a> {
    /// JSON, from clicks, keys and other payload events.
    Json(&'a RawValue),
    /// URL-encoded form fields.
    Form(&'a str),
}

/// Why an event from the client could not be decoded. The view that receives it fails.
#[derive(Debug, thiserror::Error)]
pub enum EventError {
    /// No variant has this name.
    #[error("unknown event {name:?}")]
    Unknown {
        /// The event name the client sent.
        name: String,
    },
    /// The event needs JSON but got form fields, or the other way round.
    #[error("event {name:?} expects {expected}, but the client sent {received}")]
    WrongKind {
        /// The event name the client sent.
        name: String,
        /// What the variant decodes from.
        expected: &'static str,
        /// What the client sent.
        received: &'static str,
    },
    /// The JSON does not fit the variant's fields.
    #[error("cannot decode event {name:?} from {value}: {source}")]
    Payload {
        /// The event name the client sent.
        name: String,
        /// The JSON the client sent.
        value: String,
        /// Why it does not fit.
        source: serde_json::Error,
    },
    /// The form fields do not fit the variant's type.
    #[error("cannot decode form event {name:?} from {value:?}: {source}")]
    Form {
        /// The event name the client sent.
        name: String,
        /// The URL-encoded fields the client sent.
        value: String,
        /// Why they do not fit.
        source: serde_html_form::de::Error,
    },
}

/// A value that a template accepts in an event attribute such as `phx-click`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be used as an event",
    note = "use a variant of an enum with `#[derive(Event)]`, or the constant it adds for a form event"
)]
pub trait EventBinding {
    /// How the event is written into the attribute.
    fn binding(&self) -> Binding;
}

impl<T: EventBinding> EventBinding for &T {
    fn binding(&self) -> Binding {
        (*self).binding()
    }
}

/// The name and value that an event attribute sends.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    /// The server event to push, if any.
    pub(crate) name: Option<String>,
    pub(crate) value: Option<Value>,
    /// Client-side commands run after the push.
    pub(crate) commands: Vec<Value>,
}

impl Binding {
    /// Prefixes the name, as a [`Scope`] does.
    pub(crate) fn prefixed(self, prefix: &str) -> Self {
        Self {
            name: self.name.map(|name| format!("{prefix}.{name}")),
            ..self
        }
    }

    /// The client's JS command that sends this event.
    pub(crate) fn command(&self) -> String {
        #[derive(Serialize)]
        struct Push<'a> {
            event: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            value: Option<&'a Value>,
        }
        let push = self.name.as_deref().map(|event| {
            serde_json::to_value((
                "push",
                Push {
                    event,
                    value: self.value.as_ref(),
                },
            ))
            .expect("a string and a JSON value serialize")
        });
        let commands: Vec<&Value> = push.iter().chain(&self.commands).collect();
        serde_json::to_string(&commands).expect("JSON values serialize")
    }
}

/// A form event, used in templates as `phx-submit={TodoEvent::SAVE}`.
///
/// `#[derive(Event)]` adds one for each `#[event(form)]` variant.
#[derive(Clone, Copy, Debug)]
pub struct FormEvent {
    name: &'static str,
}

impl EventBinding for FormEvent {
    fn binding(&self) -> Binding {
        Binding {
            name: Some(self.name.to_owned()),
            value: None,
            commands: Vec::new(),
        }
    }
}

/// Routes the events in a feature's markup to a nested variant.
///
/// `#[derive(Event)]` adds one for each `#[event(nested)]` variant.
#[derive(Clone, Copy, Debug)]
pub struct Scope {
    name: &'static str,
}

impl Scope {
    /// Prefixes every event in `rendered` with this scope's name.
    pub fn scope(&self, rendered: Rendered) -> Rendered {
        rendered.prefixed(self.name)
    }
}

/// Builds a [`FormEvent`] for the derive.
pub const fn form_event(name: &'static str) -> FormEvent {
    FormEvent { name }
}

/// Builds a [`Scope`] for the derive.
pub const fn scope(name: &'static str) -> Scope {
    Scope { name }
}

/// Builds the binding of a payload event for the derive.
///
/// # Panics
///
/// Panics if the fields cannot be represented as JSON, such as a map with non-string keys.
pub fn payload_binding(name: &str, fields: &impl Serialize) -> Binding {
    let value = serde_json::to_value(fields)
        .unwrap_or_else(|error| panic!("the fields of event {name:?} are not valid JSON: {error}"));
    Binding {
        name: Some(name.to_owned()),
        value: Some(value),
        commands: Vec::new(),
    }
}

/// Builds the binding of an event without a value for the derive.
pub fn name_binding(name: &str) -> Binding {
    Binding {
        name: Some(name.to_owned()),
        value: None,
        commands: Vec::new(),
    }
}

/// Prefixes the binding of a nested event for the derive.
pub fn nested_binding(prefix: &str, binding: Binding) -> Binding {
    binding.prefixed(prefix)
}

/// Decodes the fields of a payload event for the derive.
pub fn decode_payload<T: serde::de::DeserializeOwned>(
    name: &str,
    value: EventValue<'_>,
) -> Result<T, EventError> {
    match value {
        EventValue::Json(json) => {
            serde_json::from_str(json.get()).map_err(|source| EventError::Payload {
                name: name.to_owned(),
                value: json.get().to_owned(),
                source,
            })
        }
        EventValue::Form(_) => Err(EventError::WrongKind {
            name: name.to_owned(),
            expected: "a JSON value",
            received: "form fields",
        }),
    }
}

/// Decodes the fields of a form event for the derive.
pub fn decode_form<T: serde::de::DeserializeOwned>(
    name: &str,
    value: EventValue<'_>,
) -> Result<T, EventError> {
    match value {
        EventValue::Form(form) => {
            serde_html_form::from_str(form).map_err(|source| EventError::Form {
                name: name.to_owned(),
                value: form.to_owned(),
                source,
            })
        }
        EventValue::Json(_) => Err(EventError::WrongKind {
            name: name.to_owned(),
            expected: "form fields",
            received: "a JSON value",
        }),
    }
}
