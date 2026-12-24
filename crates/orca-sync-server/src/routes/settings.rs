use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::Json;
use orca_sync_protocol::dto::{SyncEntityType, UpsertSettingRequest, UpsertSettingResponse};
use orca_sync_protocol::settings::validate_setting_payload;
use orca_sync_protocol::MAX_SETTINGS_BYTES;

use crate::rate_limit::RateLimitBucket;
use crate::routes::{authenticate, check_rate_limit, now_ms, publish_change, ApiError};
use crate::AppState;

pub async fn upsert_setting(
    State(state): State<Arc<AppState>>,
    Path(key): Path<String>,
    headers: HeaderMap,
    Json(req): Json<UpsertSettingRequest>,
) -> Result<Json<UpsertSettingResponse>, ApiError> {
    let auth_path = format!("/api/v1/sync/settings/{key}");
    let user = authenticate(&state, "PUT", &auth_path, &headers, None).await?;
    check_rate_limit(&state, RateLimitBucket::General, &user.user_id)?;

    if req.origin_device_id.trim().is_empty() {
        return Err(ApiError::bad_request(
            "invalid_input",
            "originDeviceId must not be empty",
        ));
    }
    if req.value_json.len() > MAX_SETTINGS_BYTES {
        return Err(ApiError::payload_too_large(
            "Setting payload exceeds maximum size of 64 KiB",
        ));
    }
    validate_setting_payload(&key, &req.value_json)
        .map_err(|msg| ApiError::bad_request("invalid_setting", msg))?;

    let ts = now_ms();
    let resp = state
        .store
        .upsert_setting(
            &user.user_id,
            &key,
            &req.value_json,
            req.updated_at_ms,
            &req.origin_device_id,
            ts,
        )
        .await?;
    if resp.applied {
        publish_change(
            &state,
            &user.user_id,
            resp.server_seq,
            SyncEntityType::Setting,
            key,
            req.origin_device_id,
            ts,
        );
    }
    Ok(Json(resp))
}
