//! What the API's handlers share: path ids and paging.

use serde::Deserialize;

use crate::error::{ApiError, ApiResult};
use crate::validation::FieldErrors;

/// A path id: 404 for anything but a positive integer.
pub fn id(param: &str) -> ApiResult<i64> {
    match param.parse::<i64>() {
        Ok(n) if n > 0 && !param.starts_with('+') => Ok(n),
        _ => Err(ApiError::not_found()),
    }
}

/// `limit` (1..=500, default 100) and `offset` (0.., default 0). They arrive as strings so that
/// a bad one is a field error rather than a failed extraction.
#[derive(Debug, Default, Deserialize)]
pub struct PageQuery {
    pub limit: Option<String>,
    pub offset: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    pub limit: i64,
    pub offset: i64,
}

impl PageQuery {
    pub fn page(&self) -> Result<Page, FieldErrors> {
        let mut errors = FieldErrors::new();
        let limit = number(&mut errors, "limit", self.limit.as_deref(), 1, 500, 100);
        let offset = number(
            &mut errors,
            "offset",
            self.offset.as_deref(),
            0,
            i64::MAX,
            0,
        );
        errors.into_result()?;
        Ok(Page { limit, offset })
    }
}

fn number(
    errors: &mut FieldErrors,
    field: &str,
    value: Option<&str>,
    min: i64,
    max: i64,
    default: i64,
) -> i64 {
    let Some(value) = value else { return default };
    match value.parse::<i64>() {
        Ok(n) if n < min => errors.add(field, format!("must be at least {min}")),
        Ok(n) if n > max => errors.add(field, format!("must be at most {max}")),
        Ok(n) => return n,
        Err(_) => errors.add(field, "is not a number"),
    }
    default
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(limit: Option<&str>, offset: Option<&str>) -> PageQuery {
        PageQuery {
            limit: limit.map(String::from),
            offset: offset.map(String::from),
        }
    }

    #[test]
    fn defaults_and_bounds() {
        assert_eq!(
            query(None, None).page().unwrap(),
            Page {
                limit: 100,
                offset: 0
            }
        );
        assert_eq!(
            query(Some("500"), Some("7")).page().unwrap(),
            Page {
                limit: 500,
                offset: 7
            }
        );
        let e = query(Some("0"), Some("-1")).page().unwrap_err();
        assert!(e.has("limit") && e.has("offset"));
        assert!(query(Some("501"), None).page().unwrap_err().has("limit"));
        assert!(query(None, Some("x")).page().unwrap_err().has("offset"));
    }

    #[test]
    fn ids_are_positive_integers() {
        assert_eq!(id("12").unwrap(), 12);
        for bad in ["0", "-3", "+3", "x", ""] {
            assert!(id(bad).is_err(), "{bad}");
        }
    }
}
