//! CLI and environment configuration for RustPulse.
//!
//! Values can be supplied through CLI flags, environment variables, or a `.env`
//! file. CLI flags take precedence over environment variables.

use std::path::PathBuf;

use clap::Parser;

pub const DEFAULT_HOST: &str = "0.0.0.0";
pub const DEFAULT_PORT: u16 = 3000;
pub const DEFAULT_DB_PATH: &str = "./rustpulse.db";
pub const DEFAULT_RETENTION_DAYS: i64 = 30;
pub const DEFAULT_CLEANUP_INTERVAL_HOURS: u64 = 6;

/// Runtime configuration for the RustPulse server.
#[derive(Debug, Clone, Parser)]
#[command(
    name = "rustpulse",
    version,
    about = "Self-hosted uptime and network monitoring in a single binary"
)]
pub struct Config {
    /// Address the HTTP server binds to.
    #[arg(long, env = "RUSTPULSE_HOST", default_value = DEFAULT_HOST)]
    pub host: String,

    /// Port the HTTP server listens on.
    #[arg(long, env = "RUSTPULSE_PORT", default_value_t = DEFAULT_PORT)]
    pub port: u16,

    /// Path to the SQLite database file.
    #[arg(long, env = "RUSTPULSE_DB_PATH", default_value = DEFAULT_DB_PATH)]
    pub db_path: PathBuf,

    /// Delete heartbeats older than this many days.
    #[arg(
        long,
        env = "RUSTPULSE_RETENTION_DAYS",
        default_value_t = DEFAULT_RETENTION_DAYS,
        value_parser = clap::value_parser!(i64).range(1..=3650)
    )]
    pub retention_days: i64,

    /// Run heartbeat cleanup every N hours.
    #[arg(
        long,
        env = "RUSTPULSE_CLEANUP_INTERVAL_HOURS",
        default_value_t = DEFAULT_CLEANUP_INTERVAL_HOURS,
        value_parser = clap::value_parser!(u64).range(1..=8760)
    )]
    pub cleanup_interval_hours: u64,
}

impl Config {
    /// Load `.env` (when present) and parse CLI/environment configuration.
    pub fn load() -> Self {
        // A missing .env file is not an error: CLI flags and real environment
        // variables are still honored.
        let _ = dotenvy::dotenv();
        Self::parse()
    }

    /// Address passed to the TCP listener, e.g. `0.0.0.0:3000`.
    pub fn bind_addr(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[test]
    fn retention_defaults_match_prd() {
        let config = Config::try_parse_from(["rustpulse"]).expect("parse defaults");

        assert_eq!(config.retention_days, 30);
        assert_eq!(config.cleanup_interval_hours, 6);
    }

    #[test]
    fn retention_can_be_overridden_by_cli() {
        let config = Config::try_parse_from([
            "rustpulse",
            "--retention-days",
            "7",
            "--cleanup-interval-hours",
            "12",
        ])
        .expect("parse overrides");

        assert_eq!(config.retention_days, 7);
        assert_eq!(config.cleanup_interval_hours, 12);
    }

    #[test]
    fn invalid_retention_is_rejected() {
        assert!(Config::try_parse_from(["rustpulse", "--retention-days", "0"]).is_err());
        assert!(Config::try_parse_from(["rustpulse", "--cleanup-interval-hours", "0"]).is_err());
    }
}
