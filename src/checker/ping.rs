//! Cross-platform ICMP ping checker built on `surge-ping`.

use std::net::IpAddr;
use std::str::FromStr;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};

use surge_ping::{Client, Config, PingIdentifier, PingSequence, ICMP};

use super::{CheckError, CheckOutcome};

const PAYLOAD: &[u8] = b"rustpulse-icmp";
static NEXT_IDENTIFIER: AtomicU16 = AtomicU16::new(1);

/// Send a single ICMP echo request and measure the round-trip time.
pub async fn check(target: &str, timeout: Duration) -> Result<CheckOutcome, CheckError> {
    let host = resolve(target)
        .await
        .map_err(|reason| CheckError::InvalidTarget {
            target: target.to_string(),
            reason,
        })?;

    let config = match host {
        IpAddr::V4(_) => Config::default(),
        IpAddr::V6(_) => Config::builder().kind(ICMP::V6).build(),
    };

    let client = match Client::new(&config) {
        Ok(client) => client,
        Err(error) => {
            return Ok(CheckOutcome::down(
                None,
                format!("failed to open ICMP socket: {error}"),
            ));
        }
    };

    let identifier = NEXT_IDENTIFIER.fetch_add(1, Ordering::Relaxed);
    let mut pinger = client.pinger(host, PingIdentifier(identifier)).await;
    pinger.timeout(timeout);

    let started = Instant::now();
    match pinger.ping(PingSequence(0), PAYLOAD).await {
        Ok((_packet, rtt)) => Ok(CheckOutcome::up(duration_ms(rtt))),
        Err(error) => Ok(CheckOutcome::down(
            Some(duration_ms(started.elapsed())),
            format!("ping failed: {error}"),
        )),
    }
}

/// Resolve an IP literal or hostname to a single address.
async fn resolve(target: &str) -> Result<IpAddr, String> {
    let target = target.trim();
    if target.is_empty() {
        return Err("target is empty".to_string());
    }

    if let Ok(ip) = IpAddr::from_str(target) {
        return Ok(ip);
    }

    match tokio::net::lookup_host((target, 0)).await {
        Ok(mut addresses) => addresses
            .next()
            .map(|address| address.ip())
            .ok_or_else(|| format!("no IP address found for '{target}'")),
        Err(error) => Err(format!("DNS lookup failed: {error}")),
    }
}

fn duration_ms(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn resolves_ip_literal_and_hostname() {
        assert_eq!(
            resolve("127.0.0.1").await.expect("literal"),
            "127.0.0.1".parse::<IpAddr>().expect("ip")
        );

        let resolved = resolve("localhost").await;
        assert!(resolved.is_ok(), "{resolved:?}");
    }

    #[tokio::test]
    async fn rejects_empty_target() {
        assert!(resolve("   ").await.is_err());
    }

    #[tokio::test]
    async fn loopback_check_reports_outcome_without_panicking() {
        let outcome = check("127.0.0.1", Duration::from_secs(2))
            .await
            .expect("valid target");
        println!("loopback outcome: {outcome:?}");

        if outcome.success {
            assert!(outcome.latency_ms.is_some());
            assert!(outcome.error_message.is_none());
        } else {
            assert!(outcome.error_message.is_some());
        }
    }
}
