//! One device streaming one file over HLS: a tokio task owning the
//! playlists and the ffmpeg run writing the segments. Started by [`super::start_session`], found
//! by id in [`super::Sessions`].
//!
//! Every run is cut on the same boundaries, fixed when the session starts
//! ([`super::segmenting`]), so a run can be killed and another started at any segment and the
//! segments still fit one playlist. That makes ffmpeg disposable: a run reads ahead of the player
//! up to the read-ahead and is stopped there, and is killed and restarted at a seek.
//!
//! Each ffmpeg run belongs to a task of its own, which forwards its lines to the session as
//! messages and kills it when told to (or when the session goes). On each `-progress` block, and
//! when a run exits, callers waiting for a segment that is now written get their answer. A run is
//! killed and its exit awaited before the next starts, so two runs never write the same files.
//!
//! A session nobody asks anything of for a minute stops its ffmpeg (a paused player resumes by
//! asking again), and is closed after ten.
//!
//! A remux cut on keyframes from the container's index checks every segment ffmpeg cuts, as its
//! own playlist lists them, against the boundaries: the index is the muxer's list, and one
//! keyframe it leaves out shifts every segment after it. On a mismatch the index is marked bad,
//! ffmpeg is stopped and the keyframes are read from the packets (players asking meanwhile wait,
//! then retry). The playlist the player has stays: when each of its segments starts on a real
//! keyframe, as it does when the index only left some out, the session cuts on the real
//! keyframes from then on. Otherwise it fails, and the next play uses the packets'.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use regex::Regex;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::Sessions;
use super::capabilities::Caps;
use super::plan::{BurnText, Plan};
use super::playlist;
use super::segmenting::{self, Segments};
use crate::db::models::FileKeyframes;
use crate::ffmpeg::Ffmpeg;
use crate::ffmpeg::{self, FfmpegProcess};
use crate::keyframes::Keyframes;
use crate::media::MediaFile;
use crate::playback::decision::Decision;
use crate::probe::ProbeError;

// A segment no further than this past where the run is gets waited for; further is a seek.
const WAIT_AHEAD_MS: i64 = 2 * 6 * 1000;
// A run's clock may run this far past what it has written: the segment being made, and the
// encoder's lag. Its position is held to that, so a stalled video encoder isn't taken for
// progress.
const WRITE_LAG_MS: i64 = 2 * 6 * 1000;
const IDLE_STOP: Duration = Duration::from_secs(60);
const IDLE_CLOSE: Duration = Duration::from_secs(10 * 60);
const IDLE_CHECK: Duration = Duration::from_secs(10);
const KEPT_LINES: usize = 20;
// A cut's length in ffmpeg's playlist against the boundaries': both are from the same
// timestamps, so this covers only their rounding to ms.
const CUT_TOLERANCE_MS: i64 = 2;
// ffmpeg saying the GPU, not the file, is what's failing: it hangs, or the device is lost.
static GPU_FAULT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)GPU Hang|MFX_ERR_GPU_HANG|MFX_ERR_DEVICE_FAILED|Error during QSV decoding|device lost")
        .unwrap()
});
static FFMPEG_CUT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^#EXTINF:([0-9.]+),\s*\n([^#\s][^\r\n]*)").unwrap());

/// Why a wait for a segment (or init.mp4) gave no file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WaitError {
    /// No such segment in the playlist (or init.mp4 of MPEG-TS segments).
    NotFound,
    /// Not written within the wait.
    Timeout,
    /// The session closed meanwhile.
    Closed,
    /// The session failed: why.
    Failed(String),
}

/// What a session's owner may ask of it. Cheap to clone; the session goes on without it.
#[derive(Clone)]
pub struct SessionHandle {
    pub owner_id: i64,
    tx: mpsc::UnboundedSender<Msg>,
}

enum Msg {
    Master(String, oneshot::Sender<String>),
    Media(String, oneshot::Sender<String>),
    Segment(i64, oneshot::Sender<Result<Vec<PathBuf>, WaitError>>),
    Init(oneshot::Sender<Result<PathBuf, WaitError>>),
    Close(oneshot::Sender<()>),
    Line(u64, String),
    Exit(u64, i32),
    Reread(Result<FileKeyframes, String>),
}

impl SessionHandle {
    /// The master playlist, naming `index.m3u8` next to it, with `query` after it (see
    /// [`SessionHandle::media_playlist`]). None when the session has closed.
    pub async fn master_playlist(&self, query: &str) -> Option<String> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(Msg::Master(query.into(), tx)).ok()?;
        rx.await.ok()
    }

    /// The media playlist: every segment, named `<n>.m4s` or `<n>.ts`, with `query` after each
    /// URI: "" or `?t=<token>`. None when the session has closed.
    pub async fn media_playlist(&self, query: &str) -> Option<String> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(Msg::Media(query.into(), tx)).ok()?;
        rx.await.ok()
    }

    /// Playlist segment `n`'s files, once written: one cut segment, or for a remux a run of them
    /// joined, to be sent one after another (fMP4 fragments and TS packets just concatenate). A
    /// segment not written yet is waited for up to `timeout`, starting a run there if none is
    /// about to write it.
    pub async fn segment(&self, n: i64, timeout: Duration) -> Result<Vec<PathBuf>, WaitError> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(Msg::Segment(n, tx))
            .map_err(|_| WaitError::Closed)?;
        wait(rx, timeout).await
    }

    /// The fMP4 initialisation segment, once the first run has written it.
    pub async fn init_segment(&self, timeout: Duration) -> Result<PathBuf, WaitError> {
        let (tx, rx) = oneshot::channel();
        self.tx.send(Msg::Init(tx)).map_err(|_| WaitError::Closed)?;
        wait(rx, timeout).await
    }

    /// Ends the session: its ffmpeg is stopped and its segments deleted (waited for).
    pub async fn close(&self) {
        let (tx, rx) = oneshot::channel();
        if self.tx.send(Msg::Close(tx)).is_ok() {
            let _ = tokio::time::timeout(Duration::from_secs(30), rx).await;
        }
    }
}

// The session answers when the files are written; the caller gives up after timeout.
async fn wait<T>(
    rx: oneshot::Receiver<Result<T, WaitError>>,
    timeout: Duration,
) -> Result<T, WaitError> {
    match tokio::time::timeout(timeout, rx).await {
        Err(_) => Err(WaitError::Timeout),
        Ok(Err(_)) => Err(WaitError::Closed),
        Ok(Ok(result)) => result,
    }
}

/// What a session starts with.
pub struct Options {
    pub id: String,
    pub owner_id: i64,
    pub file: MediaFile,
    pub decision: Decision,
    /// The files of a text subtitle the decision burns in, else None.
    pub burn_text: Option<BurnText>,
    pub boundaries: Vec<i64>,
    /// The stored keyframes the boundaries came from when read from the container's index.
    pub index_keyframes: Option<FileKeyframes>,
    pub start_ms: i64,
    pub dir: PathBuf,
    pub capabilities: Arc<Caps>,
}

/// What a session task needs from the server.
pub struct Deps {
    pub ffmpeg: Ffmpeg,
    pub keyframes: Keyframes,
    /// The registry the session leaves when it ends.
    pub sessions: Sessions,
}

/// Starts the session's task, its first segments already being written.
pub fn start(deps: Deps, options: Options) -> SessionHandle {
    let (tx, rx) = mpsc::unbounded_channel();
    let handle = SessionHandle {
        owner_id: options.owner_id,
        tx: tx.clone(),
    };
    let session = Session::new(deps, options, tx);
    tokio::spawn(session.run(rx));
    handle
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Starting,
    Running,
    Stopped,
    Failed,
    Rereading,
}

struct Run {
    id: u64,
    cancel: CancellationToken,
    task: JoinHandle<()>,
    start: usize,
    seek_ms: i64,
    clock_ms: i64,
    next_unwritten: usize,
    lines: VecDeque<String>,
    tag: String,
}

struct Killing {
    id: u64,
    task: JoinHandle<()>,
}

enum Reread {
    Reading,
    Read(Vec<i64>),
}

enum Waiter {
    Init(oneshot::Sender<Result<PathBuf, WaitError>>),
    Segment(usize, oneshot::Sender<Result<Vec<PathBuf>, WaitError>>),
}

impl Waiter {
    fn closed(&self) -> bool {
        match self {
            Waiter::Init(tx) => tx.is_closed(),
            Waiter::Segment(_, tx) => tx.is_closed(),
        }
    }
}

struct Session {
    deps: Deps,
    id: String,
    tx: mpsc::UnboundedSender<Msg>,
    file: MediaFile,
    decision: Decision,
    burn_text: Option<BurnText>,
    capabilities: Arc<Caps>,
    // set once the GPU failed to decode this file: every later run decodes in software
    software_decode: bool,
    boundaries: Vec<i64>,
    index_keyframes: Option<FileKeyframes>,
    groups: Vec<usize>,
    dir: PathBuf,
    start_ms: i64,
    read_ahead_ms: i64,
    // the ffmpeg run writing segments, and one being killed (its exit awaited)
    run: Option<Run>,
    killing: Option<Killing>,
    // where to start a run once the one being killed has gone
    pending: Option<usize>,
    status: Status,
    failure: Option<String>,
    // the cut segment the player is at, for the read-ahead
    requested: usize,
    // callers waiting for files
    waiters: Vec<Waiter>,
    // re-reading the keyframes after the index proved wrong
    reread: Option<Reread>,
    last_access: Instant,
    runs: u64,
    tag: String,
}

impl Session {
    fn new(deps: Deps, o: Options, tx: mpsc::UnboundedSender<Msg>) -> Session {
        let copy_video = o.decision.video.as_ref().is_some_and(|v| v.copy);
        let groups = if copy_video {
            segmenting::group_starts(&o.boundaries, segmenting::MIN_REMUX_SEGMENT_MS)
        } else {
            (0..o.boundaries.len()).collect()
        };
        let tag = format!("session {}", &o.id[..8.min(o.id.len())]);
        Session {
            deps,
            id: o.id,
            tx,
            read_ahead_ms: 2_000 * super::plan::burst_seconds(o.decision.method),
            file: o.file,
            decision: o.decision,
            burn_text: o.burn_text,
            capabilities: o.capabilities,
            software_decode: false,
            boundaries: o.boundaries,
            index_keyframes: o.index_keyframes,
            groups,
            dir: o.dir,
            start_ms: o.start_ms,
            run: None,
            killing: None,
            pending: None,
            status: Status::Starting,
            failure: None,
            requested: 0,
            waiters: vec![],
            reread: None,
            last_access: Instant::now(),
            runs: 0,
            tag,
        }
    }

    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Msg>) {
        let start = self.group_start(self.cut_at(self.start_ms));
        tracing::info!(
            "{}: {} of {} from {} s; {} segments ({} in the playlist)",
            self.tag,
            self.decision.method.as_str(),
            self.file.path,
            seconds(self.cut_ms(start)),
            self.boundaries.len(),
            self.groups.len()
        );
        // Segments ready before the player asks, and init.mp4 for the master playlist.
        self.requested = start;
        self.start_run(start, "start");

        let mut idle_check =
            tokio::time::interval_at(tokio::time::Instant::now() + IDLE_CHECK, IDLE_CHECK);
        let mut closed: Option<oneshot::Sender<()>> = None;
        loop {
            tokio::select! {
                msg = rx.recv() => match msg {
                    None => break,
                    Some(Msg::Close(done)) => {
                        closed = Some(done);
                        break;
                    }
                    Some(msg) => self.handle(msg).await,
                },
                _ = idle_check.tick() => {
                    let idle = self.last_access.elapsed();
                    if idle > IDLE_CLOSE {
                        tracing::info!("{}: closing after {} s idle", self.tag, idle.as_secs());
                        break;
                    } else if idle > IDLE_STOP && self.run.is_some() {
                        self.kill("player idle");
                        self.status = Status::Stopped;
                    }
                }
            }
        }
        self.terminate().await;
        if let Some(done) = closed {
            let _ = done.send(());
        }
    }

    // Kills ffmpeg, deletes the segments and leaves the registry. Waiting callers get `closed`
    // as their senders go.
    async fn terminate(mut self) {
        self.deps.sessions.remove(&self.id);
        self.waiters.clear();
        let mut tasks = vec![];
        if let Some(run) = self.run.take() {
            run.cancel.cancel();
            tasks.push(run.task);
        }
        if let Some(killing) = self.killing.take() {
            tasks.push(killing.task);
        }
        for task in tasks {
            let _ = tokio::time::timeout(Duration::from_secs(10), task).await;
        }
        if let Err(e) = std::fs::remove_dir_all(&self.dir)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("{}: deleting {} failed: {e}", self.tag, self.dir.display());
        }
        tracing::info!("{}: closed after {} run(s)", self.tag, self.runs);
    }

    async fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Master(query, reply) => {
                self.touch();
                let plan = self.plan(0);
                let _ = reply.send(playlist::master(
                    &plan,
                    &self.file,
                    &format!("index.m3u8{query}"),
                ));
            }
            Msg::Media(query, reply) => {
                self.touch();
                let starts: Vec<i64> = self.groups.iter().map(|g| self.cut_ms(*g)).collect();
                let _ = reply.send(playlist::media(
                    &starts,
                    self.file.duration_ms.unwrap_or(0),
                    self.segments(),
                    self.start_ms,
                    &query,
                ));
            }
            Msg::Segment(n, reply) => self.segment(n, reply),
            Msg::Init(reply) => self.init(reply),
            Msg::Line(id, line) => {
                if self.run.as_ref().is_some_and(|r| r.id == id) {
                    self.line(line).await;
                }
                // else: a killed run's lines, still coming after it was replaced
            }
            Msg::Exit(id, status) => {
                if self.run.as_ref().is_some_and(|r| r.id == id) {
                    self.exited(status);
                    self.answer_waiters();
                } else if self.killing.as_ref().is_some_and(|k| k.id == id) {
                    // The killed run has gone: start the next, if one is wanted.
                    let pending = self.pending.take();
                    self.killing = None;
                    self.rebase_when_stopped();
                    if let Some(n) = pending {
                        self.start_run(n, "after a seek");
                    }
                    self.answer_waiters();
                }
            }
            // The keyframes, read from the packets after the index proved wrong.
            Msg::Reread(result) => {
                if matches!(self.reread, Some(Reread::Reading)) {
                    match result {
                        Ok(stored) => {
                            self.reread = Some(Reread::Read(stored.keyframes_ms.0));
                            self.rebase_when_stopped();
                        }
                        Err(why) => {
                            self.reread = None;
                            let message = format!(
                                "Reading the keyframes of {} from its packets failed: {why}",
                                self.file.path
                            );
                            self.fail(message);
                        }
                    }
                    self.answer_waiters();
                }
            }
            Msg::Close(_) => unreachable!("handled by the loop"),
        }
    }

    fn segment(&mut self, n: i64, reply: oneshot::Sender<Result<Vec<PathBuf>, WaitError>>) {
        if self.status == Status::Failed {
            let _ = reply.send(Err(WaitError::Failed(
                self.failure.clone().unwrap_or_default(),
            )));
            return;
        }
        if n < 0 || n as usize >= self.groups.len() {
            let _ = reply.send(Err(WaitError::NotFound));
            return;
        }
        let n = n as usize;
        self.touch();
        // The cuts move once the keyframes are read: answered after.
        if self.status == Status::Rereading {
            self.waiters.push(Waiter::Segment(n, reply));
            return;
        }
        let cuts = self.cuts(n);
        match cuts.clone().find(|c| !self.cut_path(*c).exists()) {
            None => {
                let last = cuts.end - 1;
                let _ = reply.send(Ok(cuts.map(|c| self.cut_path(c)).collect()));
                self.requested = last;
                self.resume(last);
            }
            Some(missing) => {
                self.requested = missing;
                self.request(missing);
                self.waiters.push(Waiter::Segment(n, reply));
            }
        }
    }

    fn init(&mut self, reply: oneshot::Sender<Result<PathBuf, WaitError>>) {
        if self.status == Status::Failed {
            let _ = reply.send(Err(WaitError::Failed(
                self.failure.clone().unwrap_or_default(),
            )));
            return;
        }
        if self.segments() == Segments::Ts {
            let _ = reply.send(Err(WaitError::NotFound));
            return;
        }
        self.touch();
        if self.status == Status::Rereading {
            self.waiters.push(Waiter::Init(reply));
            return;
        }
        if self.init_written() {
            let _ = reply.send(Ok(self.dir.join(segmenting::INIT_SEGMENT)));
        } else {
            if self.run.is_none() && self.killing.is_none() {
                self.start_run(self.requested, "init.mp4 asked for, nothing running");
            }
            self.waiters.push(Waiter::Init(reply));
        }
    }

    async fn line(&mut self, line: String) {
        if let Some(us) = line.strip_prefix("out_time_us=") {
            if let Ok(us) = us.parse::<i64>()
                && us >= 0
                && let Some(run) = &mut self.run
            {
                run.clock_ms = run.seek_ms + us / 1000;
            }
        } else if line.starts_with("progress=") {
            self.progressed(line == "progress=end");
            self.check_cuts().await;
            self.answer_waiters();
        } else if ffmpeg::progress_line(&line) {
        } else if GPU_FAULT.is_match(&line) {
            let tag = self.run.as_ref().map(|r| r.tag.clone()).unwrap_or_default();
            tracing::warn!("{tag}: ffmpeg reports a GPU fault: {line}");
            self.gpu_fault();
        } else if let Some(run) = &mut self.run {
            tracing::debug!("{}: {line}", run.tag);
            if run.lines.len() == KEPT_LINES {
                run.lines.pop_front();
            }
            run.lines.push_back(line);
        }
    }

    fn exited(&mut self, status: i32) {
        let Some(run) = self.run.take() else { return };
        let lines = run.lines.iter().cloned().collect::<Vec<_>>().join("\n");
        if status == 0 {
            tracing::info!("{}: finished, to {} s", run.tag, seconds(run.clock_ms));
            // wrote its range to the end of the file
            self.status = Status::Stopped;
        } else if !self.software_decode && self.plan(run.start).decodes_on_gpu() {
            // An unprobed profile, a GPU at its session limit, a driver hiccup: software can
            // still do it.
            tracing::warn!(
                "{}: ffmpeg exited with {status} decoding on the GPU; retrying in software:\n{lines}",
                run.tag
            );
            self.software_decode = true;
            self.start_run(run.start, "software decode after the GPU run failed");
        } else {
            let why = if lines.is_empty() {
                format!("ffmpeg exited with {status}")
            } else {
                format!("ffmpeg exited with {status}:\n{lines}")
            };
            self.fail(why);
        }
    }

    // ---- runs ----

    // What to do for a request of cut segment n that isn't written: wait for the run that is
    // about to write it, else start one there.
    fn request(&mut self, n: usize) {
        match &self.run {
            Some(run) if n >= run.start => {
                if self.cut_ms(n) - self.position(run) > WAIT_AHEAD_MS {
                    self.restart(n, &format!("seek to segment {n}"));
                }
            }
            _ => self.restart(n, &format!("segment {n} asked for")),
        }
    }

    // With no run, start one at the first missing segment after n once the player is within
    // half the read-ahead of it. Half, not all: a run stopped at the full read-ahead would
    // otherwise be restarted at the very next request, and stopped again a segment later.
    fn resume(&mut self, n: usize) {
        if self.run.is_some()
            || self.killing.is_some()
            || matches!(self.status, Status::Failed | Status::Rereading)
        {
            return;
        }
        let last = self.boundaries.len();
        let missing = (n + 1..last).find(|c| !self.cut_path(*c).exists());
        if let Some(missing) = missing
            && self.cut_ms(missing) - self.cut_ms(n) <= self.read_ahead_ms / 2
        {
            self.start_run(missing, &format!("player at segment {n}"));
        }
    }

    fn restart(&mut self, n: usize, why: &str) {
        match (&self.run, &self.killing) {
            (None, None) => self.start_run(n, why),
            (None, Some(_)) => self.pending = Some(n),
            _ => {
                self.kill(why);
                self.pending = Some(n);
            }
        }
    }

    // A playlist segment of several joined cut segments must come from one run: a second run's
    // audio doesn't continue the first's, so a run starts where its playlist segment does.
    fn start_run(&mut self, wanted: usize, why: &str) {
        let start = self.group_start(wanted);
        let plan = self.plan(start);
        if let Err(e) = std::fs::create_dir_all(&self.dir) {
            self.fail(format!("creating {} failed: {e}", self.dir.display()));
            return;
        }
        let args = plan.args();
        let process = match self.deps.ffmpeg.open(&args) {
            Ok(p) => p,
            Err(e) => {
                self.fail(e.to_string());
                return;
            }
        };
        self.runs += 1;
        let number = self.runs;
        let tag = format!("{} run {number}", self.tag);
        tracing::info!(
            "{tag}: started at segment {start} ({} s): {why}; {}",
            seconds(plan.seek_ms),
            plan.describe()
        );
        tracing::debug!("{tag}: ffmpeg {}", args.join(" "));
        let cancel = CancellationToken::new();
        let task = tokio::spawn(follow(process, number, cancel.clone(), self.tx.clone()));
        self.run = Some(Run {
            id: number,
            cancel,
            task,
            start,
            seek_ms: plan.seek_ms,
            clock_ms: plan.seek_ms,
            next_unwritten: start,
            lines: VecDeque::new(),
            tag,
        });
        self.status = Status::Starting;
    }

    // Kills the run; its exit, awaited as a message, lets the next one start.
    fn kill(&mut self, why: &str) {
        if let Some(run) = self.run.take() {
            tracing::info!(
                "{}: stopped ({why}) at {} s",
                run.tag,
                seconds(run.clock_ms)
            );
            run.cancel.cancel();
            self.killing = Some(Killing {
                id: run.id,
                task: run.task,
            });
        }
    }

    fn progressed(&mut self, ended: bool) {
        let Some(run) = &self.run else { return };
        let at = self.position(run);
        let next = self.next_unwritten(run);
        let ahead = at - self.cut_ms(self.requested);
        if let Some(run) = &mut self.run {
            run.next_unwritten = next;
        }
        self.status = Status::Running;
        if !ended && ahead > self.read_ahead_ms {
            self.kill(&format!("read-ahead: {} s ahead", seconds(ahead)));
            self.status = Status::Stopped;
        }
    }

    // How far into the file a run has got: its clock, held to just past the last segment it
    // has written; and at least everything before the first one it hasn't written.
    fn position(&self, run: &Run) -> i64 {
        let next = self.next_unwritten(run);
        if next >= self.boundaries.len() {
            run.clock_ms
        } else {
            let cut = self.cut_ms(next);
            run.clock_ms.min(cut + WRITE_LAG_MS).max(cut)
        }
    }

    fn next_unwritten(&self, run: &Run) -> usize {
        let last = self.boundaries.len();
        (run.next_unwritten..last)
            .find(|c| !self.cut_path(*c).exists())
            .unwrap_or(last)
    }

    fn fail(&mut self, why: String) {
        tracing::warn!("{} failed: {why}", self.tag);
        self.kill("session failed");
        self.status = Status::Failed;
        self.failure = Some(why);
    }

    // Re-reads the keyframes when ffmpeg cut a segment where the index's don't say: see the
    // module doc. A run's first cut starts where its seek landed, which isn't the index's
    // doing, and the file's last runs to its end, so neither is checked.
    async fn check_cuts(&mut self) {
        if self.index_keyframes.is_none() {
            return;
        }
        let Ok(text) = std::fs::read_to_string(self.dir.join(segmenting::FFMPEG_PLAYLIST)) else {
            return;
        };
        let last = self.boundaries.len() - 1;
        let why = ffmpeg_cuts(&text)
            .into_iter()
            .skip(1)
            .find_map(|(n, ms)| self.cut_mismatch(n, ms, last));
        if let Some(why) = why {
            self.reread(why).await;
        }
    }

    fn cut_mismatch(&self, n: usize, ms: i64, last: usize) -> Option<String> {
        if n > last {
            return Some(format!(
                "ffmpeg cut segment {n}, past the index's {} keyframes",
                last + 1
            ));
        }
        if n == last {
            return None;
        }
        let expected = self.cut_ms(n + 1) - self.cut_ms(n);
        ((ms - expected).abs() > CUT_TOLERANCE_MS).then(|| {
            format!("ffmpeg cut segment {n} {ms} ms long, where the index says {expected} ms")
        })
    }

    async fn reread(&mut self, why: String) {
        let Some(stored) = self.index_keyframes.take() else {
            return;
        };
        if let Err(e) = self.deps.keyframes.distrust(&stored).await {
            tracing::error!(error = %e, "keyframes: database error");
        }
        let index = self
            .decision
            .video
            .as_ref()
            .map(|v| v.stream_index)
            .unwrap_or(0);
        tracing::warn!(
            "{}: the keyframes in {}'s index don't match its video: {why}. Reading them from its packets",
            self.tag,
            self.file.path
        );
        let keyframes = self.deps.keyframes.clone();
        let file = self.file.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let read = tokio::spawn(async move {
                keyframes
                    .fetch(&file, index)
                    .await
                    .map_err(|e: ProbeError| e.to_string())
            })
            .await
            .unwrap_or_else(|e| Err(format!("crashed: {e}")));
            let _ = tx.send(Msg::Reread(read));
        });
        self.kill("index keyframes wrong");
        self.status = Status::Rereading;
        self.pending = None;
        self.reread = Some(Reread::Reading);
    }

    // Cuts on the keyframes read, once the killed run has gone (it could still write a segment
    // under the old numbering). Every playlist segment must start on one of them: the player has
    // the playlist, so its segments' times can't move.
    fn rebase_when_stopped(&mut self) {
        if self.killing.is_some() || !matches!(self.reread, Some(Reread::Read(_))) {
            return;
        }
        let Some(Reread::Read(keyframes)) = self.reread.take() else {
            return;
        };
        let duration = self.file.duration_ms.unwrap_or(0);
        let boundaries: Vec<i64> = segmenting::keyframe_boundaries(&keyframes)
            .into_iter()
            .filter(|b| *b < duration)
            .collect();
        let starts: Vec<i64> = self.groups.iter().map(|g| self.cut_ms(*g)).collect();
        let at = self.cut_ms(self.requested);
        match match_starts(&starts, &boundaries) {
            Ok(groups) => {
                let _ = std::fs::remove_dir_all(&self.dir);
                self.boundaries = boundaries;
                self.groups = groups;
                self.status = Status::Stopped;
                let requested = self.cut_at(at);
                tracing::info!(
                    "{}: {} keyframes read from the packets, {} segments; the playlist stays",
                    self.tag,
                    keyframes.len(),
                    self.boundaries.len()
                );
                self.requested = requested;
                self.start_run(requested, "keyframes read from the packets");
            }
            Err(ms) => {
                let why = format!(
                    "The keyframes in {}'s index don't match its video, and the playlist has a \
                     segment at {} s, where the video has no keyframe. Play it again: its \
                     keyframes are now read from the packets.",
                    self.file.path,
                    seconds(ms)
                );
                self.fail(why);
            }
        }
    }

    // Answers every caller whose files are written; on failure, all of them.
    fn answer_waiters(&mut self) {
        match self.status {
            Status::Failed => {
                let why = self.failure.clone().unwrap_or_default();
                for w in self.waiters.drain(..) {
                    match w {
                        Waiter::Init(tx) => {
                            let _ = tx.send(Err(WaitError::Failed(why.clone())));
                        }
                        Waiter::Segment(_, tx) => {
                            let _ = tx.send(Err(WaitError::Failed(why.clone())));
                        }
                    }
                }
            }
            // Nothing is ready while the cuts are about to move.
            Status::Rereading => {}
            _ => {
                // A caller that gave up (its wait timed out) has nothing more to wait for.
                let waiters: Vec<Waiter> = self.waiters.drain(..).filter(|w| !w.closed()).collect();
                for w in waiters {
                    match w {
                        Waiter::Init(tx) => {
                            if self.init_written() {
                                let _ = tx.send(Ok(self.dir.join(segmenting::INIT_SEGMENT)));
                            } else {
                                self.waiters.push(Waiter::Init(tx));
                            }
                        }
                        Waiter::Segment(n, tx) => {
                            let cuts = self.cuts(n);
                            if cuts.clone().all(|c| self.cut_path(c).exists()) {
                                let _ = tx.send(Ok(cuts.map(|c| self.cut_path(c)).collect()));
                            } else {
                                self.waiters.push(Waiter::Segment(n, tx));
                            }
                        }
                    }
                }
            }
        }
    }

    // The cut segments playlist segment n joins.
    fn cuts(&self, n: usize) -> std::ops::Range<usize> {
        let from = self.groups[n];
        let to = self
            .groups
            .get(n + 1)
            .copied()
            .unwrap_or(self.boundaries.len());
        from..to
    }

    // ffmpeg writes init.mp4 in place (temp_file only covers media segments), so it exists,
    // empty, well before it's complete: it is once it has bytes and a media segment exists,
    // since ffmpeg finishes it before the first segment.
    fn init_written(&self) -> bool {
        match std::fs::metadata(self.dir.join(segmenting::INIT_SEGMENT)) {
            Ok(m) if m.len() > 0 => std::fs::read_dir(&self.dir).is_ok_and(|entries| {
                entries.flatten().any(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .ends_with(segmenting::extension(Segments::Fmp4))
                })
            }),
            _ => false,
        }
    }

    // ---- helpers ----

    fn plan(&self, start: usize) -> Plan {
        let plan = Plan::new(
            &self.file,
            &self.decision,
            self.burn_text.as_ref(),
            &self.boundaries,
            start,
            &self.dir.to_string_lossy(),
            self.capabilities.clone(),
        );
        if self.software_decode {
            plan.with_software_decode()
        } else {
            plan
        }
    }

    // ffmpeg doesn't exit when the GPU fails: it retries every packet and writes nothing, so
    // waiting for it to fail never comes. Decode in software from the first segment not written.
    fn gpu_fault(&mut self) {
        let Some(run) = &self.run else { return };
        if self.software_decode || !self.plan(run.start).decodes_on_gpu() {
            return;
        }
        let next = self.next_unwritten(run);
        self.software_decode = true;
        self.restart(next, "software decode after the GPU faulted");
    }

    fn segments(&self) -> Segments {
        self.decision.segments()
    }

    fn cut_ms(&self, n: usize) -> i64 {
        self.boundaries[n]
    }

    fn cut_path(&self, n: usize) -> PathBuf {
        self.dir.join(segmenting::segment_name(n, self.segments()))
    }

    // The cut segment holding this position.
    fn cut_at(&self, ms: i64) -> usize {
        self.boundaries
            .iter()
            .take_while(|b| **b <= ms)
            .count()
            .max(1)
            - 1
    }

    // The cut segment the playlist segment holding cut n starts at.
    fn group_start(&self, n: usize) -> usize {
        self.groups
            .iter()
            .copied()
            .take_while(|g| *g <= n)
            .last()
            .unwrap_or(0)
    }

    fn touch(&mut self) {
        self.last_access = Instant::now();
    }
}

// Forwards a run's lines to its session, and its exit status; kills it when cancelled (or when
// the session goes, as dropping the process kills it).
async fn follow(
    mut process: FfmpegProcess,
    id: u64,
    cancel: CancellationToken,
    tx: mpsc::UnboundedSender<Msg>,
) {
    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                let _ = process.kill().await;
                let _ = tx.send(Msg::Exit(id, 137));
                return;
            }
            line = process.next_line() => match line {
                Some(line) => {
                    if tx.send(Msg::Line(id, line)).is_err() {
                        return;
                    }
                }
                None => break,
            }
        }
    }
    let status = tokio::select! {
        _ = cancel.cancelled() => {
            let _ = process.kill().await;
            137
        }
        status = process.wait() => status.map(ffmpeg::exit_code).unwrap_or(-1),
    };
    let _ = tx.send(Msg::Exit(id, status));
}

// Each playlist segment's start (ascending) as an index into the boundaries (ascending), to
// within the rounding of either to ms; else the first start without a keyframe.
fn match_starts(starts: &[i64], boundaries: &[i64]) -> Result<Vec<usize>, i64> {
    let mut groups = vec![];
    let mut i = 0;
    let mut s = 0;
    while s < starts.len() {
        let ms = starts[s];
        let Some(&boundary) = boundaries.get(i) else {
            return Err(ms);
        };
        if (boundary - ms).abs() <= CUT_TOLERANCE_MS {
            groups.push(i);
            i += 1;
            s += 1;
        } else if boundary < ms {
            i += 1;
        } else {
            return Err(ms);
        }
    }
    Ok(groups)
}

// The cut segments ffmpeg's own playlist lists, in order: (n, length in ms).
fn ffmpeg_cuts(playlist: &str) -> Vec<(usize, i64)> {
    FFMPEG_CUT
        .captures_iter(playlist)
        .filter_map(|c| {
            let seconds: f64 = c[1].parse().ok()?;
            let name = Path::new(&c[2]).file_name()?.to_string_lossy().into_owned();
            let digits: String = name.chars().take_while(|ch| ch.is_ascii_digit()).collect();
            Some((digits.parse().ok()?, (seconds * 1000.0).round() as i64))
        })
        .collect()
}

fn seconds(ms: i64) -> String {
    format!("{:.1}", ms as f64 / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_playlist_starts_to_keyframes() {
        assert_eq!(
            match_starts(&[0, 2000, 6000], &[0, 2000, 4000, 6001, 8000]),
            Ok(vec![0, 1, 3])
        );
        assert_eq!(match_starts(&[0, 3000], &[0, 2000, 4000]), Err(3000));
        assert_eq!(match_starts(&[0, 9000], &[0, 2000]), Err(9000));
    }

    #[test]
    fn reads_ffmpegs_cuts() {
        let text = "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:2.000000,\n/tmp/x/1.m4s\n\
                    #EXTINF:1.958000,\n/tmp/x/2.m4s\n#EXT-X-ENDLIST\n";
        assert_eq!(ffmpeg_cuts(text), vec![(1, 2000), (2, 1958)]);
    }
}
