use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use orca_sync_protocol::dto::{BootstrapResponse, ChangesResponse, HealthResponse};
use orca_sync_protocol::PROTOCOL_VERSION;
use serde::Deserialize;

use crate::rate_limit::RateLimitBucket;
use crate::routes::{authenticate, check_rate_limit, ApiError};
use crate::AppState;

const DEFAULT_CHANGES_LIMIT: u32 = 200;
const DEFAULT_BOOTSTRAP_MESSAGE_LIMIT: usize = 500;
const MAX_BOOTSTRAP_MESSAGE_LIMIT: usize = 2000;

#[derive(Debug, Deserialize)]
pub struct BootstrapQuery {
    #[serde(rename = "messageLimit", alias = "message_limit")]
    pub message_limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct ChangesQuery {
    pub since_seq: Option<u64>,
    pub limit: Option<u32>,
}

pub async fn healthz(State(state): State<Arc<AppState>>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        store: "sqlite".to_string(),
        media: state.media.store_name().to_string(),
        broker: "memory".to_string(),
        protocol_version: PROTOCOL_VERSION,
    })
}

pub async fn bootstrap(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<BootstrapQuery>,
) -> Result<Json<BootstrapResponse>, ApiError> {
    let user = authenticate(&state, "GET", "/api/v1/sync/bootstrap", &headers, None).await?;
    check_rate_limit(&state, RateLimitBucket::General, &user.user_id)?;

    let mut resp = state.store.bootstrap(&user.user_id).await?;
    let limit = query
        .message_limit
        .unwrap_or(DEFAULT_BOOTSTRAP_MESSAGE_LIMIT)
        .clamp(1, MAX_BOOTSTRAP_MESSAGE_LIMIT);
    if resp.ai_messages.len() > limit {
        let start = resp.ai_messages.len() - limit;
        resp.ai_messages = resp.ai_messages.split_off(start);
    }
    Ok(Json(resp))
}

pub async fn changes(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<ChangesQuery>,
) -> Result<Json<ChangesResponse>, ApiError> {
    let user = authenticate(&state, "GET", "/api/v1/sync/changes", &headers, None).await?;
    check_rate_limit(&state, RateLimitBucket::General, &user.user_id)?;

    let since_seq = query.since_seq.unwrap_or(0);
    let limit = query.limit.unwrap_or(DEFAULT_CHANGES_LIMIT).clamp(1, 500);
    let resp = state.store.get_changes(&user.user_id, since_seq, limit).await?;
    Ok(Json(resp))
}
