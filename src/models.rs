//! Database entities and API payloads (Serde).
//!
//! Some types are consumed incrementally in later phases (scheduler, REST API,
//! SSE and frontend). The module-level allowance keeps the Phase 1 build clean
//! while those consumers are still being built.

#![allow(dead_code)]

use std::fmt;
use std::str::FromStr;

use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

/// Supported monitor check types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MonitorType {
    Http,
    Ping,
    Tcp,
}

impl MonitorType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Ping => "ping",
            Self::Tcp => "tcp",
        }
    }
}

impl fmt::Display for MonitorType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for MonitorType {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "http" => Ok(Self::Http),
            "ping" => Ok(Self::Ping),
            "tcp" => Ok(Self::Tcp),
            other => Err(format!("unsupported monitor type: {other}")),
        }
    }
}

/// Heartbeat status stored in the database (`UP`, `DOWN`, `PENDING`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum CheckStatus {
    Up,
    Down,
    Pending,
}

impl CheckStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Up => "UP",
            Self::Down => "DOWN",
            Self::Pending => "PENDING",
        }
    }
}

impl fmt::Display for CheckStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CheckStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_uppercase().as_str() {
            "UP" => Ok(Self::Up),
            "DOWN" => Ok(Self::Down),
            "PENDING" => Ok(Self::Pending),
            other => Err(format!("unsupported heartbeat status: {other}")),
        }
    }
}

/// Row in the `users` table.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub password_hash: String,
    pub created_at: Option<NaiveDateTime>,
}

/// Row in the `monitors` table.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Monitor {
    pub id: i64,
    pub name: String,
    pub group_name: String,
    pub monitor_type: String,
    pub target: String,
    pub port: Option<i64>,
    pub interval_sec: i64,
    pub timeout_ms: i64,
    pub max_retries: i64,
    pub latency_threshold_ms: Option<i64>,
    pub is_active: bool,
    pub created_at: Option<NaiveDateTime>,
}

/// Row in the `heartbeats` table.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Heartbeat {
    pub id: i64,
    pub monitor_id: i64,
    pub status: String,
    pub latency_ms: Option<i64>,
    pub error_message: Option<String>,
    pub checked_at: Option<NaiveDateTime>,
}

/// Row in the `notification_channels` table.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct NotificationChannel {
    pub id: i64,
    pub name: String,
    pub channel_type: String,
    pub config_json: String,
    pub is_active: bool,
    pub created_at: Option<NaiveDateTime>,
}

/// Supported notification channel types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChannelType {
    Telegram,
    Webhook,
}

impl ChannelType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Telegram => "telegram",
            Self::Webhook => "webhook",
        }
    }
}

impl fmt::Display for ChannelType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ChannelType {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "telegram" => Ok(Self::Telegram),
            "webhook" => Ok(Self::Webhook),
            other => Err(format!("unsupported channel type: {other}")),
        }
    }
}

/// Payload for creating a notification channel.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateChannel {
    pub name: String,
    pub channel_type: ChannelType,
    /// Channel-specific configuration, e.g. `TelegramConfig` or `WebhookConfig`.
    pub config: serde_json::Value,
    #[serde(default = "default_is_active")]
    pub is_active: bool,
}

/// Payload for partially updating a notification channel.
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateChannel {
    pub name: Option<String>,
    pub channel_type: Option<ChannelType>,
    pub config: Option<serde_json::Value>,
    pub is_active: Option<bool>,
}

fn default_group_name() -> String {
    "General".to_string()
}

fn default_interval_sec() -> i64 {
    60
}

fn default_timeout_ms() -> i64 {
    5000
}

fn default_max_retries() -> i64 {
    3
}

fn default_latency_threshold_ms() -> Option<i64> {
    Some(500)
}

fn default_is_active() -> bool {
    true
}

/// Payload for creating a monitor. Also used by the JSON export/import format.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateMonitor {
    pub name: String,
    #[serde(default = "default_group_name")]
    pub group_name: String,
    pub monitor_type: MonitorType,
    pub target: String,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default = "default_interval_sec")]
    pub interval_sec: i64,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: i64,
    #[serde(default = "default_max_retries")]
    pub max_retries: i64,
    #[serde(default = "default_latency_threshold_ms")]
    pub latency_threshold_ms: Option<i64>,
    #[serde(default = "default_is_active")]
    pub is_active: bool,
}

/// Payload for partially updating a monitor.
///
/// `port` and `latency_threshold_ms` use a nested `Option` so that a PATCH
/// request can tell three cases apart: field absent (keep the current value),
/// explicit `null` (clear the value) and a concrete value (replace it).
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateMonitor {
    pub name: Option<String>,
    pub group_name: Option<String>,
    pub monitor_type: Option<MonitorType>,
    pub target: Option<String>,
    #[serde(default, deserialize_with = "deserialize_some")]
    pub port: Option<Option<u16>>,
    pub interval_sec: Option<i64>,
    pub timeout_ms: Option<i64>,
    pub max_retries: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_some")]
    pub latency_threshold_ms: Option<Option<i64>>,
    pub is_active: Option<bool>,
}

/// Deserialize a present field as `Some(value)`; a missing field keeps the
/// derived `Option` default (`None`).
fn deserialize_some<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// Re-importable collection of monitor configurations (export/import payload).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorBundle {
    pub monitors: Vec<CreateMonitor>,
}

/// Monitor row combined with its most recent observed state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorWithStatus {
    #[serde(flatten)]
    pub monitor: Monitor,
    pub status: Option<CheckStatus>,
    pub latency_ms: Option<i64>,
    pub checked_at: Option<NaiveDateTime>,
}

/// Uptime percentages over the standard reporting windows.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UptimeStats {
    pub uptime_24h: f64,
    pub uptime_7d: f64,
    pub uptime_30d: f64,
}

/// Aggregate dashboard counters.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DashboardStats {
    pub total_monitors: i64,
    pub up: i64,
    pub down: i64,
    pub pending: i64,
    pub avg_latency_ms: Option<f64>,
}

/// Login credentials payload.
#[derive(Debug, Clone, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

/// First-run admin setup payload.
#[derive(Debug, Clone, Deserialize)]
pub struct SetupRequest {
    pub username: String,
    pub password: String,
}

/// Safe authentication response (never includes the password hash).
#[derive(Debug, Clone, Serialize)]
pub struct AuthResponse {
    pub username: String,
}

/// Telegram notification channel configuration (`config_json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelegramConfig {
    pub bot_token: String,
    pub chat_id: String,
}

/// Generic webhook notification channel configuration (`config_json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookConfig {
    pub url: String,
}
