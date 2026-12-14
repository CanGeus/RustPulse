//! Asynchronous TCP port checker.

use std::time::{Duration, Instant};

use tokio::net::TcpStream;

use super::{CheckError, CheckOutcome};
use crate::models::Monitor;

/// Open a TCP connection to `monitor.target:monitor.port` and measure the
/// handshake latency.
pub async fn check(monitor: &Monitor, timeout: Duration) -> Result<CheckOutcome, CheckError> {
    let port = monitor
        .port
        .ok_or_else(|| CheckError::MissingPort {
            name: monitor.name.clone(),
        })
        .and_then(|port| {
            u16::try_from(port).map_err(|_| CheckError::InvalidPort {
                name: monitor.name.clone(),
                port,
            })
        })?;

    let target = monitor.target.trim();
    if target.is_empty() {
        return Ok(CheckOutcome::down(None, "TCP target is empty"));
    }

    let started = Instant::now();
    match tokio::time::timeout(timeout, TcpStream::connect((target, port))).await {
        Ok(Ok(stream)) => {
            drop(stream);
            Ok(CheckOutcome::up(elapsed_ms(started)))
        }
        Ok(Err(error)) => Ok(CheckOutcome::down(
            Some(elapsed_ms(started)),
            format!("TCP connection failed: {error}"),
        )),
        Err(_) => Ok(CheckOutcome::down(
            Some(elapsed_ms(started)),
            format!("TCP connection timed out after {} ms", timeout.as_millis()),
        )),
    }
}

fn elapsed_ms(started: Instant) -> i64 {
    i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use tokio::net::TcpListener;

    use super::*;

    #[tokio::test]
    async fn connects_to_open_port() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();

        let outcome = check(&monitor(port as i64), Duration::from_secs(2))
            .await
            .expect("check");

        assert!(outcome.success);
        assert!(outcome.latency_ms.is_some());
        drop(listener);
    }

    #[tokio::test]
    async fn reports_closed_port() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);

        let outcome = check(&monitor(port as i64), Duration::from_secs(2))
            .await
            .expect("check");

        assert!(!outcome.success);
        assert!(outcome.error_message.is_some());
    }

    #[tokio::test]
    async fn rejects_missing_or_invalid_port() {
        let mut missing = monitor(0);
        missing.port = None;
        assert!(matches!(
            check(&missing, Duration::from_secs(1)).await,
            Err(CheckError::MissingPort { .. })
        ));

        assert!(matches!(
            check(&monitor(-1), Duration::from_secs(1)).await,
            Err(CheckError::InvalidPort { .. })
        ));

        assert!(matches!(
            check(&monitor(70_000), Duration::from_secs(1)).await,
            Err(CheckError::InvalidPort { .. })
        ));
    }

    fn monitor(port: i64) -> Monitor {
        Monitor {
            id: 1,
            name: "tcp-sample".to_string(),
            group_name: "General".to_string(),
            monitor_type: "tcp".to_string(),
            target: "127.0.0.1".to_string(),
            port: Some(port),
            interval_sec: 60,
            timeout_ms: 2000,
            max_retries: 3,
            latency_threshold_ms: Some(500),
            is_active: true,
            created_at: None,
        }
    }
}
