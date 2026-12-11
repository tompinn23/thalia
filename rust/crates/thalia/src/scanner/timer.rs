//! Scans libraries on a timer, for those with a
//! `scan_interval_minutes`. A library's next timed scan is due one interval after its latest
//! scan was queued, whatever started that one (an admin, a folder change, this timer), or after
//! the library was added if it never was. So nothing needs saving: a restart picks up where it
//! was, a scan that came due while the server was down starts at once, and a changed interval
//! counts from the latest scan.
//!
//! Checks once a minute, so a scan may start up to a minute late. One already queued or running
//! is left alone.

use std::time::Duration;

use chrono::{DateTime, Utc};

use super::Scanner;
use crate::db::{Ts, TsUsec};

const CHECK_EVERY: Duration = Duration::from_secs(60);

/// A library's next timed scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Timer {
    pub library_id: i64,
    pub next_scan_at: DateTime<Utc>,
    /// Counted from a scan's queue time (microseconds) rather than the library's creation
    /// (seconds).
    pub from_scan: bool,
}

impl Timer {
    pub fn next_scan_at_iso8601(&self) -> String {
        if self.from_scan {
            TsUsec::from(self.next_scan_at).to_iso8601()
        } else {
            Ts::from(self.next_scan_at).to_iso8601()
        }
    }
}

impl Scanner {
    /// Every library's next timed scan, soonest first.
    pub async fn timers(&self) -> sqlx::Result<Vec<Timer>> {
        let rows: Vec<(i64, i64, Ts, Option<TsUsec>)> = sqlx::query_as(
            "SELECT l.id, l.scan_interval_minutes, l.inserted_at, MAX(s.queued_at) \
             FROM libraries l LEFT JOIN scans s ON s.library_id = l.id \
             WHERE l.scan_interval_minutes IS NOT NULL \
             GROUP BY l.id, l.scan_interval_minutes, l.inserted_at",
        )
        .fetch_all(&self.db)
        .await?;

        let mut timers: Vec<Timer> = rows
            .into_iter()
            .map(|(library_id, minutes, created_at, last_queued_at)| {
                let from_scan = last_queued_at.is_some();
                let since: DateTime<Utc> = match last_queued_at {
                    Some(t) => t.0,
                    None => created_at.0,
                };
                Timer {
                    library_id,
                    next_scan_at: since + chrono::Duration::minutes(minutes),
                    from_scan,
                }
            })
            .collect();
        timers.sort_by_key(|t| t.next_scan_at);
        Ok(timers)
    }

    /// Starts the timed scans that are due. Returns the libraries whose scan was queued.
    pub async fn start_due_scans(&self) -> sqlx::Result<Vec<i64>> {
        let now = Utc::now();
        let mut started = Vec::new();
        for timer in self.timers().await? {
            if timer.next_scan_at <= now
                && let Ok(_scan) = self.queue_scan(timer.library_id).await?
            {
                tracing::info!("Timed scan of library {} queued", timer.library_id);
                started.push(timer.library_id);
            }
        }
        Ok(started)
    }

    /// Checks every minute (from [`Scanner::start`]).
    pub(super) fn spawn_timer(&self) {
        let scanner = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(CHECK_EVERY);
            tick.tick().await;
            loop {
                tick.tick().await;
                if let Err(e) = scanner.start_due_scans().await {
                    tracing::warn!(error = %e, "timed scan check failed");
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::tests::library;
    use crate::testing;

    #[tokio::test]
    async fn a_librarys_timed_scan_is_due_one_interval_after_its_latest_scan() {
        let t = testing::app().await;
        let dir = t.dir.path();
        let timed = library(&t.state, &dir.join("timed"), "TV", "shows", Some(60)).await;
        let _untimed = library(&t.state, &dir.join("untimed"), "Movies", "movies", None).await;
        // Never scanned: an interval after it was added.
        let created: Ts = sqlx::query_scalar("SELECT inserted_at FROM libraries WHERE id = ?")
            .bind(timed)
            .fetch_one(t.state.db())
            .await
            .unwrap();
        let listed = t.state.scanner.timers().await.unwrap();
        assert_eq!(
            listed,
            vec![Timer {
                library_id: timed,
                next_scan_at: created.0 + chrono::Duration::minutes(60),
                from_scan: false,
            }]
        );
        assert!(t.state.scanner.start_due_scans().await.unwrap().is_empty());

        let queued_at = TsUsec::from(Utc::now() - chrono::Duration::minutes(61));
        sqlx::query(
            "INSERT INTO scans (library_id, status, queued_at, finished_at) VALUES (?, 'completed', ?, ?)",
        )
        .bind(timed)
        .bind(queued_at)
        .bind(queued_at)
        .execute(t.state.db())
        .await
        .unwrap();
        let listed = t.state.scanner.timers().await.unwrap();
        assert_eq!(
            listed[0].next_scan_at,
            queued_at.0 + chrono::Duration::minutes(60)
        );

        // Due: started, once.
        let mut events = t.state.events.subscribe();
        assert_eq!(
            t.state.scanner.start_due_scans().await.unwrap(),
            vec![timed]
        );
        assert!(t.state.scanner.start_due_scans().await.unwrap().is_empty());
        crate::scanner::tests::wait_for_completed(&mut events, timed).await;

        // Counted from the scan it started.
        let listed = t.state.scanner.timers().await.unwrap();
        assert!(listed[0].next_scan_at > Utc::now() + chrono::Duration::minutes(59));
    }
}
