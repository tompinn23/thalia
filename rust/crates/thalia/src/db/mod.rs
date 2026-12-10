//! The SQLite database: the pool, the migrator, column types and one struct per table.

pub mod migrate;
pub mod models;
pub mod types;

use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
pub use sqlx::SqlitePool as Pool;

pub use types::{Ts, TsUsec};

/// Opens (creating it if need be) the database at `path`, set up as ecto_sqlite3 sets it up.
pub async fn connect(path: &Path, pool_size: u32) -> anyhow::Result<Pool> {
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));
    Ok(SqlitePoolOptions::new().max_connections(pool_size).connect_with(options).await?)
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
