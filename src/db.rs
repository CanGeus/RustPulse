//! SQLite connection pool initialization, automatic migrations and heartbeat
//! retention cleanup.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{Duration as ChronoDuration, NaiveDateTime, Utc};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::SqlitePool;
use tokio::task::JoinHandle;
use tokio::time::{self, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

/// Open (or create) the SQLite database, configure safe connection defaults,
/// and apply all embedded migrations.
pub async fn init_db(path: &Path) -> Result<SqlitePool> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await.with_context(|| {
                format!("failed to create database directory {}", parent.display())
            })?;
        }
    }

    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(5));

    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .min_connections(1)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(options)
        .await
        .with_context(|| format!("failed to connect to SQLite database {}", path.display()))?;

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .context("failed to run database migrations")?;

    tracing::info!(path = %path.display(), "SQLite database ready");

    Ok(pool)
}

/// Number of registered admin users. Used by the first-run setup wizard.
pub async fn count_users(pool: &SqlitePool) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(pool)
        .await
}

/// Delete heartbeats older than `cutoff` and refresh SQLite statistics.
///
/// Returns the number of deleted rows. The `PRAGMA optimize` call keeps the
/// database compact after large deletions, as required by the PRD.
pub async fn cleanup_heartbeats(pool: &SqlitePool, cutoff: NaiveDateTime) -> sqlx::Result<u64> {
    let result = sqlx::query("DELETE FROM heartbeats WHERE checked_at < ?")
        .bind(cutoff)
        .execute(pool)
        .await?;

    sqlx::query("PRAGMA optimize").execute(pool).await?;

    Ok(result.rows_affected())
}

/// Background heartbeat retention task. Runs immediately on startup and then
/// every `interval`.
pub struct CleanupHandle {
    cancel: CancellationToken,
    task: JoinHandle<()>,
}

impl CleanupHandle {
    pub fn start(pool: SqlitePool, retention_days: i64, interval: Duration) -> Self {
        let cancel = CancellationToken::new();
        let task_cancel = cancel.clone();

        let task = tokio::spawn(async move {
            run_cleanup(pool, retention_days, interval, task_cancel).await;
        });

        Self { cancel, task }
    }

    /// Stop the cleanup task and wait for it to finish.
    pub async fn shutdown(self) {
        self.cancel.cancel();
        if let Err(error) = self.task.await {
            tracing::warn!(%error, "heartbeat cleanup task failed");
        }
    }
}

async fn run_cleanup(
    pool: SqlitePool,
    retention_days: i64,
    interval: Duration,
    cancel: CancellationToken,
) {
    tracing::info!(
        retention_days,
        interval_secs = interval.as_secs(),
        "heartbeat cleanup started"
    );

    let mut ticker = time::interval(interval);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = ticker.tick() => {}
        }

        let cutoff = Utc::now().naive_utc() - ChronoDuration::days(retention_days);

        match cleanup_heartbeats(&pool, cutoff).await {
            Ok(deleted) => {
                tracing::info!(deleted, retention_days, "heartbeat cleanup finished");
            }
            Err(error) => {
                tracing::error!(%error, "heartbeat cleanup failed");
            }
        }
    }

    tracing::info!("heartbeat cleanup stopped");
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use chrono::Duration as ChronoDuration;

    use super::*;

    #[tokio::test]
    async fn cleanup_deletes_only_expired_heartbeats() {
        let path = temp_db_path();
        let pool = init_db(&path).await.expect("init db");

        let monitor_id = sqlx::query(
            "INSERT INTO monitors (name, group_name, monitor_type, target) \
             VALUES ('sample', 'General', 'http', 'http://127.0.0.1/')",
        )
        .execute(&pool)
        .await
        .expect("insert monitor")
        .last_insert_rowid();

        let now = Utc::now().naive_utc();
        insert_heartbeat(&pool, monitor_id, now - ChronoDuration::days(40)).await;
        insert_heartbeat(&pool, monitor_id, now - ChronoDuration::days(10)).await;
        insert_heartbeat(&pool, monitor_id, now - ChronoDuration::hours(1)).await;

        let deleted = cleanup_heartbeats(&pool, now - ChronoDuration::days(30))
            .await
            .expect("cleanup");
        assert_eq!(deleted, 1);

        let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM heartbeats")
            .fetch_one(&pool)
            .await
            .expect("count");
        assert_eq!(remaining, 2);

        pool.close().await;
        cleanup_db(&path).await;
    }

    #[tokio::test]
    async fn cleanup_handle_stops_cleanly() {
        let path = temp_db_path();
        let pool = init_db(&path).await.expect("init db");

        let handle = CleanupHandle::start(pool.clone(), 30, Duration::from_secs(3600));
        handle.shutdown().await;

        pool.close().await;
        cleanup_db(&path).await;
    }

    async fn insert_heartbeat(pool: &SqlitePool, monitor_id: i64, checked_at: NaiveDateTime) {
        sqlx::query(
            "INSERT INTO heartbeats (monitor_id, status, latency_ms, checked_at) \
             VALUES (?, 'UP', 1, ?)",
        )
        .bind(monitor_id)
        .bind(checked_at)
        .execute(pool)
        .await
        .expect("insert heartbeat");
    }

    fn temp_db_path() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "rustpulse-cleanup-test-{}-{nanos}.db",
            std::process::id()
        ))
    }

    async fn cleanup_db(path: &Path) {
        let _ = tokio::fs::remove_file(path).await;
        let _ = tokio::fs::remove_file(format!("{}-wal", path.display())).await;
        let _ = tokio::fs::remove_file(format!("{}-shm", path.display())).await;
    }
}
