//! Where files' main videos have their keyframes: the only places copied video can be cut, so a
//! remux's segments (`transcode`). Done by the library scan and stored (`file_keyframes`) until
//! the file changes.
//!
//! Read from the container's index where it has one (Matroska's Cues: [`probe::index_keyframes`]),
//! which reads only the headers and the index. Else from every packet of the stream
//! ([`probe::keyframes`]), which goes through the whole file (in MP4 the demuxer skips other
//! frames without reading them, so it reads only the keyframes).
//!
//! The index is the muxer's list, not the packets' keyframe flags ffmpeg cuts at, and may leave
//! some out. A remux cut on it checks each segment ffmpeg cuts against it, and on a mismatch
//! marks it bad ([`distrust`]): the next read takes the packets.

use std::collections::HashSet;
use std::path::Path;

use futures::StreamExt;
use sqlx::types::Json;

use crate::db::Pool;
use crate::db::Ts;
use crate::db::models::{FileKeyframes, MediaFile};
use crate::media;
use crate::probe::{FailKind, KeyframeTimes, Probe, ProbeError};

/// What keyframes are stored against: a file's id, path and version. Both the `media_files`
/// row and `media::MediaFile` have it.
pub trait FileVersion: Sync {
    fn file_id(&self) -> i64;
    fn file_path(&self) -> &str;
    fn version(&self) -> (i64, Ts);
}

impl FileVersion for MediaFile {
    fn file_id(&self) -> i64 {
        self.id
    }
    fn file_path(&self) -> &str {
        &self.path
    }
    fn version(&self) -> (i64, Ts) {
        (self.size_bytes, self.mtime)
    }
}

impl FileVersion for crate::media::MediaFile {
    fn file_id(&self) -> i64 {
        self.id
    }
    fn file_path(&self) -> &str {
        &self.path
    }
    fn version(&self) -> (i64, Ts) {
        (self.size_bytes, self.mtime)
    }
}

/// Files read at once: a read from the packets goes through a whole file, so the disk sets the
/// pace.
const CONCURRENCY: usize = 2;

/// Stored keyframe lists: read through the probe, kept per file version in `file_keyframes`.
#[derive(Clone)]
pub struct Keyframes {
    db: Pool,
    probe: Probe,
}

impl Keyframes {
    pub fn new(db: Pool, probe: Probe) -> Self {
        Keyframes { db, probe }
    }

    /// The keyframes of `file`'s stream `stream_index`, in ms of file time: stored, or read now and
    /// stored. A bad index stored is read again from the packets.
    pub async fn fetch(
        &self,
        file: &(impl FileVersion + ?Sized),
        stream_index: i64,
    ) -> Result<FileKeyframes, ProbeError> {
        let stored: Option<FileKeyframes> =
            sqlx::query_as("SELECT * FROM file_keyframes WHERE file_id = ? AND stream_index = ?")
                .bind(file.file_id())
                .bind(stream_index)
                .fetch_optional(&self.db)
                .await
                .map_err(db_error)?;

        if let Some(stored) = stored {
            let current = (stored.size_bytes, stored.mtime) == file.version();
            if current && (stored.source == "index" || stored.source == "packets") {
                return Ok(stored);
            }
            if current && stored.source == "bad_index" {
                let read = self
                    .probe
                    .keyframes(Path::new(file.file_path()), stream_index as i32)
                    .await;
                return self.store(file, stream_index, "packets", read).await;
            }
        }
        self.read(file, stream_index).await
    }

    /// Marks keyframes read from the index as not matching the packets, so the next [`fetch`] (or
    /// scan) reads the packets. Keyframes stored since for another version of the file are left.
    pub async fn distrust(&self, stored: &FileKeyframes) -> sqlx::Result<()> {
        if stored.source != "index" {
            return Ok(());
        }
        sqlx::query(
            "UPDATE file_keyframes SET source = 'bad_index' \
             WHERE file_id = ? AND stream_index = ? AND size_bytes = ? AND mtime = ? AND source = 'index'",
        )
        .bind(stored.file_id)
        .bind(stored.stream_index)
        .bind(stored.size_bytes)
        .bind(stored.mtime)
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// Reads and stores the keyframes of every file in the library whose main video has none stored
    /// for its current version (or a bad index), a couple at a time. Calls `on_progress(done,
    /// total)` from `(0, total)` and then as each file finishes. A file that can't be read is
    /// logged and left for the next scan.
    pub async fn read_library(
        &self,
        library_id: i64,
        mut on_progress: impl FnMut(usize, usize),
    ) -> sqlx::Result<()> {
        let pending = self.pending(library_id).await?;
        let total = pending.len();
        on_progress(0, total);

        let mut reads = futures::stream::iter(pending)
            .map(|(file, index)| async move {
                let _ = self.fetch(&file, index).await;
            })
            .buffer_unordered(CONCURRENCY);
        let mut done = 0;
        while reads.next().await.is_some() {
            done += 1;
            on_progress(done, total);
        }
        Ok(())
    }

    /// The library's probed files with a main video and no keyframes stored for this version of it,
    /// or only a bad index.
    async fn pending(&self, library_id: i64) -> sqlx::Result<Vec<(MediaFile, i64)>> {
        let stored: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT k.file_id, k.stream_index FROM file_keyframes k \
             JOIN media_files f ON f.id = k.file_id \
             WHERE f.library_id = ? AND k.size_bytes = f.size_bytes AND k.mtime = f.mtime \
             AND k.source != 'bad_index'",
        )
        .bind(library_id)
        .fetch_all(&self.db)
        .await?;
        let stored: HashSet<(i64, i64)> = stored.into_iter().collect();

        let files: Vec<MediaFile> = sqlx::query_as(
            "SELECT * FROM media_files WHERE library_id = ? AND probe_error IS NULL ORDER BY path",
        )
        .bind(library_id)
        .fetch_all(&self.db)
        .await?;

        Ok(files
            .into_iter()
            .filter_map(|file| {
                let streams: Vec<media::MediaStream> = file
                    .streams
                    .0
                    .iter()
                    .filter_map(|v| serde_json::from_value(v.clone()).ok())
                    .collect();
                let index = media::MediaStream::main_video(&streams)?.stream_index;
                Some((file, index))
            })
            .filter(|(file, index)| !stored.contains(&(file.id, *index)))
            .collect())
    }

    /// From the index, else (none) from the packets.
    async fn read(
        &self,
        file: &(impl FileVersion + ?Sized),
        stream_index: i64,
    ) -> Result<FileKeyframes, ProbeError> {
        let path = Path::new(file.file_path());
        match self.probe.index_keyframes(path, stream_index as i32).await {
            Err(ProbeError::Failed {
                kind: FailKind::NoIndex,
                ..
            }) => {
                let read = self.probe.keyframes(path, stream_index as i32).await;
                self.store(file, stream_index, "packets", read).await
            }
            result => self.store(file, stream_index, "index", result).await,
        }
    }

    async fn store(
        &self,
        file: &(impl FileVersion + ?Sized),
        stream_index: i64,
        source: &str,
        read: Result<KeyframeTimes, ProbeError>,
    ) -> Result<FileKeyframes, ProbeError> {
        match read {
            Ok(times) => {
                let stored: FileKeyframes = sqlx::query_as(
                    "INSERT INTO file_keyframes (file_id, stream_index, size_bytes, mtime, keyframes_ms, source) \
                     VALUES (?, ?, ?, ?, ?, ?) \
                     ON CONFLICT (file_id, stream_index) DO UPDATE SET size_bytes = excluded.size_bytes, \
                     mtime = excluded.mtime, keyframes_ms = excluded.keyframes_ms, source = excluded.source \
                     RETURNING *",
                )
                .bind(file.file_id())
                .bind(stream_index)
                .bind(file.version().0)
                .bind(file.version().1)
                .bind(Json(times.keyframes_ms))
                .bind(source)
                .fetch_one(&self.db)
                .await
                .map_err(db_error)?;
                Ok(stored)
            }
            Err(error) => {
                tracing::warn!(
                    "Couldn't read the keyframes of {} from its {source}: {error:?}",
                    file.file_path()
                );
                Err(error)
            }
        }
    }
}

/// A database failure while storing: reported as the probe's crash.
fn db_error(e: sqlx::Error) -> ProbeError {
    tracing::error!(error = %e, "keyframes: database error");
    ProbeError::Crashed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Ts;
    use crate::testing;

    const MEDIA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../test/fixtures/media");

    async fn file_row(state: &crate::state::AppState, path: &str) -> MediaFile {
        let now = Ts::now();
        sqlx::query("INSERT INTO libraries (name, type, inserted_at, updated_at, auto_trickplay) VALUES ('L', 'movies', ?, ?, 0)")
            .bind(now)
            .bind(now)
            .execute(&state.db)
            .await
            .unwrap();
        let meta = std::fs::metadata(path).unwrap();
        sqlx::query_as(
            "INSERT INTO media_files (library_id, path, size_bytes, mtime, added_at, updated_at) \
             VALUES (1, ?, ?, ?, ?, ?) RETURNING *",
        )
        .bind(path)
        .bind(meta.len() as i64)
        .bind(now)
        .bind(now)
        .bind(now)
        .fetch_one(&state.db)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn reads_from_the_index_stores_and_goes_to_the_packets_once_distrusted() {
        let t = testing::app().await;
        let file = file_row(&t.state, &format!("{MEDIA}/sample.mkv")).await;

        let first = t.state.keyframes.fetch(&file, 0).await.unwrap();
        // The fixture has no cue index: its packets are read (or its index, if it ever has one).
        assert!(["index", "packets"].contains(&first.source.as_str()));
        assert!(!first.keyframes_ms.0.is_empty());

        // Stored: the same row comes back.
        let again = t.state.keyframes.fetch(&file, 0).await.unwrap();
        assert_eq!(again.keyframes_ms.0, first.keyframes_ms.0);

        t.state.keyframes.distrust(&first).await.unwrap();
        let packets = t.state.keyframes.fetch(&file, 0).await.unwrap();
        assert_eq!(packets.source, "packets");

        // A changed file (size) is read again.
        let mut changed = file.clone();
        changed.size_bytes += 1;
        let reread = t.state.keyframes.fetch(&changed, 0).await.unwrap();
        assert_eq!(reread.size_bytes, changed.size_bytes);
    }
}
