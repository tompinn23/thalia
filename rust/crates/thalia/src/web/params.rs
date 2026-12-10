//! Request parameters the API's handlers share (ThaliaWeb.API.Params): path ids and paging.

use serde::Deserialize;

use crate::error::{ApiError, ApiResult};

/// A path id: 404 for anything but a positive integer.
pub fn id(param: &str) -> ApiResult<i64> {
    match param.parse::<i64>() {
        Ok(n) if n > 0 && !param.starts_with('+') => Ok(n),
        _ => Err(ApiError::not_found()),
    }
}

/// `limit` (1..500, default 100) and `offset` (0.., default 0), as strings in the query.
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
    pub fn page(&self) -> ApiResult<Page> {
        let mut errors = vec![];
        let limit = match self.limit.as_deref() {
            None => 100,
            Some(s) => match s.parse::<i64>() {
                Ok(n) if n < 1 => {
                    errors.push((
                        "limit".into(),
                        vec!["must be greater than or equal to 1".into()],
                    ));
                    0
                }
                Ok(n) if n > 500 => {
                    errors.push((
                        "limit".into(),
                        vec!["must be less than or equal to 500".into()],
                    ));
                    0
                }
                Ok(n) => n,
                Err(_) => {
                    errors.push(("limit".into(), vec!["is invalid".into()]));
                    0
                }
            },
        };
        let offset = match self.offset.as_deref() {
            None => 0,
            Some(s) => match s.parse::<i64>() {
                Ok(n) if n < 0 => {
                    errors.push((
                        "offset".into(),
                        vec!["must be greater than or equal to 0".into()],
                    ));
                    0
                }
                Ok(n) => n,
                Err(_) => {
                    errors.push(("offset".into(), vec!["is invalid".into()]));
                    0
                }
            },
        };
        if errors.is_empty() {
            Ok(Page { limit, offset })
        } else {
            Err(ApiError::invalid(errors))
        }
    }
}
