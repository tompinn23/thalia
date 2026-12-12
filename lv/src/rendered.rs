//! The output of a template, with its fixed and changing parts kept separate.

use std::{borrow::Cow, collections::HashSet, fmt};

use crate::event::{Binding, EventBinding};

/// The markup around a template's dynamic parts.
pub(crate) type Statics = &'static [&'static str];

/// The result of a template. Its [`Display`](fmt::Display) output is HTML.
#[derive(Clone, Debug)]
pub struct Rendered {
    /// Always one longer than `dynamics`.
    pub(crate) statics: Statics,
    pub(crate) dynamics: Vec<Dynamic>,
    /// Whether the template is exactly one element.
    pub(crate) root: bool,
}

/// One changing part of a template.
#[derive(Clone, Debug)]
pub struct Dynamic(pub(crate) DynamicKind);

#[derive(Clone, Debug)]
pub(crate) enum DynamicKind {
    /// HTML that is already escaped.
    Text(String),
    /// Kept structured so that a scope can prefix its name.
    Event(EventAttribute),
    Nested(Rendered),
    Keyed(Vec<(String, Rendered)>),
}

/// An event attribute such as `phx-click`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EventAttribute {
    name: &'static str,
    binding: Binding,
}

impl fmt::Display for EventAttribute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, " {}=\"{}\"", self.name, escape(&self.binding.command()))
    }
}

impl Rendered {
    /// Prefixes the name of every event inside, for [`Scope`](crate::Scope).
    pub(crate) fn prefixed(self, prefix: &str) -> Self {
        Self {
            dynamics: self
                .dynamics
                .into_iter()
                .map(|dynamic| Dynamic(dynamic.0.prefixed(prefix)))
                .collect(),
            ..self
        }
    }
}

impl DynamicKind {
    fn prefixed(self, prefix: &str) -> Self {
        match self {
            Self::Text(html) => Self::Text(html),
            Self::Event(event) => Self::Event(EventAttribute {
                binding: event.binding.prefixed(prefix),
                ..event
            }),
            Self::Nested(rendered) => Self::Nested(rendered.prefixed(prefix)),
            Self::Keyed(rows) => Self::Keyed(
                rows.into_iter()
                    .map(|(key, row)| (key, row.prefixed(prefix)))
                    .collect(),
            ),
        }
    }
}

impl fmt::Display for Rendered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (first, rest) = self
            .statics
            .split_first()
            .expect("a template has at least one static part");
        f.write_str(first)?;
        self.dynamics
            .iter()
            .zip(rest)
            .try_for_each(|(dynamic, fixed)| write!(f, "{dynamic}{fixed}"))
    }
}

impl fmt::Display for Dynamic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            DynamicKind::Text(html) => f.write_str(html),
            DynamicKind::Event(event) => event.fmt(f),
            DynamicKind::Nested(rendered) => rendered.fmt(f),
            DynamicKind::Keyed(rows) => rows.iter().try_for_each(|(_, row)| row.fmt(f)),
        }
    }
}

/// A value that a template accepts as `{value}` between tags.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be used as template content",
    note = "use text, a number, `Rendered`, `keyed(...)`, `raw(...)`, or an `Option` of these"
)]
pub trait Content {
    /// Turns the value into the part of a template that it fills.
    fn into_dynamic(self) -> Dynamic;
}

impl Content for Rendered {
    fn into_dynamic(self) -> Dynamic {
        Dynamic(DynamicKind::Nested(self))
    }
}

/// `None` renders nothing.
impl<T: Content> Content for Option<T> {
    fn into_dynamic(self) -> Dynamic {
        self.map_or_else(|| text(String::new()), Content::into_dynamic)
    }
}

/// Trusted HTML, created with [`raw`].
#[derive(Clone, Debug)]
pub struct Raw(String);

/// Inserts HTML without escaping it. Never pass user input to this function.
pub fn raw(html: impl Into<String>) -> Raw {
    Raw(html.into())
}

impl Content for Raw {
    fn into_dynamic(self) -> Dynamic {
        text(self.0)
    }
}

/// A list of rows, created with [`keyed`].
#[derive(Clone, Debug)]
pub struct Keyed(Vec<(String, Rendered)>);

/// Renders a list. Keys let the client move rows instead of rebuilding them.
///
/// # Panics
///
/// Panics if two items have the same key.
pub fn keyed<T, K: ToString>(
    items: impl IntoIterator<Item = T>,
    key: impl Fn(&T) -> K,
    row: impl Fn(T) -> Rendered,
) -> Keyed {
    let rows: Vec<(String, Rendered)> = items
        .into_iter()
        .map(|item| (key(&item).to_string(), row(item)))
        .collect();
    let mut seen = HashSet::with_capacity(rows.len());
    if let Some((duplicate, _)) = rows.iter().find(|(key, _)| !seen.insert(key)) {
        panic!("duplicate key {duplicate:?} in a keyed list");
    }
    Keyed(rows)
}

impl Content for Keyed {
    fn into_dynamic(self) -> Dynamic {
        Dynamic(DynamicKind::Keyed(self.0))
    }
}

/// A value that a template accepts as `name={value}`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be used as an attribute value",
    note = "use text, a number, `bool`, or an `Option` of these"
)]
pub trait AttributeValue {
    /// Returns the whole attribute, including the space before it.
    fn into_attribute(self, name: &'static str) -> String;
}

/// `true` adds the attribute without a value, and `false` omits it.
impl AttributeValue for bool {
    fn into_attribute(self, name: &'static str) -> String {
        if self {
            format!(" {name}")
        } else {
            String::new()
        }
    }
}

/// `None` omits the attribute.
impl<T: AttributeValue> AttributeValue for Option<T> {
    fn into_attribute(self, name: &'static str) -> String {
        self.map_or_else(String::new, |value| value.into_attribute(name))
    }
}

macro_rules! impl_text {
    ($($type:ty),+ $(,)?) => {$(
        impl Content for $type {
            fn into_dynamic(self) -> Dynamic {
                text(escape(self.as_ref()).into_owned())
            }
        }

        impl AttributeValue for $type {
            fn into_attribute(self, name: &'static str) -> String {
                format!(" {name}=\"{}\"", escape(self.as_ref()))
            }
        }
    )+};
}

impl_text!(&str, String, &String, Cow<'_, str>);

macro_rules! impl_display {
    ($($type:ty),+ $(,)?) => {$(
        impl_display!(@one $type);
        impl_display!(@one &$type);
    )+};
    (@one $type:ty) => {
        impl Content for $type {
            fn into_dynamic(self) -> Dynamic {
                self.to_string().into_dynamic()
            }
        }

        impl AttributeValue for $type {
            fn into_attribute(self, name: &'static str) -> String {
                self.to_string().into_attribute(name)
            }
        }
    };
}

impl_display!(
    char, f32, f64, i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize,
);

fn text(html: String) -> Dynamic {
    Dynamic(DynamicKind::Text(html))
}

/// Escapes text for use between tags and in quoted attributes.
fn escape(text: &str) -> Cow<'_, str> {
    if !text.contains(['&', '<', '>', '"', '\'']) {
        return Cow::Borrowed(text);
    }
    let mut escaped = String::with_capacity(text.len() + 16);
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    Cow::Owned(escaped)
}

/// Builds the result of a template macro.
pub fn template(statics: Statics, dynamics: Vec<Dynamic>, root: bool) -> Rendered {
    assert_eq!(
        statics.len(),
        dynamics.len() + 1,
        "a template needs one more static part than dynamic parts"
    );
    Rendered {
        statics,
        dynamics,
        root,
    }
}

/// Builds a dynamic attribute for a template macro.
pub fn attribute(name: &'static str, value: impl AttributeValue) -> Dynamic {
    text(value.into_attribute(name))
}

/// Builds an event attribute for a template macro.
pub fn event(name: &'static str, value: &impl EventBinding) -> Dynamic {
    Dynamic(DynamicKind::Event(EventAttribute {
        name,
        binding: value.binding(),
    }))
}
