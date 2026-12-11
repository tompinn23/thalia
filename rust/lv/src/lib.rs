//! Server-driven UI for axum, modelled on Phoenix LiveView.

#![warn(missing_docs)]

// Lets the template macros refer to `::lv` inside this crate too.
extern crate self as lv;

mod client;
mod config;
pub mod diff;
mod event;
mod js;
mod links;
mod params;
mod protocol;
mod rendered;
mod routes;
mod runtime;
mod session;
mod view;

pub use config::{Config, ConfigError};
pub use event::{Binding, Event, EventBinding, EventError, EventValue, FormEvent, Scope};
pub use links::{navigate_link, patch_link};
pub use js::Js;
pub use lv_macros::{Event, html, html_file};
pub use params::ParamsError;
pub use rendered::{AttributeValue, Content, Dynamic, Keyed, Raw, Rendered, keyed, raw};
pub use routes::{Layout, LiveRoutes, Page, Shutdown};
pub use view::{LiveView, Mount, Mounted, Update, ViewError, ViewResult};

/// Called by the code that the macros generate.
#[doc(hidden)]
pub mod macro_support {
    pub use serde;

    pub use crate::{
        event::{
            decode_form, decode_payload, form_event, name_binding, nested_binding, payload_binding,
            scope,
        },
        rendered::{attribute, event, template},
    };
}
