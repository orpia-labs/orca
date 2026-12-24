use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use orca_sync_protocol::dto::{
    PutVaultRequest, PutVaultResponse, SyncEntityType, VaultStatusResponse,
};
use orca_sync_protocol::MAX_VAULT_ENVELOPE_BYTES;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::rate_limit::RateLimitBucket;
use crate::routes::{
    authenticate, check_rate_limit, now_ms, origin_device_id, publish_change, ApiError,
};
use crate::AppState;

#[derive(Debug, Deserialize)]
pub struct DeleteVaultQuery {
    pub origin_device_id: Option<String>,
}

pub async fn get_vault(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<VaultStatusResponse>, ApiError> {
    let user = authenticate(&state, "GET", "/api/v1/sync/vault", &headers, None).await?;
    check_rate_limit(&state, RateLimitBucket::General, &user.user_id)?;

    let vault = state.store.get_vault(&user.user_id).await?;
    Ok(Json(VaultStatusResponse {
        exists: vault.is_some(),
        vault,
    }))
}

pub async fn put_vault(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<PutVaultRequest>,
) -> Result<Json<PutVaultResponse>, ApiError> {
    let user = authenticate(&state, "PUT", "/api/v1/sync/vault", &headers, None).await?;
    check_rate_limit(&state, RateLimitBucket::Vault, &user.user_id)?;

    if req.origin_device_id.trim().is_empty() {
        return Err(ApiError::bad_request(
            "invalid_input",
            "originDeviceId must not be empty",
        ));
    }
    let env_json = serde_json::to_string(&req.envelope)
        .map_err(|_| ApiError::bad_request("invalid_input", "Invalid vault envelope"))?;
    if env_json.len() > MAX_VAULT_ENVELOPE_BYTES {
        return Err(ApiError::payload_too_large(
            "Vault envelope exceeds maximum size of 128 KiB",
        ));
    }

    let ts = now_ms();
    let origin = req.origin_device_id.clone();
    let resp = state
        .store
        .put_vault(
            &user.user_id,
            req.expected_version,
            req.envelope,
            &origin,
            ts,
        )
        .await?;
    publish_change(
        &state,
        &user.user_id,
        resp.server_seq,
        SyncEntityType::Vault,
        "vault",
        origin,
        ts,
    );
    Ok(Json(resp))
}

pub async fn delete_vault(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<DeleteVaultQuery>,
) -> Result<Json<Value>, ApiError> {
    let user = authenticate(&state, "DELETE", "/api/v1/sync/vault", &headers, None).await?;
    check_rate_limit(&state, RateLimitBucket::Vault, &user.user_id)?;

    let device_id = origin_device_id(&headers, query.origin_device_id.as_deref());
    let ts = now_ms();
    let res = state
        .store
        .delete_vault(&user.user_id, &device_id, ts)
        .await?;
    if res.deleted {
        publish_change(
            &state,
            &user.user_id,
            res.server_seq,
            SyncEntityType::Vault,
            "vault",
            device_id,
            ts,
        );
    }
    Ok(Json(json!({
        "deleted": res.deleted,
        "serverSeq": res.server_seq,
    })))
}
