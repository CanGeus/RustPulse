//! Admin setup, login, logout and the session auth middleware (Phase 3).
//!
//! The application supports exactly one admin account. Sessions are stored in
//! the `sessions` table (migration 002) so a server restart does not log the
//! operator out. Credentials are verified against an Argon2id hash and the
//! session token travels in an `HttpOnly` cookie.

use std::sync::Arc;

use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use axum::{Extension, Json};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use chrono::{Duration, Utc};
use rand::rngs::OsRng;
use rand::RngCore;
use sqlx::{FromRow, SqlitePool};

use crate::api::{ApiError, AppState};
use crate::models::{AuthResponse, LoginRequest, SetupRequest};

/// Name of the session cookie.
pub const SESSION_COOKIE: &str = "rustpulse_session";

/// Server-side session lifetime in days.
pub const SESSION_TTL_DAYS: i64 = 7;

const MIN_USERNAME_LEN: usize = 3;
const MAX_USERNAME_LEN: usize = 64;
const MIN_PASSWORD_LEN: usize = 8;
const MAX_PASSWORD_LEN: usize = 128;
const SESSION_TOKEN_BYTES: usize = 32;

/// Authenticated admin attached to the request by [`require_auth`].
#[derive(Debug, Clone, FromRow)]
pub struct AuthUser {
    pub username: String,
}

/// `POST /api/auth/setup` — create the first admin and log it in.
pub async fn setup(
    State(state): State<Arc<AppState>>,
    jar: CookieJar,
    Json(payload): Json<SetupRequest>,
) -> Result<(CookieJar, Json<AuthResponse>), ApiError> {
    let username = validate_username(&payload.username)?;
    validate_password(&payload.password)?;

    let password_hash = hash_password(payload.password).await?;

    // The `WHERE NOT EXISTS` guard makes "first admin only" atomic even when
    // two setup requests arrive at the same time.
    let result = sqlx::query(
        "INSERT INTO users (username, password_hash) \
         SELECT ?, ? WHERE NOT EXISTS (SELECT 1 FROM users)",
    )
    .bind(&username)
    .bind(&password_hash)
    .execute(&state.pool)
    .await?;

    if result.rows_affected() == 0 {
        return Err(ApiError::conflict("admin account already exists"));
    }

    let token = create_session(&state.pool, result.last_insert_rowid()).await?;

    Ok((
        jar.add(session_cookie(token)),
        Json(AuthResponse { username }),
    ))
}

/// `POST /api/auth/login` — verify credentials and start a new session.
pub async fn login(
    State(state): State<Arc<AppState>>,
    jar: CookieJar,
    Json(payload): Json<LoginRequest>,
) -> Result<(CookieJar, Json<AuthResponse>), ApiError> {
    let username = payload.username.trim().to_string();

    let row: Option<(i64, String, String)> =
        sqlx::query_as("SELECT id, username, password_hash FROM users WHERE username = ?")
            .bind(&username)
            .fetch_optional(&state.pool)
            .await?;

    let Some((user_id, username, password_hash)) = row else {
        return Err(invalid_credentials());
    };

    if !verify_password(payload.password, password_hash).await? {
        return Err(invalid_credentials());
    }

    let token = create_session(&state.pool, user_id).await?;

    Ok((
        jar.add(session_cookie(token)),
        Json(AuthResponse { username }),
    ))
}

/// `POST /api/auth/logout` — delete the session and clear the cookie.
///
/// This route is public on purpose: an expired or already deleted session must
/// still be able to clear its cookie.
pub async fn logout(
    State(state): State<Arc<AppState>>,
    jar: CookieJar,
) -> Result<(CookieJar, StatusCode), ApiError> {
    if let Some(token) = jar.get(SESSION_COOKIE) {
        sqlx::query("DELETE FROM sessions WHERE token = ?")
            .bind(token.value())
            .execute(&state.pool)
            .await?;
    }

    Ok((jar.remove(removal_cookie()), StatusCode::NO_CONTENT))
}

/// `GET /api/auth/me` — current admin for the active session.
pub async fn me(Extension(user): Extension<AuthUser>) -> Json<AuthResponse> {
    Json(AuthResponse {
        username: user.username,
    })
}

/// Middleware that rejects requests without a valid, unexpired session.
pub async fn require_auth(
    State(state): State<Arc<AppState>>,
    jar: CookieJar,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let token = jar
        .get(SESSION_COOKIE)
        .map(|cookie| cookie.value().to_string())
        .ok_or_else(ApiError::unauthorized)?;

    let user = load_session_user(&state.pool, &token)
        .await?
        .ok_or_else(ApiError::unauthorized)?;

    request.extensions_mut().insert(user);

    Ok(next.run(request).await)
}

async fn load_session_user(pool: &SqlitePool, token: &str) -> sqlx::Result<Option<AuthUser>> {
    sqlx::query_as::<_, AuthUser>(
        "SELECT u.username AS username \
         FROM sessions s JOIN users u ON u.id = s.user_id \
         WHERE s.token = ? AND s.expires_at > ?",
    )
    .bind(token)
    .bind(Utc::now().naive_utc())
    .fetch_optional(pool)
    .await
}

async fn create_session(pool: &SqlitePool, user_id: i64) -> Result<String, ApiError> {
    let now = Utc::now();

    // Opportunistic cleanup: expired sessions never authenticate, so removing
    // them here keeps the table small without a dedicated background task.
    sqlx::query("DELETE FROM sessions WHERE expires_at <= ?")
        .bind(now.naive_utc())
        .execute(pool)
        .await?;

    let token = generate_session_token();
    let expires_at = (now + Duration::days(SESSION_TTL_DAYS)).naive_utc();

    sqlx::query("INSERT INTO sessions (token, user_id, expires_at) VALUES (?, ?, ?)")
        .bind(&token)
        .bind(user_id)
        .bind(expires_at)
        .execute(pool)
        .await?;

    Ok(token)
}

fn invalid_credentials() -> ApiError {
    ApiError::new(StatusCode::UNAUTHORIZED, "invalid username or password")
}

fn validate_username(raw: &str) -> Result<String, ApiError> {
    let username = raw.trim();

    if username.chars().count() < MIN_USERNAME_LEN || username.chars().count() > MAX_USERNAME_LEN {
        return Err(ApiError::bad_request(format!(
            "username must be between {MIN_USERNAME_LEN} and {MAX_USERNAME_LEN} characters"
        )));
    }

    if !username
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-'))
    {
        return Err(ApiError::bad_request(
            "username may only contain letters, digits, '.', '_' and '-'",
        ));
    }

    Ok(username.to_string())
}

fn validate_password(password: &str) -> Result<(), ApiError> {
    if password.chars().count() < MIN_PASSWORD_LEN || password.chars().count() > MAX_PASSWORD_LEN {
        return Err(ApiError::bad_request(format!(
            "password must be between {MIN_PASSWORD_LEN} and {MAX_PASSWORD_LEN} characters"
        )));
    }

    Ok(())
}

fn generate_session_token() -> String {
    let mut bytes = [0_u8; SESSION_TOKEN_BYTES];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn session_cookie(token: String) -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, token))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .build()
}

fn removal_cookie() -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, "")).path("/").build()
}

async fn hash_password(password: String) -> Result<String, ApiError> {
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|hash| hash.to_string())
            .map_err(|error| ApiError::internal(format!("failed to hash password: {error}")))
    })
    .await
    .map_err(|error| ApiError::internal(format!("password hash task failed: {error}")))?
}

async fn verify_password(password: String, password_hash: String) -> Result<bool, ApiError> {
    tokio::task::spawn_blocking(move || {
        let Ok(parsed) = PasswordHash::new(&password_hash) else {
            return false;
        };
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok()
    })
    .await
    .map_err(|error| ApiError::internal(format!("password verify task failed: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames_are_trimmed_and_validated() {
        assert_eq!(validate_username("  admin  ").expect("valid"), "admin");
        assert!(validate_username("ab").is_err());
        assert!(validate_username("bad name").is_err());
        assert!(validate_username("admin@host").is_err());
    }

    #[test]
    fn passwords_require_minimum_length() {
        assert!(validate_password("short").is_err());
        assert!(validate_password("password123").is_ok());
    }

    #[test]
    fn session_tokens_are_hex_and_unique() {
        let first = generate_session_token();
        let second = generate_session_token();

        assert_eq!(first.len(), SESSION_TOKEN_BYTES * 2);
        assert!(first.chars().all(|character| character.is_ascii_hexdigit()));
        assert_ne!(first, second);
    }

    #[test]
    fn session_cookie_is_http_only() {
        let cookie = session_cookie("token-value".to_string());

        assert_eq!(cookie.name(), SESSION_COOKIE);
        assert_eq!(cookie.value(), "token-value");
        assert_eq!(cookie.path(), Some("/"));
        assert_eq!(cookie.http_only(), Some(true));
        assert_eq!(cookie.same_site(), Some(SameSite::Lax));
    }

    #[tokio::test]
    async fn password_hashes_round_trip() {
        let hash = hash_password("password123".to_string())
            .await
            .expect("hash");

        assert!(hash.starts_with("$argon2"));
        assert!(verify_password("password123".to_string(), hash.clone())
            .await
            .expect("verify"));
        assert!(!verify_password("wrong-password".to_string(), hash)
            .await
            .expect("verify"));
    }
}
