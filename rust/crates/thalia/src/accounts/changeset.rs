//! What Ecto changesets did for the sign-in code: casting request params and collecting
//! per-field errors with Ecto's messages, so invalid input gets the same
//! `{"title": "Invalid request", "details": {"username": [...]}}` as before.

use serde_json::{Map, Value};

use crate::error::ApiError;

/// Params as Ecto casts them: string keys to JSON values (form params are all strings).
pub type Attrs = Map<String, Value>;

/// Per-field error messages, fields in the order they first failed. Within a field the newest
/// message comes first, as `Ecto.Changeset.traverse_errors/2` lists them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Errors(pub Vec<(String, Vec<String>)>);

impl Errors {
    pub fn add(&mut self, field: &str, message: impl Into<String>) {
        let message = message.into();
        match self.0.iter_mut().find(|(f, _)| f == field) {
            Some((_, messages)) => messages.insert(0, message),
            None => self.0.push((field.to_string(), vec![message])),
        }
    }

    pub fn has(&self, field: &str) -> bool {
        self.0.iter().any(|(f, _)| f == field)
    }

    pub fn get(&self, field: &str) -> &[String] {
        self.0
            .iter()
            .find(|(f, _)| f == field)
            .map(|(_, m)| m.as_slice())
            .unwrap_or(&[])
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn merge(&mut self, other: Errors) {
        for (field, messages) in other.0 {
            for m in messages.into_iter().rev() {
                self.add(&field, m);
            }
        }
    }

    /// One line for a page: "username has already been taken; password should be ...".
    pub fn to_sentence(&self) -> String {
        let mut lines: Vec<String> = vec![];
        for (field, messages) in &self.0 {
            for m in messages {
                let line = format!("{} {m}", humanize(field));
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
        }
        lines.join("; ")
    }
}

fn humanize(field: &str) -> String {
    let s = field.replace('_', " ");
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => s,
    }
}

impl From<Errors> for ApiError {
    /// FallbackController's `{:error, %Ecto.Changeset{}}`: 400 "Invalid request".
    fn from(errors: Errors) -> Self {
        ApiError::invalid(errors.0)
    }
}

/// What `cast/3` made of one param.
#[derive(Clone, Debug, PartialEq)]
pub enum Cast<T> {
    /// Not in the params: no change.
    Absent,
    /// Given as null or blank: a change to nil.
    Nil,
    Value(T),
    /// The wrong type ("is invalid").
    Invalid,
}

impl<T> Cast<T> {
    pub fn value(self) -> Option<T> {
        match self {
            Cast::Value(v) => Some(v),
            _ => None,
        }
    }
}

/// A `:string` field. Ecto's default `empty_values` turn "" and whitespace into nil.
pub fn cast_string(attrs: &Attrs, key: &str) -> Cast<String> {
    match attrs.get(key) {
        None => Cast::Absent,
        Some(Value::Null) => Cast::Nil,
        Some(Value::String(s)) if s.trim().is_empty() => Cast::Nil,
        Some(Value::String(s)) => Cast::Value(s.clone()),
        Some(_) => Cast::Invalid,
    }
}

/// An `{:array, :string}` field.
pub fn cast_strings(attrs: &Attrs, key: &str) -> Cast<Vec<String>> {
    match attrs.get(key) {
        None => Cast::Absent,
        Some(Value::Null) => Cast::Nil,
        Some(Value::Array(items)) => {
            let strings: Option<Vec<String>> =
                items.iter().map(|v| v.as_str().map(String::from)).collect();
            match strings {
                Some(s) => Cast::Value(s),
                None => Cast::Invalid,
            }
        }
        Some(_) => Cast::Invalid,
    }
}

/// Ecto's `validate_length` counts graphemes; characters are close enough here.
pub fn length(s: &str) -> usize {
    s.chars().count()
}

/// `validate_length(field, min:, max:)` for a string that changed.
pub fn validate_length(
    errors: &mut Errors,
    field: &str,
    value: &str,
    min: Option<usize>,
    max: Option<usize>,
) {
    let n = length(value);
    if let Some(min) = min
        && n < min
    {
        errors.add(field, format!("should be at least {min} character(s)"));
    } else if let Some(max) = max
        && n > max
    {
        errors.add(field, format!("should be at most {max} character(s)"));
    }
}
