//! Telegram and webhook notification delivery (Phase 4).
//!
//! A notifier subscribes to confirmed status transitions from the monitoring
//! worker and sends them to every active row in `notification_channels`.
//! Delivery failures are logged per channel and never stop the loop.

use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use reqwest::Client;
use serde::Serialize;
use sqlx::SqlitePool;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::models::{ChannelType, CheckStatus, NotificationChannel, TelegramConfig, WebhookConfig};
use crate::worker::StatusTransition;

/// Per-request timeout so one unhealthy endpoint cannot stall the notifier.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Maximum number of response-body bytes included in an error log.
const MAX_ERROR_BODY_CHARS: usize = 200;

/// Structured payload sent to webhooks and used to compose Telegram messages.
///
/// `text` and `content` duplicate the human-readable message on purpose:
/// Slack expects `text`, Discord expects `content`, and both ignore unknown
/// fields. The structured fields stay available for custom integrations.
#[derive(Debug, Clone, Serialize)]
pub struct NotificationPayload {
    pub event: &'static str,
    pub status: CheckStatus,
    pub monitor_id: i64,
    pub monitor_name: String,
    pub target: String,
    pub previous: Option<CheckStatus>,
    pub error_message: Option<String>,
    pub occurred_at: DateTime<Utc>,
    pub text: String,
    pub content: String,
}

impl NotificationPayload {
    pub fn from_transition(transition: &StatusTransition) -> Self {
        let event = match transition.current {
            CheckStatus::Up => "monitor_up",
            CheckStatus::Down => "monitor_down",
            CheckStatus::Pending => "monitor_pending",
        };

        let text = notification_text(transition);

        Self {
            event,
            status: transition.current,
            monitor_id: transition.monitor_id,
            monitor_name: transition.monitor_name.clone(),
            target: transition.target.clone(),
            previous: transition.previous,
            error_message: transition.error_message.clone(),
            occurred_at: transition.occurred_at,
            content: text.clone(),
            text,
        }
    }
}

/// Build the human-readable notification body shared by Telegram and webhooks.
fn notification_text(transition: &StatusTransition) -> String {
    let emoji = match transition.current {
        CheckStatus::Up => "🟢",
        CheckStatus::Down => "🔴",
        CheckStatus::Pending => "🟡",
    };

    let mut text = format!(
        "{emoji} RustPulse: {} is {}\nTarget: {}\nTime: {}",
        transition.monitor_name,
        transition.current,
        transition.target,
        transition.occurred_at.format("%Y-%m-%d %H:%M:%S UTC"),
    );

    if let Some(error) = &transition.error_message {
        text.push_str(&format!("\nError: {error}"));
    }

    text
}

/// Owns the notification loop.
pub struct Notifier {
    cancel: CancellationToken,
    task: JoinHandle<()>,
}

impl Notifier {
    /// Start the delivery loop for an already-subscribed transition stream.
    ///
    /// Subscribe *before* starting the monitoring worker where possible so no
    /// early transition is missed.
    pub fn start(
        pool: SqlitePool,
        transitions: broadcast::Receiver<StatusTransition>,
    ) -> Result<Self, NotifierError> {
        let client = Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(NotifierError::Client)?;

        let cancel = CancellationToken::new();
        let task_cancel = cancel.clone();

        let task = tokio::spawn(async move {
            run(pool, client, transitions, task_cancel).await;
        });

        Ok(Self { cancel, task })
    }

    /// Stop the delivery loop and wait for it to finish.
    pub async fn shutdown(self) {
        self.cancel.cancel();
        if let Err(error) = self.task.await {
            tracing::warn!(%error, "notification task failed");
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum NotifierError {
    #[error("failed to build HTTP client: {0}")]
    Client(#[source] reqwest::Error),
}

async fn run(
    pool: SqlitePool,
    client: Client,
    mut transitions: broadcast::Receiver<StatusTransition>,
    cancel: CancellationToken,
) {
    tracing::info!("notification worker started");

    loop {
        let transition = tokio::select! {
            _ = cancel.cancelled() => break,
            received = transitions.recv() => match received {
                Ok(transition) => transition,
                Err(RecvError::Lagged(skipped)) => {
                    tracing::warn!(
                        skipped,
                        "notifier lagged behind status transitions; notifications were dropped"
                    );
                    continue;
                }
                Err(RecvError::Closed) => break,
            },
        };

        if transition.current == CheckStatus::Pending {
            continue;
        }

        dispatch(&pool, &client, &transition).await;
    }

    tracing::info!("notification worker stopped");
}

/// Deliver one transition to every active channel, concurrently.
async fn dispatch(pool: &SqlitePool, client: &Client, transition: &StatusTransition) {
    let channels = match load_active_channels(pool).await {
        Ok(channels) => channels,
        Err(error) => {
            tracing::error!(%error, "failed to load notification channels");
            return;
        }
    };

    if channels.is_empty() {
        return;
    }

    let payload = Arc::new(NotificationPayload::from_transition(transition));

    let deliveries = channels.into_iter().map(|channel| {
        let client = client.clone();
        let payload = Arc::clone(&payload);
        async move {
            let result = deliver(&client, &channel, &payload).await;
            (channel, result)
        }
    });

    for (channel, result) in futures_util::future::join_all(deliveries).await {
        match result {
            Ok(()) => {
                tracing::info!(
                    channel_id = channel.id,
                    channel = %channel.name,
                    channel_type = %channel.channel_type,
                    monitor_id = transition.monitor_id,
                    status = %transition.current,
                    "notification delivered"
                );
            }
            Err(error) => {
                tracing::warn!(
                    channel_id = channel.id,
                    channel = %channel.name,
                    channel_type = %channel.channel_type,
                    monitor_id = transition.monitor_id,
                    %error,
                    "notification delivery failed"
                );
            }
        }
    }
}

async fn load_active_channels(pool: &SqlitePool) -> sqlx::Result<Vec<NotificationChannel>> {
    sqlx::query_as::<_, NotificationChannel>(
        "SELECT id, name, channel_type, config_json, is_active, created_at \
         FROM notification_channels WHERE is_active = 1 ORDER BY id",
    )
    .fetch_all(pool)
    .await
}

async fn deliver(
    client: &Client,
    channel: &NotificationChannel,
    payload: &NotificationPayload,
) -> Result<(), String> {
    let channel_type = ChannelType::from_str(&channel.channel_type)
        .map_err(|error| format!("invalid channel type: {error}"))?;

    match channel_type {
        ChannelType::Telegram => {
            let config: TelegramConfig = serde_json::from_str(&channel.config_json)
                .map_err(|error| format!("invalid telegram config: {error}"))?;
            send_telegram(client, &config, payload).await
        }
        ChannelType::Webhook => {
            let config: WebhookConfig = serde_json::from_str(&channel.config_json)
                .map_err(|error| format!("invalid webhook config: {error}"))?;
            send_webhook(client, &config.url, payload).await
        }
    }
}

async fn send_telegram(
    client: &Client,
    config: &TelegramConfig,
    payload: &NotificationPayload,
) -> Result<(), String> {
    let url = format!(
        "https://api.telegram.org/bot{}/sendMessage",
        config.bot_token
    );
    let body = TelegramMessage {
        chat_id: &config.chat_id,
        text: &payload.text,
        disable_web_page_preview: true,
    };

    let response = client
        .post(url)
        .json(&body)
        .send()
        .await
        .map_err(|error| format!("telegram request failed: {error}"))?;

    ensure_success(response, "telegram").await
}

async fn send_webhook(
    client: &Client,
    url: &str,
    payload: &NotificationPayload,
) -> Result<(), String> {
    let response = client
        .post(url)
        .json(payload)
        .send()
        .await
        .map_err(|error| format!("webhook request failed: {error}"))?;

    ensure_success(response, "webhook").await
}

async fn ensure_success(response: reqwest::Response, kind: &str) -> Result<(), String> {
    if response.status().is_success() {
        return Ok(());
    }

    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    let body: String = body.chars().take(MAX_ERROR_BODY_CHARS).collect();

    Err(format!("{kind} endpoint returned {status}: {body}"))
}

/// Telegram `sendMessage` request body.
#[derive(Debug, Serialize)]
struct TelegramMessage<'a> {
    chat_id: &'a str,
    text: &'a str,
    disable_web_page_preview: bool,
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use axum::extract::Json as AxumJson;
    use axum::http::StatusCode;
    use axum::routing::post;
    use axum::Router;
    use chrono::{TimeZone, Utc};
    use serde_json::{json, Value};
    use tokio::net::TcpListener;
    use tokio::sync::mpsc;

    use super::*;

    fn sample_transition(current: CheckStatus) -> StatusTransition {
        StatusTransition {
            monitor_id: 7,
            monitor_name: "core-router".to_string(),
            target: "192.168.1.1".to_string(),
            previous: Some(CheckStatus::Up),
            current,
            error_message: Some("connection refused".to_string()),
            occurred_at: Utc
                .with_ymd_and_hms(2026, 12, 14, 10, 30, 0)
                .single()
                .expect("timestamp"),
        }
    }

    #[test]
    fn payload_maps_transition_fields() {
        let payload = NotificationPayload::from_transition(&sample_transition(CheckStatus::Down));

        assert_eq!(payload.event, "monitor_down");
        assert_eq!(payload.status, CheckStatus::Down);
        assert_eq!(payload.monitor_id, 7);
        assert_eq!(payload.target, "192.168.1.1");
        assert!(payload.text.contains("core-router"));
        assert!(payload.text.contains("connection refused"));
        assert_eq!(payload.text, payload.content);
    }

    #[test]
    fn telegram_text_includes_error_and_time() {
        let payload = NotificationPayload::from_transition(&sample_transition(CheckStatus::Down));

        assert!(payload.text.contains("2026-12-14 10:30:00 UTC"));
        assert!(payload.text.contains("DOWN"));
        assert!(payload.text.contains("🔴"));
    }

    #[tokio::test]
    async fn webhook_delivery_posts_json() {
        let (url, mut received, server) = spawn_webhook_server().await;
        let client = Client::builder().build().expect("client");
        let payload = NotificationPayload::from_transition(&sample_transition(CheckStatus::Down));

        send_webhook(&client, &url, &payload)
            .await
            .expect("deliver webhook");

        let body = tokio::time::timeout(Duration::from_secs(5), received.recv())
            .await
            .expect("webhook timeout")
            .expect("webhook body");

        assert_eq!(body["event"], "monitor_down");
        assert_eq!(body["monitor_name"], "core-router");
        assert_eq!(body["status"], "DOWN");
        assert!(body["text"]
            .as_str()
            .is_some_and(|text| text.contains("DOWN")));

        server.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn notifier_delivers_active_channels() {
        let path = temp_db_path();
        let pool = crate::db::init_db(&path).await.expect("init db");

        let (url, mut received, server) = spawn_webhook_server().await;
        insert_channel(
            &pool,
            "ops",
            "webhook",
            &json!({ "url": url }).to_string(),
            true,
        )
        .await;
        insert_channel(
            &pool,
            "disabled",
            "webhook",
            &json!({ "url": "http://127.0.0.1:1/hook" }).to_string(),
            false,
        )
        .await;

        let (transitions, receiver) = broadcast::channel(8);
        let notifier = Notifier::start(pool.clone(), receiver).expect("start notifier");

        transitions
            .send(sample_transition(CheckStatus::Down))
            .expect("send transition");

        let body = tokio::time::timeout(Duration::from_secs(5), received.recv())
            .await
            .expect("notification timeout")
            .expect("notification body");
        assert_eq!(body["monitor_id"], 7);

        notifier.shutdown().await;
        server.abort();
        pool.close().await;
        cleanup_db(&path).await;
    }

    /// Full path: monitor worker sees `UP`, the target disappears, and the
    /// resulting `DOWN` transition reaches a real webhook channel.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn worker_down_transition_reaches_webhook_channel() {
        let path = temp_db_path();
        let pool = crate::db::init_db(&path).await.expect("init db");

        let (url, mut received, server) = spawn_webhook_server().await;
        insert_channel(
            &pool,
            "ops",
            "webhook",
            &json!({ "url": url }).to_string(),
            true,
        )
        .await;

        // Bind a TCP target and keep it open so the first check confirms UP.
        let target = TcpListener::bind("127.0.0.1:0").await.expect("target bind");
        let target_port = target.local_addr().expect("target addr").port();
        let monitor_id = insert_tcp_monitor(&pool, target_port).await;

        let worker = crate::worker::Worker::start(pool.clone()).expect("start monitoring worker");
        let notifier =
            Notifier::start(pool.clone(), worker.handle().subscribe()).expect("start notifier");

        wait_for_status(&pool, monitor_id, "UP").await;

        // Closing the listener turns the next check into a confirmed DOWN.
        drop(target);
        wait_for_status(&pool, monitor_id, "DOWN").await;

        let body = tokio::time::timeout(Duration::from_secs(10), received.recv())
            .await
            .expect("notification timeout")
            .expect("notification body");
        assert_eq!(body["event"], "monitor_down");
        assert_eq!(body["monitor_id"], monitor_id);
        assert_eq!(body["status"], "DOWN");

        notifier.shutdown().await;
        worker.shutdown().await;
        server.abort();
        pool.close().await;
        cleanup_db(&path).await;
    }

    async fn insert_tcp_monitor(pool: &SqlitePool, port: u16) -> i64 {
        sqlx::query(
            "INSERT INTO monitors \
             (name, group_name, monitor_type, target, port, interval_sec, timeout_ms, \
              max_retries, latency_threshold_ms, is_active) \
             VALUES ('flappy', 'General', 'tcp', '127.0.0.1', ?, 1, 1000, 1, 500, 1)",
        )
        .bind(i64::from(port))
        .execute(pool)
        .await
        .expect("insert monitor")
        .last_insert_rowid()
    }

    async fn wait_for_status(pool: &SqlitePool, monitor_id: i64, expected: &str) {
        for _ in 0..120 {
            let status = sqlx::query_scalar::<_, String>(
                "SELECT status FROM heartbeats WHERE monitor_id = ? ORDER BY id DESC LIMIT 1",
            )
            .bind(monitor_id)
            .fetch_optional(pool)
            .await
            .expect("heartbeat query");

            if status.as_deref() == Some(expected) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        panic!("monitor {monitor_id} did not reach {expected}");
    }

    async fn insert_channel(
        pool: &SqlitePool,
        name: &str,
        channel_type: &str,
        config_json: &str,
        is_active: bool,
    ) {
        sqlx::query(
            "INSERT INTO notification_channels (name, channel_type, config_json, is_active) \
             VALUES (?, ?, ?, ?)",
        )
        .bind(name)
        .bind(channel_type)
        .bind(config_json)
        .bind(is_active)
        .execute(pool)
        .await
        .expect("insert channel");
    }

    async fn spawn_webhook_server() -> (String, mpsc::Receiver<Value>, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let (sender, receiver) = mpsc::channel(8);

        let app = Router::new().route(
            "/hook",
            post(move |AxumJson(payload): AxumJson<Value>| {
                let sender = sender.clone();
                async move {
                    let _ = sender.send(payload).await;
                    StatusCode::OK
                }
            }),
        );

        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        (format!("http://127.0.0.1:{port}/hook"), receiver, server)
    }

    fn temp_db_path() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "rustpulse-notifier-test-{}-{nanos}.db",
            std::process::id()
        ))
    }

    async fn cleanup_db(path: &Path) {
        let _ = tokio::fs::remove_file(path).await;
        let _ = tokio::fs::remove_file(format!("{}-wal", path.display())).await;
        let _ = tokio::fs::remove_file(format!("{}-shm", path.display())).await;
    }
}
