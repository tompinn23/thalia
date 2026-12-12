//! Field-level validation errors for request bodies.
//!
//! Requests are typed structs (`#[derive(Deserialize)]`); shape and type errors are serde's job
//! (see `web::extract::Json`). What's left is checking values, which collects into
//! [`FieldErrors`] and becomes a 400 "Invalid request" with `details: {field: [messages]}`.
//!
//! ```ignore
//! let mut errors = FieldErrors::new();
//! errors.check(!name.trim().is_empty(), "name", "can't be blank");
//! errors.check(name.chars().count() <= 100, "name", "is too long (at most 100 characters)");
//! errors.into_result()?;
//! ```

use std::fmt;

use crate::error::ApiError;

/// Messages per field, fields in the order they first failed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FieldErrors(Vec<(String, Vec<String>)>);

impl FieldErrors {
    pub fn new() -> Self {
        Self::default()
    }

    /// A single error.
    pub fn one(field: impl Into<String>, message: impl Into<String>) -> Self {
        let mut e = Self::new();
        e.add(field, message);
        e
    }

    pub fn add(&mut self, field: impl Into<String>, message: impl Into<String>) {
        let (field, message) = (field.into(), message.into());
        match self.0.iter_mut().find(|(f, _)| *f == field) {
            Some((_, messages)) => messages.push(message),
            None => self.0.push((field, vec![message])),
        }
    }

    /// Adds `message` for `field` unless `ok`.
    pub fn check(&mut self, ok: bool, field: &str, message: impl Into<String>) {
        if !ok {
            self.add(field, message);
        }
    }

    pub fn has(&self, field: &str) -> bool {
        self.0.iter().any(|(f, _)| f == field)
    }

    pub fn get(&self, field: &str) -> &[String] {
        self.0
            .iter()
            .find(|(f, _)| f == field)
            .map_or(&[], |(_, m)| m.as_slice())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn extend(&mut self, other: FieldErrors) {
        for (field, messages) in other.0 {
            for m in messages {
                self.add(field.clone(), m);
            }
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.0.iter().map(|(f, m)| (f.as_str(), m.as_slice()))
    }

    /// `Ok(())` when nothing failed.
    pub fn into_result(self) -> Result<(), FieldErrors> {
        if self.is_empty() { Ok(()) } else { Err(self) }
    }
}

/// "name can't be blank; password is too short", for HTML pages.
impl fmt::Display for FieldErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for (field, messages) in &self.0 {
            for m in messages {
                if !first {
                    f.write_str("; ")?;
                }
                first = false;
                write!(f, "{} {m}", field.replace('_', " "))?;
            }
        }
        Ok(())
    }
}

impl std::error::Error for FieldErrors {}

impl From<FieldErrors> for ApiError {
    fn from(e: FieldErrors) -> Self {
        ApiError::invalid(e.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_by_field_in_order() {
        let mut e = FieldErrors::new();
        e.check(false, "name", "can't be blank");
        e.check(true, "role", "is invalid");
        e.add("email", "is invalid");
        e.add("name", "is too short");
        assert_eq!(e.get("name"), ["can't be blank", "is too short"]);
        assert!(!e.has("role"));
        assert_eq!(
            e.to_string(),
            "name can't be blank; name is too short; email is invalid"
        );
        let body = ApiError::from(e).body();
        assert_eq!(body["details"]["email"], serde_json::json!(["is invalid"]));
        assert!(FieldErrors::new().into_result().is_ok());
    }
}
