//! The part of Thalia.Keyframes a remux needs: `fetch/2` and `distrust/1`, on the
//! `file_keyframes` table. The scanner agent owns `crate::keyframes` (the library-wide reads);
//! this is a private copy of the two functions until the integrator dedupes them.
//!
//! Keyframes are read from the container's index where it has one (Matroska's Cues), which
//! reads only the headers and the index; else from every packet of the stream. The index is the
//! muxer's list, not the packets' keyframe flags ffmpeg cuts at, and may leave some out: a remux
//! cut on it checks each segment ffmpeg cuts against it, and on a mismatch marks it bad
//! ([`distrust`]), so the next read takes the packets.

use std::path::Path;

use sqlx::types::Json;

use crate::db::models::FileKeyframes;
use crate::media::MediaFile;
use crate::probe::{self, FailKind, KeyframeTimes, ProbeError};
use crate::state::AppState;

/// The keyframes of `file`'s stream `stream_index`, in ms of file time: stored, or read now and
/// stored. A bad index stored is read again from the packets.
pub async fn fetch(
    state: &AppState,
    file: &MediaFile,
    stream_index: i64,
) -> Result<FileKeyframes, ProbeError> {
    let stored: Option<FileKeyframes> =
        sqlx::query_as("SELECT * FROM file_keyframes WHERE file_id = ? AND stream_index = ?")
            .bind(file.id)
            .bind(stream_index)
            .fetch_optional(state.db())
            .await
            .map_err(db_error)?;
    let path = Path::new(&file.path);
    match stored {
        Some(s)
            if s.size_bytes == file.size_bytes
                && s.mtime == file.mtime
                && (s.source == "index" || s.source == "packets") =>
        {
            Ok(s)
        }
        Some(s)
            if s.size_bytes == file.size_bytes
                && s.mtime == file.mtime
                && s.source == "bad_index" =>
        {
            let read = probe::keyframes(state, path, stream_index as i32).await;
            store(state, file, stream_index, "packets", read).await
        }
        _ => match probe::index_keyframes(state, path, stream_index as i32).await {
            Err(ProbeError::Failed {
                kind: FailKind::NoIndex,
                ..
            }) => {
                let read = probe::keyframes(state, path, stream_index as i32).await;
                store(state, file, stream_index, "packets", read).await
            }
            result => store(state, file, stream_index, "index", result).await,
        },
    }
}

/// Marks keyframes read from the index as not matching the packets, so the next [`fetch`] (or
/// scan) reads the packets. Keyframes stored since for another version of the file are left.
pub async fn distrust(state: &AppState, stored: &FileKeyframes) {
    if stored.source != "index" {
        return;
    }
    let result = sqlx::query(
        "UPDATE file_keyframes SET source = 'bad_index' WHERE file_id = ? AND stream_index = ? \
         AND size_bytes = ? AND mtime = ? AND source = 'index'",
    )
    .bind(stored.file_id)
    .bind(stored.stream_index)
    .bind(stored.size_bytes)
    .bind(stored.mtime)
    .execute(state.db())
    .await;
    if let Err(e) = result {
        tracing::error!(error = %e, "marking keyframes as a bad index failed");
    }
}

async fn store(
    state: &AppState,
    file: &MediaFile,
    stream_index: i64,
    source: &str,
    read: Result<KeyframeTimes, ProbeError>,
) -> Result<FileKeyframes, ProbeError> {
    match read {
        Ok(times) => sqlx::query_as(
            "INSERT INTO file_keyframes (file_id, stream_index, size_bytes, mtime, keyframes_ms, source) \
             VALUES (?, ?, ?, ?, ?, ?) \
             ON CONFLICT (file_id, stream_index) DO UPDATE SET size_bytes = excluded.size_bytes, \
             mtime = excluded.mtime, keyframes_ms = excluded.keyframes_ms, source = excluded.source \
             RETURNING *",
        )
        .bind(file.id)
        .bind(stream_index)
        .bind(file.size_bytes)
        .bind(file.mtime)
        .bind(Json(times.keyframes_ms))
        .bind(source)
        .fetch_one(state.db())
        .await
        .map_err(db_error),
        Err(e) => {
            tracing::warn!(
                "Couldn't read the keyframes of {} from its {source}: {e}",
                file.path
            );
            Err(e)
        }
    }
}

fn db_error(e: sqlx::Error) -> ProbeError {
    tracing::error!(error = %e, "keyframes: database error");
    ProbeError::Failed {
        kind: FailKind::ReadFailed,
        message: format!("database error: {e}"),
    }
}
