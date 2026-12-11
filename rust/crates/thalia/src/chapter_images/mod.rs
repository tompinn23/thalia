//! Port of lib/thalia/chapter_images.ex, chapter_images/queue.ex.
//! OWNER: wave-2 background-jobs agent.
//!
//! A picture of each of a file's chapters, for a player's chapter menu: one frame a little way
//! into the chapter (10 s, or a quarter of a shorter one), scaled to a fixed width, as JPEG. Kept
//! under `<data_dir>/chapters`, in a folder named after the file's size and mtime and the width,
//! so a changed file or width is made afresh; a `.done` marker is written last.
//!
//! [`generate`] runs ffmpeg once per chapter, seeking to the keyframe before its time, so it
//! reads little of the file. It's for the [`Queue`], never requests: those only read what's made.
//!
//! The settings: `chapter_images_enabled` and `chapter_images_width` (at least 16, rounded down
//! to even).
//!
//! The [`Queue`] makes them in the background, one file at a time, so a request never waits for
//! ffmpeg: the first request for a file's chapters queues it ([`Queue::ensure`]). A file ffmpeg
//! failed on isn't tried again until it changes or the server restarts.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use crate::ffmpeg::Ffmpeg;
use crate::media::{Chapter, MediaFile, MediaStream, StreamType};
use crate::state::AppState;

const DONE: &str = ".done";
const INTO_CHAPTER_MS: i64 = 10_000;
const TIMEOUT: Duration = Duration::from_secs(2 * 60);

/// Why making a file's pictures stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Unavailable(String),
    Failed(String),
}

impl Error {
    pub fn message(&self) -> &str {
        match self {
            Error::Unavailable(m) | Error::Failed(m) => m,
        }
    }
}

/// Whether chapter pictures are made at all.
pub fn enabled(state: &AppState) -> bool {
    state.settings().chapter_images_enabled
}

/// The width pictures are made at.
pub fn width(state: &AppState) -> u32 {
    let width = state.settings().chapter_images_width.max(16);
    width - width % 2
}

/// The file's chapters in order, each with its index: what the API numbers them by.
pub fn chapters(file: &MediaFile) -> Vec<(usize, Chapter)> {
    let mut chapters = file.chapters.clone();
    chapters.sort_by_key(|c| c.start_ms);
    chapters.into_iter().enumerate().collect()
}

fn dir(state: &AppState, file: &MediaFile) -> PathBuf {
    state.config.data_dir().join("chapters").join(format!(
        "f{}-{}-{}-{}",
        file.id,
        file.size_bytes,
        file.mtime.timestamp(),
        width(state)
    ))
}

/// Whether the file's pictures are made, for its current size and mtime and the width.
pub fn ready(state: &AppState, file: &MediaFile) -> bool {
    dir(state, file).join(DONE).exists()
}

/// Chapter `index`'s picture; None until they're made, or when ffmpeg made none for it.
pub fn image(state: &AppState, file: &MediaFile, index: usize) -> Option<PathBuf> {
    let dir = dir(state, file);
    let image = dir.join(format!("{index}.jpg"));
    (dir.join(DONE).exists() && image.is_file()).then_some(image)
}

/// Whether the file can have pictures: it has chapters and video.
pub fn possible(file: &MediaFile) -> bool {
    !file.chapters.is_empty() && video(file).is_some()
}

/// The first real video stream: not the cover art some files carry as one.
fn video(file: &MediaFile) -> Option<&MediaStream> {
    file.streams
        .iter()
        .find(|s| s.stream_type == StreamType::Video && !s.attached_pic)
}

/// Makes the file's pictures; returns at once if they're made. A chapter whose picture would be
/// past the file's end has none; a file with no chapter before its end can't have any.
pub async fn generate(state: &AppState, file: &MediaFile) -> Result<(), Error> {
    let dir = dir(state, file);
    if dir.join(DONE).exists() {
        return Ok(());
    }
    if !possible(file) {
        return Err(Error::Unavailable(format!(
            "{} has no chapters or no video",
            file.path
        )));
    }
    make(state, file, &dir).await
}

async fn make(state: &AppState, file: &MediaFile, dir: &Path) -> Result<(), Error> {
    let cache = dir.parent().expect("the chapters dir has a parent");
    let work = cache.join(format!(".work-{}", uuid::Uuid::new_v4().simple()));
    let io = |e: std::io::Error| Error::Failed(format!("{}: {e}", dir.display()));
    tokio::fs::create_dir_all(&work).await.map_err(io)?;

    let result = async {
        pictures(state, file, &work).await?;
        let mut made = vec![];
        let mut names = tokio::fs::read_dir(&work).await.map_err(io)?;
        while let Some(entry) = names.next_entry().await.map_err(io)? {
            made.push(entry);
        }
        if made.is_empty() {
            return Err(Error::Failed(format!(
                "ffmpeg made no chapter pictures from {}",
                file.path
            )));
        }
        let _ = tokio::fs::remove_dir_all(dir).await;
        tokio::fs::create_dir_all(dir).await.map_err(io)?;
        for entry in made {
            tokio::fs::rename(entry.path(), dir.join(entry.file_name()))
                .await
                .map_err(io)?;
        }
        tokio::fs::write(dir.join(DONE), "").await.map_err(io)
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&work).await;
    result
}

async fn pictures(state: &AppState, file: &MediaFile, work: &Path) -> Result<(), Error> {
    let video = video(file).expect("checked by possible()");
    let width = width(state);
    let ffmpeg = Ffmpeg::from_state(state);
    for (index, chapter) in chapters(file) {
        let at = picture_at(&chapter);
        if !file.duration_ms.is_some_and(|d| at < d) {
            continue;
        }
        // -ss before -i seeks to a keyframe rather than decoding up to the time.
        let mut args: Vec<String> = "-nostdin -hide_banner -v error -y"
            .split(' ')
            .map(String::from)
            .collect();
        args.extend(["-ss".into(), secs(at), "-i".into(), file.path.clone()]);
        args.extend(["-map".into(), format!("0:{}", video.stream_index)]);
        args.extend(["-an", "-sn", "-dn", "-frames:v", "1", "-vf"].map(String::from));
        args.push(format!("scale={width}:-2:flags=bicubic,setsar=1"));
        args.extend(["-q:v", "3"].map(String::from));
        args.push(
            work.join(format!("{index}.jpg"))
                .to_string_lossy()
                .into_owned(),
        );
        ffmpeg
            .run(args, TIMEOUT, (), |_, ()| {})
            .await
            .map_err(|message| {
                Error::Failed(format!("chapter {index} of {}: {message}", file.path))
            })?;
    }
    Ok(())
}

fn picture_at(chapter: &Chapter) -> i64 {
    chapter.start_ms + INTO_CHAPTER_MS.min((chapter.end_ms - chapter.start_ms).max(0) / 4)
}

fn secs(ms: i64) -> String {
    format!("{:.3}", ms as f64 / 1000.0)
}

// --- the queue -------------------------------------------------------------------------------

/// A file as it is: what a failure is of.
type Version = (i64, i64, i64);

fn version(file: &MediaFile) -> Version {
    (file.id, file.size_bytes, file.mtime.timestamp())
}

#[derive(Default)]
struct Inner {
    queue: VecDeque<MediaFile>,
    /// File ids waiting or being made.
    queued: HashSet<i64>,
    running: bool,
    failed: HashSet<Version>,
}

/// Handle kept in `AppState::services`.
pub struct Queue {
    inner: Mutex<Inner>,
}

impl Queue {
    pub fn new() -> Self {
        Queue {
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Queues the file's pictures, unless they're made, can't be made, are queued or being made,
    /// or failed for the file as it is now.
    pub fn ensure(&self, state: &AppState, file: &MediaFile) {
        if !enabled(state) || !possible(file) || ready(state, file) {
            return;
        }
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.queued.contains(&file.id) || inner.failed.contains(&version(file)) {
                return;
            }
            inner.queued.insert(file.id);
            inner.queue.push_back(file.clone());
        }
        next(state);
    }
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

fn next(state: &AppState) {
    let file = {
        let mut inner = state.services.chapter_images.inner.lock().unwrap();
        if inner.running {
            return;
        }
        let Some(file) = inner.queue.pop_front() else {
            return;
        };
        inner.running = true;
        file
    };
    let state = state.clone();
    tokio::spawn(async move {
        let worker = {
            let (state, file) = (state.clone(), file.clone());
            tokio::spawn(async move { generate(&state, &file).await })
        };
        let failed = match worker.await {
            Ok(Ok(())) => false,
            Ok(Err(e)) => {
                tracing::warn!("Chapter pictures for {} failed: {}", file.path, e.message());
                true
            }
            Err(e) => {
                tracing::error!("Chapter pictures for {} crashed: {e}", file.path);
                true
            }
        };
        {
            let mut inner = state.services.chapter_images.inner.lock().unwrap();
            if failed {
                inner.failed.insert(version(&file));
            }
            inner.running = false;
            inner.queued.remove(&file.id);
        }
        next(&state);
    });
}

/// Starts the background work (from `AppState::start`): the queue needs none, it works as files
/// are asked for.
pub async fn start(_state: &AppState) -> anyhow::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests;
