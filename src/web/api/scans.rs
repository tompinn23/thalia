//! Library scans ([`crate::scanner`]):
//!
//! * `GET /libraries/{libraryId}/scans` (`listScans`, `library:read`): the newest 20
//! * `POST /libraries/{libraryId}/scans` (`startScan`, `library:manage`): 409 with the queued or
//!   running scan's id in `details.scanId` when there is one
//! * `GET /scans/{scanId}` (`getScan`, `library:read`)
//! * `GET /scans/events` (`scanEvents`, `library:read`): a server-sent event stream, a `scan`
//!   event per change to any scan, the queued and running ones first, and a comment every 15 s
//!   so idle connections survive proxies
//!

use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use bytes::Bytes;
use serde_json::Value;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use crate::db::models::Scan;
use crate::error::{ApiError, ApiResult};
use crate::scanner::{SCANS_TOPIC, Scanner, scan_json};
use crate::state::AppState;
use crate::web::auth::Auth;
use crate::web::params;

const KEEPALIVE: Duration = Duration::from_secs(15);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/libraries/{libraryId}/scans", get(index).post(create))
        .route("/scans/events", get(events))
        .route("/scans/{scanId}", get(show))
}

async fn index(
    State(scanner): State<Scanner>,
    auth: Auth,
    Path(library_id): Path<String>,
) -> ApiResult<Json<Value>> {
    auth.require("library:read")?;
    let id = params::id(&library_id)?;
    let scans = scanner.list_scans(id).await?;
    Ok(Json(scans.iter().map(scan_json).collect()))
}

async fn create(
    State(scanner): State<Scanner>,
    auth: Auth,
    Path(library_id): Path<String>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let scan = scanner.start_scan(id).await?;
    Ok((StatusCode::ACCEPTED, Json(scan_json(&scan))))
}

async fn show(
    State(scanner): State<Scanner>,
    auth: Auth,
    Path(scan_id): Path<String>,
) -> ApiResult<Json<Value>> {
    auth.require("library:read")?;
    let id = params::id(&scan_id)?;
    let scan = scanner
        .get_scan(id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(scan_json(&scan)))
}

async fn events(
    State(scanner): State<Scanner>,
    State(shutdown): State<CancellationToken>,
    auth: Auth,
) -> ApiResult<Response> {
    auth.require("library:read")?;
    // Subscribed before the snapshot, so no change falls between the two.
    let rx = scanner.subscribe();
    let active = scanner.list_active_scans().await?;
    let first: Vec<Bytes> = active.iter().map(event).collect();
    let stream = futures::stream::unfold(
        (first.into_iter(), rx, shutdown),
        |(mut pending, mut rx, shutdown)| async move {
            if let Some(chunk) = pending.next() {
                return Some((Ok::<_, std::io::Error>(chunk), (pending, rx, shutdown)));
            }
            loop {
                let received = tokio::select! {
                    () = shutdown.cancelled() => return None,
                    received = tokio::time::timeout(KEEPALIVE, rx.recv()) => received,
                };
                let chunk = match received {
                    Err(_) => Bytes::from_static(b": keepalive\n\n"),
                    Ok(Ok(e)) if e.topic == SCANS_TOPIC && e.name == "scan" => {
                        payload_event(&e.payload)
                    }
                    Ok(Ok(_)) | Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                    Ok(Err(broadcast::error::RecvError::Closed)) => return None,
                };
                return Some((Ok(chunk), (pending, rx, shutdown)));
            }
        },
    );
    Ok((
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

fn event(scan: &Scan) -> Bytes {
    payload_event(&scan_json(scan))
}

fn payload_event(scan: &Value) -> Bytes {
    let id = scan.get("id").cloned().unwrap_or(Value::Null);
    Bytes::from(format!("event: scan\nid: {id}\ndata: {scan}\n\n"))
}
