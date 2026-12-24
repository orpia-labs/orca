pub mod ai;
pub mod media;
pub mod settings;
pub mod sync;
pub mod vault;
pub mod ws;

use std::sync::Arc;

use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use orca_sync_protocol::dto::{SyncEntityType, SyncWsEvent, VaultEnvelope};
use serde_json::json;

use crate::auth::{AuthError, VerifiedUser};
use crate::media::{MediaStoreError, MediaValidationError};
use crate::rate_limit::RateLimitBucket;
use crate::store::StoreError;
use crate::AppState;

pub const GENERAL_BODY_LIMIT: usize = 512 * 1024;
pub const HEADER_DEVICE_ID: &str = "x-orca-device-id";

#[derive(Debug)]
pub enum ApiError {
    Status {
        status: StatusCode,
        code: &'static str,
        message: String,
    },
    VaultConflict {
        envelope: Box<VaultEnvelope>,
    },
    ResyncRequired {
        min_retained_seq: u64,
        latest_seq: u64,
    },
    RateLimited {
        retry_after_secs: u64,
    },
}

impl ApiError {
    pub fn bad_request(code: &'static str, message: impl Into<String>) -> Self {
        Self::Status {
            status: StatusCode::BAD_REQUEST,
            code,
            message: message.into(),
        }
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::Status {
            status: StatusCode::FORBIDDEN,
            code: "forbidden",
            message: message.into(),
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::Status {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: message.into(),
        }
    }

    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self::Status {
            status: StatusCode::CONFLICT,
            code,
            message: message.into(),
        }
    }

    pub fn payload_too_large(message: impl Into<String>) -> Self {
        Self::Status {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            code: "payload_too_large",
            message: message.into(),
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::Status {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "internal_error",
            message: message.into(),
        }
    }
}

impl From<AuthError> for ApiError {
    fn from(err: AuthError) -> Self {
        match err {
            AuthError::MissingCredentials | AuthError::ExpiredTimestamp => Self::Status {
                status: StatusCode::UNAUTHORIZED,
                code: "unauthorized",
                message: err.to_string(),
            },
            AuthError::InvalidCredentials(msg) | AuthError::Disabled(msg) => Self::Status {
                status: StatusCode::UNAUTHORIZED,
                code: "unauthorized",
                message: msg,
            },
            AuthError::UpstreamUnavailable(msg) => Self::Status {
                status: StatusCode::SERVICE_UNAVAILABLE,
                code: "upstream_unavailable",
                message: msg,
            },
        }
    }
}

impl From<StoreError> for ApiError {
    fn from(err: StoreError) -> Self {
        match err {
            StoreError::Conflict(envelope) => Self::VaultConflict { envelope },
            StoreError::ResyncRequired {
                min_retained_seq,
                latest_seq,
            } => Self::ResyncRequired {
                min_retained_seq,
                latest_seq,
            },
            StoreError::MediaNotReady(msg) => Self::conflict("media_not_ready", msg),
            StoreError::NotFound(msg) => Self::not_found(msg),
            StoreError::Forbidden(msg) => Self::forbidden(msg),
            StoreError::InvalidInput(msg) => Self::bad_request("invalid_input", msg),
            StoreError::Internal(_) => Self::internal("Internal storage error"),
        }
    }
}

impl From<MediaStoreError> for ApiError {
    fn from(err: MediaStoreError) -> Self {
        match err {
            MediaStoreError::InvalidKey(msg) => Self::bad_request("invalid_media_id", msg),
            MediaStoreError::NotFound => Self::not_found("Media object not found"),
            MediaStoreError::Forbidden(msg) => Self::forbidden(msg),
            MediaStoreError::Io(_) => Self::internal("Media storage error"),
        }
    }
}

impl From<MediaValidationError> for ApiError {
    fn from(err: MediaValidationError) -> Self {
        match err {
            MediaValidationError::TooLarge => {
                Self::payload_too_large("Image exceeds maximum size of 5 MiB")
            }
            MediaValidationError::MetadataNotStripped(msg) => {
                Self::bad_request("metadata_not_stripped", msg)
            }
            MediaValidationError::MagicMismatch(msg) => Self::bad_request("magic_mismatch", msg),
            MediaValidationError::InvalidSha256(msg) => Self::bad_request("sha256_mismatch", msg),
            MediaValidationError::UnsupportedMime(msg) => Self::bad_request("invalid_media", msg),
            MediaValidationError::MalformedImage(msg) => Self::bad_request("malformed_image", msg),
            MediaValidationError::DimensionsExceeded { .. } => {
                Self::bad_request("dimensions_exceeded", err.to_string())
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self {
            Self::Status {
                status,
                code,
                message,
            } => (
                status,
                Json(json!({
                    "error": code,
                    "message": message,
                })),
            )
                .into_response(),
            Self::VaultConflict { envelope } => (
                StatusCode::CONFLICT,
                Json(json!({
                    "error": "vault_conflict",
                    "message": "Vault version conflict",
                    "vault": envelope,
                })),
            )
                .into_response(),
            Self::ResyncRequired {
                min_retained_seq,
                latest_seq,
            } => (
                StatusCode::CONFLICT,
                Json(json!({
                    "error": "resync_required",
                    "message": "Changelog compacted; full bootstrap required",
                    "minRetainedSeq": min_retained_seq,
                    "latestSeq": latest_seq,
                })),
            )
                .into_response(),
            Self::RateLimited { retry_after_secs } => {
                let mut resp = (
                    StatusCode::TOO_MANY_REQUESTS,
                    Json(json!({
                        "error": "rate_limited",
                        "message": "Rate limit exceeded; retry later",
                        "retryAfterSecs": retry_after_secs,
                    })),
                )
                    .into_response();
                if let Ok(val) = HeaderValue::from_str(&retry_after_secs.to_string()) {
                    resp.headers_mut().insert(RETRY_AFTER, val);
                }
                resp
            }
        }
    }
}

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn now_secs() -> i64 {
    Utc::now().timestamp()
}

pub async fn authenticate(
    state: &Arc<AppState>,
    method: &str,
    path: &str,
    headers: &HeaderMap,
    ticket: Option<&str>,
) -> Result<VerifiedUser, ApiError> {
    let user = state.auth.verify_request(method, path, headers, ticket).await?;
    state.store.ensure_user(&user, now_ms()).await?;
    Ok(user)
}

pub fn check_rate_limit(
    state: &Arc<AppState>,
    bucket: RateLimitBucket,
    user_id: &str,
) -> Result<(), ApiError> {
    state
        .rate_limiter
        .check(bucket, user_id)
        .map_err(|retry_after_secs| ApiError::RateLimited { retry_after_secs })
}

pub fn origin_device_id(headers: &HeaderMap, query_override: Option<&str>) -> String {
    if let Some(val) = headers
        .get(HEADER_DEVICE_ID)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('\r') && !s.contains('\n'))
    {
        return val.to_string();
    }
    if let Some(val) = query_override.map(str::trim).filter(|s| !s.is_empty()) {
        return val.to_string();
    }
    "unknown".to_string()
}

pub fn publish_change(
    state: &Arc<AppState>,
    user_id: &str,
    seq: u64,
    entity_type: SyncEntityType,
    entity_id: impl Into<String>,
    origin_device_id: impl Into<String>,
    created_at_ms: i64,
) {
    state.broker.publish(
        user_id,
        SyncWsEvent::SyncChanged {
            seq,
            entity_type,
            entity_id: entity_id.into(),
            origin_device_id: origin_device_id.into(),
            created_at_ms,
        },
    );
}
