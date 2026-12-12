//! The SQLite database: the pool, the migrator, column types and one struct per table.

pub mod migrate;
pub mod models;
pub mod types;

use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use anyhow::Context;

pub use sqlx::SqlitePool as Pool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};

pub use types::{Numeric, Ts, TsUsec};

/// Opens (creating it if need be) the database at `path`, set up as ecto_sqlite3 sets it up.
pub async fn connect(path: &Path, pool_size: u32) -> anyhow::Result<Pool> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("could not create {} for the database", dir.display()))?;
    }
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));
    Ok(SqlitePoolOptions::new()
        .max_connections(pool_size)
        .connect_with(options)
        .await?)
}

/// A fresh, migrated in-memory database, for tests. One connection, so every query sees it.
pub async fn connect_memory() -> anyhow::Result<Pool> {
    let options = SqliteConnectOptions::from_str("sqlite::memory:")?.foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(options)
        .await?;
    migrate::run(&pool).await?;
    Ok(pool)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn migrates_and_reads_numeric_whole_numbers_as_f64() {
        let pool = connect_memory().await.unwrap();
        let local: (String,) = sqlx::query_as("SELECT kind FROM metadata_providers")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(local.0, "local");
        // NUMERIC affinity stores 8.0 as the integer 8: it must still read back as an f64.
        let (r,): (f64,) = sqlx::query_as("SELECT CAST(8.0 AS NUMERIC)")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(r, 8.0);
        // Running again is a no-op.
        migrate::run(&pool).await.unwrap();
    }
}
