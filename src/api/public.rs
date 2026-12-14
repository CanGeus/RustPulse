//! Public read-only status API and SSE stream (Phase 5).
//!
//! The public payload deliberately omits targets, ports, error messages and
//! internal settings so a shared `/status` page cannot leak infrastructure.
//! Latency thresholds are safe to expose because the public history bar uses
//! them to mark slow-but-successful checks.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::Json;
use chrono::{DateTime, NaiveDateTime, Utc};
use futures_util::stream::{self, Stream, StreamExt};
use serde::Serialize;
use sqlx::{FromRow, SqlitePool};
use tokio::sync::broadcast::error::RecvError;

use crate::api::monitors::list_with_status;
use crate::api::{ApiError, AppState};
use crate::models::CheckStatus;

/// Number of recent checks shown in the public heartbeat bar.
const PUBLIC_HISTORY_LIMIT: i64 = 30;

/// `GET /api/public/status` — unauthenticated, sanitized monitor snapshot.
#[derive(Debug, Serialize)]
pub struct PublicSnapshot {
    pub generated_at: DateTime<Utc>,
    pub monitors: Vec<PublicMonitor>,
}

/// Monitor fields that are safe for a shared status page.
#[derive(Debug, Serialize)]
pub struct PublicMonitor {
    pub id: i64,
    pub name: String,
    pub group_name: String,
    pub monitor_type: String,
    pub status: Option<CheckStatus>,
    pub latency_ms: Option<i64>,
    pub checked_at: Option<NaiveDateTime>,
    pub latency_threshold_ms: Option<i64>,
    pub is_active: bool,
    pub history: Vec<PublicHeartbeat>,
}

/// One entry in the public heartbeat history; no error message is included.
#[derive(Debug, Clone, Serialize)]
pub struct PublicHeartbeat {
    pub status: String,
    pub latency_ms: Option<i64>,
    pub checked_at: Option<NaiveDateTime>,
}

/// Sanitized status change sent over the public SSE stream.
#[derive(Debug, Serialize)]
struct PublicTransition {
    monitor_id: i64,
    status: CheckStatus,
    occurred_at: DateTime<Utc>,
}

/// `GET /api/public/status`
pub async fn status(State(state): State<Arc<AppState>>) -> Result<Json<PublicSnapshot>, ApiError> {
    Ok(Json(build_snapshot(&state.pool).await?))
}

/// `GET /api/public/events` — unauthenticated SSE snapshot + status stream.
pub async fn events(
    State(state): State<Arc<AppState>>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let snapshot = build_snapshot(&state.pool).await?;
    let snapshot_event = Event::default()
        .event("snapshot")
        .json_data(snapshot)
        .map_err(|error| {
            ApiError::internal(format!("failed to encode public snapshot: {error}"))
        })?;

    let initial = stream::once(async move { Ok::<_, Infallible>(snapshot_event) });

    let transitions = stream::unfold(state.worker.subscribe(), |mut receiver| async move {
        loop {
            match receiver.recv().await {
                Ok(transition) => {
                    if !matches!(transition.current, CheckStatus::Up | CheckStatus::Down) {
                        continue;
                    }

                    let event = Event::default()
                        .event("status")
                        .json_data(PublicTransition {
                            monitor_id: transition.monitor_id,
                            status: transition.current,
                            occurred_at: transition.occurred_at,
                        })
                        .unwrap_or_else(|_| {
                            Event::default()
                                .event("error")
                                .data("failed to encode public transition")
                        });

                    return Some((Ok::<_, Infallible>(event), receiver));
                }
                Err(RecvError::Lagged(skipped)) => {
                    return Some((Ok::<_, Infallible>(lagged_event(skipped)), receiver));
                }
                Err(RecvError::Closed) => return None,
            }
        }
    });

    let keep_alive = KeepAlive::new()
        .interval(Duration::from_secs(15))
        .text("keep-alive");

    Ok(Sse::new(initial.chain(transitions)).keep_alive(keep_alive))
}

async fn build_snapshot(pool: &SqlitePool) -> sqlx::Result<PublicSnapshot> {
    let monitors = list_with_status(pool).await?;
    let history = load_history(pool).await?;

    Ok(PublicSnapshot {
        generated_at: Utc::now(),
        monitors: monitors
            .into_iter()
            .map(|row| PublicMonitor {
                id: row.monitor.id,
                name: row.monitor.name,
                group_name: row.monitor.group_name,
                monitor_type: row.monitor.monitor_type,
                status: row.status,
                latency_ms: row.latency_ms,
                checked_at: row.checked_at,
                latency_threshold_ms: row.monitor.latency_threshold_ms,
                is_active: row.monitor.is_active,
                history: history.get(&row.monitor.id).cloned().unwrap_or_default(),
            })
            .collect(),
    })
}

#[derive(Debug, FromRow)]
struct HistoryRow {
    monitor_id: i64,
    status: String,
    latency_ms: Option<i64>,
    checked_at: Option<NaiveDateTime>,
}

async fn load_history(pool: &SqlitePool) -> sqlx::Result<HashMap<i64, Vec<PublicHeartbeat>>> {
    let rows = sqlx::query_as::<_, HistoryRow>(
        "SELECT monitor_id, status, latency_ms, checked_at FROM ( \
             SELECT id, monitor_id, status, latency_ms, checked_at, \
                    ROW_NUMBER() OVER ( \
                        PARTITION BY monitor_id ORDER BY checked_at DESC, id DESC \
                    ) AS rn \
             FROM heartbeats \
         ) WHERE rn <= ? \
         ORDER BY monitor_id, checked_at ASC, id ASC",
    )
    .bind(PUBLIC_HISTORY_LIMIT)
    .fetch_all(pool)
    .await?;

    let mut history: HashMap<i64, Vec<PublicHeartbeat>> = HashMap::new();
    for row in rows {
        history
            .entry(row.monitor_id)
            .or_default()
            .push(PublicHeartbeat {
                status: row.status,
                latency_ms: row.latency_ms,
                checked_at: row.checked_at,
            });
    }

    Ok(history)
}

fn lagged_event(skipped: u64) -> Event {
    Event::default()
        .event("lagged")
        .json_data(serde_json::json!({ "skipped": skipped }))
        .unwrap_or_else(|_| Event::default().event("lagged").data(skipped.to_string()))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use sqlx::SqlitePool;

    use super::*;

    #[tokio::test]
    async fn snapshot_hides_targets_and_includes_history() {
        let path = temp_db_path();
        let pool = crate::db::init_db(&path).await.expect("init db");

        let monitor_id = insert_monitor(&pool).await;
        insert_heartbeat(&pool, monitor_id, "UP", Some(12)).await;
        insert_heartbeat(&pool, monitor_id, "DOWN", None).await;

        let snapshot = build_snapshot(&pool).await.expect("snapshot");
        assert_eq!(snapshot.monitors.len(), 1);

        let monitor = &snapshot.monitors[0];
        assert_eq!(monitor.name, "public-check");
        assert_eq!(monitor.history.len(), 2);
        assert_eq!(monitor.history[0].status, "UP");
        assert_eq!(monitor.history[1].status, "DOWN");

        let json = serde_json::to_value(&snapshot).expect("encode snapshot");
        let serialized = &json["monitors"][0];
        assert!(serialized.get("target").is_none());
        assert!(serialized.get("port").is_none());
        assert!(serialized.get("error_message").is_none());
        assert!(serialized.get("interval_sec").is_none());

        pool.close().await;
        cleanup_db(&path).await;
    }

    async fn insert_monitor(pool: &SqlitePool) -> i64 {
        sqlx::query(
            "INSERT INTO monitors (name, group_name, monitor_type, target) \
             VALUES ('public-check', 'Web', 'http', 'https://internal.example/secret')",
        )
        .execute(pool)
        .await
        .expect("insert monitor")
        .last_insert_rowid()
    }

    async fn insert_heartbeat(
        pool: &SqlitePool,
        monitor_id: i64,
        status: &str,
        latency_ms: Option<i64>,
    ) {
        sqlx::query(
            "INSERT INTO heartbeats (monitor_id, status, latency_ms, error_message) \
             VALUES (?, ?, ?, 'internal detail')",
        )
        .bind(monitor_id)
        .bind(status)
        .bind(latency_ms)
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
            "rustpulse-public-test-{}-{nanos}.db",
            std::process::id()
        ))
    }

    async fn cleanup_db(path: &Path) {
        let _ = tokio::fs::remove_file(path).await;
        let _ = tokio::fs::remove_file(format!("{}-wal", path.display())).await;
        let _ = tokio::fs::remove_file(format!("{}-shm", path.display())).await;
    }
}
