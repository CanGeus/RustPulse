//! Embedded frontend assets (Phase 5).
//!
//! HTML, CSS and JavaScript from `frontend/` are compiled into the binary with
//! `rust-embed`, so the dashboard works without Node.js, a CDN or internet
//! access at runtime. HTML is served with `no-cache` so a rebuilt binary always
//! shows the current UI; generated CSS/JS are revalidated on every request too.

use axum::body::Body;
use axum::extract::Path;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "frontend/"]
struct Assets;

/// Routes for the embedded UI. Handlers do not read application state, so the
/// router is generic over the final state type and can be merged in `main`.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/", get(index))
        .route("/login", get(login))
        .route("/status", get(status))
        .route("/assets/*path", get(asset))
}

async fn index() -> Response {
    embedded("index.html")
}

async fn login() -> Response {
    embedded("login.html")
}

async fn status() -> Response {
    embedded("status.html")
}

async fn asset(Path(path): Path<String>) -> Response {
    embedded(&format!("assets/{path}"))
}

fn embedded(path: &str) -> Response {
    let Some(content) = Assets::get(path) else {
        return (StatusCode::NOT_FOUND, "asset not found").into_response();
    };

    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let mut response = Response::new(Body::from(content.data.into_owned()));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(mime.as_ref())
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

#[cfg(test)]
mod tests {
    use axum::body::{to_bytes, Body};
    use axum::http::{header, Request, StatusCode};
    use tower::ServiceExt;

    use super::*;

    #[tokio::test]
    async fn serves_pages_and_assets() {
        let app = router::<()>();

        for (path, expected) in [
            ("/", "RustPulse"),
            ("/login", "RustPulse"),
            ("/status", "RustPulse"),
        ] {
            let response = app
                .clone()
                .oneshot(request(path))
                .await
                .expect("page request");
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            let body = to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("body");
            let html = String::from_utf8(body.to_vec()).expect("utf8");
            assert!(html.contains(expected), "{path} is missing {expected}");
        }

        let response = app
            .clone()
            .oneshot(request("/assets/app.css"))
            .await
            .expect("css request");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("text/css")
        );

        let response = app
            .oneshot(request("/assets/does-not-exist.js"))
            .await
            .expect("missing asset request");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    fn request(uri: &str) -> Request<Body> {
        Request::builder()
            .uri(uri)
            .body(Body::empty())
            .expect("request")
    }
}
