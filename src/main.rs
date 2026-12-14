//! RustPulse entry point: configuration, database bootstrap, server startup and
//! the monitoring, notification and retention task lifecycles.
//!
//! REST API routes and SSE are mounted here; notification delivery and heartbeat
//! cleanup are started alongside the monitoring worker. Embedded UI assets are
//! added in Phase 5.

mod api;
mod checker;
mod config;
mod db;
mod models;
mod notifier;
mod worker;

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

use crate::api::AppState;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_tracing();

    let config = config::Config::load();
    tracing::info!(
        host = %config.host,
        port = config.port,
        db_path = %config.db_path.display(),
        retention_days = config.retention_days,
        cleanup_interval_hours = config.cleanup_interval_hours,
        "starting RustPulse"
    );

    let pool = db::init_db(&config.db_path).await?;

    let addr = config.bind_addr();
    let listener = TcpListener::bind(&addr)
        .await
        .with_context(|| format!("failed to bind server to {addr}"))?;

    tracing::info!("RustPulse listening on http://{addr}");

    let worker =
        worker::Worker::start(pool.clone()).context("failed to start monitoring worker")?;

    // Subscribe immediately so transitions emitted by the worker are delivered.
    let notifier = notifier::Notifier::start(pool.clone(), worker.handle().subscribe())
        .context("failed to start notification worker")?;

    let cleanup = db::CleanupHandle::start(
        pool.clone(),
        config.retention_days,
        Duration::from_secs(config.cleanup_interval_hours * 3600),
    );

    let state = Arc::new(AppState {
        pool: pool.clone(),
        worker: worker.handle(),
    });

    let app = Router::new()
        .route("/health", get(health))
        .merge(api::assets::router())
        .merge(api::router(state.clone()))
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .with_state(state);

    let serve_result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("HTTP server error");

    notifier.shutdown().await;
    worker.shutdown().await;
    cleanup.shutdown().await;
    pool.close().await;
    tracing::info!("database pool closed; shutdown complete");

    serve_result
}

async fn health(State(state): State<Arc<AppState>>) -> (StatusCode, Json<Value>) {
    match db::count_users(&state.pool).await {
        Ok(users) => (
            StatusCode::OK,
            Json(json!({
                "status": "ok",
                "service": "rustpulse",
                "version": env!("CARGO_PKG_VERSION"),
                "setup_required": users == 0,
            })),
        ),
        Err(error) => {
            tracing::error!(%error, "health check failed");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({
                    "status": "error",
                    "service": "rustpulse",
                    "error": error.to_string(),
                })),
            )
        }
    }
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("rustpulse=info,tower_http=info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
}

/// Cross-platform graceful shutdown: Ctrl+C everywhere, SIGTERM on Unix.
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(%error, "failed to listen for Ctrl+C");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => {
                tracing::error!(%error, "failed to listen for SIGTERM");
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    tracing::info!("shutdown signal received");
}
