//! The server's log (Thalia.Logs), kept for the admin Logs page: every event at info or above
//! goes to `<data_dir>/logs/thalia.log` as well as to stderr. The file is rotated at 10 MB,
//! keeping 5 old ones (`thalia.log.0`, the newest, to `thalia.log.4`), so it lasts across
//! restarts.
//!
//! Each event starts a line as `2026-12-04 02:00:00.123 [info] message`, in the server's local
//! time; a message's further lines follow as they are. A tracing event's fields follow its
//! message as `key=value`.
//!
//! OWNER: wave-1 media-core agent.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::NaiveDateTime;
use tracing::{Event as TracingEvent, Level, Subscriber};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt::format::{FormatEvent, FormatFields, Writer};
use tracing_subscriber::fmt::{FmtContext, MakeWriter};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{Layer, fmt};

const FILE_NAME: &str = "thalia.log";
const MAX_BYTES: u64 = 10_000_000;
const MAX_FILES: usize = 5;
/// How much of the end of the log [`recent`] reads: thousands of events.
const TAIL_BYTES: u64 = 1_000_000;

/// An event read back from the log file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub at: NaiveDateTime,
    /// Logger's level names: error, warning, info, debug (and emergency, alert, critical,
    /// notice, which Thalia's log could hold).
    pub level: String,
    pub message: String,
}

/// The log file in the logs folder (`<data_dir>/logs`).
pub fn path(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// Sets up logging: to stderr (filtered by `filter`), and when `dir` is given, info and above to
/// the log file there that the admin Logs page reads. A file that can't be opened is reported
/// and left out.
pub fn init(filter: EnvFilter, dir: Option<&Path>) {
    let stderr = fmt::layer().with_writer(io::stderr).with_filter(filter);
    let file = dir.and_then(|dir| match RotatingFile::open(&path(dir)) {
        Ok(f) => Some(
            fmt::layer()
                .event_format(LineFormat)
                .with_ansi(false)
                .with_writer(f)
                .with_filter(LevelFilter::INFO),
        ),
        Err(e) => {
            eprintln!("starting the log file in {} failed: {e}", dir.display());
            None
        }
    });
    let _ = tracing_subscriber::registry()
        .with(stderr)
        .with(file)
        .try_init();
}

/// `$date $time [$level] $message`.
struct LineFormat;

impl<S, N> FormatEvent<S, N> for LineFormat
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &TracingEvent<'_>,
    ) -> std::fmt::Result {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
        write!(writer, "{now} [{}] ", level_name(*event.metadata().level()))?;
        ctx.field_format().format_fields(writer.by_ref(), event)?;
        writeln!(writer)
    }
}

fn level_name(level: Level) -> &'static str {
    match level {
        Level::ERROR => "error",
        Level::WARN => "warning",
        Level::INFO => "info",
        Level::DEBUG | Level::TRACE => "debug",
    }
}

/// The log file, rotated when a write would take it past [`MAX_BYTES`].
struct RotatingFile {
    path: PathBuf,
    inner: Mutex<Open>,
}

struct Open {
    file: File,
    size: u64,
}

impl RotatingFile {
    fn open(path: &Path) -> io::Result<RotatingFile> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let size = file.metadata()?.len();
        Ok(RotatingFile {
            path: path.to_path_buf(),
            inner: Mutex::new(Open { file, size }),
        })
    }

    fn rotated(&self, n: usize) -> PathBuf {
        let mut p = self.path.clone().into_os_string();
        p.push(format!(".{n}"));
        PathBuf::from(p)
    }

    fn rotate(&self, open: &mut Open) -> io::Result<()> {
        open.file.flush()?;
        let _ = std::fs::remove_file(self.rotated(MAX_FILES - 1));
        for n in (0..MAX_FILES - 1).rev() {
            let _ = std::fs::rename(self.rotated(n), self.rotated(n + 1));
        }
        std::fs::rename(&self.path, self.rotated(0))?;
        open.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        open.size = 0;
        Ok(())
    }
}

impl Write for &RotatingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut open = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if open.size > 0 && open.size + buf.len() as u64 > MAX_BYTES {
            // Logging on regardless: a failed rotation keeps writing to the full file.
            let _ = self.rotate(&mut open);
        }
        open.file.write_all(buf)?;
        open.size += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .file
            .flush()
    }
}

impl<'a> MakeWriter<'a> for RotatingFile {
    type Writer = &'a RotatingFile;

    fn make_writer(&'a self) -> Self::Writer {
        self
    }
}

fn severity(level: &str) -> Option<u8> {
    [
        "debug",
        "info",
        "notice",
        "warning",
        "error",
        "critical",
        "alert",
        "emergency",
    ]
    .iter()
    .position(|l| *l == level)
    .map(|n| n as u8)
}

/// The newest `limit` events at `level` or above (info, warning or error), newest first, from
/// the end of the log file in `dir` and, when that's too short, the last one rotated out.
pub fn recent(dir: &Path, level: &str, limit: usize) -> Vec<Event> {
    let current = path(dir);
    let mut events = parse(&tail(&current));
    if events.len() < limit {
        let mut older = parse(&tail(&PathBuf::from(format!("{}.0", current.display()))));
        older.append(&mut events);
        events = older;
    }
    let min = severity(level).unwrap_or(0);
    let mut events: Vec<Event> = events
        .into_iter()
        .filter(|e| severity(&e.level).unwrap_or(0) >= min)
        .collect();
    let drop = events.len().saturating_sub(limit);
    events.drain(..drop);
    events.reverse();
    events
}

/// The last [`TAIL_BYTES`] of the file, from the first whole line; "" when there's no file.
fn tail(file: &Path) -> String {
    let Ok(mut f) = File::open(file) else {
        return String::new();
    };
    let Ok(size) = f.seek(SeekFrom::End(0)) else {
        return String::new();
    };
    let from = size.saturating_sub(TAIL_BYTES);
    let mut bytes = vec![];
    if f.seek(SeekFrom::Start(from)).is_err() || f.read_to_end(&mut bytes).is_err() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if from == 0 {
        text
    } else {
        text.split_once('\n')
            .map(|(_, rest)| rest.to_string())
            .unwrap_or_default()
    }
}

/// Oldest first. Lines before the first event's (the tail cut into its message) are dropped.
fn parse(text: &str) -> Vec<Event> {
    let start = regex::Regex::new(r"\A(\d{4}-\d\d-\d\d) (\d\d:\d\d:\d\d\.\d{3}) \[(\w+)\] (.*)\z")
        .expect("valid regex");
    let mut events: Vec<Event> = vec![];
    for line in text.split('\n') {
        let parsed = start.captures(line).and_then(|c| {
            let at = NaiveDateTime::parse_from_str(
                &format!("{} {}", &c[1], &c[2]),
                "%Y-%m-%d %H:%M:%S%.3f",
            )
            .ok()?;
            severity(&c[3])?;
            Some(Event {
                at,
                level: c[3].to_string(),
                message: c[4].to_string(),
            })
        });
        match parsed {
            Some(e) => events.push(e),
            None => {
                if let Some(last) = events.last_mut()
                    && !line.is_empty()
                {
                    last.message.push('\n');
                    last.message.push_str(line);
                }
            }
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_the_newest_events_at_a_level() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("thalia.log.0"),
            "2026-12-04 01:00:00.000 [error] old\n",
        )
        .unwrap();
        std::fs::write(
            path(dir.path()),
            "cut off\n2026-12-04 02:00:00.123 [info] hello\n2026-12-04 02:00:01.000 [warning] two\nlines\n\
             2026-12-04 02:00:02.000 [info] last\n",
        )
        .unwrap();
        let all = recent(dir.path(), "info", 10);
        let messages: Vec<&str> = all.iter().map(|e| e.message.as_str()).collect();
        assert_eq!(messages, ["last", "two\nlines", "hello", "old"]);
        assert_eq!(
            all[2].at,
            NaiveDateTime::parse_from_str("2026-12-04 02:00:00.123", "%Y-%m-%d %H:%M:%S%.3f")
                .unwrap()
        );
        let warnings: Vec<String> = recent(dir.path(), "warning", 1)
            .into_iter()
            .map(|e| e.message)
            .collect();
        assert_eq!(warnings, ["two\nlines"]);
    }

    #[test]
    fn rotates_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let f = RotatingFile::open(&path(dir.path())).unwrap();
        let line = vec![b'x'; 4_000_000];
        for _ in 0..3 {
            (&f).write_all(&line).unwrap();
        }
        assert!(dir.path().join("thalia.log.0").exists());
        assert_eq!(
            std::fs::metadata(path(dir.path())).unwrap().len(),
            4_000_000
        );
    }
}
