//! Port of lib/thalia/probe.ex, probe/worker.ex, probe/matroska.ex (the pool of `thalia probe-worker` subprocesses).
//! OWNER: wave-1 probe/native agent.

use crate::config::Config;
use crate::state::AppState;

/// The pool of probe-worker subprocesses.
pub struct ProbePool {}

impl ProbePool {
    pub fn new(_config: &Config) -> Self {
        ProbePool {}
    }
}

pub async fn start(_state: &AppState) -> anyhow::Result<()> {
    Ok(())
}

/// `thalia probe-worker`: serves probe requests on stdin/stdout until stdin closes.
pub fn worker_main() -> anyhow::Result<()> {
    anyhow::bail!("probe-worker not ported yet")
}
