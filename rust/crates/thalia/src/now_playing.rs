//! Who is playing what, for the admins' now-playing list (Thalia.NowPlaying,
//! `server::now_playing`). A player is known from the playback request that started it (the
//! playback module calls [`NowPlaying::started`]) and the progress reports it sends while it
//! plays (`media::report_progress` calls [`NowPlaying::progress`]): direct play is a plain file
//! download, so nothing else says it's still there.
//!
//! A player that hasn't reported for 30 s is paused, and after two minutes it's gone. Kept in
//! memory: a restart forgets everyone, and they reappear with their next start.
//!
//! OWNER: wave-1 media-core agent.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::state::AppState;

const GONE_AFTER_MS: i64 = 2 * 60 * 1000;
/// Players report every few seconds while playing, so a quieter one is paused.
const PAUSED_AFTER_MS: i64 = 30 * 1000;

/// What the device receives of one kind of track, and whether it's passed through as stored
/// (`copy: false` is re-encoded).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Track {
    pub codec: String,
    pub copy: bool,
}

/// What the playback decision chose, as far as the now-playing list shows it (the parts of
/// Thalia.Playback.Decision it reads).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub file_id: i64,
    /// direct, remux or transcode.
    pub method: String,
    /// Why it isn't direct play, cheapest problem first.
    pub reasons: Vec<String>,
    pub video: Option<Track>,
    pub audio: Option<Track>,
    /// How the chosen subtitle is delivered: external, convert, burn, none; None for none chosen.
    pub subtitle: Option<String>,
}

/// One player. `id` stays the same through seeks and track changes on the same file; `session`
/// is the HLS session of a remux or transcode, None for direct play; `position_ms` is None before
/// the first report. Times are in system milliseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub user_id: i64,
    pub item_id: i64,
    pub device: Option<String>,
    pub decision: Decision,
    pub session: Option<String>,
    pub started_at: i64,
    pub last_seen_at: i64,
    pub position_ms: Option<i64>,
}

/// Handle kept in `AppState::services`.
pub struct NowPlaying {
    entries: Mutex<HashMap<(i64, i64), Entry>>,
}

impl NowPlaying {
    pub fn new() -> Self {
        NowPlaying {
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// A playback request was answered with something to play.
    pub fn started(
        &self,
        user_id: i64,
        item_id: i64,
        device: Option<String>,
        decision: Decision,
        session: Option<String>,
    ) {
        self.started_at(user_id, item_id, device, decision, session, now())
    }

    fn started_at(
        &self,
        user_id: i64,
        item_id: i64,
        device: Option<String>,
        decision: Decision,
        session: Option<String>,
        now: i64,
    ) {
        let mut entries = self.entries.lock().unwrap();
        let before = entries.get(&(user_id, item_id));
        // A seek or track change on the same file carries on the same play.
        let same = before.filter(|b| {
            b.decision.file_id == decision.file_id && now - b.last_seen_at <= GONE_AFTER_MS
        });
        let entry = Entry {
            id: same
                .map(|b| b.id.clone())
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            user_id,
            item_id,
            device,
            decision,
            session,
            started_at: same.map(|b| b.started_at).unwrap_or(now),
            last_seen_at: now,
            position_ms: same.and_then(|b| b.position_ms),
        };
        entries.insert((user_id, item_id), entry);
    }

    /// A progress report: the player is there, and here. A player that never started isn't added.
    pub fn progress(&self, user_id: i64, item_id: i64, position_ms: i64) {
        self.progress_at(user_id, item_id, position_ms, now())
    }

    fn progress_at(&self, user_id: i64, item_id: i64, position_ms: i64, now: i64) {
        if let Some(entry) = self.entries.lock().unwrap().get_mut(&(user_id, item_id)) {
            entry.last_seen_at = now;
            entry.position_ms = Some(position_ms);
        }
    }

    /// Players seen in the last two minutes, the longest playing first.
    pub fn active(&self) -> Vec<Entry> {
        self.active_at(now())
    }

    fn active_at(&self, now: i64) -> Vec<Entry> {
        let mut entries = self.entries.lock().unwrap();
        entries.retain(|_, e| now - e.last_seen_at <= GONE_AFTER_MS);
        let mut list: Vec<Entry> = entries.values().cloned().collect();
        list.sort_by(|a, b| (a.started_at, &a.id).cmp(&(b.started_at, &b.id)));
        list
    }
}

/// Whether a player is paused: no report for a while.
pub fn paused(entry: &Entry) -> bool {
    now() - entry.last_seen_at > PAUSED_AFTER_MS
}

impl Default for NowPlaying {
    fn default() -> Self {
        Self::new()
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Starts the background work (from `AppState::start`): none, it lives in memory.
pub async fn start(_state: &AppState) -> anyhow::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decision(file_id: i64) -> Decision {
        Decision {
            file_id,
            method: "direct".into(),
            reasons: vec![],
            video: None,
            audio: None,
            subtitle: None,
        }
    }

    #[test]
    fn a_seek_on_the_same_file_carries_on_the_same_play() {
        let np = NowPlaying::new();
        np.started_at(1, 10, Some("TV".into()), decision(5), None, 1_000);
        let id = np.active_at(1_000)[0].id.clone();
        np.progress_at(1, 10, 42_000, 2_000);
        np.started_at(1, 10, Some("TV".into()), decision(5), None, 3_000);
        let entry = &np.active_at(3_000)[0];
        assert_eq!(entry.id, id);
        assert_eq!(entry.started_at, 1_000);
        assert_eq!(entry.position_ms, Some(42_000));

        // Another file is another play.
        np.started_at(1, 10, None, decision(6), None, 4_000);
        assert_ne!(np.active_at(4_000)[0].id, id);

        // Unknown players aren't added by progress; quiet ones go.
        np.progress_at(2, 11, 1, 4_000);
        assert_eq!(np.active_at(4_000).len(), 1);
        assert!(np.active_at(4_000 + GONE_AFTER_MS + 1).is_empty());
    }
}
