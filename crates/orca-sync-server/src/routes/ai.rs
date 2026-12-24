use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use orca_sync_protocol::dto::{
    AiMessageDto, AiThreadDto, AppendAiMessageRequest, DeleteAiMessageResponse, SyncEntityType,
    UpsertAiThreadRequest,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::rate_limit::RateLimitBucket;
use crate::routes::{
    authenticate, check_rate_limit, now_ms, origin_device_id, publish_change, ApiError,
};
use crate::AppState;

const DEFAULT_MESSAGES_LIMIT: usize = 100;
const MAX_MESSAGES_LIMIT: usize = 500;

#[derive(Debug, Deserialize)]
pub struct ListMessagesQuery {
    pub before_ms: Option<i64>,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct DeleteMessageQuery {
    pub origin_device_id: Option<String>,
}

pub async fn upsert_thread(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<UpsertAiThreadRequest>,
) -> Result<Json<AiThreadDto>, ApiError> {
    let user = authenticate(&state, "POST", "/api/v1/sync/ai/threads", &headers, None).await?;
    check_rate_limit(&state, RateLimitBucket::General, &user.user_id)?;

    if req.origin_device_id.trim().is_empty() {
        return Err(ApiError::bad_request(
            "invalid_input",
            "originDeviceId must not be empty",
        ));
    }

    let ts = now_ms();
    let res = state.store.upsert_thread(&user.user_id, &req, ts).await?;
    if res.applied {
        publish_change(
            &state,
            &user.user_id,
            res.thread.server_seq,
            SyncEntityType::AiThread,
            res.thread.id.clone(),
            req.origin_device_id,
            ts,
        );
    }
    Ok(Json(res.thread))
}

pub async fn list_thread_messages(
    State(state): State<Arc<AppState>>,
    Path(thread_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<ListMessagesQuery>,
) -> Result<Json<Value>, ApiError> {
    let auth_path = format!("/api/v1/sync/ai/threads/{thread_id}/messages");
    let user = authenticate(&state, "GET", &auth_path, &headers, None).await?;
    check_rate_limit(&state, RateLimitBucket::General, &user.user_id)?;

    let mut msgs = state
        .store
        .list_thread_messages(&user.user_id, &thread_id)
        .await?;
    if let Some(before_ms) = query.before_ms {
        msgs.retain(|m| m.created_at_ms < before_ms);
    }

    let limit = query
        .limit
        .unwrap_or(DEFAULT_MESSAGES_LIMIT)
        .clamp(1, MAX_MESSAGES_LIMIT);
    let has_more = msgs.len() > limit;
    if has_more {
        let start = msgs.len() - limit;
        msgs = msgs.split_off(start);
    }

    Ok(Json(json!({
        "messages": msgs,
        "hasMore": has_more,
    })))
}

pub async fn append_message(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<AppendAiMessageRequest>,
) -> Result<(StatusCode, Json<AiMessageDto>), ApiError> {
    let user = authenticate(&state, "POST", "/api/v1/sync/ai/messages", &headers, None).await?;
    check_rate_limit(&state, RateLimitBucket::General, &user.user_id)?;

    if req.origin_device_id.trim().is_empty() {
        return Err(ApiError::bad_request(
            "invalid_input",
            "originDeviceId must not be empty",
        ));
    }

    let ts = now_ms();
    let res = state.store.append_message(&user.user_id, &req, ts).await?;
    let status = if res.inserted {
        publish_change(
            &state,
            &user.user_id,
            res.message.server_seq,
            SyncEntityType::AiMessage,
            res.message.id.clone(),
            req.origin_device_id,
            ts,
        );
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(res.message)))
}

pub async fn delete_message(
    State(state): State<Arc<AppState>>,
    Path(message_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<DeleteMessageQuery>,
) -> Result<Json<DeleteAiMessageResponse>, ApiError> {
    let auth_path = format!("/api/v1/sync/ai/messages/{message_id}");
    let user = authenticate(&state, "DELETE", &auth_path, &headers, None).await?;
    check_rate_limit(&state, RateLimitBucket::General, &user.user_id)?;

    let device_id = origin_device_id(&headers, query.origin_device_id.as_deref());
    let ts = now_ms();
    let resp = state
        .store
        .delete_message(&user.user_id, &message_id, &device_id, ts)
        .await?;
    if resp.deleted_at_ms == ts {
        publish_change(
            &state,
            &user.user_id,
            resp.server_seq,
            SyncEntityType::AiMessage,
            resp.id.clone(),
            device_id,
            ts,
        );
    }
    Ok(Json(resp))
}
