//! Errors the API answers with, in calliope's `Error` shape: `{"status", "title", "details"}`.
//! One constructor per case of ThaliaWeb.API.FallbackController, with the same status and title,
//! so handlers end in `?` and clients see what they saw before.

use axum::Json;
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub title: String,
    pub details: Map<String, Value>,
    pub headers: Vec<(HeaderName, HeaderValue)>,
}

impl ApiError {
    pub fn new(status: StatusCode, title: impl Into<String>) -> Self {
        ApiError {
            status,
            title: title.into(),
            details: Map::new(),
            headers: vec![],
        }
    }

    pub fn with_details(mut self, details: Map<String, Value>) -> Self {
        self.details = details;
        self
    }

    pub fn with_header(mut self, name: HeaderName, value: &str) -> Self {
        if let Ok(v) = HeaderValue::from_str(value) {
            self.headers.push((name, v));
        }
        self
    }

    // -- the FallbackController cases --

    pub fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "Not found")
    }
    pub fn not_implemented() -> Self {
        Self::new(StatusCode::NOT_IMPLEMENTED, "Not implemented yet")
    }
    /// Something the request names can't be had, and why (a file with no video has no trickplay).
    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, message)
    }
    /// A segment ffmpeg hasn't written yet: players retry.
    pub fn not_ready() -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, "Not ready yet; try again")
            .with_header(axum::http::header::RETRY_AFTER, "1")
    }
    pub fn forbidden() -> Self {
        Self::new(StatusCode::FORBIDDEN, "Not allowed for this account")
    }
    pub fn wrong_password() -> Self {
        Self::new(StatusCode::FORBIDDEN, "The current password is wrong")
    }
    pub fn built_in() -> Self {
        Self::new(StatusCode::FORBIDDEN, "Built-in apps can't be removed")
    }
    pub fn last_admin() -> Self {
        Self::new(StatusCode::CONFLICT, "There has to be a working admin left")
    }
    pub fn already_scanning(library_id: i64, scan_id: i64) -> Self {
        let mut d = Map::new();
        d.insert("scanId".into(), Value::String(scan_id.to_string()));
        Self::new(
            StatusCode::CONFLICT,
            format!("Library {library_id} is already being scanned (scan {scan_id})"),
        )
        .with_details(d)
    }
    pub fn last_root() -> Self {
        Self::new(StatusCode::CONFLICT, "A library keeps at least one folder")
    }
    pub fn trickplay_disabled() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "Trickplay is turned off on this server",
        )
    }
    pub fn already_set_up() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "Setup is done: there is an account already",
        )
    }
    pub fn wrong_token() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "Wrong setup token; it is in the server's log",
        )
    }
    pub fn too_many_attempts() -> Self {
        Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many wrong setup tokens; try again later",
        )
    }
    pub fn too_many_passwords() -> Self {
        Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many wrong passwords; try again later",
        )
    }
    pub fn locked() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "The setting is set in the server's config, so it can't be changed here",
        )
    }
    /// `{:invalid, message}` and `{:bad_request, message}`.
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }
    pub fn follows_tmdb() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "The collection follows TMDB, so it can't be changed by hand",
        )
    }
    pub fn wrong_item_type() -> Self {
        Self::bad_request("That kind of item can't go in this list")
    }
    pub fn no_episodes() -> Self {
        Self::bad_request("Movies and episodes have no episodes")
    }
    pub fn not_playable() -> Self {
        Self::bad_request("Shows and seasons aren't played themselves; report their episodes")
    }
    /// An HLS session closed while the request waited.
    pub fn gone() -> Self {
        Self::new(StatusCode::GONE, "The session closed")
    }
    pub fn failed(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }
    /// Reading the media file failed: kind is open_failed, no_stream_info or read_failed.
    pub fn read_failed(kind: &str, message: &str) -> Self {
        Self::failed(format!("Reading the file failed ({kind}): {message}"))
    }
    /// probe_crashed or probe_timeout.
    pub fn probe_failed(reason: &str) -> Self {
        Self::failed(format!("Reading the file failed: {reason}"))
    }
    /// An invalid changeset: "Invalid request" with per-field messages,
    /// e.g. `{"limit": ["must be less than or equal to 500"]}`.
    pub fn invalid(fields: impl IntoIterator<Item = (String, Vec<String>)>) -> Self {
        let details = fields.into_iter().map(|(k, v)| (k, json!(v))).collect();
        Self::bad_request("Invalid request").with_details(details)
    }
    pub fn invalid_field(field: &str, message: &str) -> Self {
        Self::invalid([(field.to_string(), vec![message.to_string()])])
    }

    // -- from ThaliaWeb.API.Auth --

    pub fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "Not signed in")
    }
    pub fn first_party_only() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "Only calliope's own apps may manage the account",
        )
    }
    pub fn admin_only() -> Self {
        Self::new(StatusCode::FORBIDDEN, "Only admins may do this")
    }
    pub fn insufficient_scope(scope: &str) -> Self {
        Self::new(StatusCode::FORBIDDEN, format!("Needs the {scope} scope")).with_header(
            axum::http::header::WWW_AUTHENTICATE,
            &format!(r#"Bearer realm="calliope", error="insufficient_scope", scope="{scope}""#),
        )
    }

    /// The `{status, title, details}` body.
    pub fn body(&self) -> Value {
        json!({ "status": self.status.as_u16(), "title": self.title, "details": self.details })
    }
}

/// The title, and for invalid fields what was wrong with them.
impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.title)?;
        if !self.details.is_empty() {
            write!(f, ": {}", Value::Object(self.details.clone()))?;
        }
        Ok(())
    }
}

impl std::error::Error for ApiError {}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = self.body();
        let mut res = (self.status, Json(body)).into_response();
        for (k, v) in self.headers {
            res.headers_mut().append(k, v);
        }
        res
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        match e {
            sqlx::Error::RowNotFound => ApiError::not_found(),
            e => {
                tracing::error!(error = %e, "database error");
                ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error")
            }
        }
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        tracing::error!(error = %format!("{e:#}"), "internal error");
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error")
    }
}

/// `None` from a "get" function is a 404, as in the FallbackController.
pub trait OrNotFound<T> {
    fn or_not_found(self) -> ApiResult<T>;
}

impl<T> OrNotFound<T> for Option<T> {
    fn or_not_found(self) -> ApiResult<T> {
        self.ok_or_else(ApiError::not_found)
    }
}

/// The body ThaliaWeb.ErrorJSON renders for a bare status (unknown routes, crashes).
pub fn status_body(status: StatusCode) -> Value {
    json!({
        "status": status.as_u16(),
        "title": status.canonical_reason().unwrap_or("Error"),
        "details": {}
    })
}
