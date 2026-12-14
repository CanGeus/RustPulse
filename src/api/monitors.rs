//! Monitor CRUD, pause/resume, heartbeat history, uptime statistics and
//! JSON import/export (Phase 3).
//!
//! Every mutation calls [`crate::worker::WorkerHandle::reload`] so the
//! monitoring supervisor reconciles immediately instead of waiting for its
//! 30 second refresh tick.

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::{Duration, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{FromRow, SqlitePool};
use url::Url;

use crate::api::{ApiError, AppState};
use crate::models::{
    CheckStatus, CreateMonitor, DashboardStats, Heartbeat, Monitor, MonitorBundle, MonitorType,
    MonitorWithStatus, UpdateMonitor, UptimeStats,
};

const MAX_NAME_CHARS: usize = 128;
const MAX_GROUP_CHARS: usize = 64;
const MAX_TARGET_CHARS: usize = 2048;
const MAX_INTERVAL_SEC: i64 = 86_400;
const MAX_TIMEOUT_MS: i64 = 120_000;
const MAX_RETRIES_LIMIT: i64 = 100;
const HEARTBEAT_LIMIT_DEFAULT: u32 = 30;
const HEARTBEAT_LIMIT_MAX: u32 = 500;
const UPTIME_WINDOW_DAYS: i64 = 30;

/// Latest heartbeat joined onto a monitor row, used to build API responses.
const MONITOR_STATUS_QUERY: &str = "\
SELECT m.id, m.name, m.group_name, m.monitor_type, m.target, m.port, \
       m.interval_sec, m.timeout_ms, m.max_retries, m.latency_threshold_ms, \
       m.is_active, m.created_at, \
       latest.status AS last_status, \
       latest.latency_ms AS last_latency, \
       latest.checked_at AS last_checked \
FROM monitors m \
LEFT JOIN ( \
    SELECT monitor_id, status, latency_ms, checked_at, \
           ROW_NUMBER() OVER (PARTITION BY monitor_id ORDER BY checked_at DESC, id DESC) AS rn \
    FROM heartbeats \
) AS latest ON latest.monitor_id = m.id AND latest.rn = 1";

#[derive(Debug, FromRow)]
struct MonitorStatusRow {
    id: i64,
    name: String,
    group_name: String,
    monitor_type: String,
    target: String,
    port: Option<i64>,
    interval_sec: i64,
    timeout_ms: i64,
    max_retries: i64,
    latency_threshold_ms: Option<i64>,
    is_active: bool,
    created_at: Option<NaiveDateTime>,
    last_status: Option<String>,
    last_latency: Option<i64>,
    last_checked: Option<NaiveDateTime>,
}

impl MonitorStatusRow {
    fn into_monitor_with_status(self) -> MonitorWithStatus {
        MonitorWithStatus {
            status: self
                .last_status
                .as_deref()
                .and_then(|status| CheckStatus::from_str(status).ok()),
            latency_ms: self.last_latency,
            checked_at: self.last_checked,
            monitor: Monitor {
                id: self.id,
                name: self.name,
                group_name: self.group_name,
                monitor_type: self.monitor_type,
                target: self.target,
                port: self.port,
                interval_sec: self.interval_sec,
                timeout_ms: self.timeout_ms,
                max_retries: self.max_retries,
                latency_threshold_ms: self.latency_threshold_ms,
                is_active: self.is_active,
                created_at: self.created_at,
            },
        }
    }
}

/// Validated monitor configuration ready to be written to SQLite.
#[derive(Debug, Clone)]
pub(crate) struct MonitorDraft {
    name: String,
    group_name: String,
    monitor_type: MonitorType,
    target: String,
    port: Option<i64>,
    interval_sec: i64,
    timeout_ms: i64,
    max_retries: i64,
    latency_threshold_ms: Option<i64>,
    is_active: bool,
}

impl MonitorDraft {
    fn from_create(payload: CreateMonitor) -> Self {
        let port = match payload.monitor_type {
            MonitorType::Tcp => payload.port.map(i64::from),
            // `port` is meaningless for HTTP and ping checks.
            MonitorType::Http | MonitorType::Ping => None,
        };

        Self {
            name: payload.name.trim().to_string(),
            group_name: normalize_group_name(&payload.group_name),
            monitor_type: payload.monitor_type,
            target: payload.target.trim().to_string(),
            port,
            interval_sec: payload.interval_sec,
            timeout_ms: payload.timeout_ms,
            max_retries: payload.max_retries,
            latency_threshold_ms: payload.latency_threshold_ms,
            is_active: payload.is_active,
        }
    }

    fn from_patch(existing: &Monitor, patch: UpdateMonitor) -> Self {
        let monitor_type = patch.monitor_type.unwrap_or_else(|| {
            MonitorType::from_str(&existing.monitor_type).unwrap_or(MonitorType::Http)
        });

        let port = match patch.port {
            Some(port) => port.map(i64::from),
            None => existing.port,
        };
        let port = match monitor_type {
            MonitorType::Tcp => port,
            MonitorType::Http | MonitorType::Ping => None,
        };

        Self {
            name: patch
                .name
                .map_or_else(|| existing.name.clone(), |name| name.trim().to_string()),
            group_name: patch.group_name.map_or_else(
                || existing.group_name.clone(),
                |group_name| normalize_group_name(&group_name),
            ),
            monitor_type,
            target: patch.target.map_or_else(
                || existing.target.clone(),
                |target| target.trim().to_string(),
            ),
            port,
            interval_sec: patch.interval_sec.unwrap_or(existing.interval_sec),
            timeout_ms: patch.timeout_ms.unwrap_or(existing.timeout_ms),
            max_retries: patch.max_retries.unwrap_or(existing.max_retries),
            latency_threshold_ms: patch
                .latency_threshold_ms
                .unwrap_or(existing.latency_threshold_ms),
            is_active: patch.is_active.unwrap_or(existing.is_active),
        }
    }
}

fn normalize_group_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "General".to_string()
    } else {
        trimmed.to_string()
    }
}

fn validate_draft(draft: &MonitorDraft) -> Result<(), ApiError> {
    if draft.name.is_empty() {
        return Err(ApiError::bad_request("monitor name is required"));
    }
    if draft.name.chars().count() > MAX_NAME_CHARS {
        return Err(ApiError::bad_request(format!(
            "monitor name must be at most {MAX_NAME_CHARS} characters"
        )));
    }
    if draft.group_name.chars().count() > MAX_GROUP_CHARS {
        return Err(ApiError::bad_request(format!(
            "group name must be at most {MAX_GROUP_CHARS} characters"
        )));
    }
    if draft.target.is_empty() {
        return Err(ApiError::bad_request("monitor target is required"));
    }
    if draft.target.chars().count() > MAX_TARGET_CHARS {
        return Err(ApiError::bad_request(format!(
            "monitor target must be at most {MAX_TARGET_CHARS} characters"
        )));
    }
    if !(1..=MAX_INTERVAL_SEC).contains(&draft.interval_sec) {
        return Err(ApiError::bad_request(format!(
            "interval_sec must be between 1 and {MAX_INTERVAL_SEC}"
        )));
    }
    if !(1..=MAX_TIMEOUT_MS).contains(&draft.timeout_ms) {
        return Err(ApiError::bad_request(format!(
            "timeout_ms must be between 1 and {MAX_TIMEOUT_MS}"
        )));
    }
    if !(1..=MAX_RETRIES_LIMIT).contains(&draft.max_retries) {
        return Err(ApiError::bad_request(format!(
            "max_retries must be between 1 and {MAX_RETRIES_LIMIT}"
        )));
    }
    if let Some(threshold) = draft.latency_threshold_ms {
        if threshold < 1 {
            return Err(ApiError::bad_request(
                "latency_threshold_ms must be positive or null",
            ));
        }
    }

    match draft.monitor_type {
        MonitorType::Tcp => match draft.port {
            Some(port) if (1..=i64::from(u16::MAX)).contains(&port) => {}
            Some(port) => {
                return Err(ApiError::bad_request(format!("invalid TCP port: {port}")));
            }
            None => {
                return Err(ApiError::bad_request("TCP monitors require a port"));
            }
        },
        MonitorType::Http => {
            let url = Url::parse(&draft.target)
                .map_err(|_| ApiError::bad_request("HTTP target must be a valid absolute URL"))?;
            if !matches!(url.scheme(), "http" | "https") {
                return Err(ApiError::bad_request(
                    "HTTP target scheme must be http or https",
                ));
            }
            if url.host_str().is_none() {
                return Err(ApiError::bad_request("HTTP target must include a host"));
            }
        }
        MonitorType::Ping => {
            if draft.target.contains("://") || draft.target.contains(char::is_whitespace) {
                return Err(ApiError::bad_request(
                    "Ping target must be a hostname or IP address without a scheme",
                ));
            }
        }
    }

    Ok(())
}

/// `GET /api/monitors`
pub async fn list(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<MonitorWithStatus>>, ApiError> {
    Ok(Json(list_with_status(&state.pool).await?))
}

pub(crate) async fn list_with_status(pool: &SqlitePool) -> sqlx::Result<Vec<MonitorWithStatus>> {
    let query = format!("{MONITOR_STATUS_QUERY} ORDER BY m.group_name, m.name, m.id");
    let rows = sqlx::query_as::<_, MonitorStatusRow>(&query)
        .fetch_all(pool)
        .await?;

    Ok(rows
        .into_iter()
        .map(MonitorStatusRow::into_monitor_with_status)
        .collect())
}

/// `GET /api/monitors/:id`
pub async fn get_one(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<Json<MonitorWithStatus>, ApiError> {
    load_with_status(&state.pool, id)
        .await?
        .map(Json)
        .ok_or_else(|| monitor_not_found(id))
}

/// `POST /api/monitors`
pub async fn create(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<CreateMonitor>,
) -> Result<(StatusCode, Json<MonitorWithStatus>), ApiError> {
    let draft = MonitorDraft::from_create(payload);
    validate_draft(&draft)?;

    let id = insert_monitor(&state.pool, &draft).await?;
    state.worker.reload();

    let monitor = load_with_status(&state.pool, id)
        .await?
        .ok_or_else(|| ApiError::internal("created monitor could not be loaded"))?;

    Ok((StatusCode::CREATED, Json(monitor)))
}

/// `PATCH /api/monitors/:id` — partial update; omitted fields stay unchanged.
pub async fn update(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    Json(payload): Json<UpdateMonitor>,
) -> Result<Json<MonitorWithStatus>, ApiError> {
    let existing = load_monitor(&state.pool, id)
        .await?
        .ok_or_else(|| monitor_not_found(id))?;

    let draft = MonitorDraft::from_patch(&existing, payload);
    validate_draft(&draft)?;

    update_monitor(&state.pool, id, &draft).await?;
    state.worker.reload();

    load_with_status(&state.pool, id)
        .await?
        .map(Json)
        .ok_or_else(|| monitor_not_found(id))
}

/// `DELETE /api/monitors/:id` — heartbeats are removed by `ON DELETE CASCADE`.
pub async fn delete(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let result = sqlx::query("DELETE FROM monitors WHERE id = ?")
        .bind(id)
        .execute(&state.pool)
        .await?;

    if result.rows_affected() == 0 {
        return Err(monitor_not_found(id));
    }

    state.worker.reload();
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/monitors/:id/pause`
pub async fn pause(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<Json<MonitorWithStatus>, ApiError> {
    set_active(&state, id, false).await
}

/// `POST /api/monitors/:id/resume`
pub async fn resume(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<Json<MonitorWithStatus>, ApiError> {
    set_active(&state, id, true).await
}

/// `GET /api/monitors/:id/heartbeats?limit=30`
pub async fn heartbeats(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    Query(query): Query<HeartbeatQuery>,
) -> Result<Json<Vec<Heartbeat>>, ApiError> {
    if load_monitor(&state.pool, id).await?.is_none() {
        return Err(monitor_not_found(id));
    }

    let limit = i64::from(query.limit.clamp(1, HEARTBEAT_LIMIT_MAX));
    let heartbeats = sqlx::query_as::<_, Heartbeat>(
        "SELECT id, monitor_id, status, latency_ms, error_message, checked_at \
         FROM heartbeats WHERE monitor_id = ? \
         ORDER BY checked_at DESC, id DESC LIMIT ?",
    )
    .bind(id)
    .bind(limit)
    .fetch_all(&state.pool)
    .await?;

    Ok(Json(heartbeats))
}

/// `GET /api/monitors/:id/uptime` — 24h/7d/30d percentages.
pub async fn uptime(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<Json<UptimeStats>, ApiError> {
    if load_monitor(&state.pool, id).await?.is_none() {
        return Err(monitor_not_found(id));
    }

    let cutoff = (Utc::now() - Duration::days(UPTIME_WINDOW_DAYS)).naive_utc();
    let samples = sqlx::query_as::<_, HeartbeatSample>(
        "SELECT status, checked_at FROM heartbeats \
         WHERE monitor_id = ? AND checked_at >= ?",
    )
    .bind(id)
    .bind(cutoff)
    .fetch_all(&state.pool)
    .await?;

    Ok(Json(compute_uptime(&samples, Utc::now().naive_utc())))
}

/// `GET /api/stats` — dashboard counters derived from the latest heartbeat.
pub async fn dashboard(
    State(state): State<Arc<AppState>>,
) -> Result<Json<DashboardStats>, ApiError> {
    let monitors = list_with_status(&state.pool).await?;

    let mut stats = DashboardStats {
        total_monitors: i64::try_from(monitors.len()).unwrap_or(i64::MAX),
        up: 0,
        down: 0,
        pending: 0,
        avg_latency_ms: None,
    };
    let mut latency_sum = 0_f64;
    let mut latency_samples = 0_i64;

    for monitor in &monitors {
        match monitor.status {
            Some(CheckStatus::Up) => {
                stats.up += 1;
                if let Some(latency) = monitor.latency_ms {
                    latency_sum += latency as f64;
                    latency_samples += 1;
                }
            }
            Some(CheckStatus::Down) => stats.down += 1,
            Some(CheckStatus::Pending) => stats.pending += 1,
            None => {}
        }
    }

    if latency_samples > 0 {
        stats.avg_latency_ms = Some(round_two(latency_sum / latency_samples as f64));
    }

    Ok(Json(stats))
}

/// `GET /api/groups` — monitor counts per group.
pub async fn groups(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<GroupSummary>>, ApiError> {
    let monitors = list_with_status(&state.pool).await?;

    let mut summaries: BTreeMap<String, GroupSummary> = BTreeMap::new();
    for monitor in monitors {
        let summary = summaries
            .entry(monitor.monitor.group_name.clone())
            .or_insert_with(|| GroupSummary {
                group_name: monitor.monitor.group_name.clone(),
                total: 0,
                active: 0,
            });
        summary.total += 1;
        if monitor.monitor.is_active {
            summary.active += 1;
        }
    }

    Ok(Json(summaries.into_values().collect()))
}

/// `GET /api/monitors/export` — every monitor as a re-importable bundle.
pub async fn export(State(state): State<Arc<AppState>>) -> Result<Json<MonitorBundle>, ApiError> {
    let monitors = sqlx::query_as::<_, Monitor>(
        "SELECT id, name, group_name, monitor_type, target, port, interval_sec, \
         timeout_ms, max_retries, latency_threshold_ms, is_active, created_at \
         FROM monitors ORDER BY id",
    )
    .fetch_all(&state.pool)
    .await?;

    Ok(Json(MonitorBundle {
        monitors: monitors.iter().map(to_create_monitor).collect(),
    }))
}

/// `POST /api/monitors/import` — insert every monitor in the bundle.
pub async fn import(
    State(state): State<Arc<AppState>>,
    Json(bundle): Json<MonitorBundle>,
) -> Result<Json<Value>, ApiError> {
    if bundle.monitors.is_empty() {
        return Err(ApiError::bad_request("import payload contains no monitors"));
    }

    let mut drafts = Vec::with_capacity(bundle.monitors.len());
    for (index, payload) in bundle.monitors.into_iter().enumerate() {
        let draft = MonitorDraft::from_create(payload);
        validate_draft(&draft).map_err(|error| {
            ApiError::bad_request(format!("monitors[{index}]: {}", error.message()))
        })?;
        drafts.push(draft);
    }

    let mut transaction = state.pool.begin().await?;
    for draft in &drafts {
        insert_monitor(&mut *transaction, draft).await?;
    }
    transaction.commit().await?;

    state.worker.reload();

    Ok(Json(json!({ "imported": drafts.len() })))
}

#[derive(Debug, Deserialize)]
pub struct HeartbeatQuery {
    #[serde(default = "default_heartbeat_limit")]
    limit: u32,
}

fn default_heartbeat_limit() -> u32 {
    HEARTBEAT_LIMIT_DEFAULT
}

#[derive(Debug, Clone, Serialize)]
pub struct GroupSummary {
    pub group_name: String,
    pub total: i64,
    pub active: i64,
}

#[derive(Debug, FromRow)]
struct HeartbeatSample {
    status: String,
    checked_at: Option<NaiveDateTime>,
}

fn compute_uptime(samples: &[HeartbeatSample], now: NaiveDateTime) -> UptimeStats {
    UptimeStats {
        uptime_24h: window_uptime(samples, now, Duration::hours(24)),
        uptime_7d: window_uptime(samples, now, Duration::days(7)),
        uptime_30d: window_uptime(samples, now, Duration::days(30)),
    }
}

/// `UP / (UP + DOWN)` inside the window. `PENDING` rows are retries, not
/// confirmed states, so they are ignored. A window without confirmed
/// heartbeats reports 100%.
fn window_uptime(samples: &[HeartbeatSample], now: NaiveDateTime, window: Duration) -> f64 {
    let cutoff = now - window;
    let mut confirmed = 0_u64;
    let mut up = 0_u64;

    for sample in samples {
        let Some(checked_at) = sample.checked_at else {
            continue;
        };
        if checked_at < cutoff {
            continue;
        }

        match sample.status.as_str() {
            "UP" => {
                confirmed += 1;
                up += 1;
            }
            "DOWN" => confirmed += 1,
            _ => {}
        }
    }

    if confirmed == 0 {
        100.0
    } else {
        round_two(up as f64 / confirmed as f64 * 100.0)
    }
}

fn round_two(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

async fn load_monitor(pool: &SqlitePool, id: i64) -> sqlx::Result<Option<Monitor>> {
    sqlx::query_as::<_, Monitor>(
        "SELECT id, name, group_name, monitor_type, target, port, interval_sec, \
         timeout_ms, max_retries, latency_threshold_ms, is_active, created_at \
         FROM monitors WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

async fn load_with_status(pool: &SqlitePool, id: i64) -> sqlx::Result<Option<MonitorWithStatus>> {
    let query = format!("{MONITOR_STATUS_QUERY} WHERE m.id = ?");
    let row = sqlx::query_as::<_, MonitorStatusRow>(&query)
        .bind(id)
        .fetch_optional(pool)
        .await?;

    Ok(row.map(MonitorStatusRow::into_monitor_with_status))
}

async fn insert_monitor<'e, E>(executor: E, draft: &MonitorDraft) -> sqlx::Result<i64>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    let result = sqlx::query(
        "INSERT INTO monitors \
         (name, group_name, monitor_type, target, port, interval_sec, timeout_ms, \
          max_retries, latency_threshold_ms, is_active) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&draft.name)
    .bind(&draft.group_name)
    .bind(draft.monitor_type.as_str())
    .bind(&draft.target)
    .bind(draft.port)
    .bind(draft.interval_sec)
    .bind(draft.timeout_ms)
    .bind(draft.max_retries)
    .bind(draft.latency_threshold_ms)
    .bind(draft.is_active)
    .execute(executor)
    .await?;

    Ok(result.last_insert_rowid())
}

async fn update_monitor(pool: &SqlitePool, id: i64, draft: &MonitorDraft) -> sqlx::Result<u64> {
    let result = sqlx::query(
        "UPDATE monitors SET name = ?, group_name = ?, monitor_type = ?, target = ?, \
         port = ?, interval_sec = ?, timeout_ms = ?, max_retries = ?, \
         latency_threshold_ms = ?, is_active = ? WHERE id = ?",
    )
    .bind(&draft.name)
    .bind(&draft.group_name)
    .bind(draft.monitor_type.as_str())
    .bind(&draft.target)
    .bind(draft.port)
    .bind(draft.interval_sec)
    .bind(draft.timeout_ms)
    .bind(draft.max_retries)
    .bind(draft.latency_threshold_ms)
    .bind(draft.is_active)
    .bind(id)
    .execute(pool)
    .await?;

    Ok(result.rows_affected())
}

async fn set_active(
    state: &Arc<AppState>,
    id: i64,
    is_active: bool,
) -> Result<Json<MonitorWithStatus>, ApiError> {
    let result = sqlx::query("UPDATE monitors SET is_active = ? WHERE id = ?")
        .bind(is_active)
        .bind(id)
        .execute(&state.pool)
        .await?;

    if result.rows_affected() == 0 {
        return Err(monitor_not_found(id));
    }

    state.worker.reload();

    load_with_status(&state.pool, id)
        .await?
        .map(Json)
        .ok_or_else(|| monitor_not_found(id))
}

fn to_create_monitor(monitor: &Monitor) -> CreateMonitor {
    CreateMonitor {
        name: monitor.name.clone(),
        group_name: monitor.group_name.clone(),
        monitor_type: MonitorType::from_str(&monitor.monitor_type).unwrap_or(MonitorType::Http),
        target: monitor.target.clone(),
        port: monitor.port.and_then(|port| u16::try_from(port).ok()),
        interval_sec: monitor.interval_sec,
        timeout_ms: monitor.timeout_ms,
        max_retries: monitor.max_retries,
        latency_threshold_ms: monitor.latency_threshold_ms,
        is_active: monitor.is_active,
    }
}

fn monitor_not_found(id: i64) -> ApiError {
    ApiError::not_found(format!("monitor {id} not found"))
}

#[cfg(test)]
mod tests {
    use chrono::Duration;

    use super::*;

    fn http_draft() -> MonitorDraft {
        MonitorDraft::from_create(CreateMonitor {
            name: "example".to_string(),
            group_name: "General".to_string(),
            monitor_type: MonitorType::Http,
            target: "https://example.com/".to_string(),
            port: None,
            interval_sec: 60,
            timeout_ms: 5000,
            max_retries: 3,
            latency_threshold_ms: Some(500),
            is_active: true,
        })
    }

    #[test]
    fn http_requires_valid_scheme() {
        let mut draft = http_draft();
        assert!(validate_draft(&draft).is_ok());

        draft.target = "ftp://example.com".to_string();
        assert!(validate_draft(&draft).is_err());

        draft.target = "example.com".to_string();
        assert!(validate_draft(&draft).is_err());
    }

    #[test]
    fn tcp_requires_port() {
        let mut draft = http_draft();
        draft.monitor_type = MonitorType::Tcp;
        draft.target = "example.com".to_string();
        draft.port = None;

        assert!(validate_draft(&draft).is_err());

        draft.port = Some(443);
        assert!(validate_draft(&draft).is_ok());
    }

    #[test]
    fn non_tcp_monitors_drop_port() {
        let draft = MonitorDraft::from_create(CreateMonitor {
            name: "web".to_string(),
            group_name: "General".to_string(),
            monitor_type: MonitorType::Http,
            target: "http://example.com".to_string(),
            port: Some(8080),
            interval_sec: 60,
            timeout_ms: 5000,
            max_retries: 3,
            latency_threshold_ms: None,
            is_active: true,
        });

        assert_eq!(draft.port, None);
    }

    #[test]
    fn blank_group_falls_back_to_general() {
        assert_eq!(normalize_group_name("   "), "General");
        assert_eq!(normalize_group_name("  CCTV "), "CCTV");
    }

    #[test]
    fn uptime_ignores_pending_and_unknown_windows() {
        let now = Utc::now().naive_utc();
        let samples = vec![
            HeartbeatSample {
                status: "UP".to_string(),
                checked_at: Some(now - Duration::hours(1)),
            },
            HeartbeatSample {
                status: "PENDING".to_string(),
                checked_at: Some(now - Duration::hours(2)),
            },
            HeartbeatSample {
                status: "DOWN".to_string(),
                checked_at: Some(now - Duration::hours(3)),
            },
            HeartbeatSample {
                status: "DOWN".to_string(),
                checked_at: Some(now - Duration::days(10)),
            },
        ];

        let stats = compute_uptime(&samples, now);

        assert_eq!(stats.uptime_24h, 50.0);
        assert_eq!(stats.uptime_7d, 50.0);
        // One UP and two DOWN inside 30 days.
        assert_eq!(stats.uptime_30d, 33.33);
    }

    #[test]
    fn empty_uptime_window_reports_full() {
        let stats = compute_uptime(&[], Utc::now().naive_utc());
        assert_eq!(stats.uptime_24h, 100.0);
        assert_eq!(stats.uptime_7d, 100.0);
        assert_eq!(stats.uptime_30d, 100.0);
    }
}
