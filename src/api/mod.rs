//! REST API router, shared application state and error handling.
//!
//! Routes are mounted under `/api`. Authentication endpoints and the public
//! surface live outside the auth layer; every monitor, notification channel,
//! statistics, import and SSE route requires a valid session cookie. The
//! embedded UI is served by [`assets`] (Phase 5).

pub mod assets;
pub mod auth;
pub mod channels;
pub mod monitors;
pub mod public;
pub mod sse;

use std::sync::Arc;

use axum::http::StatusCode;
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;
use sqlx::SqlitePool;

use crate::worker::WorkerHandle;

/// State shared by every API handler.
pub struct AppState {
    pub pool: SqlitePool,
    pub worker: WorkerHandle,
}

/// Error returned by API handlers. Rendered as `{"error": "<message>"}`.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    pub fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "authentication required")
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }

    /// Log the real cause and hide internal details from the client.
    pub fn internal(error: impl std::fmt::Display) -> Self {
        tracing::error!(%error, "internal API error");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal server error")
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        Self::internal(error)
    }
}

/// Build the `/api` router. State is provided by the caller (`main.rs`), which
/// keeps the worker handle and the SQLite pool in one place.
pub fn router(state: Arc<AppState>) -> Router<Arc<AppState>> {
    let protected = Router::new()
        .route("/auth/me", get(auth::me))
        .route("/monitors", get(monitors::list).post(monitors::create))
        .route("/monitors/export", get(monitors::export))
        .route("/monitors/import", post(monitors::import))
        .route(
            "/monitors/:id",
            get(monitors::get_one)
                .patch(monitors::update)
                .delete(monitors::delete),
        )
        .route("/monitors/:id/pause", post(monitors::pause))
        .route("/monitors/:id/resume", post(monitors::resume))
        .route("/monitors/:id/heartbeats", get(monitors::heartbeats))
        .route("/monitors/:id/uptime", get(monitors::uptime))
        .route("/stats", get(monitors::dashboard))
        .route("/groups", get(monitors::groups))
        .route(
            "/notification-channels",
            get(channels::list).post(channels::create),
        )
        .route(
            "/notification-channels/:id",
            get(channels::get_one)
                .patch(channels::update)
                .delete(channels::delete),
        )
        .route("/events", get(sse::events))
        .route_layer(middleware::from_fn_with_state(state, auth::require_auth));

    Router::new().nest(
        "/api",
        Router::new()
            .route("/auth/setup", post(auth::setup))
            .route("/auth/login", post(auth::login))
            .route("/auth/logout", post(auth::logout))
            .route("/public/status", get(public::status))
            .route("/public/events", get(public::events))
            .merge(protected),
    )
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use axum::body::{to_bytes, Body};
    use axum::http::{header, Request, StatusCode};
    use tower::ServiceExt;

    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn auth_flow_protects_api_and_persists_session() {
        let path = temp_db_path();
        let pool = crate::db::init_db(&path).await.expect("init db");
        let worker = crate::worker::Worker::start(pool.clone()).expect("start worker");
        let state = Arc::new(AppState {
            pool: pool.clone(),
            worker: worker.handle(),
        });
        let app = router(state.clone()).with_state(state);

        // Protected routes reject anonymous callers.
        let response = app
            .clone()
            .oneshot(get_request("/api/auth/me"))
            .await
            .expect("request");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

        // First-run setup creates the admin and logs it in immediately.
        let response = app
            .clone()
            .oneshot(json_request(
                "POST",
                "/api/auth/setup",
                r#"{"username":"admin","password":"password123"}"#,
            ))
            .await
            .expect("setup request");
        assert_eq!(response.status(), StatusCode::OK);

        let cookie = session_cookie_from(&response);
        assert!(cookie.starts_with("rustpulse_session="));

        // Setup only works once.
        let response = app
            .clone()
            .oneshot(json_request(
                "POST",
                "/api/auth/setup",
                r#"{"username":"second","password":"password123"}"#,
            ))
            .await
            .expect("second setup request");
        assert_eq!(response.status(), StatusCode::CONFLICT);

        // The session cookie authenticates the admin.
        let response = app
            .clone()
            .oneshot(request_with_cookie("GET", "/api/auth/me", &cookie, None))
            .await
            .expect("me request");
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_json(response).await;
        assert_eq!(body["username"], "admin");

        // Monitor creation requires auth and triggers a worker reload.
        let response = app
            .clone()
            .oneshot(request_with_cookie(
                "POST",
                "/api/monitors",
                &cookie,
                Some(r#"{"name":"example","monitor_type":"http","target":"http://127.0.0.1:9/"}"#),
            ))
            .await
            .expect("create monitor");
        assert_eq!(response.status(), StatusCode::CREATED);
        let monitor = body_json(response).await;
        assert_eq!(monitor["name"], "example");

        let response = app
            .clone()
            .oneshot(request_with_cookie("GET", "/api/monitors", &cookie, None))
            .await
            .expect("list monitors");
        assert_eq!(response.status(), StatusCode::OK);
        let monitors = body_json(response).await;
        assert_eq!(monitors.as_array().map(Vec::len), Some(1));

        // Notification channels are session-protected and support full CRUD.
        let response = app
            .clone()
            .oneshot(json_request(
                "POST",
                "/api/notification-channels",
                r#"{"name":"ops","channel_type":"webhook","config":{"url":"https://example.com/hook"}}"#,
            ))
            .await
            .expect("create channel without auth");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

        let response = app
            .clone()
            .oneshot(request_with_cookie(
                "POST",
                "/api/notification-channels",
                &cookie,
                Some(
                    r#"{"name":"ops","channel_type":"webhook","config":{"url":"https://example.com/hook"}}"#,
                ),
            ))
            .await
            .expect("create channel");
        assert_eq!(response.status(), StatusCode::CREATED);
        let channel = body_json(response).await;
        assert_eq!(channel["channel_type"], "webhook");
        assert_eq!(channel["config"]["url"], "<redacted>");
        let channel_id = channel["id"].as_i64().expect("channel id");

        let response = app
            .clone()
            .oneshot(request_with_cookie(
                "GET",
                "/api/notification-channels",
                &cookie,
                None,
            ))
            .await
            .expect("list channels");
        assert_eq!(response.status(), StatusCode::OK);
        let channels = body_json(response).await;
        assert_eq!(channels.as_array().map(Vec::len), Some(1));

        let response = app
            .clone()
            .oneshot(request_with_cookie(
                "PATCH",
                &format!("/api/notification-channels/{channel_id}"),
                &cookie,
                Some(r#"{"is_active":false}"#),
            ))
            .await
            .expect("disable channel");
        assert_eq!(response.status(), StatusCode::OK);
        let channel = body_json(response).await;
        assert_eq!(channel["is_active"], false);

        // Omitting `config` keeps the stored credential even though the API
        // only ever exposes a redacted value.
        let stored: String =
            sqlx::query_scalar("SELECT config_json FROM notification_channels WHERE id = ?")
                .bind(channel_id)
                .fetch_one(&pool)
                .await
                .expect("stored channel config");
        assert!(stored.contains("https://example.com/hook"));

        // The public status endpoint needs no session and never exposes targets.
        let response = app
            .clone()
            .oneshot(get_request("/api/public/status"))
            .await
            .expect("public status");
        assert_eq!(response.status(), StatusCode::OK);
        let public = body_json(response).await;
        assert_eq!(public["monitors"].as_array().map(Vec::len), Some(1));
        let public_monitor = &public["monitors"][0];
        assert!(public_monitor.get("target").is_none());
        assert!(public_monitor.get("port").is_none());
        assert!(public_monitor.get("error_message").is_none());
        assert!(public_monitor["history"].is_array());

        let response = app
            .clone()
            .oneshot(request_with_cookie(
                "DELETE",
                &format!("/api/notification-channels/{channel_id}"),
                &cookie,
                None,
            ))
            .await
            .expect("delete channel");
        assert_eq!(response.status(), StatusCode::NO_CONTENT);

        // Logout removes the server-side session.
        let response = app
            .clone()
            .oneshot(request_with_cookie(
                "POST",
                "/api/auth/logout",
                &cookie,
                None,
            ))
            .await
            .expect("logout");
        assert_eq!(response.status(), StatusCode::NO_CONTENT);

        let response = app
            .clone()
            .oneshot(request_with_cookie("GET", "/api/auth/me", &cookie, None))
            .await
            .expect("me after logout");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

        worker.shutdown().await;
        pool.close().await;
        cleanup_db(&path).await;
    }

    fn get_request(uri: &str) -> Request<Body> {
        Request::builder()
            .method("GET")
            .uri(uri)
            .body(Body::empty())
            .expect("request")
    }

    fn json_request(method: &str, uri: &str, body: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .expect("request")
    }

    fn request_with_cookie(
        method: &str,
        uri: &str,
        cookie: &str,
        body: Option<&str>,
    ) -> Request<Body> {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::COOKIE, cookie);
        if body.is_some() {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
        }
        builder
            .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
            .expect("request")
    }

    fn session_cookie_from(response: &axum::response::Response) -> String {
        response
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .map(str::to_string)
            .expect("session cookie")
    }

    async fn body_json(response: axum::response::Response) -> serde_json::Value {
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body");
        serde_json::from_slice(&bytes).expect("json body")
    }

    fn temp_db_path() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "rustpulse-api-test-{}-{nanos}.db",
            std::process::id()
        ))
    }

    async fn cleanup_db(path: &Path) {
        let _ = tokio::fs::remove_file(path).await;
        let _ = tokio::fs::remove_file(format!("{}-wal", path.display())).await;
        let _ = tokio::fs::remove_file(format!("{}-shm", path.display())).await;
    }
}
