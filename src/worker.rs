//! Background monitoring scheduler.
//!
//! The supervisor keeps one Tokio task per active monitor, reconciles that set
//! against SQLite every [`REFRESH_INTERVAL`], applies the anti-false-alarm retry
//! threshold, stores heartbeats, and broadcasts confirmed `UP`/`DOWN`
//! transitions. The notifier (Phase 4) and the SSE stream subscribe to that
//! broadcast channel.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use sqlx::SqlitePool;
use tokio::sync::{broadcast, Notify};
use tokio::task::JoinHandle;
use tokio::time::{self, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

use crate::checker::{check_timeout, CheckError, CheckOutcome, Checker};
use crate::models::{CheckStatus, Monitor};

/// How often the supervisor re-reads the monitor list from SQLite.
const REFRESH_INTERVAL: Duration = Duration::from_secs(30);

/// Lower bound for `interval_sec` so a bad value cannot busy-loop.
const MIN_CHECK_INTERVAL_SEC: i64 = 1;

/// Capacity of the status transition broadcast channel.
const TRANSITION_CHANNEL_CAPACITY: usize = 256;

/// Confirmed `UP`/`DOWN` state change. Phase 4 subscribes to this stream to
/// send notifications; Phase 3 forwards it over SSE.
#[derive(Debug, Clone, serde::Serialize)]
pub struct StatusTransition {
    pub monitor_id: i64,
    pub monitor_name: String,
    pub target: String,
    pub previous: Option<CheckStatus>,
    pub current: CheckStatus,
    pub error_message: Option<String>,
    pub occurred_at: DateTime<Utc>,
}

/// Cloneable control surface for the running worker.
#[derive(Clone)]
pub struct WorkerHandle {
    cancel: CancellationToken,
    reload: Arc<Notify>,
    transitions: broadcast::Sender<StatusTransition>,
}

impl WorkerHandle {
    /// Subscribe to confirmed status transitions.
    pub fn subscribe(&self) -> broadcast::Receiver<StatusTransition> {
        self.transitions.subscribe()
    }

    /// Ask the supervisor to reconcile monitors immediately. The Phase 3 API
    /// calls this after creating, editing, pausing or deleting a monitor.
    pub fn reload(&self) {
        self.reload.notify_one();
    }
}

/// Owns the supervisor task and shuts it down gracefully.
pub struct Worker {
    handle: WorkerHandle,
    supervisor: JoinHandle<()>,
}

impl Worker {
    pub fn start(pool: SqlitePool) -> Result<Self, CheckError> {
        let checker = Arc::new(Checker::new()?);
        let cancel = CancellationToken::new();
        let reload = Arc::new(Notify::new());
        let (transitions, _) = broadcast::channel(TRANSITION_CHANNEL_CAPACITY);

        let handle = WorkerHandle {
            cancel: cancel.clone(),
            reload: reload.clone(),
            transitions: transitions.clone(),
        };

        let supervisor = tokio::spawn(supervise(pool, checker, cancel, reload, transitions));

        Ok(Self { handle, supervisor })
    }

    /// Control handle for later API/SSE wiring.
    pub fn handle(&self) -> WorkerHandle {
        self.handle.clone()
    }

    /// Cancel all monitor tasks and wait for the supervisor to finish.
    pub async fn shutdown(self) {
        self.handle.cancel.cancel();
        if let Err(error) = self.supervisor.await {
            tracing::error!(%error, "monitoring worker supervisor failed");
        }
    }
}

/// One running monitor task and the configuration snapshot it was started with.
struct MonitorTask {
    snapshot: Monitor,
    cancel: CancellationToken,
    join: JoinHandle<()>,
}

async fn supervise(
    pool: SqlitePool,
    checker: Arc<Checker>,
    cancel: CancellationToken,
    reload: Arc<Notify>,
    transitions: broadcast::Sender<StatusTransition>,
) {
    tracing::info!("monitoring worker started");

    let mut tasks: HashMap<i64, MonitorTask> = HashMap::new();
    let mut ticker = time::interval(REFRESH_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = reload.notified() => {}
            _ = ticker.tick() => {}
        }

        reconcile(&pool, &checker, &cancel, &transitions, &mut tasks).await;
    }

    for (monitor_id, task) in tasks.drain() {
        task.cancel.cancel();
        if let Err(error) = task.join.await {
            if !error.is_cancelled() {
                tracing::warn!(monitor_id, %error, "monitor task panicked during shutdown");
            }
        }
    }

    tracing::info!("monitoring worker stopped");
}

/// Start, restart, stop or leave monitor tasks so they match the database.
async fn reconcile(
    pool: &SqlitePool,
    checker: &Arc<Checker>,
    parent_cancel: &CancellationToken,
    transitions: &broadcast::Sender<StatusTransition>,
    tasks: &mut HashMap<i64, MonitorTask>,
) {
    // Reap tasks that ended on their own before deciding what to start.
    let finished: Vec<i64> = tasks
        .iter()
        .filter(|(_, task)| task.join.is_finished())
        .map(|(monitor_id, _)| *monitor_id)
        .collect();
    for monitor_id in finished {
        if let Some(task) = tasks.remove(&monitor_id) {
            log_join_result(
                monitor_id,
                task.join.await,
                "monitor task ended unexpectedly",
            );
        }
    }

    let monitors = match load_active_monitors(pool).await {
        Ok(monitors) => monitors,
        Err(error) => {
            tracing::error!(%error, "failed to load active monitors");
            return;
        }
    };

    let active_ids: HashSet<i64> = monitors.iter().map(|monitor| monitor.id).collect();

    // Stop workers for monitors that were paused, deleted or deactivated.
    let stale: Vec<i64> = tasks
        .keys()
        .copied()
        .filter(|monitor_id| !active_ids.contains(monitor_id))
        .collect();
    for monitor_id in stale {
        if let Some(task) = tasks.remove(&monitor_id) {
            task.cancel.cancel();
            log_join_result(
                monitor_id,
                task.join.await,
                "monitor task ended unexpectedly",
            );
            tracing::info!(monitor_id, "monitor paused or removed; worker stopped");
        }
    }

    for monitor in monitors {
        let monitor_id = monitor.id;
        let needs_restart = match tasks.get(&monitor_id) {
            Some(task) => !same_config(&task.snapshot, &monitor),
            None => true,
        };
        if !needs_restart {
            continue;
        }

        // A configuration change restarts the task from a clean retry streak.
        if let Some(task) = tasks.remove(&monitor_id) {
            task.cancel.cancel();
            log_join_result(
                monitor_id,
                task.join.await,
                "monitor task ended unexpectedly during restart",
            );
        }

        let task_cancel = parent_cancel.child_token();
        let stored_cancel = task_cancel.clone();
        let task_pool = pool.clone();
        let task_checker = Arc::clone(checker);
        let task_transitions = transitions.clone();
        let task_monitor = monitor.clone();
        let join = tokio::spawn(async move {
            run_monitor(
                task_pool,
                task_checker,
                task_monitor,
                task_cancel,
                task_transitions,
            )
            .await;
        });

        tracing::info!(
            monitor_id,
            name = %monitor.name,
            monitor_type = %monitor.monitor_type,
            interval_sec = monitor.interval_sec,
            "monitor worker started"
        );

        tasks.insert(
            monitor_id,
            MonitorTask {
                snapshot: monitor,
                cancel: stored_cancel,
                join,
            },
        );
    }

    tracing::debug!(active = tasks.len(), "monitor tasks reconciled");
}

/// Check one monitor forever, persisting a heartbeat after every attempt.
async fn run_monitor(
    pool: SqlitePool,
    checker: Arc<Checker>,
    monitor: Monitor,
    cancel: CancellationToken,
    transitions: broadcast::Sender<StatusTransition>,
) {
    let interval = Duration::from_secs(monitor.interval_sec.max(MIN_CHECK_INTERVAL_SEC) as u64);
    let timeout = check_timeout(&monitor);
    let threshold = monitor.max_retries.max(1) as u32;

    let mut failures: u32 = 0;
    let mut confirmed = match load_last_confirmed(&pool, monitor.id).await {
        Ok(status) => status,
        Err(error) => {
            tracing::warn!(
                monitor_id = monitor.id,
                %error,
                "failed to load last confirmed status"
            );
            None
        }
    };

    let mut ticker = time::interval(interval);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = ticker.tick() => {}
        }

        // Bound the whole probe, including DNS resolution that happens before
        // a checker's own timeout starts. Cancellation interrupts the probe.
        let outcome = tokio::select! {
            _ = cancel.cancelled() => break,
            result = tokio::time::timeout(timeout, checker.check(&monitor)) => match result {
                Ok(Ok(outcome)) => outcome,
                Ok(Err(error)) => CheckOutcome::down(None, error.to_string()),
                Err(_) => CheckOutcome::down(
                    None,
                    format!("check timed out after {} ms", timeout.as_millis()),
                ),
            },
        };

        if let Some(tls) = &outcome.tls_expiry {
            if tls.is_warning() {
                tracing::warn!(
                    monitor_id = monitor.id,
                    name = %monitor.name,
                    days_remaining = tls.days_remaining,
                    expires_at = %tls.expires_at,
                    "TLS certificate expires soon"
                );
            }
        }

        if outcome.success {
            if let (Some(latency_ms), Some(threshold_ms)) =
                (outcome.latency_ms, monitor.latency_threshold_ms)
            {
                if latency_ms > threshold_ms {
                    tracing::warn!(
                        monitor_id = monitor.id,
                        name = %monitor.name,
                        latency_ms,
                        threshold_ms,
                        "monitor latency above threshold"
                    );
                }
            }
        }

        let (next_failures, status) = classify_outcome(outcome.success, failures, threshold);
        failures = next_failures;

        if let Err(error) = persist_heartbeat(
            &pool,
            monitor.id,
            status,
            outcome.latency_ms,
            outcome.error_message.as_deref(),
        )
        .await
        {
            tracing::error!(monitor_id = monitor.id, %error, "failed to store heartbeat");
        }

        // Only fully confirmed UP/DOWN states take part in transitions. During
        // a failure streak below the threshold the heartbeat is PENDING.
        if matches!(status, CheckStatus::Up | CheckStatus::Down) && confirmed != Some(status) {
            let transition = StatusTransition {
                monitor_id: monitor.id,
                monitor_name: monitor.name.clone(),
                target: monitor.target.clone(),
                previous: confirmed,
                current: status,
                error_message: outcome.error_message.clone(),
                occurred_at: Utc::now(),
            };

            // The first observed state after startup is not a transition.
            if confirmed.is_some() {
                tracing::info!(
                    monitor_id = transition.monitor_id,
                    name = %transition.monitor_name,
                    previous = ?transition.previous,
                    current = %transition.current,
                    error = ?transition.error_message,
                    at = %transition.occurred_at,
                    "monitor status changed"
                );
                let _ = transitions.send(transition);
            }

            confirmed = Some(status);
        }
    }

    tracing::info!(
        monitor_id = monitor.id,
        name = %monitor.name,
        "monitor worker stopped"
    );
}

/// Apply the retry threshold: a single success is `UP`, otherwise the first
/// failures stay `PENDING` until `failures >= threshold`, then `DOWN`.
fn classify_outcome(success: bool, failures: u32, threshold: u32) -> (u32, CheckStatus) {
    if success {
        return (0, CheckStatus::Up);
    }

    let failures = failures.saturating_add(1);
    let status = if failures >= threshold.max(1) {
        CheckStatus::Down
    } else {
        CheckStatus::Pending
    };
    (failures, status)
}

async fn load_active_monitors(pool: &SqlitePool) -> sqlx::Result<Vec<Monitor>> {
    sqlx::query_as::<_, Monitor>(
        "SELECT id, name, group_name, monitor_type, target, port, interval_sec, timeout_ms, \
         max_retries, latency_threshold_ms, is_active, created_at \
         FROM monitors WHERE is_active = 1 ORDER BY id",
    )
    .fetch_all(pool)
    .await
}

/// Latest confirmed `UP`/`DOWN` heartbeat, used to seed transition detection
/// after a restart. `PENDING` rows are ignored by design.
async fn load_last_confirmed(
    pool: &SqlitePool,
    monitor_id: i64,
) -> sqlx::Result<Option<CheckStatus>> {
    let status = sqlx::query_scalar::<_, String>(
        "SELECT status FROM heartbeats \
         WHERE monitor_id = ? AND status IN ('UP', 'DOWN') \
         ORDER BY checked_at DESC, id DESC LIMIT 1",
    )
    .bind(monitor_id)
    .fetch_optional(pool)
    .await?;

    Ok(status.and_then(|value| CheckStatus::from_str(&value).ok()))
}

async fn persist_heartbeat(
    pool: &SqlitePool,
    monitor_id: i64,
    status: CheckStatus,
    latency_ms: Option<i64>,
    error_message: Option<&str>,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO heartbeats (monitor_id, status, latency_ms, error_message) \
         VALUES (?, ?, ?, ?)",
    )
    .bind(monitor_id)
    .bind(status.as_str())
    .bind(latency_ms)
    .bind(error_message)
    .execute(pool)
    .await?;

    Ok(())
}

/// Whether a running task still matches the monitor row that spawned it.
fn same_config(current: &Monitor, next: &Monitor) -> bool {
    current.name == next.name
        && current.monitor_type == next.monitor_type
        && current.target == next.target
        && current.port == next.port
        && current.interval_sec == next.interval_sec
        && current.timeout_ms == next.timeout_ms
        && current.max_retries == next.max_retries
        && current.latency_threshold_ms == next.latency_threshold_ms
}

fn log_join_result(monitor_id: i64, result: Result<(), tokio::task::JoinError>, message: &str) {
    if let Err(error) = result {
        if !error.is_cancelled() {
            tracing::warn!(monitor_id, %error, "{message}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_runs_checks_and_persists_heartbeats() {
        let path = temp_db_path();
        let pool = crate::db::init_db(&path).await.expect("init db");

        let (http_port, http_server) = spawn_http_ok_server().await;
        let tcp_listener = TcpListener::bind("127.0.0.1:0").await.expect("tcp bind");
        let tcp_port = tcp_listener.local_addr().expect("tcp addr").port();

        let closed_listener = TcpListener::bind("127.0.0.1:0").await.expect("closed bind");
        let closed_port = closed_listener.local_addr().expect("closed addr").port();
        drop(closed_listener);

        let http_id = insert_monitor(
            &pool,
            "http-local",
            "http",
            &format!("http://127.0.0.1:{http_port}/"),
            None,
            1,
            1000,
            1,
        )
        .await;
        let tcp_id = insert_monitor(
            &pool,
            "tcp-open",
            "tcp",
            "127.0.0.1",
            Some(i64::from(tcp_port)),
            1,
            1000,
            1,
        )
        .await;
        let closed_id = insert_monitor(
            &pool,
            "tcp-closed",
            "tcp",
            "127.0.0.1",
            Some(i64::from(closed_port)),
            1,
            500,
            2,
        )
        .await;
        let ping_id = insert_monitor(
            &pool,
            "ping-loopback",
            "ping",
            "127.0.0.1",
            None,
            1,
            1000,
            1,
        )
        .await;

        let worker = Worker::start(pool.clone()).expect("start worker");

        wait_for_status(&pool, http_id, "UP").await;
        wait_for_status(&pool, tcp_id, "UP").await;
        wait_for_status(&pool, closed_id, "DOWN").await;
        wait_for_any_heartbeat(&pool, ping_id).await;

        let pending: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM heartbeats WHERE monitor_id = ? AND status = 'PENDING'",
        )
        .bind(closed_id)
        .fetch_one(&pool)
        .await
        .expect("pending count");
        assert!(
            pending >= 1,
            "expected a PENDING heartbeat before the DOWN threshold"
        );

        let downs: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM heartbeats WHERE monitor_id = ? AND status = 'DOWN'",
        )
        .bind(closed_id)
        .fetch_one(&pool)
        .await
        .expect("down count");
        assert!(downs >= 1, "expected a DOWN heartbeat after max_retries");

        worker.shutdown().await;
        pool.close().await;
        http_server.abort();
        drop(tcp_listener);
        cleanup_db(&path).await;
    }

    #[test]
    fn failures_stay_pending_until_threshold() {
        let threshold = 3;

        let (failures, status) = classify_outcome(false, 0, threshold);
        assert_eq!((failures, status), (1, CheckStatus::Pending));

        let (failures, status) = classify_outcome(false, failures, threshold);
        assert_eq!((failures, status), (2, CheckStatus::Pending));

        let (failures, status) = classify_outcome(false, failures, threshold);
        assert_eq!((failures, status), (3, CheckStatus::Down));
    }

    #[test]
    fn success_resets_failure_streak() {
        assert_eq!(classify_outcome(true, 2, 3), (0, CheckStatus::Up));
    }

    #[test]
    fn threshold_of_one_goes_down_immediately() {
        assert_eq!(classify_outcome(false, 0, 1), (1, CheckStatus::Down));
    }

    #[test]
    fn failure_streak_saturates() {
        assert_eq!(
            classify_outcome(false, u32::MAX, 3),
            (u32::MAX, CheckStatus::Down)
        );
    }

    #[allow(clippy::too_many_arguments)]
    async fn insert_monitor(
        pool: &SqlitePool,
        name: &str,
        monitor_type: &str,
        target: &str,
        port: Option<i64>,
        interval_sec: i64,
        timeout_ms: i64,
        max_retries: i64,
    ) -> i64 {
        sqlx::query(
            "INSERT INTO monitors \
             (name, group_name, monitor_type, target, port, interval_sec, timeout_ms, \
              max_retries, latency_threshold_ms, is_active) \
             VALUES (?, 'General', ?, ?, ?, ?, ?, ?, 500, 1)",
        )
        .bind(name)
        .bind(monitor_type)
        .bind(target)
        .bind(port)
        .bind(interval_sec)
        .bind(timeout_ms)
        .bind(max_retries)
        .execute(pool)
        .await
        .expect("insert monitor")
        .last_insert_rowid()
    }

    async fn wait_for_status(pool: &SqlitePool, monitor_id: i64, expected: &str) {
        for _ in 0..120 {
            let status = latest_status(pool, monitor_id).await;
            if status.as_deref() == Some(expected) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        panic!("monitor {monitor_id} did not reach {expected}");
    }

    async fn wait_for_any_heartbeat(pool: &SqlitePool, monitor_id: i64) {
        for _ in 0..120 {
            if latest_status(pool, monitor_id).await.is_some() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        panic!("monitor {monitor_id} produced no heartbeat");
    }

    async fn latest_status(pool: &SqlitePool, monitor_id: i64) -> Option<String> {
        sqlx::query_scalar::<_, String>(
            "SELECT status FROM heartbeats WHERE monitor_id = ? ORDER BY id DESC LIMIT 1",
        )
        .bind(monitor_id)
        .fetch_optional(pool)
        .await
        .expect("heartbeat query")
    }

    async fn spawn_http_ok_server() -> (u16, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("http bind");
        let port = listener.local_addr().expect("http addr").port();

        let handle = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buffer = [0_u8; 1024];
                    let _ = stream.read(&mut buffer).await;
                    let response = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\
                                    Connection: close\r\n\r\nOK";
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });

        (port, handle)
    }

    fn temp_db_path() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "rustpulse-worker-test-{}-{nanos}.db",
            std::process::id()
        ))
    }

    async fn cleanup_db(path: &Path) {
        let _ = tokio::fs::remove_file(path).await;
        let _ = tokio::fs::remove_file(format!("{}-wal", path.display())).await;
        let _ = tokio::fs::remove_file(format!("{}-shm", path.display())).await;
    }
}
