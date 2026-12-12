//! StreamController: direct play (`streamFile`), `GET` and `HEAD /files/{fileId}/stream`: a media
//! file's bytes exactly as they are on disk, with range requests so players can seek.
//!
//! * `Range` gets 206 with `Content-Range` (see [`crate::web::byte_range`]); a range past the
//!   end gets 416
//! * the ETag and Last-Modified come from the file on disk now (size and modified time), not from
//!   the last scan, so a replaced file is never stitched together from two versions: `If-Range`
//!   with an old validator gets the whole new file
//! * `If-None-Match` / `If-Modified-Since` get 304
//!
//! Players send the bearer token, the browser its session cookie, or anything handed the playback
//! response's URL its media token (`?t=`).
//!

use std::io::SeekFrom;
use std::path::Path as FsPath;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use bytes::Bytes;
use chrono::{DateTime, NaiveDateTime, Utc};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::error::{ApiError, ApiResult};
use crate::media::Media;
use crate::state::AppState;
use crate::web::auth::Auth;
use crate::web::byte_range::{self, ByteRange};
use crate::web::params;

pub fn routes() -> Router<AppState> {
    Router::new().route("/files/{fileId}/stream", get(show))
}

const CONTENT_TYPES: &[(&str, &str)] = &[
    ("mkv", "video/x-matroska"),
    ("mk3d", "video/x-matroska"),
    ("webm", "video/webm"),
    ("mp4", "video/mp4"),
    ("m4v", "video/mp4"),
    ("mov", "video/quicktime"),
    ("avi", "video/x-msvideo"),
    ("wmv", "video/x-ms-wmv"),
    ("ts", "video/mp2t"),
    ("m2ts", "video/mp2t"),
    ("mts", "video/mp2t"),
    ("mpg", "video/mpeg"),
    ("mpeg", "video/mpeg"),
    ("flv", "video/x-flv"),
    ("ogv", "video/ogg"),
    ("3gp", "video/3gpp"),
];

async fn show(
    State(media): State<Media>,
    auth: Auth,
    method: Method,
    Path(file_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    auth.require("playback")?;
    let id = params::id(&file_id)?;
    let path = media.file_path(id).await?;
    let (size, mtime) = stat(&path)?;
    let etag = format!("\"{size:X}-{mtime:X}\"");

    let mut base = HeaderMap::new();
    base.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    base.insert(header::ETAG, value(&etag));
    base.insert(header::LAST_MODIFIED, value(&http_date(mtime)));
    base.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-cache"),
    );

    if not_modified(&headers, &etag, mtime) {
        return Ok((StatusCode::NOT_MODIFIED, base).into_response());
    }
    let range = range(&headers, &etag, mtime, size);
    send_range(&path, size, range, base, method == Method::HEAD).await
}

fn value(s: &str) -> HeaderValue {
    HeaderValue::from_str(s).unwrap_or_else(|_| HeaderValue::from_static(""))
}

// The file as it is on disk now; 404 when it's gone since the scan, or isn't a plain file.
// Anything else (it can't be read) is the server's problem.
fn stat(path: &FsPath) -> ApiResult<(u64, i64)> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_file() => {
            let modified = m.modified().map_err(|e| {
                anyhow::anyhow!("could not read modified time of {}: {e}", path.display())
            })?;
            Ok((m.len(), DateTime::<Utc>::from(modified).timestamp()))
        }
        Ok(_) => Err(ApiError::not_found()),
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                || e.raw_os_error() == Some(libc::ENOTDIR) =>
        {
            Err(ApiError::not_found())
        }
        Err(e) => {
            Err(anyhow::anyhow!("could not read file info of {}: {e}", path.display()).into())
        }
    }
}

async fn send_range(
    path: &FsPath,
    size: u64,
    range: ByteRange,
    mut headers: HeaderMap,
    head: bool,
) -> ApiResult<Response> {
    let (status, offset, length) = match range {
        ByteRange::Unsatisfiable => {
            let error = ApiError::new(
                StatusCode::RANGE_NOT_SATISFIABLE,
                format!("Range not satisfiable: the file is {size} bytes"),
            );
            let mut response = (headers, error).into_response();
            response
                .headers_mut()
                .insert(header::CONTENT_RANGE, value(&format!("bytes */{size}")));
            return Ok(response);
        }
        ByteRange::Whole => (StatusCode::OK, 0, size),
        ByteRange::Partial(first, last) => (StatusCode::PARTIAL_CONTENT, first, last - first + 1),
    };
    if status == StatusCode::PARTIAL_CONTENT {
        headers.insert(
            header::CONTENT_RANGE,
            value(&format!("bytes {offset}-{}/{size}", offset + length - 1)),
        );
    }
    headers.insert(header::CONTENT_TYPE, value(content_type(path)));
    headers.insert(header::CONTENT_DISPOSITION, value(&disposition(path)));
    headers.insert(header::CONTENT_LENGTH, value(&length.to_string()));

    let body = if head {
        Body::empty()
    } else {
        let mut file = tokio::fs::File::open(path)
            .await
            .map_err(|e| anyhow::anyhow!("could not open {}: {e}", path.display()))?;
        file.seek(SeekFrom::Start(offset))
            .await
            .map_err(|e| anyhow::anyhow!("could not seek in {}: {e}", path.display()))?;
        Body::from_stream(file_stream(file, length))
    };
    Ok((status, headers, body).into_response())
}

/// `length` bytes from where `file` is, in chunks.
fn file_stream(
    file: tokio::fs::File,
    length: u64,
) -> impl futures::Stream<Item = std::io::Result<Bytes>> + Send {
    const CHUNK: u64 = 256 * 1024;
    futures::stream::try_unfold((file, length), |(mut file, left)| async move {
        if left == 0 {
            return Ok(None);
        }
        let mut buf = vec![0; CHUNK.min(left) as usize];
        let n = file.read(&mut buf).await?;
        if n == 0 {
            // The file got shorter since it was looked at: the response ends early.
            return Ok(None);
        }
        buf.truncate(n);
        Ok(Some((Bytes::from(buf), (file, left - n as u64))))
    })
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

// The Range header, honoured only when If-Range (if sent) names this version.
fn range(headers: &HeaderMap, etag: &str, mtime: i64, size: u64) -> ByteRange {
    let holds = match header_str(headers, header::IF_RANGE).map(str::trim) {
        None => true,
        // A strong comparison: a weak tag never matches.
        Some(tag) if tag.starts_with('"') => tag == etag,
        Some(tag) if tag.starts_with("W/") => false,
        Some(date) => parse_http_date(date) == Some(mtime),
    };
    if holds {
        byte_range::parse(header_str(headers, header::RANGE), size)
    } else {
        ByteRange::Whole
    }
}

// RFC 9110 §13.2.2: If-None-Match wins over If-Modified-Since when both are sent.
fn not_modified(headers: &HeaderMap, etag: &str, mtime: i64) -> bool {
    if let Some(tags) = headers.get(header::IF_NONE_MATCH) {
        return tags.to_str().unwrap_or("").split(',').any(|t| {
            let t = t.trim();
            let t = t.strip_prefix("W/").unwrap_or(t);
            t == "*" || t == etag
        });
    }
    match header_str(headers, header::IF_MODIFIED_SINCE).and_then(parse_http_date) {
        Some(since) => mtime <= since,
        None => false,
    }
}

fn content_type(path: &FsPath) -> &'static str {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    CONTENT_TYPES
        .iter()
        .find(|(e, _)| *e == extension)
        .map_or("application/octet-stream", |(_, t)| t)
}

// inline, so a browser plays it, with the real name for "save as".
fn disposition(path: &FsPath) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ascii: String = name
        .chars()
        .map(|c| {
            if (' '..='~').contains(&c) && c != '"' && c != '\\' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    format!("inline; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

// IMF-fixdate (RFC 9110 §5.6.7), as Last-Modified is written.
fn http_date(posix: i64) -> String {
    DateTime::from_timestamp(posix, 0)
        .unwrap_or_default()
        .format("%a, %d %b %Y %H:%M:%S GMT")
        .to_string()
}

// The IMF-fixdate form only (the obsolete ones are long gone); None for anything else.
fn parse_http_date(text: &str) -> Option<i64> {
    let text = text.trim();
    let rest = text.strip_suffix(" GMT")?;
    let (weekday, rest) = rest.split_once(", ")?;
    if weekday.len() != 3 || rest.len() != 20 {
        return None;
    }
    NaiveDateTime::parse_from_str(rest, "%d %b %Y %H:%M:%S")
        .ok()
        .map(|t| t.and_utc().timestamp())
}

#[cfg(test)]
mod tests;
