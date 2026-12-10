//! Port of lib/thalia/trickplay/failure.ex.
//!
//! A file ffmpeg could not make trickplay thumbnails for, kept across restarts: a file that
//! failed hasn't changed because the server restarted. A failure is of the file as it was
//! (`size_bytes` and `mtime`); once the file changes it no longer counts.

use sqlx::FromRow;

use crate::db::{Pool, Ts};
use crate::media::MediaFile;

/// A failure that still counts (the file is as it was), with the file's path.
#[derive(Clone, Debug, FromRow)]
pub struct CurrentFailure {
    pub file_id: i64,
    pub message: String,
    pub failed_at: Ts,
    pub path: String,
}

/// Records (or replaces) the failure of `file` as it is now.
pub async fn record(db: &Pool, file: &MediaFile, message: &str) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO trickplay_failures (file_id, size_bytes, mtime, message, failed_at) \
         VALUES (?, ?, ?, ?, ?) ON CONFLICT (file_id) DO UPDATE SET \
         size_bytes = excluded.size_bytes, mtime = excluded.mtime, \
         message = excluded.message, failed_at = excluded.failed_at",
    )
    .bind(file.id)
    .bind(file.size_bytes)
    .bind(file.mtime)
    .bind(message)
    .bind(Ts::now())
    .execute(db)
    .await?;
    Ok(())
}

/// Forgets the failures of these files.
pub async fn delete(db: &Pool, file_ids: &[i64]) -> sqlx::Result<()> {
    for chunk in file_ids.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(", ");
        let sql = format!("DELETE FROM trickplay_failures WHERE file_id IN ({marks})");
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for id in chunk {
            query = query.bind(id);
        }
        query.execute(db).await?;
    }
    Ok(())
}

/// Failures of files that haven't changed since, newest first.
pub async fn current(db: &Pool, limit: Option<i64>) -> sqlx::Result<Vec<CurrentFailure>> {
    sqlx::query_as(
        "SELECT t.file_id, t.message, t.failed_at, f.path FROM trickplay_failures t \
         JOIN media_files f ON f.id = t.file_id AND f.size_bytes = t.size_bytes \
         AND f.mtime = t.mtime ORDER BY t.failed_at DESC, t.file_id DESC LIMIT ?",
    )
    .bind(limit.unwrap_or(-1))
    .fetch_all(db)
    .await
}
