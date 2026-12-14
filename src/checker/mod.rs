//! Network checkers and the dispatcher used by the monitoring worker.
//!
//! Each checker performs a single probe and reports a [`CheckOutcome`]. Retry
//! handling, heartbeat persistence and status transitions live in
//! [`crate::worker`], not here.

pub mod http;
pub mod ping;
pub mod tcp;

use std::str::FromStr;
use std::time::Duration;

use chrono::{DateTime, Utc};
use thiserror::Error;

use crate::models::{Monitor, MonitorType};

/// Default timeout used when a monitor has a non-positive `timeout_ms`.
pub const DEFAULT_CHECK_TIMEOUT_MS: i64 = 5000;

/// Number of days before a TLS certificate expiry that triggers a warning.
pub const TLS_EXPIRY_WARNING_DAYS: i64 = 14;

/// Observed TLS certificate expiry for an HTTPS check.
#[derive(Debug, Clone)]
pub struct TlsExpiry {
    pub expires_at: DateTime<Utc>,
    pub days_remaining: i64,
}

impl TlsExpiry {
    /// True when the certificate expires within [`TLS_EXPIRY_WARNING_DAYS`].
    pub fn is_warning(&self) -> bool {
        self.days_remaining < TLS_EXPIRY_WARNING_DAYS
    }
}

/// Result of a single check attempt.
#[derive(Debug, Clone)]
pub struct CheckOutcome {
    /// Whether the probe itself succeeded (for HTTP: a 2xx response).
    pub success: bool,
    /// Measured latency in milliseconds, when it could be measured.
    pub latency_ms: Option<i64>,
    /// Failure reason, suitable for the `heartbeats.error_message` column.
    pub error_message: Option<String>,
    /// Certificate information for successful HTTPS connections.
    pub tls_expiry: Option<TlsExpiry>,
}

impl CheckOutcome {
    pub fn up(latency_ms: i64) -> Self {
        Self {
            success: true,
            latency_ms: Some(latency_ms),
            error_message: None,
            tls_expiry: None,
        }
    }

    pub fn down(latency_ms: Option<i64>, error_message: impl Into<String>) -> Self {
        Self {
            success: false,
            latency_ms,
            error_message: Some(error_message.into()),
            tls_expiry: None,
        }
    }
}

/// Invalid monitor configuration. Runtime network errors are reported through
/// [`CheckOutcome`] so that they can be stored as heartbeat error messages.
#[derive(Debug, Error)]
pub enum CheckError {
    #[error("unsupported monitor type: {0}")]
    UnsupportedType(String),

    #[error("monitor '{name}' is missing a TCP port")]
    MissingPort { name: String },

    #[error("monitor '{name}' has an invalid TCP port: {port}")]
    InvalidPort { name: String, port: i64 },

    #[error("invalid ping target '{target}': {reason}")]
    InvalidTarget { target: String, reason: String },

    #[error("failed to build HTTP client: {0}")]
    Http(#[from] reqwest::Error),
}

/// Dispatches a monitor to the correct checker.
pub struct Checker {
    http: http::HttpChecker,
}

impl Checker {
    pub fn new() -> Result<Self, CheckError> {
        Ok(Self {
            http: http::HttpChecker::new()?,
        })
    }

    /// Run a single check. Configuration problems return [`CheckError`];
    /// network failures are returned as an unsuccessful [`CheckOutcome`].
    pub async fn check(&self, monitor: &Monitor) -> Result<CheckOutcome, CheckError> {
        let monitor_type =
            MonitorType::from_str(&monitor.monitor_type).map_err(CheckError::UnsupportedType)?;
        let timeout = check_timeout(monitor);

        match monitor_type {
            MonitorType::Http => Ok(self.http.check(&monitor.target, timeout).await),
            MonitorType::Ping => ping::check(&monitor.target, timeout).await,
            MonitorType::Tcp => tcp::check(monitor, timeout).await,
        }
    }
}

/// Effective per-check timeout for a monitor.
pub fn check_timeout(monitor: &Monitor) -> Duration {
    let millis = if monitor.timeout_ms > 0 {
        monitor.timeout_ms
    } else {
        DEFAULT_CHECK_TIMEOUT_MS
    };
    Duration::from_millis(millis as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tls_warning_uses_fourteen_day_boundary() {
        let expires_at = Utc::now();
        let warning = TlsExpiry {
            expires_at,
            days_remaining: 13,
        };
        let healthy = TlsExpiry {
            expires_at,
            days_remaining: 14,
        };

        assert!(warning.is_warning());
        assert!(!healthy.is_warning());
    }

    #[test]
    fn timeout_falls_back_for_non_positive_values() {
        let mut monitor = sample_monitor();
        monitor.timeout_ms = 0;
        assert_eq!(check_timeout(&monitor), Duration::from_millis(5000));

        monitor.timeout_ms = 2500;
        assert_eq!(check_timeout(&monitor), Duration::from_millis(2500));
    }

    fn sample_monitor() -> Monitor {
        Monitor {
            id: 1,
            name: "sample".to_string(),
            group_name: "General".to_string(),
            monitor_type: "http".to_string(),
            target: "http://127.0.0.1/".to_string(),
            port: None,
            interval_sec: 60,
            timeout_ms: 5000,
            max_retries: 3,
            latency_threshold_ms: Some(500),
            is_active: true,
            created_at: None,
        }
    }
}
