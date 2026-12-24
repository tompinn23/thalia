//! Runs the SQL in `migrations/` and records each in Ecto's own `schema_migrations` table, so a
//! database the Elixir server made is picked up where it left off, and the other way round.

use sqlx::SqlitePool;
use tracing::info;

/// `(version, name, sql)`, oldest first: one per file in `migrations/`, named like the Ecto
/// migration it stands for.
macro_rules! migrations {
    ($($version:literal $name:literal),* $(,)?) => {
        &[$(($version, $name, include_str!(concat!("../../migrations/", stringify!($version), "_", $name, ".sql")))),*]
    };
}

pub const MIGRATIONS: &[(i64, &str, &str)] = migrations![
    20261122101533 "create_users_auth_tables",
    20261122131400 "create_oauth_tables",
    20261124153439 "create_libraries",
    20261125105218 "create_media_files",
    20261125145221 "create_scans",
    20261127165400 "create_items",
    20261128001250 "create_watch_states",
    20261128001251 "create_item_lists",
    20261128001252 "create_user_preferences",
    20261128195454 "create_metadata_providers",
    20261128200029 "create_item_metadata",
    20261129140747 "create_subtitle_files",
    20261129202000 "create_trickplay_failures",
    20261129202819 "add_chapters_to_media_files",
    20261129202820 "create_media_segments",
    20261202180053 "create_file_keyframes",
    20261202210017 "add_source_to_file_keyframes",
    20261203174830 "create_server_settings",
    20261203230607 "add_rich_metadata_to_item_metadata",
    20261212120000 "make_fanart_a_single_row",
    20261212150000 "create_watchlist",
    20261223140000 "add_parent_to_oauth_refresh_tokens",
];

/// Applies every migration the database hasn't had, each in its own transaction.
pub async fn run(pool: &SqlitePool) -> anyhow::Result<()> {
    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS "schema_migrations" ("version" INTEGER PRIMARY KEY, "inserted_at" TEXT)"#,
    )
    .execute(pool)
    .await?;

    let done: Vec<i64> = sqlx::query_scalar(r#"SELECT version FROM schema_migrations"#)
        .fetch_all(pool)
        .await?;

    for (version, name, sql) in MIGRATIONS {
        if done.contains(version) {
            continue;
        }
        let mut tx = pool.begin().await?;
        sqlx::raw_sql(sqlx::AssertSqlSafe(*sql))
            .execute(&mut *tx)
            .await?;
        sqlx::query(r#"INSERT INTO schema_migrations (version, inserted_at) VALUES (?, ?)"#)
            .bind(version)
            .bind(
                chrono::Utc::now()
                    .naive_utc()
                    .format("%Y-%m-%dT%H:%M:%S")
                    .to_string(),
            )
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        info!(version, name, "migrated");
    }
    Ok(())
}
