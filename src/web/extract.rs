//! Request-body extractors that answer in the API's error shape instead of axum's plain text.

use axum::extract::rejection::{FormRejection, JsonRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::request::Parts;
use serde::de::DeserializeOwned;

use crate::error::ApiError;

/// A typed JSON body. A body that isn't JSON or doesn't fit `T` (missing field, wrong type,
/// unknown enum value) is a 400 "Invalid request" whose details say what serde said.
pub struct Json<T>(pub T);

impl<S, T> FromRequest<S> for Json<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match axum::Json::<T>::from_request(req, state).await {
            Ok(axum::Json(v)) => Ok(Json(v)),
            Err(e) => Err(json_rejection(e)),
        }
    }
}

/// So a handler can take and return the same `Json`.
impl<T: serde::Serialize> axum::response::IntoResponse for Json<T> {
    fn into_response(self) -> axum::response::Response {
        axum::Json(self.0).into_response()
    }
}

/// A typed query string; a value that doesn't fit `T` is a 400 "Invalid request".
pub struct Query<T>(pub T);

impl<S, T> FromRequestParts<S> for Query<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match axum::extract::Query::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Query(v)) => Ok(Query(v)),
            Err(e) => Err(query_rejection(e)),
        }
    }
}

/// A typed form body, with the same error handling.
pub struct Form<T>(pub T);

impl<S, T> FromRequest<S> for Form<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match axum::Form::<T>::from_request(req, state).await {
            Ok(axum::Form(v)) => Ok(Form(v)),
            Err(e) => Err(form_rejection(e)),
        }
    }
}

fn json_rejection(e: JsonRejection) -> ApiError {
    let message = match &e {
        JsonRejection::JsonDataError(e) => serde_message(&e.body_text()),
        JsonRejection::JsonSyntaxError(_) => "is not valid JSON".to_string(),
        JsonRejection::MissingJsonContentType(_) => "must be sent as application/json".to_string(),
        _ => e.body_text(),
    };
    ApiError::invalid_field("body", &message)
}

fn query_rejection(e: QueryRejection) -> ApiError {
    ApiError::invalid_field("query", &e.body_text())
}

fn form_rejection(e: FormRejection) -> ApiError {
    ApiError::invalid_field("body", &serde_message(&e.body_text()))
}

/// axum prefixes serde's message with its own ("Failed to deserialize the JSON body into the
/// target type: name: invalid type ..."); keep serde's part.
fn serde_message(text: &str) -> String {
    text.split_once("target type: ")
        .map_or(text, |(_, rest)| rest)
        .to_string()
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::http::{Method, StatusCode};
    use axum::routing::post;
    use serde::Deserialize;
    use tower::ServiceExt;

    use super::*;

    #[derive(Deserialize)]
    #[allow(dead_code)]
    struct Body {
        name: String,
        limit: Option<u32>,
    }

    async fn status_and_details(body: &str) -> (StatusCode, serde_json::Value) {
        let app = Router::new().route("/", post(|Json(_b): Json<Body>| async { "ok" }));
        let req = axum::http::Request::builder()
            .method(Method::POST)
            .uri("/")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = http_body_util::BodyExt::collect(res.into_body())
            .await
            .unwrap()
            .to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
        (status, json["details"].clone())
    }

    #[tokio::test]
    async fn bad_bodies_are_invalid_requests() {
        assert_eq!(
            status_and_details(r#"{"name":"x"}"#).await.0,
            StatusCode::OK
        );
        for body in [r#"{"limit":1}"#, r#"{"name":"x","limit":-1}"#, "{"] {
            let (status, details) = status_and_details(body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert!(details["body"][0].is_string(), "{body}: {details}");
        }
    }
}
