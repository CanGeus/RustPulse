//! HTTP/HTTPS checker with latency measurement and TLS expiry inspection.

use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use reqwest::redirect::Policy;
use reqwest::tls::TlsInfo;
use reqwest::Client;
use x509_parser::parse_x509_certificate;

use super::{CheckOutcome, TlsExpiry};

/// Reusable HTTP client configured for rustls-only TLS and certificate info.
pub struct HttpChecker {
    client: Client,
}

impl HttpChecker {
    pub fn new() -> Result<Self, reqwest::Error> {
        let client = Client::builder()
            .user_agent(concat!("RustPulse/", env!("CARGO_PKG_VERSION")))
            .redirect(Policy::limited(10))
            .tls_info(true)
            .build()?;
        Ok(Self { client })
    }

    /// Perform one HTTP request and validate that the status is `200..=299`.
    pub async fn check(&self, target: &str, timeout: Duration) -> CheckOutcome {
        let started = Instant::now();
        let response = match self.client.get(target).timeout(timeout).send().await {
            Ok(response) => response,
            Err(error) => {
                return CheckOutcome::down(
                    Some(elapsed_ms(started)),
                    describe_request_error(&error, timeout),
                );
            }
        };

        let latency_ms = elapsed_ms(started);
        let status = response.status();
        let tls_expiry = response
            .extensions()
            .get::<TlsInfo>()
            .and_then(inspect_certificate);

        if status.is_success() {
            CheckOutcome {
                success: true,
                latency_ms: Some(latency_ms),
                error_message: None,
                tls_expiry,
            }
        } else {
            CheckOutcome {
                success: false,
                latency_ms: Some(latency_ms),
                error_message: Some(format!("unexpected HTTP status {status}")),
                tls_expiry,
            }
        }
    }
}

/// Extract the peer certificate's expiry date from a completed TLS handshake.
fn inspect_certificate(info: &TlsInfo) -> Option<TlsExpiry> {
    let der = info.peer_certificate()?;
    let (_, certificate) = parse_x509_certificate(der).ok()?;
    let expires_at =
        DateTime::<Utc>::from_timestamp(certificate.validity().not_after.timestamp(), 0)?;
    let days_remaining = (expires_at - Utc::now()).num_days();

    Some(TlsExpiry {
        expires_at,
        days_remaining,
    })
}

fn describe_request_error(error: &reqwest::Error, timeout: Duration) -> String {
    if error.is_timeout() {
        format!("request timed out after {} ms", timeout.as_millis())
    } else if error.is_redirect() {
        format!("too many redirects: {error}")
    } else if error.is_connect() {
        format!("connection failed: {error}")
    } else {
        format!("request failed: {error}")
    }
}

fn elapsed_ms(started: Instant) -> i64 {
    i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    #[tokio::test]
    async fn accepts_2xx_response() {
        let target = serve_once("HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n").await;
        let checker = HttpChecker::new().expect("client");

        let outcome = checker.check(&target, Duration::from_secs(5)).await;

        assert!(outcome.success, "{:?}", outcome.error_message);
        assert!(outcome.latency_ms.is_some());
        assert!(outcome.error_message.is_none());
    }

    #[tokio::test]
    async fn reports_unexpected_status() {
        let target =
            serve_once("HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n").await;
        let checker = HttpChecker::new().expect("client");

        let outcome = checker.check(&target, Duration::from_secs(5)).await;

        assert!(!outcome.success);
        assert!(outcome
            .error_message
            .as_deref()
            .is_some_and(|message| message.contains("503")));
    }

    #[tokio::test]
    async fn reports_connection_failure() {
        // Bind and immediately release a port so that nothing is listening.
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        drop(listener);

        let checker = HttpChecker::new().expect("client");
        let outcome = checker
            .check(&format!("http://{addr}/"), Duration::from_secs(2))
            .await;

        assert!(!outcome.success);
        assert!(outcome.error_message.is_some());
    }

    async fn serve_once(response: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");

        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buffer = [0_u8; 1024];
                let _ = stream.read(&mut buffer).await;
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });

        format!("http://{addr}/")
    }
}
