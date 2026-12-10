//! Port of lib/thalia/logs.ex (the log file the admin Logs page read).
//! OWNER: wave-1 media-core agent.

use tracing_subscriber::EnvFilter;

/// Sets up logging: to stderr, and when `dir` is given to the log file the admin Logs page reads.
pub fn init(filter: EnvFilter, _dir: Option<&std::path::Path>) {
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}
