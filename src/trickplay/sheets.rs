//! Trickplay: the small preview frames a player shows while the viewer drags the scrub bar. One
//! frame is taken every interval, scaled to a fixed width and packed into JPEG sprite sheets of
//! columns x rows frames, row by row, as Jellyfin lays them out. They're kept under
//! `<data_dir>/trickplay`.
//!
//! [`Trickplay::generate`] runs ffmpeg once over the whole file and packs the frames into sheets
//! (`image_resizer::sheet`). It's for the workers, never requests: those only read
//! what's made. A file's folder is named after its size and mtime and the settings, so a changed
//! file or a changed setting is made afresh. A `.done` marker, holding how many frames there
//! are, is written last: a folder without one is a failed or interrupted run, and is redone.
//!
//! The settings, read again for every file (`Trickplay::params`): `trickplay_width` (each
//! frame's width in pixels, at least 16, rounded down to even), `trickplay_interval_seconds`
//! (at least 1), `trickplay_columns` and `trickplay_rows` (frames per sheet) and
//! `trickplay_keyframes_only` (decode only keyframes: far faster, but each frame is the keyframe
//! nearest its time, so with keyframes far apart some repeat).

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::image_resizer;
use crate::media::{MediaFile, MediaStream, StreamType};
use crate::trickplay::Trickplay;

const DONE: &str = ".done";
const TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// Where each frame is: frame `n` (from 0, at `n * interval_ms`) is in sheet
/// `n / (columns * rows)`, at column `n % columns` and row `(n / columns) % rows`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub columns: u32,
    pub rows: u32,
    pub interval_ms: i64,
    pub thumbnail_count: i64,
}

impl Layout {
    /// How many sheets the layout has.
    pub fn sheets(&self) -> i64 {
        let per_sheet = i64::from(self.columns) * i64::from(self.rows);
        (self.thumbnail_count + per_sheet - 1) / per_sheet
    }
}

/// Why making a file's trickplay stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MakeError {
    /// The file can't have trickplay (no video, no duration ...).
    Unavailable(String),
    /// ffmpeg or the packing failed.
    Failed(String),
}

/// Why a made layout can't be had.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutError {
    Unavailable(String),
    /// Not made yet.
    NotFound,
}

/// The settings trickplay is made with.
#[derive(Clone, Copy, Debug)]
pub struct Params {
    pub width: u32,
    pub interval_ms: i64,
    pub columns: u32,
    pub rows: u32,
    pub keyframes_only: bool,
}

impl Trickplay {
    /// The settings as they are now, kept to what the code can work with; the settings' own
    /// validation keeps them in range anyway.
    pub fn params(&self) -> Params {
        let s = self.settings.get();
        let width = s.trickplay_width.max(16);
        Params {
            // yuv420 wants even sizes
            width: width - width % 2,
            interval_ms: i64::from(s.trickplay_interval_seconds.max(1)) * 1000,
            columns: s.trickplay_columns.max(1),
            rows: s.trickplay_rows.max(1),
            keyframes_only: s.trickplay_keyframes_only,
        }
    }
}

/// The first real video stream: not the cover art some files carry as one.
fn video(file: &MediaFile) -> Result<&MediaStream, String> {
    file.streams
        .iter()
        .find(|s| s.stream_type == StreamType::Video && !s.attached_pic)
        .ok_or_else(|| "the file has no video".to_string())
}

fn layout_of(file: &MediaFile, video: &MediaStream, params: &Params) -> Result<Layout, String> {
    let duration = match file.duration_ms {
        Some(d) if d > 0 => d,
        _ => return Err("the file has no known duration".into()),
    };
    let (Some(w), Some(h)) = (video.width, video.height) else {
        return Err("the video's size is unknown".into());
    };
    let height =
        (((f64::from(params.width) * h as f64 / w as f64) / 2.0).round() as i64 * 2).max(2);
    let count = (duration + params.interval_ms - 1) / params.interval_ms;
    Ok(Layout {
        width: params.width,
        height: height as u32,
        columns: params.columns,
        rows: params.rows,
        interval_ms: params.interval_ms,
        thumbnail_count: count.max(1),
    })
}

impl Trickplay {
    /// How the file's sheets are laid out; runs no ffmpeg. Err: why it can't have any.
    pub fn layout(&self, file: &MediaFile) -> Result<Layout, String> {
        layout_of(file, video(file)?, &self.params())
    }

    /// The layout of the file's sheets as made: as [`Trickplay::layout`], but with the frames
    /// ffmpeg made, which can be fewer than the container's duration promised. `NotFound` until
    /// they're made.
    pub async fn made_layout(&self, file: &MediaFile) -> Result<Layout, LayoutError> {
        let params = self.params();
        let video = video(file).map_err(LayoutError::Unavailable)?;
        let mut layout = layout_of(file, video, &params).map_err(LayoutError::Unavailable)?;
        let count = tokio::fs::read_to_string(self.dir(file, &params).join(DONE))
            .await
            .map_err(|_| LayoutError::NotFound)?;
        layout.thumbnail_count = count.trim().parse().map_err(|_| LayoutError::NotFound)?;
        Ok(layout)
    }

    /// Where a file's sheets live for these settings.
    fn dir(&self, file: &MediaFile, params: &Params) -> PathBuf {
        dir_of(
            &self.data_dir,
            file.id,
            file.size_bytes,
            file.mtime.timestamp(),
            params,
        )
    }
}

/// [`Trickplay::dir`] from the parts of a file that name it.
pub fn dir_of(data_dir: &Path, id: i64, size_bytes: i64, mtime: i64, params: &Params) -> PathBuf {
    data_dir.join("trickplay").join(format!(
        "f{id}-{size_bytes}-{mtime}-{}-{}-{}x{}",
        params.width, params.interval_ms, params.columns, params.rows
    ))
}

impl Trickplay {
    /// Whether the file's sheets are made, for its current size and mtime and the settings.
    pub fn ready(&self, file: &MediaFile) -> bool {
        self.dir(file, &self.params()).join(DONE).exists()
    }

    /// Sheet `n` (from 0) in the cache. None when the sheets aren't made, or the video ran out
    /// before this sheet.
    pub fn sheet(&self, file: &MediaFile, n: u64) -> Option<PathBuf> {
        let dir = self.dir(file, &self.params());
        let sheet = dir.join(format!("{n}.jpg"));
        (dir.join(DONE).exists() && sheet.is_file()).then_some(sheet)
    }

    /// Makes all the file's sheets, with one ffmpeg run over it; returns at once if they're
    /// made. Takes as long as the file takes to read. `progress` is called with how many of the
    /// file's frames are made, and how many there will be, as they are.
    pub async fn generate(
        &self,
        file: &MediaFile,
        progress: impl Fn(u64, u64) + Send + Sync,
    ) -> Result<(), MakeError> {
        let params = self.params();
        let video = video(file).map_err(MakeError::Unavailable)?;
        let layout = layout_of(file, video, &params).map_err(MakeError::Unavailable)?;
        let dir = self.dir(file, &params);
        if dir.join(DONE).exists() {
            return Ok(());
        }
        self.make_sheets(file, video, &layout, &params, &dir, &progress)
            .await
    }

    async fn make_sheets(
        &self,
        file: &MediaFile,
        video: &MediaStream,
        layout: &Layout,
        params: &Params,
        dir: &Path,
        progress: &(impl Fn(u64, u64) + Send + Sync),
    ) -> Result<(), MakeError> {
        let cache = dir.parent().expect("the trickplay dir has a parent");
        let work = cache.join(format!(".work-{}", uuid::Uuid::new_v4().simple()));
        let failed = |e: std::io::Error| MakeError::Failed(format!("{}: {e}", work.display()));
        tokio::fs::create_dir_all(&work).await.map_err(failed)?;
        let total = layout.thumbnail_count as u64;
        progress(0, total);

        let result = async {
            self.run_ffmpeg(file, video, layout, params, &work, progress)
                .await?;
            let count = stitch(file, &work, layout).await?;
            progress(total, total);
            // Every sheet first, then the marker: a crash between leaves no marker, and it's
            // redone.
            let io = |e: std::io::Error| MakeError::Failed(format!("{}: {e}", dir.display()));
            let _ = tokio::fs::remove_dir_all(dir).await;
            tokio::fs::create_dir_all(dir).await.map_err(io)?;
            let mut names = tokio::fs::read_dir(&work).await.map_err(io)?;
            while let Some(entry) = names.next_entry().await.map_err(io)? {
                let name = entry.file_name();
                if is_sheet_name(&name.to_string_lossy()) {
                    tokio::fs::rename(entry.path(), dir.join(&name))
                        .await
                        .map_err(io)?;
                }
            }
            tokio::fs::write(dir.join(DONE), count.to_string())
                .await
                .map_err(io)
        }
        .await;
        let _ = tokio::fs::remove_dir_all(&work).await;
        result
    }
}

/// `<digits>.jpg`, as the packed sheets are named (the single frames are `t<digits>.jpg`).
fn is_sheet_name(name: &str) -> bool {
    name.strip_suffix(".jpg")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

impl Trickplay {
    /// fps takes one frame per interval. scale to a computed height (not -2), so it matches the
    /// layout players are told. One file per frame rather than ffmpeg's tile filter, whose
    /// progress only moves once a whole sheet is done.
    async fn run_ffmpeg(
        &self,
        file: &MediaFile,
        video: &MediaStream,
        layout: &Layout,
        params: &Params,
        work: &Path,
        progress: &(impl Fn(u64, u64) + Send + Sync),
    ) -> Result<(), MakeError> {
        let total = layout.thumbnail_count as u64;
        let filter = format!(
            "fps=1000/{},scale={}:{}:flags=bicubic,setsar=1",
            layout.interval_ms, layout.width, layout.height
        );
        let mut args: Vec<String> = ["-nostdin", "-hide_banner", "-v", "error", "-y"]
            .map(String::from)
            .to_vec();
        if params.keyframes_only {
            args.extend(["-skip_frame".into(), "nokey".into()]);
        }
        args.extend(["-i".into(), file.path.clone()]);
        args.extend(["-map".into(), format!("0:{}", video.stream_index)]);
        args.extend(["-an", "-sn", "-dn", "-vf"].map(String::from));
        args.push(filter);
        args.extend(["-fps_mode", "passthrough", "-q:v", "2", "-f", "image2"].map(String::from));
        args.extend(["-start_number", "0", "-progress", "pipe:1", "-nostats"].map(String::from));
        args.push(work.join("t%d.jpg").to_string_lossy().into_owned());

        self.ffmpeg
            .run(args, TIMEOUT, (), |line, ()| {
                if let Some(frames) = line.strip_prefix("frame=") {
                    let digits: String = frames
                        .trim_start()
                        .chars()
                        .take_while(char::is_ascii_digit)
                        .collect();
                    if let Ok(done) = digits.parse::<u64>() {
                        progress(done.min(total), total);
                    }
                }
            })
            .await
            .map_err(|e| MakeError::Failed(e.to_string()))
    }
}

/// Packs t0.jpg, t1.jpg ... into 0.jpg, 1.jpg ..., columns x rows frames each, and returns how
/// many frames there were. The duration is the container's: the video can be shorter, and
/// keyframes-only decoding can lose the last frame, so there may be fewer than the layout says.
async fn stitch(file: &MediaFile, work: &Path, layout: &Layout) -> Result<usize, MakeError> {
    let mut frames = vec![];
    loop {
        let frame = work.join(format!("t{}.jpg", frames.len()));
        if !tokio::fs::metadata(&frame).await.is_ok_and(|m| m.is_file()) {
            break;
        }
        frames.push(frame);
    }
    if frames.is_empty() {
        return Err(MakeError::Failed(format!(
            "ffmpeg made no frames from {}",
            file.path
        )));
    }
    let per_sheet = (layout.columns * layout.rows) as usize;
    for (n, chunk) in frames.chunks(per_sheet).enumerate() {
        image_resizer::sheet(
            chunk.to_vec(),
            work.join(format!("{n}.jpg")),
            layout.columns,
            layout.rows,
        )
        .await
        .map_err(|m| MakeError::Failed(format!("libvips: {m}")))?;
    }
    Ok(frames.len())
}
