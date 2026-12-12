//! A copy of the database a day, in `<data>/backups/thalia-<UTC date>.db`, the newest 7 kept:
//! accounts, watch state and lists can't be rebuilt by a scan. Each is a whole database, so
//! restoring is putting one in place of `thalia.db` (with its `-wal` and `-shm` removed) while
//! the server is stopped. They hold what it does, signing keys included.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use chrono::{NaiveDate, Utc};

use crate::db::Pool;

const KEEP: usize = 7;
/// How often to look whether today's is made.
const CHECK: Duration = Duration::from_secs(60 * 60);

#[derive(Clone)]
pub struct Backups {
    db: Pool,
    dir: PathBuf,
}

impl Backups {
    pub fn new(db: Pool, dir: PathBuf) -> Self {
        Backups { db, dir }
    }

    /// Backs up now if today's is missing, and then as each day comes.
    pub fn spawn(&self) {
        let backups = self.clone();
        tokio::spawn(async move {
            let mut every = tokio::time::interval(CHECK);
            loop {
                every.tick().await;
                if let Err(e) = backups.back_up(Utc::now().date_naive()).await {
                    tracing::error!(error = %format!("{e:#}"), "the database backup failed");
                }
            }
        });
    }

    /// Makes `day`'s backup unless there is one, and removes all but the newest.
    async fn back_up(&self, day: NaiveDate) -> anyhow::Result<()> {
        let path = self.dir.join(format!("thalia-{day}.db"));
        if tokio::fs::try_exists(&path).await? {
            return Ok(());
        }
        tokio::fs::create_dir_all(&self.dir)
            .await
            .with_context(|| format!("creating {}", self.dir.display()))?;
        self.write(&path)
            .await
            .with_context(|| format!("writing {}", path.display()))?;
        self.prune().await
    }

    /// Writes a snapshot under another name first, so a stop part-way leaves no half backup.
    async fn write(&self, path: &Path) -> anyhow::Result<()> {
        let partial = path.with_extension("partial");
        if tokio::fs::try_exists(&partial).await? {
            tokio::fs::remove_file(&partial).await?;
        }
        let target = partial.to_str().context("the data directory isn't UTF-8")?;
        sqlx::query("VACUUM INTO ?")
            .bind(target)
            .execute(&self.db)
            .await?;
        tokio::fs::rename(&partial, path).await?;
        Ok(())
    }

    async fn prune(&self) -> anyhow::Result<()> {
        let mut entries = tokio::fs::read_dir(&self.dir).await?;
        let mut backups = Vec::new();
        while let Some(entry) = entries.next_entry().await? {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("thalia-") && name.ends_with(".db") {
                backups.push(entry.path());
            }
        }
        // The names sort by date.
        backups.sort();
        let old = backups.len().saturating_sub(KEEP);
        for path in &backups[..old] {
            tokio::fs::remove_file(path)
                .await
                .with_context(|| format!("removing {}", path.display()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use chrono::Days;
    use sqlx::Connection;
    use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};

    use super::*;

    #[tokio::test]
    async fn keeps_a_week_of_copies() {
        // A database in a file: VACUUM INTO from an in-memory one writes no file.
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::connect(&dir.path().join("thalia.db"), 1)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE kept (name TEXT); INSERT INTO kept VALUES ('alice')")
            .execute(&db)
            .await
            .unwrap();
        let backups = Backups::new(db, dir.path().join("backups"));
        let first = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        for day in 0..9 {
            backups.back_up(first + Days::new(day)).await.unwrap();
        }
        // Again the same day: nothing to do.
        backups.back_up(first + Days::new(8)).await.unwrap();

        let mut names: Vec<String> = std::fs::read_dir(&backups.dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        let expected: Vec<String> = (3..10).map(|d| format!("thalia-2026-01-0{d}.db")).collect();
        assert_eq!(names, expected);

        let copy = SqliteConnectOptions::new().filename(backups.dir.join(&names[6]));
        let mut copy = SqliteConnection::connect_with(&copy).await.unwrap();
        let name: String = sqlx::query_scalar("SELECT name FROM kept")
            .fetch_one(&mut copy)
            .await
            .unwrap();
        assert_eq!(name, "alice");
        copy.close().await.unwrap();
    }
}
