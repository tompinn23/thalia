//! ScanController: library scans ([`crate::libraries`]):
//!
//! * `GET /libraries/{libraryId}/scans` (`listScans`, `library:read`): the newest 20
//! * `POST /libraries/{libraryId}/scans` (`startScan`, `library:manage`): 409 with the queued or
//!   running scan's id in `details.scanId` when there is one
//! * `GET /scans/{scanId}` (`getScan`, `library:read`)
//! * `GET /scans/events` (`scanEvents`, `library:read`): a server-sent event stream, a `scan`
//!   event per change to any scan, the queued and running ones first, and a comment every 15 s
//!   so idle connections survive proxies
//!
//! OWNER: wave-1 media-core agent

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

use crate::db::models::Scan;
use crate::error::{ApiError, ApiResult};
use crate::libraries::{self, SCANS_TOPIC, scan_json};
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
    State(state): State<AppState>,
    auth: Auth,
    Path(library_id): Path<String>,
) -> ApiResult<Json<Value>> {
    auth.require("library:read")?;
    let id = params::id(&library_id)?;
    let scans = libraries::list_scans(&state, &auth, id).await?;
    Ok(Json(scans.iter().map(scan_json).collect()))
}

async fn create(
    State(state): State<AppState>,
    auth: Auth,
    Path(library_id): Path<String>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    auth.require("library:manage")?;
    let id = params::id(&library_id)?;
    let scan = libraries::start_scan(&state, &auth, id).await?;
    Ok((StatusCode::ACCEPTED, Json(scan_json(&scan))))
}

async fn show(
    State(state): State<AppState>,
    auth: Auth,
    Path(scan_id): Path<String>,
) -> ApiResult<Json<Value>> {
    auth.require("library:read")?;
    let id = params::id(&scan_id)?;
    let scan = libraries::get_scan(&state, &auth, id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(scan_json(&scan)))
}

async fn events(State(state): State<AppState>, auth: Auth) -> ApiResult<Response> {
    auth.require("library:read")?;
    // Subscribed before the snapshot, so no change falls between the two.
    let rx = state.events.subscribe();
    let active = libraries::list_active_scans(&state, &auth).await?;
    let first: Vec<Bytes> = active.iter().map(event).collect();
    let stream = futures::stream::unfold(
        (first.into_iter(), rx),
        |(mut pending, mut rx)| async move {
            if let Some(chunk) = pending.next() {
                return Some((Ok::<_, std::io::Error>(chunk), (pending, rx)));
            }
            loop {
                match tokio::time::timeout(KEEPALIVE, rx.recv()).await {
                    Err(_) => {
                        return Some((Ok(Bytes::from_static(b": keepalive\n\n")), (pending, rx)));
                    }
                    Ok(Ok(e)) if e.topic == SCANS_TOPIC && e.name == "scan" => {
                        return Some((Ok(payload_event(&e.payload)), (pending, rx)));
                    }
                    Ok(Ok(_)) | Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                    Ok(Err(broadcast::error::RecvError::Closed)) => return None,
                }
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
