//! Notification channel CRUD (Phase 4).
//!
//! Channels are stored as rows in `notification_channels` with a type-specific
//! JSON configuration. Telegram uses `{"bot_token","chat_id"}`, webhooks use
//! `{"url"}`.
//!
//! API responses redact the credentials (`bot_token`, webhook `url`). A PATCH
//! that omits `config` keeps the stored secret, which lets the UI update the
//! name or active flag without ever seeing the token again.

use std::str::FromStr;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::NaiveDateTime;
use serde::Serialize;
use serde_json::Value;
use url::Url;

use crate::api::{ApiError, AppState};
use crate::models::{
    ChannelType, CreateChannel, NotificationChannel, TelegramConfig, UpdateChannel, WebhookConfig,
};

const MAX_CHANNEL_NAME_CHARS: usize = 128;
const REDACTED: &str = "<redacted>";

/// Safe representation returned to the browser.
#[derive(Debug, Serialize)]
pub struct ChannelResponse {
    pub id: i64,
    pub name: String,
    pub channel_type: String,
    pub config: Value,
    pub is_active: bool,
    pub created_at: Option<NaiveDateTime>,
}

impl From<NotificationChannel> for ChannelResponse {
    fn from(channel: NotificationChannel) -> Self {
        let mut config: Value = serde_json::from_str(&channel.config_json).unwrap_or(Value::Null);
        redact_config(&channel.channel_type, &mut config);

        Self {
            id: channel.id,
            name: channel.name,
            channel_type: channel.channel_type,
            config,
            is_active: channel.is_active,
            created_at: channel.created_at,
        }
    }
}

fn redact_config(channel_type: &str, config: &mut Value) {
    let Some(object) = config.as_object_mut() else {
        return;
    };

    let secret_field = match channel_type {
        "telegram" => "bot_token",
        "webhook" => "url",
        _ => return,
    };

    object.insert(
        secret_field.to_string(),
        Value::String(REDACTED.to_string()),
    );
}

/// `GET /api/notification-channels`
pub async fn list(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<ChannelResponse>>, ApiError> {
    let channels = sqlx::query_as::<_, NotificationChannel>(
        "SELECT id, name, channel_type, config_json, is_active, created_at \
         FROM notification_channels ORDER BY id",
    )
    .fetch_all(&state.pool)
    .await?;

    Ok(Json(
        channels.into_iter().map(ChannelResponse::from).collect(),
    ))
}

/// `GET /api/notification-channels/:id`
pub async fn get_one(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<Json<ChannelResponse>, ApiError> {
    load_channel(&state, id)
        .await
        .map(ChannelResponse::from)
        .map(Json)
}

/// `POST /api/notification-channels`
pub async fn create(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<CreateChannel>,
) -> Result<(StatusCode, Json<ChannelResponse>), ApiError> {
    let name = validate_name(&payload.name)?;
    let config_json = validate_config(payload.channel_type, &payload.config)?;

    let result = sqlx::query(
        "INSERT INTO notification_channels (name, channel_type, config_json, is_active) \
         VALUES (?, ?, ?, ?)",
    )
    .bind(&name)
    .bind(payload.channel_type.as_str())
    .bind(&config_json)
    .bind(payload.is_active)
    .execute(&state.pool)
    .await?;

    let channel = load_channel(&state, result.last_insert_rowid()).await?;

    Ok((StatusCode::CREATED, Json(ChannelResponse::from(channel))))
}

/// `PATCH /api/notification-channels/:id`
pub async fn update(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    Json(payload): Json<UpdateChannel>,
) -> Result<Json<ChannelResponse>, ApiError> {
    let existing = load_channel(&state, id).await?;

    let name = match payload.name {
        Some(name) => validate_name(&name)?,
        None => existing.name,
    };
    let channel_type = match payload.channel_type {
        Some(channel_type) => channel_type,
        None => ChannelType::from_str(&existing.channel_type)
            .map_err(|error| ApiError::internal(format!("invalid stored channel type: {error}")))?,
    };
    let config = match payload.config {
        Some(config) => config,
        None => serde_json::from_str(&existing.config_json).unwrap_or(Value::Null),
    };
    let config_json = validate_config(channel_type, &config)?;
    let is_active = payload.is_active.unwrap_or(existing.is_active);

    let result = sqlx::query(
        "UPDATE notification_channels \
         SET name = ?, channel_type = ?, config_json = ?, is_active = ? WHERE id = ?",
    )
    .bind(&name)
    .bind(channel_type.as_str())
    .bind(&config_json)
    .bind(is_active)
    .bind(id)
    .execute(&state.pool)
    .await?;

    if result.rows_affected() == 0 {
        return Err(channel_not_found(id));
    }

    load_channel(&state, id)
        .await
        .map(ChannelResponse::from)
        .map(Json)
}

/// `DELETE /api/notification-channels/:id`
pub async fn delete(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let result = sqlx::query("DELETE FROM notification_channels WHERE id = ?")
        .bind(id)
        .execute(&state.pool)
        .await?;

    if result.rows_affected() == 0 {
        return Err(channel_not_found(id));
    }

    Ok(StatusCode::NO_CONTENT)
}

async fn load_channel(state: &Arc<AppState>, id: i64) -> Result<NotificationChannel, ApiError> {
    sqlx::query_as::<_, NotificationChannel>(
        "SELECT id, name, channel_type, config_json, is_active, created_at \
         FROM notification_channels WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| channel_not_found(id))
}

fn validate_name(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim();

    if name.is_empty() {
        return Err(ApiError::bad_request("channel name is required"));
    }
    if name.chars().count() > MAX_CHANNEL_NAME_CHARS {
        return Err(ApiError::bad_request(format!(
            "channel name must be at most {MAX_CHANNEL_NAME_CHARS} characters"
        )));
    }

    Ok(name.to_string())
}

fn validate_config(channel_type: ChannelType, config: &Value) -> Result<String, ApiError> {
    match channel_type {
        ChannelType::Telegram => {
            let telegram: TelegramConfig =
                serde_json::from_value(config.clone()).map_err(|error| {
                    ApiError::bad_request(format!("invalid telegram config: {error}"))
                })?;

            if telegram.bot_token.trim().is_empty() {
                return Err(ApiError::bad_request("telegram bot_token is required"));
            }
            if telegram.chat_id.trim().is_empty() {
                return Err(ApiError::bad_request("telegram chat_id is required"));
            }

            serde_json::to_string(&telegram)
                .map_err(|error| ApiError::internal(format!("failed to encode config: {error}")))
        }
        ChannelType::Webhook => {
            let webhook: WebhookConfig =
                serde_json::from_value(config.clone()).map_err(|error| {
                    ApiError::bad_request(format!("invalid webhook config: {error}"))
                })?;
            let url = Url::parse(webhook.url.trim())
                .map_err(|_| ApiError::bad_request("webhook url must be a valid absolute URL"))?;

            if !matches!(url.scheme(), "http" | "https") {
                return Err(ApiError::bad_request(
                    "webhook url scheme must be http or https",
                ));
            }
            if url.host_str().is_none() {
                return Err(ApiError::bad_request("webhook url must include a host"));
            }

            serde_json::to_string(&webhook)
                .map_err(|error| ApiError::internal(format!("failed to encode config: {error}")))
        }
    }
}

fn channel_not_found(id: i64) -> ApiError {
    ApiError::not_found(format!("notification channel {id} not found"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn valid_telegram_config_is_normalized() {
        let config = json!({ "bot_token": "123:abc", "chat_id": "42" });
        let stored = validate_config(ChannelType::Telegram, &config).expect("valid");

        assert_eq!(stored, config.to_string());
    }

    #[test]
    fn telegram_requires_credentials() {
        assert!(validate_config(
            ChannelType::Telegram,
            &json!({ "bot_token": "", "chat_id": "42" })
        )
        .is_err());
        assert!(validate_config(
            ChannelType::Telegram,
            &json!({ "bot_token": "123:abc", "chat_id": " " })
        )
        .is_err());
    }

    #[test]
    fn webhook_requires_http_url() {
        assert!(validate_config(
            ChannelType::Webhook,
            &json!({ "url": "https://discord.example/hook" })
        )
        .is_ok());
        assert!(validate_config(ChannelType::Webhook, &json!({ "url": "ftp://host" })).is_err());
        assert!(validate_config(ChannelType::Webhook, &json!({ "url": "not-a-url" })).is_err());
    }

    #[test]
    fn channel_names_are_trimmed_and_bounded() {
        assert_eq!(validate_name("  ops  ").expect("valid"), "ops");
        assert!(validate_name("   ").is_err());
        assert!(validate_name(&"x".repeat(MAX_CHANNEL_NAME_CHARS + 1)).is_err());
    }

    #[test]
    fn responses_redact_credentials() {
        let telegram = NotificationChannel {
            id: 1,
            name: "alerts".to_string(),
            channel_type: "telegram".to_string(),
            config_json: r#"{"bot_token":"123:secret","chat_id":"42"}"#.to_string(),
            is_active: true,
            created_at: None,
        };
        let response = ChannelResponse::from(telegram);
        assert_eq!(response.config["bot_token"], REDACTED);
        assert_eq!(response.config["chat_id"], "42");

        let webhook = NotificationChannel {
            id: 2,
            name: "hooks".to_string(),
            channel_type: "webhook".to_string(),
            config_json: r#"{"url":"https://hooks.example/secret"}"#.to_string(),
            is_active: true,
            created_at: None,
        };
        let response = ChannelResponse::from(webhook);
        assert_eq!(response.config["url"], REDACTED);
    }
}
