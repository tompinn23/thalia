//! Running the ffmpeg command-line tool.
//!
//! Runs the ffmpeg command-line tool, for the work that may: trickplay thumbnails, intro and
//! credits detection, transcoding (`transcode`) and subtitles (`subtitles`). Everything else uses
//! FFmpeg's libraries (`probe`).
//!
//! `config.ffmpeg_path` is its path: the static build `native/ffmpeg/cli/fetch-cli.sh` downloads
//! (it has chromaprint, which intro and credits detection needs). On Unix it runs under `nice`
//! (`settings.ffmpeg_nice`, 1 to 19, 0 for normal priority); on Windows at normal priority.
//!
//! stdout and stderr are read together, line by line, as one stream. A run that is cut short (a timeout, or its caller going away) kills ffmpeg: the
//! child is killed when its handle is dropped.
//!
//! An ffmpeg without `ffmpeg-cli.properties` beside it is run anyway
//! (with a warning, once), so a system ffmpeg works for development and tests; one whose
//! properties name a different sha256 is refused.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail};
use regex::Regex;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;

use crate::state::AppState;

/// Lines ffmpeg's -progress writes, as opposed to its messages.
static PROGRESS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z_0-9]+=").unwrap());
const KEPT_LINES: usize = 20;
const FETCH: &str = "run native/ffmpeg/cli/fetch-cli.sh <platform>";

/// A time in ms as the seconds ffmpeg's options and playlists take: `1.500`.
pub fn seconds(ms: i64) -> String {
    format!("{:.3}", ms as f64 / 1000.0)
}

/// Whether a line ffmpeg wrote is `-progress` output (`key=value`), not a message.
pub fn progress_line(line: &str) -> bool {
    PROGRESS.is_match(line)
}

/// How to start ffmpeg: its path and the `nice` level. [`Ffmpeg::from_state`] for the server's.
#[derive(Clone, Debug)]
pub struct Ffmpeg {
    pub path: PathBuf,
    /// 1 to 19 runs it under `nice -n`, on Unix; anything else at normal priority.
    pub nice: u32,
}

impl Ffmpeg {
    pub fn new(path: impl Into<PathBuf>, nice: u32) -> Self {
        Ffmpeg {
            path: path.into(),
            nice,
        }
    }

    /// The configured ffmpeg at the current `ffmpeg_nice`.
    pub fn from_state(state: &AppState) -> Self {
        Ffmpeg::new(
            state.config.ffmpeg_path.clone(),
            state.settings().ffmpeg_nice,
        )
    }

    /// ffmpeg's absolute path. The first time for a path it's checked to be the build its
    /// `ffmpeg-cli.properties` (beside it) describes, by sha256, so nothing runs a different
    /// ffmpeg than the one pinned. Fails when it isn't there, or isn't that build.
    pub fn executable(&self) -> anyhow::Result<PathBuf> {
        let path = resolve(&self.path).ok_or_else(|| {
            anyhow!(
                "ffmpeg (FFMPEG_PATH) is not at {}: {FETCH}",
                self.path.display()
            )
        })?;
        static VERIFIED: Mutex<Option<PathBuf>> = Mutex::new(None);
        let mut verified = VERIFIED.lock().unwrap();
        if verified.as_deref() != Some(path.as_path()) {
            verify(&path)?;
            *verified = Some(path.clone());
        }
        Ok(path)
    }

    /// The pinned build's ffmpeg version (`ffmpeg.version=` in its `ffmpeg-cli.properties`).
    pub fn version(&self) -> anyhow::Result<String> {
        let exe = self.executable()?;
        let properties = properties_path(&exe);
        let text = std::fs::read_to_string(&properties)
            .map_err(|e| anyhow!("{}: {e}: {FETCH}", properties.display()))?;
        static VERSION: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?m)^ffmpeg\.version=(\S+)\s*$").unwrap());
        VERSION
            .captures(&text)
            .map(|c| c[1].to_string())
            .ok_or_else(|| {
                anyhow!(
                    "{} has no ffmpeg.version= line: {FETCH}",
                    properties.display()
                )
            })
    }

    /// The program and arguments to start: `nice -n <n> ffmpeg args` or `ffmpeg args`.
    fn command<I, S>(&self, args: I) -> anyhow::Result<Command>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let ffmpeg = self.executable()?;
        let mut command = if cfg!(unix) && (1..=19).contains(&self.nice) {
            let nice = resolve(Path::new("nice"))
                .ok_or_else(|| anyhow!("nice was not found on the PATH"))?;
            let mut c = Command::new(nice);
            c.arg("-n").arg(self.nice.to_string()).arg(&ffmpeg);
            c
        } else {
            Command::new(&ffmpeg)
        };
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            // No console window.
            command.creation_flags(0x0800_0000);
        }
        Ok(command)
    }

    /// Runs ffmpeg with `args` (without the program), folding each line it writes to stdout or
    /// stderr into `acc` with `on_line`. `Err(message)` when it exits with an error or takes
    /// longer than `timeout`; the message has its last lines that aren't `-progress` output.
    pub async fn run<I, S, A>(
        &self,
        args: I,
        timeout: Duration,
        acc: A,
        mut on_line: impl FnMut(&str, A) -> A,
    ) -> anyhow::Result<A>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut process = self.open(args)?;
        // kept: the last messages, oldest first.
        let mut kept: std::collections::VecDeque<String> = Default::default();
        let work = async {
            let mut acc = acc;
            while let Some(line) = process.next_line().await {
                if !progress_line(&line) {
                    if kept.len() == KEPT_LINES {
                        kept.pop_front();
                    }
                    kept.push_back(line.clone());
                }
                acc = on_line(&line, acc);
            }
            process.wait().await.map(|status| (status, acc))
        };
        match tokio::time::timeout(timeout, work).await {
            Ok(Ok((status, acc))) if status.success() => Ok(acc),
            Ok(Ok((status, _))) => bail!(
                "ffmpeg exited with status {}: {}",
                exit_code(status),
                kept.iter().cloned().collect::<Vec<_>>().join("\n")
            ),
            Ok(Err(e)) => bail!("ffmpeg could not be waited for: {e}"),
            // Dropping the process kills ffmpeg.
            Err(_) => bail!("ffmpeg did not finish within {}s", timeout.as_secs()),
        }
    }

    /// Starts ffmpeg with `args` (without the program). Its output comes line by line (stdout
    /// and stderr together) from [`FfmpegProcess::next_line`]; it's killed when the handle is
    /// dropped.
    pub fn open<I, S>(&self, args: I) -> anyhow::Result<FfmpegProcess>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut command = self.command(args)?;
        let mut child = command
            .spawn()
            .map_err(|e| anyhow!("ffmpeg could not be started: {e}"))?;
        let (tx, rx) = mpsc::channel(256);
        if let Some(stdout) = child.stdout.take() {
            tokio::spawn(forward_lines(stdout, tx.clone()));
        }
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(forward_lines(stderr, tx));
        }
        Ok(FfmpegProcess { child, lines: rx })
    }
}

/// Runs the server's ffmpeg (see [`Ffmpeg::run`]).
pub async fn run<I, S, A>(
    state: &AppState,
    args: I,
    timeout: Duration,
    acc: A,
    on_line: impl FnMut(&str, A) -> A,
) -> anyhow::Result<A>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    Ffmpeg::from_state(state)
        .run(args, timeout, acc, on_line)
        .await
}

/// Starts the server's ffmpeg (see [`Ffmpeg::open`]).
pub fn open<I, S>(state: &AppState, args: I) -> anyhow::Result<FfmpegProcess>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    Ffmpeg::from_state(state).open(args)
}

/// A running ffmpeg. Killed when dropped.
pub struct FfmpegProcess {
    child: Child,
    lines: mpsc::Receiver<String>,
}

impl FfmpegProcess {
    /// The next line it wrote (without the line end, and a trailing `\r`), from stdout or
    /// stderr; None once both are closed.
    pub async fn next_line(&mut self) -> Option<String> {
        self.lines.recv().await
    }

    /// Waits for it to exit (read its lines first, or it may block writing them).
    pub async fn wait(&mut self) -> std::io::Result<ExitStatus> {
        self.child.wait().await
    }

    /// Kills it and waits for it.
    pub async fn kill(&mut self) -> std::io::Result<()> {
        self.child.kill().await
    }

    pub fn id(&self) -> Option<u32> {
        self.child.id()
    }
}

/// The exit code, or 128 + the signal (as a shell shows it).
pub fn exit_code(status: ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return 128 + signal;
        }
    }
    -1
}

async fn forward_lines(pipe: impl AsyncRead + Unpin, tx: mpsc::Sender<String>) {
    let mut reader = BufReader::new(pipe);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if buf.last() == Some(&b'\n') {
                    buf.pop();
                }
                if buf.last() == Some(&b'\r') {
                    buf.pop();
                }
                let line = String::from_utf8_lossy(&buf).into_owned();
                if tx.send(line).await.is_err() {
                    break;
                }
            }
        }
    }
}

/// An absolute path for `program`: as given when it has a directory part, else found on the
/// PATH (like a shell would).
fn resolve(program: &Path) -> Option<PathBuf> {
    if program.components().count() > 1 || program.is_absolute() {
        return program
            .is_file()
            .then(|| std::path::absolute(program).unwrap_or_else(|_| program.to_path_buf()));
    }
    let path = std::env::var_os("PATH")?;
    let exts: Vec<OsString> = if cfg!(windows) {
        vec!["".into(), ".exe".into()]
    } else {
        vec!["".into()]
    };
    std::env::split_paths(&path).find_map(|dir| {
        exts.iter().find_map(|ext| {
            let mut name = program.as_os_str().to_os_string();
            name.push(ext);
            let candidate = dir.join(name);
            candidate.is_file().then_some(candidate)
        })
    })
}

fn properties_path(exe: &Path) -> PathBuf {
    exe.parent()
        .unwrap_or(Path::new("."))
        .join("ffmpeg-cli.properties")
}

fn verify(path: &Path) -> anyhow::Result<()> {
    let properties = properties_path(path);
    let text = match std::fs::read_to_string(&properties) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            tracing::warn!(
                "{} has no {} beside it, so it isn't the pinned build; running it anyway ({FETCH} for the pinned one)",
                path.display(),
                "ffmpeg-cli.properties"
            );
            return Ok(());
        }
        Err(e) => {
            bail!(
                "{} has no ffmpeg-cli.properties beside it ({e}), so it isn't the pinned build: {FETCH}",
                path.display()
            );
        }
    };
    static SHA: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^sha256=([0-9a-f]{64})\s*$").unwrap());
    let expected = SHA
        .captures(&text)
        .map(|c| c[1].to_string())
        .ok_or_else(|| {
            anyhow!(
                "{} has no sha256= line for ffmpeg: {FETCH}",
                properties.display()
            )
        })?;
    let mut file = std::fs::File::open(path).map_err(|e| anyhow!("{}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 2 * 1024 * 1024];
    loop {
        let n = std::io::Read::read(&mut file, &mut buf)
            .map_err(|e| anyhow!("{}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = hex::encode(hasher.finalize());
    if actual != expected {
        bail!(
            "{} isn't the build ffmpeg-cli.properties describes (sha256 {actual}, expected {expected}): {FETCH}",
            path.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ffmpeg() -> Ffmpeg {
        Ffmpeg::new("ffmpeg", 10)
    }

    #[test]
    fn seconds_has_three_decimals() {
        assert_eq!(seconds(1500), "1.500");
        assert_eq!(seconds(0), "0.000");
    }

    #[test]
    fn progress_lines() {
        assert!(progress_line("out_time_ms=1000"));
        assert!(progress_line("progress=continue"));
        assert!(!progress_line("Error opening input"));
        assert!(!progress_line("[h264 @ 0x0] x=1"));
    }

    #[tokio::test]
    async fn folds_lines_and_reports_errors() {
        let found = ffmpeg()
            .run(
                ["-hide_banner", "-muxers"],
                Duration::from_secs(30),
                false,
                |line, found| found || line.contains("matroska"),
            )
            .await
            .unwrap();
        assert!(found);

        let err = ffmpeg()
            .run(
                ["-hide_banner", "-i", "/nonexistent/file.mkv"],
                Duration::from_secs(30),
                (),
                |_, acc| acc,
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(err.starts_with("ffmpeg exited with status "), "{err}");
        assert!(err.contains("/nonexistent/file.mkv"), "{err}");
    }

    #[tokio::test]
    async fn times_out() {
        let err = ffmpeg()
            .run(
                [
                    "-hide_banner",
                    "-re",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=duration=60",
                    "-f",
                    "null",
                    "-",
                ],
                Duration::from_millis(500),
                (),
                |_, acc| acc,
            )
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(err, "ffmpeg did not finish within 0s");
    }

    #[tokio::test]
    async fn opens_a_stream_of_lines() {
        let mut p = ffmpeg().open(["-hide_banner", "-version"]).unwrap();
        let first = p.next_line().await.unwrap();
        assert!(first.starts_with("ffmpeg version"), "{first}");
        while p.next_line().await.is_some() {}
        assert!(p.wait().await.unwrap().success());
    }

    #[test]
    fn a_missing_ffmpeg() {
        let err = Ffmpeg::new("/nonexistent/ffmpeg", 0)
            .executable()
            .unwrap_err()
            .to_string();
        assert!(err.contains("is not at /nonexistent/ffmpeg"), "{err}");
    }
}
