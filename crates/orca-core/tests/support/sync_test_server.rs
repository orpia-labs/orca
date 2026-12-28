#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use chrono::Utc;
use orca_sync_protocol::dto::{
    AiMessageDto, AiThreadDto, AppendAiMessageRequest, BootstrapResponse, ChangesResponse,
    ChartSnapshotMeta, CommitMediaResponse, DeleteAiMessageResponse, MediaMetadataResponse,
    MediaStatus, PresignUploadRequest, PresignUploadResponse, PutVaultRequest, PutVaultResponse,
    SyncChangeItem, SyncEntityType, SyncOp, SyncWsEvent, UpsertAiThreadRequest,
    UpsertSettingRequest, UpsertSettingResponse, VaultEnvelope, VaultStatusResponse,
};
use orca_sync_protocol::settings::validate_setting_payload;
use orca_sync_protocol::{MAX_MEDIA_BYTES, MAX_VAULT_ENVELOPE_BYTES};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, oneshot};
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

pub const DEFAULT_MAX_CHANGELOG_ROWS: usize = 5000;
pub const DEFAULT_RATE_LIMIT_VAULT_PER_MIN: u32 = 30;
pub const DEFAULT_RATE_LIMIT_MEDIA_PER_MIN: u32 = 30;
pub const DEFAULT_RATE_LIMIT_GENERAL_PER_MIN: u32 = 120;

#[derive(Clone, Debug)]
pub struct VerifiedUser {
    pub user_id: String,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
}

#[derive(Clone, Debug)]
pub enum AuthMode {
    StaticDevTokens {
        tokens: BTreeMap<String, VerifiedUser>,
    },
}

#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub bind_addr: String,
    pub sqlite_path: PathBuf,
    pub media_dir: PathBuf,
    pub media_signing_secret: Zeroizing<String>,
    pub auth_mode: AuthMode,
    pub allow_dev_tokens: bool,
    pub max_changelog_rows: usize,
    pub rate_limit_vault_per_min: u32,
    pub rate_limit_media_per_min: u32,
    pub rate_limit_general_per_min: u32,
}

#[derive(Clone)]
struct MediaEntry {
    owner_id: String,
    mime_type: String,
    expected_sha256: String,
    expected_size: u64,
    width: Option<u32>,
    height: Option<u32>,
    chart_meta: Option<ChartSnapshotMeta>,
    status: MediaStatus,
    staged_bytes: Option<Vec<u8>>,
    ready_bytes: Option<Vec<u8>>,
}

#[derive(Clone)]
struct ChangelogEntry {
    seq: u64,
    entity_type: SyncEntityType,
    entity_id: String,
    op: SyncOp,
    origin_device_id: String,
    created_at_ms: i64,
    data: Option<Value>,
}

#[derive(Default)]
struct UserData {
    seq: u64,
    vault: Option<VaultEnvelope>,
    settings: BTreeMap<String, UpsertSettingResponse>,
    threads: BTreeMap<String, AiThreadDto>,
    messages: BTreeMap<String, AiMessageDto>,
    changelog: Vec<ChangelogEntry>,
}

struct StoreInner {
    users: HashMap<String, UserData>,
    media: HashMap<String, MediaEntry>,
    channels: HashMap<String, broadcast::Sender<SyncWsEvent>>,
    max_changelog_rows: usize,
}

pub struct MemorySyncStore {
    inner: Mutex<StoreInner>,
}

#[derive(Debug)]
pub enum VaultPutError {
    Conflict(Option<VaultEnvelope>),
    Other(String),
}

impl MemorySyncStore {
    fn new(max_changelog_rows: usize) -> Self {
        Self {
            inner: Mutex::new(StoreInner {
                users: HashMap::new(),
                media: HashMap::new(),
                channels: HashMap::new(),
                max_changelog_rows: max_changelog_rows.max(1),
            }),
        }
    }

    fn subscribe(&self, user_id: &str) -> broadcast::Receiver<SyncWsEvent> {
        let mut inner = self.inner.lock().unwrap();
        let tx = inner
            .channels
            .entry(user_id.to_string())
            .or_insert_with(|| broadcast::channel(256).0);
        tx.subscribe()
    }

    fn record_event(
        inner: &mut StoreInner,
        user_id: &str,
        entity_type: SyncEntityType,
        entity_id: String,
        op: SyncOp,
        origin_device_id: String,
        created_at_ms: i64,
        data: Option<Value>,
    ) -> u64 {
        let max_rows = inner.max_changelog_rows;
        let user = inner.users.entry(user_id.to_string()).or_default();
        user.seq += 1;
        let seq = user.seq;
        user.changelog.push(ChangelogEntry {
            seq,
            entity_type,
            entity_id: entity_id.clone(),
            op,
            origin_device_id: origin_device_id.clone(),
            created_at_ms,
            data,
        });
        if user.changelog.len() > max_rows {
            let drain = user.changelog.len() - max_rows;
            user.changelog.drain(0..drain);
        }
        seq
    }

    fn publish(
        &self,
        user_id: &str,
        seq: u64,
        entity_type: SyncEntityType,
        entity_id: String,
        origin_device_id: String,
        created_at_ms: i64,
    ) {
        let inner = self.inner.lock().unwrap();
        if let Some(tx) = inner.channels.get(user_id) {
            let _ = tx.send(SyncWsEvent::SyncChanged {
                seq,
                entity_type,
                entity_id,
                origin_device_id,
                created_at_ms,
            });
        }
    }

    pub async fn bootstrap(&self, user_id: &str) -> Result<BootstrapResponse, String> {
        let inner = self.inner.lock().unwrap();
        let Some(data) = inner.users.get(user_id) else {
            return Ok(BootstrapResponse {
                user_id: user_id.to_string(),
                latest_seq: 0,
                vault: None,
                settings: Vec::new(),
                ai_threads: Vec::new(),
                ai_messages: Vec::new(),
            });
        };
        let mut ai_messages: Vec<AiMessageDto> = data.messages.values().cloned().collect();
        ai_messages.sort_by_key(|m| (m.created_at_ms, m.server_seq));
        Ok(BootstrapResponse {
            user_id: user_id.to_string(),
            latest_seq: data.seq,
            vault: data.vault.clone(),
            settings: data.settings.values().cloned().collect(),
            ai_threads: data.threads.values().cloned().collect(),
            ai_messages,
        })
    }

    pub async fn get_vault(&self, user_id: &str) -> Result<Option<VaultEnvelope>, String> {
        let inner = self.inner.lock().unwrap();
        Ok(inner.users.get(user_id).and_then(|u| u.vault.clone()))
    }

    pub async fn put_vault(
        &self,
        user_id: &str,
        expected_version: u64,
        envelope: VaultEnvelope,
        origin_device_id: &str,
        now_ms: i64,
    ) -> Result<PutVaultResponse, VaultPutError> {
        let mut inner = self.inner.lock().unwrap();
        let current = inner.users.get(user_id).and_then(|u| u.vault.clone());
        let current_version = current.as_ref().map_or(0, |v| v.vault_version);
        if expected_version != current_version {
            return Err(VaultPutError::Conflict(current));
        }
        let mut stored = envelope;
        stored.vault_version = current_version + 1;
        stored.updated_at_ms = now_ms;
        inner
            .users
            .entry(user_id.to_string())
            .or_default()
            .vault = Some(stored.clone());
        let seq = Self::record_event(
            &mut inner,
            user_id,
            SyncEntityType::Vault,
            "vault".to_string(),
            SyncOp::Upsert,
            origin_device_id.to_string(),
            now_ms,
            None,
        );
        Ok(PutVaultResponse {
            vault_version: stored.vault_version,
            server_seq: seq,
            envelope: stored,
        })
    }

    pub async fn delete_vault(
        &self,
        user_id: &str,
        origin_device_id: &str,
        now_ms: i64,
    ) -> Result<(bool, u64), String> {
        let mut inner = self.inner.lock().unwrap();
        let deleted = inner
            .users
            .entry(user_id.to_string())
            .or_default()
            .vault
            .take()
            .is_some();
        let seq = Self::record_event(
            &mut inner,
            user_id,
            SyncEntityType::Vault,
            "vault".to_string(),
            SyncOp::Delete,
            origin_device_id.to_string(),
            now_ms,
            None,
        );
        Ok((deleted, seq))
    }

    pub async fn get_changes(
        &self,
        user_id: &str,
        since_seq: u64,
        limit: u32,
    ) -> Result<ChangesResponse, String> {
        let inner = self.inner.lock().unwrap();
        let Some(user) = inner.users.get(user_id) else {
            return Ok(ChangesResponse {
                latest_seq: 0,
                has_more: false,
                changes: Vec::new(),
            });
        };
        let min_retained = user.changelog.first().map_or(user.seq, |e| e.seq);
        if since_seq > 0 && !user.changelog.is_empty() && since_seq + 1 < min_retained {
            return Err(format!("resync_required:{min_retained}:{}", user.seq));
        }
        let max_items = limit.clamp(1, 500) as usize;
        let matching: Vec<&ChangelogEntry> = user
            .changelog
            .iter()
            .filter(|e| e.seq > since_seq)
            .collect();
        let has_more = matching.len() > max_items;
        let changes = matching
            .into_iter()
            .take(max_items)
            .map(|e| {
                let data = match (e.entity_type, e.op) {
                    // Pointer-only vault upsert resolves against current vault; if deleted, stays None.
                    (SyncEntityType::Vault, SyncOp::Upsert) => user
                        .vault
                        .as_ref()
                        .and_then(|v| serde_json::to_value(v).ok()),
                    _ => e.data.clone(),
                };
                SyncChangeItem {
                    seq: e.seq,
                    entity_type: e.entity_type,
                    entity_id: e.entity_id.clone(),
                    op: e.op,
                    origin_device_id: e.origin_device_id.clone(),
                    created_at_ms: e.created_at_ms,
                    data,
                }
            })
            .collect();
        Ok(ChangesResponse {
            latest_seq: user.seq,
            has_more,
            changes,
        })
    }
}

pub struct TestServerState {
    pub store: Arc<MemorySyncStore>,
    tokens: BTreeMap<String, VerifiedUser>,
    base_url: String,
}

impl TestServerState {
    fn authenticate(&self, headers: &HeaderMap) -> Result<VerifiedUser, Response> {
        let Some(raw) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
            return Err(error_response(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Missing authorization header",
            ));
        };
        let token = raw
            .strip_prefix("Bearer ")
            .or_else(|| raw.strip_prefix("bearer "))
            .map(str::trim)
            .unwrap_or("");
        self.tokens.get(token).cloned().ok_or_else(|| {
            error_response(StatusCode::UNAUTHORIZED, "unauthorized", "Invalid token")
        })
    }
}

pub struct TestServer {
    pub base_url: String,
    pub state: Arc<TestServerState>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

impl TestServer {
    pub async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.await;
        }
    }
}

pub async fn spawn_test_server(cfg: ServerConfig) -> Result<TestServer, String> {
    let AuthMode::StaticDevTokens { tokens } = cfg.auth_mode;
    if !cfg.allow_dev_tokens {
        return Err("Dev tokens must be enabled for test server".to_string());
    }
    let listener = TcpListener::bind(&cfg.bind_addr)
        .await
        .map_err(|e| e.to_string())?;
    let addr: SocketAddr = listener.local_addr().map_err(|e| e.to_string())?;
    let base_url = format!("http://{addr}");

    let state = Arc::new(TestServerState {
        store: Arc::new(MemorySyncStore::new(cfg.max_changelog_rows)),
        tokens,
        base_url: base_url.clone(),
    });

    let vault_routes = Router::new()
        .route(
            "/api/v1/sync/vault",
            get(get_vault).put(put_vault).delete(delete_vault),
        )
        .layer(DefaultBodyLimit::max(MAX_VAULT_ENVELOPE_BYTES));

    let media_upload_routes = Router::new()
        .route("/api/v1/media/upload/{media_id}", put(upload_media))
        .layer(DefaultBodyLimit::max(MAX_MEDIA_BYTES));

    let router = Router::new()
        .merge(vault_routes)
        .merge(media_upload_routes)
        .route("/api/v1/sync/bootstrap", get(bootstrap))
        .route("/api/v1/sync/changes", get(changes))
        .route("/api/v1/sync/settings/{key}", put(upsert_setting))
        .route("/api/v1/sync/ai/threads", post(upsert_thread))
        .route("/api/v1/sync/ai/messages", post(append_message))
        .route("/api/v1/sync/ai/messages/{id}", delete(delete_message))
        .route("/api/v1/media/presign-upload", post(presign_upload))
        .route("/api/v1/media/{media_id}/commit", post(commit_media))
        .route("/api/v1/media/{media_id}", get(get_media_metadata))
        .route("/api/v1/media/download/{media_id}", get(download_media))
        .route("/api/v1/sync/ws", get(ws_handler))
        .with_state(Arc::clone(&state));

    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await;
    });

    Ok(TestServer {
        base_url,
        state,
        shutdown_tx: Some(shutdown_tx),
        handle: Some(handle),
    })
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        Json(json!({ "error": code, "message": message })),
    )
        .into_response()
}

fn device_id(headers: &HeaderMap, query_override: Option<&str>) -> String {
    if let Some(v) = query_override.map(str::trim).filter(|s| !s.is_empty()) {
        return v.to_string();
    }
    headers
        .get("x-orca-device-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown")
        .to_string()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BootstrapQuery {
    message_limit: Option<usize>,
}

async fn bootstrap(
    State(state): State<Arc<TestServerState>>,
    headers: HeaderMap,
    Query(query): Query<BootstrapQuery>,
) -> Response {
    let user = match state.authenticate(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let mut resp = match state.store.bootstrap(&user.user_id).await {
        Ok(r) => r,
        Err(err) => return error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", &err),
    };
    if let Some(limit) = query.message_limit {
        if resp.ai_messages.len() > limit {
            resp.ai_messages = resp.ai_messages.split_off(resp.ai_messages.len() - limit);
        }
    }
    Json(resp).into_response()
}

#[derive(Deserialize)]
struct ChangesQuery {
    since_seq: Option<u64>,
    limit: Option<u32>,
}

async fn changes(
    State(state): State<Arc<TestServerState>>,
    headers: HeaderMap,
    Query(query): Query<ChangesQuery>,
) -> Response {
    let user = match state.authenticate(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    match state
        .store
        .get_changes(
            &user.user_id,
            query.since_seq.unwrap_or(0),
            query.limit.unwrap_or(100),
        )
        .await
    {
        Ok(resp) => Json(resp).into_response(),
        Err(err) if err.starts_with("resync_required:") => {
            let mut parts = err.split(':');
            let _ = parts.next();
            let min_retained: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
            let latest: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
            (
                StatusCode::CONFLICT,
                Json(json!({
                    "error": "resync_required",
                    "message": "Changelog compacted",
                    "minRetainedSeq": min_retained,
                    "latestSeq": latest,
                })),
            )
                .into_response()
        }
        Err(err) => error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", &err),
    }
}

async fn get_vault(State(state): State<Arc<TestServerState>>, headers: HeaderMap) -> Response {
    let user = match state.authenticate(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let vault = state.store.get_vault(&user.user_id).await.unwrap_or(None);
    Json(VaultStatusResponse {
        exists: vault.is_some(),
        vault,
    })
    .into_response()
}

async fn put_vault(
    State(state): State<Arc<TestServerState>>,
    headers: HeaderMap,
    Json(req): Json<PutVaultRequest>,
) -> Response {
    let user = match state.authenticate(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let origin = if req.origin_device_id.trim().is_empty() {
        device_id(&headers, None)
    } else {
        req.origin_device_id
    };
    let ts = now_ms();
    match state
        .store
        .put_vault(&user.user_id, req.expected_version, req.envelope, &origin, ts)
        .await
    {
        Ok(resp) => {
            state.store.publish(
                &user.user_id,
                resp.server_seq,
                SyncEntityType::Vault,
                "vault".to_string(),
                origin,
                ts,
            );
            Json(resp).into_response()
        }
        Err(VaultPutError::Conflict(remote)) => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "vault_conflict",
                "message": "Vault version conflict",
                "vault": remote,
            })),
        )
            .into_response(),
        Err(VaultPutError::Other(err)) => {
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", &err)
        }
    }
}

#[derive(Deserialize)]
struct OriginQuery {
    origin_device_id: Option<String>,
}

async fn delete_vault(
    State(state): State<Arc<TestServerState>>,
    headers: HeaderMap,
    Query(query): Query<OriginQuery>,
) -> Response {
    let user = match state.authenticate(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let origin = device_id(&headers, query.origin_device_id.as_deref());
    let ts = now_ms();
    match state.store.delete_vault(&user.user_id, &origin, ts).await {
        Ok((deleted, server_seq)) => {
            state.store.publish(
                &user.user_id,
                server_seq,
                SyncEntityType::Vault,
                "vault".to_string(),
                origin,
                ts,
            );
            Json(json!({ "deleted": deleted, "serverSeq": server_seq })).into_response()
        }
        Err(err) => error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", &err),
    }
}

async fn upsert_setting(
    State(state): State<Arc<TestServerState>>,
    Path(key): Path<String>,
    headers: HeaderMap,
    Json(req): Json<UpsertSettingRequest>,
) -> Response {
    let user = match state.authenticate(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if let Err(err) = validate_setting_payload(&key, &req.value_json) {
        return error_response(StatusCode::BAD_REQUEST, "invalid_setting", &err);
    }
    let origin = if req.origin_device_id.trim().is_empty() {
        device_id(&headers, None)
    } else {
        req.origin_device_id
    };
    let mut inner = state.store.inner.lock().unwrap();
    let existing = inner
        .users
        .get(&user.user_id)
        .and_then(|u| u.settings.get(&key).cloned());
    if let Some(prev) = existing.as_ref() {
        if req.updated_at_ms < prev.updated_at_ms {
            let mut stale = prev.clone();
            stale.applied = false;
            return Json(stale).into_response();
        }
    }
    let version = existing.map_or(1, |p| p.version + 1);
    let mut dto = UpsertSettingResponse {
        applied: true,
        key: key.clone(),
        value_json: req.value_json,
        updated_at_ms: req.updated_at_ms,
        version,
        server_seq: 0,
    };
    let origin_for_pub = origin.clone();
    let seq = MemorySyncStore::record_event(
        &mut inner,
        &user.user_id,
        SyncEntityType::Setting,
        key.clone(),
        SyncOp::Upsert,
        origin,
        req.updated_at_ms,
        None,
    );
    dto.server_seq = seq;
    let dto_key = dto.key.clone();
    let dto_ts = dto.updated_at_ms;
    let payload = serde_json::to_value(&dto).ok();
    if let Some(u) = inner.users.get_mut(&user.user_id) {
        u.settings.insert(key, dto.clone());
        if let Some(last) = u.changelog.last_mut() {
            last.data = payload;
        }
    }
    drop(inner);
    state.store.publish(
        &user.user_id,
        seq,
        SyncEntityType::Setting,
        dto_key,
        origin_for_pub,
        dto_ts,
    );
    Json(dto).into_response()
}

async fn upsert_thread(
    State(state): State<Arc<TestServerState>>,
    headers: HeaderMap,
    Json(req): Json<UpsertAiThreadRequest>,
) -> Response {
    let user = match state.authenticate(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let origin = if req.origin_device_id.trim().is_empty() {
        device_id(&headers, None)
    } else {
        req.origin_device_id
    };
    let mut inner = state.store.inner.lock().unwrap();
    if let Some(prev) = inner
        .users
        .get(&user.user_id)
        .and_then(|u| u.threads.get(&req.id).cloned())
    {
        if req.updated_at_ms < prev.updated_at_ms {
            return Json(prev).into_response();
        }
    }
    let op = if req.deleted_at_ms.is_some() {
        SyncOp::Delete
    } else {
        SyncOp::Upsert
    };
    let origin_for_pub = origin.clone();
    let seq = MemorySyncStore::record_event(
        &mut inner,
        &user.user_id,
        SyncEntityType::AiThread,
        req.id.clone(),
        op,
        origin,
        req.updated_at_ms,
        None,
    );
    let dto = AiThreadDto {
        id: req.id.clone(),
        title: req.title,
        symbol_hint: req.symbol_hint,
        timeframe_hint: req.timeframe_hint,
        archived_at_ms: req.archived_at_ms,
        deleted_at_ms: req.deleted_at_ms,
        created_at_ms: req.created_at_ms,
        updated_at_ms: req.updated_at_ms,
        server_seq: seq,
    };
    let dto_id = dto.id.clone();
    let dto_ts = dto.updated_at_ms;
    let payload = serde_json::to_value(&dto).ok();
    if let Some(u) = inner.users.get_mut(&user.user_id) {
        u.threads.insert(req.id, dto.clone());
        if let Some(last) = u.changelog.last_mut() {
            last.data = payload;
        }
    }
    drop(inner);
    state.store.publish(
        &user.user_id,
        seq,
        SyncEntityType::AiThread,
        dto_id,
        origin_for_pub,
        dto_ts,
    );
    Json(dto).into_response()
}

async fn append_message(
    State(state): State<Arc<TestServerState>>,
    headers: HeaderMap,
    Json(req): Json<AppendAiMessageRequest>,
) -> Response {
    let user = match state.authenticate(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let origin = if req.origin_device_id.trim().is_empty() {
        device_id(&headers, None)
    } else {
        req.origin_device_id
    };
    let mut inner = state.store.inner.lock().unwrap();
    if let Some(existing) = inner
        .users
        .get(&user.user_id)
        .and_then(|u| u.messages.get(&req.id).cloned())
    {
        return Json(existing).into_response();
    }
    for att in &req.attachments {
        let ok = inner
            .media
            .get(&att.media_id)
            .is_some_and(|m| m.owner_id == user.user_id && m.status == MediaStatus::Ready);
        if !ok {
            return error_response(
                StatusCode::CONFLICT,
                "media_not_ready",
                "Media attachment is not ready",
            );
        }
    }
    let origin_for_pub = origin.clone();
    let seq = MemorySyncStore::record_event(
        &mut inner,
        &user.user_id,
        SyncEntityType::AiMessage,
        req.id.clone(),
        SyncOp::Upsert,
        origin,
        req.created_at_ms,
        None,
    );
    let dto = AiMessageDto {
        id: req.id.clone(),
        thread_id: req.thread_id,
        role: req.role,
        content: req.content,
        thought: req.thought,
        calls: req.calls,
        attachments: req.attachments,
        deleted_at_ms: None,
        created_at_ms: req.created_at_ms,
        server_seq: seq,
    };
    let dto_id = dto.id.clone();
    let dto_ts = dto.created_at_ms;
    let payload = serde_json::to_value(&dto).ok();
    if let Some(u) = inner.users.get_mut(&user.user_id) {
        u.messages.insert(req.id, dto.clone());
        if let Some(last) = u.changelog.last_mut() {
            last.data = payload;
        }
    }
    drop(inner);
    state.store.publish(
        &user.user_id,
        seq,
        SyncEntityType::AiMessage,
        dto_id,
        origin_for_pub,
        dto_ts,
    );
    Json(dto).into_response()
}

async fn delete_message(
    State(state): State<Arc<TestServerState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<OriginQuery>,
) -> Response {
    let user = match state.authenticate(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let origin = device_id(&headers, query.origin_device_id.as_deref());
    let ts = now_ms();
    let mut inner = state.store.inner.lock().unwrap();
    let exists = inner
        .users
        .get(&user.user_id)
        .is_some_and(|u| u.messages.contains_key(&id));
    if !exists {
        return error_response(StatusCode::NOT_FOUND, "not_found", "Message not found");
    }
    let origin_for_pub = origin.clone();
    let seq = MemorySyncStore::record_event(
        &mut inner,
        &user.user_id,
        SyncEntityType::AiMessage,
        id.clone(),
        SyncOp::Delete,
        origin,
        ts,
        None,
    );
    if let Some(msg) = inner
        .users
        .get_mut(&user.user_id)
        .and_then(|u| u.messages.get_mut(&id))
    {
        msg.deleted_at_ms = Some(ts);
        msg.server_seq = seq;
    }
    drop(inner);
    state.store.publish(
        &user.user_id,
        seq,
        SyncEntityType::AiMessage,
        id.clone(),
        origin_for_pub,
        ts,
    );
    Json(DeleteAiMessageResponse {
        id,
        deleted_at_ms: ts,
        server_seq: seq,
    })
    .into_response()
}

async fn presign_upload(
    State(state): State<Arc<TestServerState>>,
    headers: HeaderMap,
    Json(req): Json<PresignUploadRequest>,
) -> Response {
    let user = match state.authenticate(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let mut inner = state.store.inner.lock().unwrap();
    if let Some(existing) = inner.media.get(&req.media_id) {
        if existing.owner_id != user.user_id {
            return error_response(StatusCode::FORBIDDEN, "forbidden", "Media ID unavailable");
        }
    } else {
        inner.media.insert(
            req.media_id.clone(),
            MediaEntry {
                owner_id: user.user_id,
                mime_type: req.mime_type.clone(),
                expected_sha256: req.sha256.to_ascii_lowercase(),
                expected_size: req.size_bytes,
                width: req.width,
                height: req.height,
                chart_meta: req.chart_meta,
                status: MediaStatus::Pending,
                staged_bytes: None,
                ready_bytes: None,
            },
        );
    }
    let mut upload_headers = BTreeMap::new();
    upload_headers.insert("Content-Type".to_string(), req.mime_type);
    Json(PresignUploadResponse {
        upload_url: format!("{}/api/v1/media/upload/{}", state.base_url, req.media_id),
        media_id: req.media_id,
        upload_method: "PUT".to_string(),
        upload_headers,
        expires_at_ms: now_ms() + 300_000,
    })
    .into_response()
}

async fn upload_media(
    State(state): State<Arc<TestServerState>>,
    Path(media_id): Path<String>,
    body: Bytes,
) -> Response {
    let mut inner = state.store.inner.lock().unwrap();
    let Some(entry) = inner.media.get_mut(&media_id) else {
        return error_response(StatusCode::NOT_FOUND, "not_found", "Media not found");
    };
    if entry.status == MediaStatus::Ready {
        return error_response(
            StatusCode::CONFLICT,
            "media_immutable",
            "Media already committed",
        );
    }
    entry.staged_bytes = Some(body.to_vec());
    StatusCode::OK.into_response()
}

async fn commit_media(
    State(state): State<Arc<TestServerState>>,
    Path(media_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<OriginQuery>,
) -> Response {
    let user = match state.authenticate(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let origin = device_id(&headers, query.origin_device_id.as_deref());
    let mut inner = state.store.inner.lock().unwrap();
    let Some(entry) = inner.media.get(&media_id).cloned() else {
        return error_response(StatusCode::NOT_FOUND, "not_found", "Media not found");
    };
    if entry.owner_id != user.user_id {
        return error_response(StatusCode::FORBIDDEN, "forbidden", "Forbidden");
    }
    if entry.status == MediaStatus::Ready {
        let size = entry.ready_bytes.as_ref().map_or(entry.expected_size, |b| b.len() as u64);
        return Json(CommitMediaResponse {
            media_id,
            status: MediaStatus::Ready,
            mime_type: entry.mime_type,
            size_bytes: size,
            width: entry.width.unwrap_or(1),
            height: entry.height.unwrap_or(1),
            sha256: entry.expected_sha256,
            server_seq: inner.users.get(&user.user_id).map_or(0, |u| u.seq),
        })
        .into_response();
    }
    let Some(bytes) = entry.staged_bytes else {
        return error_response(
            StatusCode::CONFLICT,
            "media_not_ready",
            "No staged upload bytes found",
        );
    };
    let actual_sha = sha256_hex(&bytes);
    if actual_sha != entry.expected_sha256 {
        return error_response(StatusCode::BAD_REQUEST, "sha256_mismatch", "SHA-256 mismatch");
    }
    let (width, height) = image::load_from_memory(&bytes)
        .map(|img| (img.width(), img.height()))
        .unwrap_or((entry.width.unwrap_or(1), entry.height.unwrap_or(1)));
    let size_bytes = bytes.len() as u64;
    if let Some(m) = inner.media.get_mut(&media_id) {
        m.status = MediaStatus::Ready;
        m.width = Some(width);
        m.height = Some(height);
        m.ready_bytes = Some(bytes);
        m.staged_bytes = None;
    }
    let ts = now_ms();
    let origin_for_pub = origin.clone();
    let seq = MemorySyncStore::record_event(
        &mut inner,
        &user.user_id,
        SyncEntityType::Media,
        media_id.clone(),
        SyncOp::Upsert,
        origin,
        ts,
        Some(json!({
            "mediaId": media_id,
            "mimeType": entry.mime_type,
            "sizeBytes": size_bytes,
            "width": width,
            "height": height,
            "sha256": actual_sha,
        })),
    );
    drop(inner);
    state.store.publish(
        &user.user_id,
        seq,
        SyncEntityType::Media,
        media_id.clone(),
        origin_for_pub,
        ts,
    );
    Json(CommitMediaResponse {
        media_id,
        status: MediaStatus::Ready,
        mime_type: entry.mime_type,
        size_bytes,
        width,
        height,
        sha256: actual_sha,
        server_seq: seq,
    })
    .into_response()
}

async fn get_media_metadata(
    State(state): State<Arc<TestServerState>>,
    Path(media_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match state.authenticate(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    let inner = state.store.inner.lock().unwrap();
    let Some(entry) = inner.media.get(&media_id) else {
        return error_response(StatusCode::NOT_FOUND, "not_found", "Media not found");
    };
    if entry.owner_id != user.user_id {
        return error_response(StatusCode::FORBIDDEN, "forbidden", "Forbidden");
    }
    if entry.status != MediaStatus::Ready {
        return error_response(
            StatusCode::CONFLICT,
            "media_not_ready",
            "Media is not committed yet",
        );
    }
    let size_bytes = entry
        .ready_bytes
        .as_ref()
        .map_or(entry.expected_size, |b| b.len() as u64);
    Json(MediaMetadataResponse {
        download_url: format!("{}/api/v1/media/download/{}", state.base_url, media_id),
        media_id,
        mime_type: entry.mime_type.clone(),
        size_bytes,
        width: entry.width,
        height: entry.height,
        sha256: entry.expected_sha256.clone(),
        chart_meta: entry.chart_meta.clone(),
        expires_at_ms: now_ms() + 300_000,
    })
    .into_response()
}

async fn download_media(
    State(state): State<Arc<TestServerState>>,
    Path(media_id): Path<String>,
) -> Response {
    let inner = state.store.inner.lock().unwrap();
    let Some(entry) = inner.media.get(&media_id) else {
        return error_response(StatusCode::NOT_FOUND, "not_found", "Media not found");
    };
    let Some(bytes) = entry.ready_bytes.clone() else {
        return error_response(StatusCode::NOT_FOUND, "not_found", "Media not ready");
    };
    let mut resp = (StatusCode::OK, bytes).into_response();
    if let Ok(val) = HeaderValue::from_str(&entry.mime_type) {
        resp.headers_mut().insert(CONTENT_TYPE, val);
    }
    resp
}

async fn ws_handler(
    State(state): State<Arc<TestServerState>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let user = match state.authenticate(&headers) {
        Ok(u) => u,
        Err(r) => return r,
    };
    upgrade.on_upgrade(move |socket| handle_socket(socket, state, user.user_id))
}

async fn handle_socket(mut socket: WebSocket, state: Arc<TestServerState>, user_id: String) {
    let mut rx = state.store.subscribe(&user_id);
    loop {
        tokio::select! {
            ev = rx.recv() => {
                match ev {
                    Ok(event) => {
                        if let Ok(text) = serde_json::to_string(&event) {
                            if socket.send(Message::Text(text.into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Ping(payload))) => {
                        if socket.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }
}
