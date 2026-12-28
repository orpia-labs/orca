use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use orca_sync_protocol::dto::{
    AiMessageDto, AiThreadDto, AppendAiMessageRequest, ChartSnapshotMeta, ChatAttachmentDto,
    MediaVisibility, PresignUploadRequest, PutVaultRequest, SyncChangeItem, SyncEntityType, SyncOp,
    SyncWsEvent, UpsertAiThreadRequest, UpsertSettingRequest, UpsertSettingResponse, VaultEntry,
    VaultEnvelope, VaultPayload,
};
use orca_sync_protocol::settings::{
    is_allowlisted_setting_key, sanitize_ai_config_for_sync, validate_setting_payload,
};
use orca_sync_protocol::vault::{
    create_vault_envelope, decrypt_payload_with_dek, merge_vault_payloads, rewrap_passphrase_slot,
    seal_payload_with_dek, unlock_with_passphrase, unlock_with_recovery_key, RecoveryKey,
};
use orca_sync_protocol::MAX_MEDIA_BYTES;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{watch, Mutex as AsyncMutex, Notify};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::ai_credentials;
use crate::db::{
    Database, StoredAiAttachment, StoredAiMessage, StoredAiThread, StoredSyncKv, SyncMeta,
    SyncOutboxItem,
};
use crate::paths::AppPaths;
use crate::sync::client::{
    redact_secret_text, validate_sync_base_url, SyncClientError, SyncHttpClient,
};
use crate::sync::media::{normalize_image_bytes, save_normalized_media_to_cache, NormalizedImage};
use crate::{CoreEvent, EventSink};

const AI_CONFIG_KEY: &str = "orca_ai_agent_config_v1";
const SYNC_MEDIA_DIR_NAME: &str = "sync_media";
const BOOTSTRAP_MESSAGE_LIMIT: usize = 500;
const CHANGES_PAGE_LIMIT: u32 = 200;
const MAX_CHANGES_PAGES_PER_CYCLE: usize = 50;
const OUTBOX_BATCH_LIMIT: usize = 50;
const MAX_VAULT_CONFLICT_RETRIES: usize = 3;
const WORKER_IDLE_POLL: Duration = Duration::from_secs(30);
const MIN_BACKOFF_MS: i64 = 500;
const MAX_BACKOFF_MS: i64 = 30_000;
const POISON_RETRY_DELAY_MS: i64 = 300_000;

/// Returns `"acct:<first_16_bytes_sha256_hex>"` for a non-empty trimmed email, or `"local"`.
pub fn account_scope_for_email(email: Option<&str>) -> String {
    let Some(normalized) = email
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
    else {
        return "local".to_string();
    };
    let digest = Sha256::digest(normalized.as_bytes());
    let mut out = String::with_capacity(5 + 32);
    out.push_str("acct:");
    for b in &digest[..16] {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Resolves the sync server base URL: `sync_meta.sync_base_url` -> `ORCA_SYNC_BASE_URL` -> `auth_base_url`.
pub fn resolve_sync_base_url(db: &Database, account_scope: &str, auth_base_url: &str) -> String {
    let stored = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT sync_base_url FROM sync_meta WHERE account_scope = ?1",
                params![account_scope],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(|e| format!("failed to query sync_base_url: {e}"))
        })
        .ok()
        .flatten()
        .flatten();

    if let Some(url) = stored.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(valid) = validate_sync_base_url(url) {
            return valid;
        }
    }

    if let Ok(env_url) = std::env::var("ORCA_SYNC_BASE_URL") {
        let trimmed = env_url.trim();
        if !trimmed.is_empty() {
            if let Ok(valid) = validate_sync_base_url(trimmed) {
                return valid;
            }
        }
    }

    auth_base_url.trim().trim_end_matches('/').to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncConnectionState {
    Disabled,
    Idle,
    Syncing,
    Offline,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncStatusSnapshot {
    pub state: SyncConnectionState,
    pub pending_outbox: usize,
    pub last_synced_at_ms: Option<i64>,
    pub last_error: Option<String>,
    pub sync_base_url: String,
}

impl Default for SyncStatusSnapshot {
    fn default() -> Self {
        Self {
            state: SyncConnectionState::Disabled,
            pending_outbox: 0,
            last_synced_at_ms: None,
            last_error: None,
            sync_base_url: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultState {
    NotInitialized,
    Locked,
    Unlocked { version: u64, entry_count: usize },
    Error(String),
}

/// Storage backend for account-scoped vault session slots and local AI provider import.
pub trait VaultKeyStore: Send + Sync {
    fn save_dek(&self, account_scope: &str, dek: &[u8; 32]) -> Result<(), String>;
    fn load_dek(&self, account_scope: &str) -> Result<Option<[u8; 32]>, String>;
    fn clear_dek(&self, account_scope: &str) -> Result<(), String>;
    fn save_active_entry(&self, account_scope: &str, entry_json: &str) -> Result<(), String>;
    fn load_active_entry(&self, account_scope: &str) -> Result<Option<String>, String>;
    fn clear_active_entry(&self, account_scope: &str) -> Result<(), String>;
    fn clear_session(&self, account_scope: &str) -> Result<(), String>;
    fn load_local_ai_provider(&self) -> Result<Option<String>, String>;
}

/// Default OS keyring-backed vault keystore.
pub struct OsVaultKeyStore;

impl VaultKeyStore for OsVaultKeyStore {
    fn save_dek(&self, account_scope: &str, dek: &[u8; 32]) -> Result<(), String> {
        ai_credentials::save_vault_dek(account_scope, dek)
    }

    fn load_dek(&self, account_scope: &str) -> Result<Option<[u8; 32]>, String> {
        ai_credentials::load_vault_dek(account_scope)
    }

    fn clear_dek(&self, account_scope: &str) -> Result<(), String> {
        ai_credentials::clear_vault_dek(account_scope)
    }

    fn save_active_entry(&self, account_scope: &str, entry_json: &str) -> Result<(), String> {
        ai_credentials::save_vault_active_entry(account_scope, entry_json)
    }

    fn load_active_entry(&self, account_scope: &str) -> Result<Option<String>, String> {
        ai_credentials::load_vault_active_entry(account_scope)
    }

    fn clear_active_entry(&self, account_scope: &str) -> Result<(), String> {
        ai_credentials::clear_vault_active_entry(account_scope)
    }

    fn clear_session(&self, account_scope: &str) -> Result<(), String> {
        ai_credentials::clear_vault_session(account_scope)
    }

    fn load_local_ai_provider(&self) -> Result<Option<String>, String> {
        ai_credentials::load_ai_provider_credentials()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MediaUploadOutboxPayload {
    media_id: String,
    mime_type: String,
    sha256: String,
    size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    height: Option<u32>,
    visibility: MediaVisibility,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    chart_meta: Option<ChartSnapshotMeta>,
    local_path: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingOutboxWrapper {
    value_json: String,
    #[serde(default)]
    updated_at_ms: Option<i64>,
    #[serde(default)]
    origin_device_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MediaChangePayload {
    media_id: String,
    mime_type: String,
    size_bytes: u64,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
    sha256: String,
    #[serde(default)]
    chart_meta: Option<ChartSnapshotMeta>,
}

struct ActiveSession {
    epoch: u64,
    account_scope: String,
    client: SyncHttpClient,
    fallback_base_url: String,
    device_id: String,
    server_user_id: Option<String>,
    cancel_tx: watch::Sender<bool>,
    wake: Arc<Notify>,
    worker_handle: Option<JoinHandle<()>>,
    ws_handle: Option<JoinHandle<()>>,
}

struct MutableSyncState {
    session_epoch: u64,
    vault_epoch: u64,
    active: Option<ActiveSession>,
    status: SyncStatusSnapshot,
    vault_state: VaultState,
    vault_dek: Option<Zeroizing<[u8; 32]>>,
    vault_envelope: Option<VaultEnvelope>,
    vault_payload: Option<VaultPayload>,
}

impl MutableSyncState {
    fn new() -> Self {
        Self {
            session_epoch: 0,
            vault_epoch: 0,
            active: None,
            status: SyncStatusSnapshot::default(),
            vault_state: VaultState::NotInitialized,
            vault_dek: None,
            vault_envelope: None,
            vault_payload: None,
        }
    }

    fn clear_vault_memory(&mut self) {
        self.vault_dek = None;
        self.vault_payload = None;
    }

    fn stop_active_session(&mut self) -> (Option<JoinHandle<()>>, Option<JoinHandle<()>>) {
        self.session_epoch = self.session_epoch.wrapping_add(1);
        self.vault_epoch = self.vault_epoch.wrapping_add(1);
        let Some(mut old) = self.active.take() else {
            return (None, None);
        };
        let _ = old.cancel_tx.send(true);
        old.wake.notify_waiters();
        (old.worker_handle.take(), old.ws_handle.take())
    }
}

struct SyncInner {
    db: Arc<Database>,
    media_cache_dir: PathBuf,
    runtime_handle: tokio::runtime::Handle,
    events: EventSink,
    keystore: Arc<dyn VaultKeyStore>,
    /// Serializes epoch verification with keyring mutations and settings projections.
    /// Lock order: `commit_lock` -> `state` -> (`db.conn` or `keystore`). Never held across `.await`.
    commit_lock: Mutex<()>,
    state: Mutex<MutableSyncState>,
    sync_op_lock: AsyncMutex<()>,
    vault_op_lock: AsyncMutex<()>,
}

/// Manages cloud sync outbox draining, delta pulls, WebSocket invalidations, media cache,
/// and the E2EE API key vault lifecycle.
#[derive(Clone)]
pub struct SyncService {
    inner: Arc<SyncInner>,
}

impl SyncService {
    pub fn new(
        db: Arc<Database>,
        paths: &AppPaths,
        runtime_handle: tokio::runtime::Handle,
        events: EventSink,
    ) -> Self {
        Self::new_with_keystore(db, paths, runtime_handle, events, Arc::new(OsVaultKeyStore))
    }

    pub fn new_with_keystore(
        db: Arc<Database>,
        paths: &AppPaths,
        runtime_handle: tokio::runtime::Handle,
        events: EventSink,
        keystore: Arc<dyn VaultKeyStore>,
    ) -> Self {
        Self {
            inner: Arc::new(SyncInner {
                db,
                media_cache_dir: paths.app_data_dir().join(SYNC_MEDIA_DIR_NAME),
                runtime_handle,
                events,
                keystore,
                commit_lock: Mutex::new(()),
                state: Mutex::new(MutableSyncState::new()),
                sync_op_lock: AsyncMutex::new(()),
                vault_op_lock: AsyncMutex::new(()),
            }),
        }
    }

    pub fn status(&self) -> SyncStatusSnapshot {
        self.inner.lock_state().status.clone()
    }

    pub fn vault_state(&self) -> VaultState {
        self.inner.lock_state().vault_state.clone()
    }

    pub fn active_account_scope(&self) -> String {
        self.inner
            .lock_state()
            .active
            .as_ref()
            .map(|s| s.account_scope.clone())
            .unwrap_or_else(|| "local".to_string())
    }

    pub fn unlocked_vault_entries(&self) -> Option<Vec<VaultEntry>> {
        self.inner
            .lock_state()
            .vault_payload
            .as_ref()
            .map(|p| p.entries.clone())
    }

    /// Returns the active entry's identity without copying its credentials.
    pub fn active_vault_entry_identity(&self, account_scope: &str) -> Option<(String, String)> {
        let st = self.inner.lock_state();
        if st.active.as_ref()?.account_scope != account_scope {
            return None;
        }
        let payload = st.vault_payload.as_ref()?;
        let active_id = payload.active_entry_id.as_deref()?;
        payload
            .entries
            .iter()
            .find(|entry| entry.id == active_id)
            .map(|entry| (entry.id.clone(), entry.label.clone()))
    }

    /// Starts background bootstrap/delta sync, outbox draining, and WS listening for `account_scope`.
    pub fn start_for_account(
        &self,
        account_scope: String,
        bearer_token: String,
        base_url_override: Option<String>,
    ) {
        let scope = account_scope.trim().to_string();
        if scope.is_empty() || scope == "local" {
            self.stop_and_sign_out("local");
            return;
        }

        let fallback_url = base_url_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(crate::auth::DEFAULT_BASE_URL);
        let sync_base_url = resolve_sync_base_url(&self.inner.db, &scope, fallback_url);

        let meta = match self.inner.db.get_or_create_sync_meta(&scope) {
            Ok(m) => m,
            Err(err) => {
                self.inner.set_status_error(sync_base_url, err);
                return;
            }
        };
        let client = match SyncHttpClient::new(&sync_base_url, &bearer_token, &meta.device_id) {
            Ok(c) => c,
            Err(err) => {
                self.inner.set_status_error(sync_base_url, err);
                return;
            }
        };

        let pending_outbox = self
            .inner
            .db
            .count_pending_outbox(&scope)
            .unwrap_or(0)
            .max(0) as usize;

        let (cancel_tx, cancel_rx_worker) = watch::channel(false);
        let cancel_rx_ws = cancel_tx.subscribe();
        let wake = Arc::new(Notify::new());

        let (old_handles, epoch, status_ev, vault_ev, projected) = {
            let _commit = self.inner.lock_commit();
            let mut st = self.inner.lock_state();
            let handles = st.stop_active_session();
            st.clear_vault_memory();
            st.vault_envelope = None;
            st.vault_state = if meta.vault_version > 0 {
                VaultState::Locked
            } else {
                VaultState::NotInitialized
            };
            st.vault_dek = self
                .inner
                .keystore
                .load_dek(&scope)
                .ok()
                .flatten()
                .map(Zeroizing::new);
            let epoch = st.session_epoch;
            st.status = SyncStatusSnapshot {
                state: SyncConnectionState::Syncing,
                pending_outbox,
                last_synced_at_ms: meta.last_synced_at_ms,
                last_error: None,
                sync_base_url: sync_base_url.clone(),
            };
            st.active = Some(ActiveSession {
                epoch,
                account_scope: scope.clone(),
                client: client.clone(),
                fallback_base_url: fallback_url.to_string(),
                device_id: meta.device_id.clone(),
                server_user_id: meta.server_user_id.clone(),
                cancel_tx,
                wake: Arc::clone(&wake),
                worker_handle: None,
                ws_handle: None,
            });
            let use_local_fallback = meta.server_user_id.is_none()
                && !self
                    .inner
                    .db
                    .has_other_account_state(&scope)
                    .unwrap_or(true)
                && !self
                    .inner
                    .db
                    .has_synced_account_state(&scope)
                    .unwrap_or(true);
            let projected = if use_local_fallback {
                self.inner
                    .db
                    .apply_account_settings_projection_with_local_fallback(&scope)
                    .is_ok()
            } else {
                self.inner
                    .db
                    .apply_account_settings_projection(&scope)
                    .is_ok()
            };
            let status_ev = st.status.clone();
            let vault_ev = st.vault_state.clone();
            (handles, epoch, status_ev, vault_ev, projected)
        };

        self.inner
            .events
            .emit(CoreEvent::SyncStatusChanged(status_ev));
        self.inner
            .events
            .emit(CoreEvent::VaultStateChanged(vault_ev));
        if projected {
            self.inner.events.emit(CoreEvent::SyncSettingsApplied {
                keys: orca_sync_protocol::SETTINGS_ALLOWLIST
                    .iter()
                    .map(|k| (*k).to_string())
                    .collect(),
            });
        }

        if let Some(w) = old_handles.0 {
            w.abort();
        }
        if let Some(s) = old_handles.1 {
            s.abort();
        }

        let inner_worker = Arc::clone(&self.inner);
        let scope_worker = scope.clone();
        let client_worker = client.clone();
        let device_worker = meta.device_id.clone();
        let wake_worker = Arc::clone(&wake);
        let worker_handle = self.inner.runtime_handle.spawn(async move {
            run_worker_loop(
                inner_worker,
                epoch,
                scope_worker,
                client_worker,
                device_worker,
                wake_worker,
                cancel_rx_worker,
            )
            .await;
        });

        let inner_ws = Arc::clone(&self.inner);
        let client_ws = client;
        let device_ws = meta.device_id;
        let wake_ws = wake;
        let ws_handle = self.inner.runtime_handle.spawn(async move {
            run_ws_loop(inner_ws, epoch, client_ws, device_ws, wake_ws, cancel_rx_ws).await;
        });

        let mut st = self.inner.lock_state();
        if st.session_epoch == epoch {
            if let Some(active) = st.active.as_mut() {
                active.worker_handle = Some(worker_handle);
                active.ws_handle = Some(ws_handle);
            } else {
                worker_handle.abort();
                ws_handle.abort();
            }
        } else {
            worker_handle.abort();
            ws_handle.abort();
        }
    }

    /// Stops sync loops, clears vault keyring slots for `account_scope`, zeroizes in-memory DEK,
    /// and restores `"local"` settings projection.
    pub fn stop_and_sign_out(&self, account_scope: &str) {
        let (handles, status_ev, vault_ev, projection_ok) = {
            let _commit = self.inner.lock_commit();
            let mut st = self.inner.lock_state();
            let active_scope = st.active.as_ref().map(|a| a.account_scope.clone());
            let handles = st.stop_active_session();
            st.clear_vault_memory();
            st.vault_envelope = None;
            st.vault_state = VaultState::NotInitialized;
            st.status = SyncStatusSnapshot::default();

            if !account_scope.trim().is_empty() && account_scope != "local" {
                let _ = self.inner.keystore.clear_session(account_scope);
            }
            if let Some(prev) = active_scope {
                if prev != account_scope && prev != "local" {
                    let _ = self.inner.keystore.clear_session(&prev);
                }
            }

            let projection_ok = self
                .inner
                .db
                .apply_account_settings_projection("local")
                .is_ok();
            (
                handles,
                st.status.clone(),
                st.vault_state.clone(),
                projection_ok,
            )
        };

        if let Some(w) = handles.0 {
            w.abort();
        }
        if let Some(s) = handles.1 {
            s.abort();
        }

        self.inner
            .events
            .emit(CoreEvent::SyncStatusChanged(status_ev));
        self.inner
            .events
            .emit(CoreEvent::VaultStateChanged(vault_ev));
        if projection_ok {
            self.inner.events.emit(CoreEvent::SyncSettingsApplied {
                keys: orca_sync_protocol::SETTINGS_ALLOWLIST
                    .iter()
                    .map(|k| (*k).to_string())
                    .collect(),
            });
        }
    }

    /// Cancels background tasks and zeroizes in-memory vault keys without clearing keyring slots.
    pub fn shutdown(&self) {
        let handles = {
            let _commit = self.inner.lock_commit();
            let mut st = self.inner.lock_state();
            let handles = st.stop_active_session();
            st.clear_vault_memory();
            st.vault_envelope = None;
            st.status.state = SyncConnectionState::Disabled;
            handles
        };
        if let Some(w) = handles.0 {
            w.abort();
        }
        if let Some(s) = handles.1 {
            s.abort();
        }
    }

    /// Triggers an immediate delta pull and outbox drain if a session is active.
    pub fn sync_now(&self) {
        let st = self.inner.lock_state();
        if let Some(active) = st.active.as_ref() {
            active.wake.notify_one();
        }
    }

    /// Persists or clears a per-account sync server URL override in `sync_meta` and reconnects
    /// the active session when its resolved URL changes.
    pub fn set_sync_base_url(&self, account_scope: &str, url: Option<String>) {
        let normalized = match url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            None => None,
            Some(raw) => match validate_sync_base_url(raw) {
                Ok(valid) => Some(valid),
                Err(err) => {
                    let cur = self.status().sync_base_url;
                    self.inner.set_status_error(cur, err);
                    return;
                }
            },
        };

        if let Err(err) = self
            .inner
            .db
            .set_sync_base_url_meta(account_scope, normalized.as_deref())
        {
            let cur = self.status().sync_base_url;
            self.inner.set_status_error(cur, err);
            return;
        }

        let Some((current_client, fallback_base_url, device_id)) = ({
            let st = self.inner.lock_state();
            st.active
                .as_ref()
                .filter(|a| a.account_scope == account_scope)
                .map(|a| {
                    (
                        a.client.clone(),
                        a.fallback_base_url.clone(),
                        a.device_id.clone(),
                    )
                })
        }) else {
            return;
        };

        let next_sync_base_url =
            resolve_sync_base_url(&self.inner.db, account_scope, &fallback_base_url);
        if next_sync_base_url == current_client.base_url() {
            let maybe_status = {
                let mut st = self.inner.lock_state();
                if st
                    .active
                    .as_ref()
                    .is_some_and(|a| a.account_scope == account_scope)
                {
                    st.status.sync_base_url = next_sync_base_url;
                    Some(st.status.clone())
                } else {
                    None
                }
            };
            if let Some(status_ev) = maybe_status {
                self.inner
                    .events
                    .emit(CoreEvent::SyncStatusChanged(status_ev));
            }
            return;
        }

        let new_client = match current_client.with_base_url(&next_sync_base_url) {
            Ok(c) => c,
            Err(err) => {
                self.inner.set_status_error(next_sync_base_url, err);
                return;
            }
        };

        let pending_outbox = self
            .inner
            .db
            .count_pending_outbox(account_scope)
            .unwrap_or(0)
            .max(0) as usize;

        let (cancel_tx, cancel_rx_worker) = watch::channel(false);
        let cancel_rx_ws = cancel_tx.subscribe();
        let wake = Arc::new(Notify::new());

        let swap = {
            let _commit = self.inner.lock_commit();
            let mut st = self.inner.lock_state();
            let Some(active_scope) = st.active.as_ref().map(|a| a.account_scope.as_str()) else {
                return;
            };
            if active_scope != account_scope {
                return;
            }
            if let Err(err) = self
                .inner
                .db
                .reset_sync_cursor_for_base_url_change(account_scope)
            {
                drop(st);
                drop(_commit);
                self.inner.set_status_error(next_sync_base_url, err);
                return;
            }
            // Increment session_epoch without bumping vault_epoch so run_bootstrap reconciles
            // the remote vault using the preserved in-memory vault_dek.
            st.session_epoch = st.session_epoch.wrapping_add(1);
            let epoch = st.session_epoch;
            let old_handles = if let Some(mut old) = st.active.take() {
                let _ = old.cancel_tx.send(true);
                old.wake.notify_waiters();
                (old.worker_handle.take(), old.ws_handle.take())
            } else {
                (None, None)
            };
            st.status = SyncStatusSnapshot {
                state: SyncConnectionState::Syncing,
                pending_outbox,
                last_synced_at_ms: None,
                last_error: None,
                sync_base_url: next_sync_base_url.clone(),
            };
            st.active = Some(ActiveSession {
                epoch,
                account_scope: account_scope.to_string(),
                client: new_client.clone(),
                fallback_base_url,
                device_id: device_id.clone(),
                server_user_id: None,
                cancel_tx,
                wake: Arc::clone(&wake),
                worker_handle: None,
                ws_handle: None,
            });
            (old_handles, epoch, st.status.clone())
        };

        let (old_handles, epoch, status_ev) = swap;
        self.inner
            .events
            .emit(CoreEvent::SyncStatusChanged(status_ev));

        if let Some(w) = old_handles.0 {
            w.abort();
        }
        if let Some(s) = old_handles.1 {
            s.abort();
        }

        let inner_worker = Arc::clone(&self.inner);
        let scope_worker = account_scope.to_string();
        let client_worker = new_client.clone();
        let device_worker = device_id.clone();
        let wake_worker = Arc::clone(&wake);
        let worker_handle = self.inner.runtime_handle.spawn(async move {
            run_worker_loop(
                inner_worker,
                epoch,
                scope_worker,
                client_worker,
                device_worker,
                wake_worker,
                cancel_rx_worker,
            )
            .await;
        });

        let inner_ws = Arc::clone(&self.inner);
        let client_ws = new_client;
        let device_ws = device_id;
        let wake_ws = wake;
        let ws_handle = self.inner.runtime_handle.spawn(async move {
            run_ws_loop(inner_ws, epoch, client_ws, device_ws, wake_ws, cancel_rx_ws).await;
        });

        let mut st = self.inner.lock_state();
        if st.session_epoch == epoch {
            if let Some(active) = st.active.as_mut() {
                active.worker_handle = Some(worker_handle);
                active.ws_handle = Some(ws_handle);
            } else {
                worker_handle.abort();
                ws_handle.abort();
            }
        } else {
            worker_handle.abort();
            ws_handle.abort();
        }
    }

    /// Sanitizes (for `orca_ai_agent_config_v1`), validates allowlist & secret guards,
    /// writes `sync_kv_state` + `sync_outbox` atomically, and triggers the sync worker.
    pub fn record_local_setting_change(
        &self,
        account_scope: &str,
        key: &str,
        value_json: &str,
    ) -> Result<(), String> {
        if !is_allowlisted_setting_key(key) {
            return Err("Setting key is not allowlisted for sync".to_string());
        }

        let ts = now_ms();
        if account_scope == "local" {
            self.inner.db.upsert_sync_kv(&StoredSyncKv {
                account_scope: "local".to_string(),
                key: key.to_string(),
                value_json: value_json.to_string(),
                updated_at_ms: ts,
                server_version: 0,
                server_seq: 0,
            })?;
            return Ok(());
        }

        let sanitized = if key == AI_CONFIG_KEY {
            sanitize_ai_config_for_sync(value_json)?
        } else {
            validate_setting_payload(key, value_json)?;
            value_json.to_string()
        };

        let meta = self.inner.db.get_or_create_sync_meta(account_scope)?;
        let wrapper = serde_json::json!({
            "key": key,
            "valueJson": sanitized,
            "updatedAtMs": ts,
            "originDeviceId": meta.device_id,
        })
        .to_string();

        self.inner.db.with_conn(|conn| {
            let tx = conn
                .transaction()
                .map_err(|e| format!("failed to start setting outbox tx: {e}"))?;
            tx.execute(
                "INSERT INTO sync_kv_state (
                    account_scope, key, value_json, updated_at_ms, server_version, server_seq
                 ) VALUES (?1, ?2, ?3, ?4, 0, 0)
                 ON CONFLICT(account_scope, key) DO UPDATE SET
                    value_json = excluded.value_json,
                    updated_at_ms = excluded.updated_at_ms",
                params![account_scope, key, sanitized, ts],
            )
            .map_err(|e| format!("failed to upsert sync_kv_state '{key}': {e}"))?;
            tx.execute(
                "INSERT INTO sync_outbox (
                    account_scope, entity_type, entity_id, op, payload_json,
                    attempts, next_retry_at_ms, last_error, created_at_ms
                 ) VALUES (?1, 'setting', ?2, 'upsert', ?3, 0, 0, NULL, ?4)",
                params![account_scope, key, wrapper, ts],
            )
            .map_err(|e| format!("failed to enqueue setting outbox item: {e}"))?;
            tx.commit()
                .map_err(|e| format!("failed to commit setting outbox tx: {e}"))
        })?;

        self.inner.refresh_pending_and_wake(account_scope);
        Ok(())
    }

    /// Saves an AI thread locally and enqueues an outbox upsert when signed into an account.
    pub fn save_local_thread_and_enqueue(&self, thread: &StoredAiThread) {
        if let Err(err) = self.try_save_local_thread_and_enqueue(thread) {
            self.inner
                .set_status_error(self.status().sync_base_url, err);
        }
    }

    pub fn try_save_local_thread_and_enqueue(&self, thread: &StoredAiThread) -> Result<(), String> {
        (|| -> Result<(), String> {
            let ts = now_ms();
            let device_id = if thread.account_scope == "local" {
                String::new()
            } else {
                self.inner
                    .db
                    .get_or_create_sync_meta(&thread.account_scope)?
                    .device_id
            };

            let req_json = if thread.account_scope == "local" {
                None
            } else {
                let req = UpsertAiThreadRequest {
                    id: thread.id.clone(),
                    title: thread.title.clone(),
                    symbol_hint: thread.symbol_hint.clone(),
                    timeframe_hint: thread.timeframe_hint.clone(),
                    archived_at_ms: thread.archived_at_ms,
                    deleted_at_ms: thread.deleted_at_ms,
                    created_at_ms: thread.created_at_ms,
                    updated_at_ms: thread.updated_at_ms,
                    origin_device_id: device_id,
                };
                Some(
                    serde_json::to_string(&req)
                        .map_err(|_| "failed to serialize thread outbox payload".to_string())?,
                )
            };

            self.inner.db.with_conn(|conn| {
                let tx = conn
                    .transaction()
                    .map_err(|e| format!("failed to start thread outbox tx: {e}"))?;
                tx.execute(
                    "INSERT INTO ai_threads (
                        account_scope, id, title, symbol_hint, timeframe_hint,
                        archived_at_ms, deleted_at_ms, created_at_ms, updated_at_ms, server_seq
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                     ON CONFLICT(account_scope, id) DO UPDATE SET
                        title = excluded.title,
                        symbol_hint = excluded.symbol_hint,
                        timeframe_hint = excluded.timeframe_hint,
                        archived_at_ms = excluded.archived_at_ms,
                        deleted_at_ms = excluded.deleted_at_ms,
                        created_at_ms = excluded.created_at_ms,
                        updated_at_ms = excluded.updated_at_ms,
                        server_seq = excluded.server_seq
                     WHERE excluded.updated_at_ms > ai_threads.updated_at_ms
                        OR (excluded.updated_at_ms = ai_threads.updated_at_ms
                            AND excluded.server_seq >= ai_threads.server_seq)",
                    params![
                        thread.account_scope,
                        thread.id,
                        thread.title,
                        thread.symbol_hint,
                        thread.timeframe_hint,
                        thread.archived_at_ms,
                        thread.deleted_at_ms,
                        thread.created_at_ms,
                        thread.updated_at_ms,
                        thread.server_seq,
                    ],
                )
                .map_err(|e| format!("failed to upsert ai_thread '{}': {e}", thread.id))?;
                if let Some(payload_json) = req_json {
                    tx.execute(
                        "INSERT INTO sync_outbox (
                            account_scope, entity_type, entity_id, op, payload_json,
                            attempts, next_retry_at_ms, last_error, created_at_ms
                         ) VALUES (?1, 'ai_thread', ?2, 'upsert', ?3, 0, 0, NULL, ?4)",
                        params![thread.account_scope, thread.id, payload_json, ts],
                    )
                    .map_err(|e| format!("failed to enqueue ai_thread outbox item: {e}"))?;
                }
                tx.commit()
                    .map_err(|e| format!("failed to commit thread outbox tx: {e}"))
            })
        })()?;
        if thread.account_scope != "local" {
            self.inner.refresh_pending_and_wake(&thread.account_scope);
        }
        Ok(())
    }

    /// Soft-deletes an AI thread locally and enqueues a tombstone upsert for sync.
    pub fn delete_local_thread_and_enqueue(&self, account_scope: &str, thread_id: &str) {
        if let Err(err) = self.try_delete_local_thread_and_enqueue(account_scope, thread_id) {
            self.inner
                .set_status_error(self.status().sync_base_url, err);
        }
    }

    pub fn try_delete_local_thread_and_enqueue(
        &self,
        account_scope: &str,
        thread_id: &str,
    ) -> Result<(), String> {
        (|| -> Result<(), String> {
            let ts = now_ms();
            let device_id = if account_scope == "local" {
                String::new()
            } else {
                self.inner
                    .db
                    .get_or_create_sync_meta(account_scope)?
                    .device_id
            };

            self.inner.db.with_conn(|conn| {
                let tx = conn
                    .transaction()
                    .map_err(|e| format!("failed to start thread delete tx: {e}"))?;
                tx.execute(
                    "UPDATE ai_threads
                     SET deleted_at_ms = COALESCE(deleted_at_ms, ?3),
                         updated_at_ms = MAX(updated_at_ms, ?3)
                     WHERE account_scope = ?1 AND id = ?2",
                    params![account_scope, thread_id, ts],
                )
                .map_err(|e| format!("failed to soft-delete ai_thread '{thread_id}': {e}"))?;

                if account_scope != "local" {
                    let row: Option<StoredAiThread> = tx
                        .query_row(
                            "SELECT account_scope, id, title, symbol_hint, timeframe_hint,
                                    archived_at_ms, deleted_at_ms, created_at_ms, updated_at_ms, server_seq
                             FROM ai_threads
                             WHERE account_scope = ?1 AND id = ?2",
                            params![account_scope, thread_id],
                            |r| {
                                Ok(StoredAiThread {
                                    account_scope: r.get(0)?,
                                    id: r.get(1)?,
                                    title: r.get(2)?,
                                    symbol_hint: r.get(3)?,
                                    timeframe_hint: r.get(4)?,
                                    archived_at_ms: r.get(5)?,
                                    deleted_at_ms: r.get(6)?,
                                    created_at_ms: r.get(7)?,
                                    updated_at_ms: r.get(8)?,
                                    server_seq: r.get(9)?,
                                })
                            },
                        )
                        .optional()
                        .map_err(|e| format!("failed to reload deleted ai_thread: {e}"))?;

                    let req = if let Some(t) = row {
                        UpsertAiThreadRequest {
                            id: t.id,
                            title: t.title,
                            symbol_hint: t.symbol_hint,
                            timeframe_hint: t.timeframe_hint,
                            archived_at_ms: t.archived_at_ms,
                            deleted_at_ms: t.deleted_at_ms.or(Some(ts)),
                            created_at_ms: t.created_at_ms,
                            updated_at_ms: t.updated_at_ms.max(ts),
                            origin_device_id: device_id,
                        }
                    } else {
                        UpsertAiThreadRequest {
                            id: thread_id.to_string(),
                            title: String::new(),
                            symbol_hint: None,
                            timeframe_hint: None,
                            archived_at_ms: None,
                            deleted_at_ms: Some(ts),
                            created_at_ms: ts,
                            updated_at_ms: ts,
                            origin_device_id: device_id,
                        }
                    };
                    let payload_json = serde_json::to_string(&req)
                        .map_err(|_| "failed to serialize thread delete payload".to_string())?;
                    tx.execute(
                        "INSERT INTO sync_outbox (
                            account_scope, entity_type, entity_id, op, payload_json,
                            attempts, next_retry_at_ms, last_error, created_at_ms
                         ) VALUES (?1, 'ai_thread', ?2, 'delete', ?3, 0, 0, NULL, ?4)",
                        params![account_scope, thread_id, payload_json, ts],
                    )
                    .map_err(|e| format!("failed to enqueue thread delete outbox item: {e}"))?;
                }

                tx.commit()
                    .map_err(|e| format!("failed to commit thread delete tx: {e}"))
            })
        })()?;
        if account_scope != "local" {
            self.inner.refresh_pending_and_wake(account_scope);
        }
        Ok(())
    }

    /// Normalizes media files into `app_data_dir()/sync_media/`, persists attachments + message,
    /// and enqueues `media_upload` rows strictly BEFORE the dependent `ai_message` row in one SQLite tx.
    pub fn save_local_message_with_media_and_enqueue(
        &self,
        msg: &StoredAiMessage,
        media: Vec<(StoredAiAttachment, Vec<u8>)>,
    ) {
        if let Err(err) = self.try_save_local_message_with_media_and_enqueue(msg, media) {
            self.inner
                .set_status_error(self.status().sync_base_url, err);
        }
    }

    pub fn try_save_local_message_with_media_and_enqueue(
        &self,
        msg: &StoredAiMessage,
        media: Vec<(StoredAiAttachment, Vec<u8>)>,
    ) -> Result<(), String> {
        let mut written_paths: Vec<PathBuf> = Vec::new();
        let res = (|| -> Result<(), String> {
            let ts = now_ms();
            let device_id = if msg.account_scope == "local" {
                String::new()
            } else {
                self.inner
                    .db
                    .get_or_create_sync_meta(&msg.account_scope)?
                    .device_id
            };

            let mut existing_dtos: Vec<ChatAttachmentDto> =
                if msg.attachments_json.trim().is_empty() {
                    Vec::new()
                } else {
                    serde_json::from_str(&msg.attachments_json)
                        .map_err(|_| "invalid message attachments JSON".to_string())?
                };

            let mut normalized_atts: Vec<(StoredAiAttachment, MediaUploadOutboxPayload)> =
                Vec::with_capacity(media.len());

            for (mut att, raw_bytes) in media {
                let parsed_uuid = Uuid::parse_str(&att.media_id)
                    .map_err(|_| "attachment media_id must be a canonical UUID".to_string())?;
                let canonical_id = parsed_uuid.hyphenated().to_string();
                let normalized = normalize_image_bytes(&raw_bytes)?;
                let cached_path = save_normalized_media_to_cache(
                    &self
                        .inner
                        .media_cache_dir
                        .join(sha256_hex(msg.account_scope.as_bytes())),
                    &canonical_id,
                    &normalized,
                )?;
                written_paths.push(cached_path.clone());

                let chart_meta: Option<ChartSnapshotMeta> = match att.chart_meta_json.as_deref() {
                    Some(raw) if !raw.trim().is_empty() => Some(
                        serde_json::from_str(raw)
                            .map_err(|_| "invalid attachment chart_meta JSON".to_string())?,
                    ),
                    _ => None,
                };

                att.account_scope = msg.account_scope.clone();
                att.media_id = canonical_id.clone();
                att.message_id = Some(msg.id.clone());
                att.mime_type = normalized.mime_type.clone();
                att.sha256 = normalized.sha256.clone();
                att.size_bytes = normalized.bytes.len() as i64;
                att.width = Some(i64::from(normalized.width));
                att.height = Some(i64::from(normalized.height));
                att.local_path = Some(cached_path.to_string_lossy().into_owned());
                att.upload_state = "local_only".to_string();

                let dto = ChatAttachmentDto {
                    media_id: canonical_id.clone(),
                    mime_type: normalized.mime_type.clone(),
                    width: Some(normalized.width),
                    height: Some(normalized.height),
                    size_bytes: normalized.bytes.len() as u64,
                    file_name: att.file_name.clone(),
                    chart_meta: chart_meta.clone(),
                };
                if let Some(slot) = existing_dtos
                    .iter_mut()
                    .find(|d| d.media_id.eq_ignore_ascii_case(&canonical_id))
                {
                    *slot = dto;
                } else {
                    existing_dtos.push(dto);
                }

                let upload_payload = MediaUploadOutboxPayload {
                    media_id: canonical_id,
                    mime_type: normalized.mime_type,
                    sha256: normalized.sha256,
                    size_bytes: normalized.bytes.len() as u64,
                    width: Some(normalized.width),
                    height: Some(normalized.height),
                    visibility: MediaVisibility::Private,
                    chart_meta,
                    local_path: cached_path.to_string_lossy().into_owned(),
                };
                normalized_atts.push((att, upload_payload));
            }

            let attachments_json = serde_json::to_string(&existing_dtos)
                .map_err(|_| "failed to serialize attachments JSON".to_string())?;
            let calls: Vec<serde_json::Value> = if msg.calls_json.trim().is_empty() {
                Vec::new()
            } else {
                serde_json::from_str(&msg.calls_json)
                    .map_err(|_| "invalid message calls JSON".to_string())?
            };

            let msg_outbox_json = if msg.account_scope == "local" {
                None
            } else {
                let req = AppendAiMessageRequest {
                    id: msg.id.clone(),
                    thread_id: msg.thread_id.clone(),
                    role: msg.role.clone(),
                    content: msg.content.clone(),
                    thought: msg.thought.clone(),
                    calls,
                    attachments: existing_dtos,
                    created_at_ms: msg.created_at_ms,
                    origin_device_id: device_id,
                };
                Some(
                    serde_json::to_string(&req)
                        .map_err(|_| "failed to serialize message outbox payload".to_string())?,
                )
            };

            self.inner.db.with_conn(|conn| {
                let tx = conn
                    .transaction()
                    .map_err(|e| format!("failed to start message+media tx: {e}"))?;

                tx.execute(
                    "INSERT INTO ai_messages (
                        account_scope, id, thread_id, role, content, thought,
                        calls_json, attachments_json, deleted_at_ms, created_at_ms, server_seq
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                     ON CONFLICT(account_scope, id) DO UPDATE SET
                        thread_id = CASE
                            WHEN excluded.server_seq >= ai_messages.server_seq THEN excluded.thread_id
                            ELSE ai_messages.thread_id
                        END,
                        role = CASE
                            WHEN excluded.server_seq >= ai_messages.server_seq THEN excluded.role
                            ELSE ai_messages.role
                        END,
                        content = CASE
                            WHEN excluded.server_seq >= ai_messages.server_seq THEN excluded.content
                            ELSE ai_messages.content
                        END,
                        thought = CASE
                            WHEN excluded.server_seq >= ai_messages.server_seq THEN excluded.thought
                            ELSE ai_messages.thought
                        END,
                        calls_json = CASE
                            WHEN excluded.server_seq >= ai_messages.server_seq THEN excluded.calls_json
                            ELSE ai_messages.calls_json
                        END,
                        attachments_json = CASE
                            WHEN excluded.server_seq >= ai_messages.server_seq THEN excluded.attachments_json
                            ELSE ai_messages.attachments_json
                        END,
                        deleted_at_ms = COALESCE(ai_messages.deleted_at_ms, excluded.deleted_at_ms),
                        created_at_ms = CASE
                            WHEN excluded.server_seq >= ai_messages.server_seq THEN excluded.created_at_ms
                            ELSE ai_messages.created_at_ms
                        END,
                        server_seq = MAX(ai_messages.server_seq, excluded.server_seq)",
                    params![
                        msg.account_scope,
                        msg.id,
                        msg.thread_id,
                        msg.role,
                        msg.content,
                        msg.thought,
                        msg.calls_json,
                        attachments_json,
                        msg.deleted_at_ms,
                        msg.created_at_ms,
                        msg.server_seq,
                    ],
                )
                .map_err(|e| format!("failed to upsert ai_message '{}': {e}", msg.id))?;

                for (att, upload_payload) in &normalized_atts {
                    tx.execute(
                        "INSERT INTO ai_attachments (
                            account_scope, media_id, message_id, mime_type, sha256,
                            size_bytes, width, height, file_name, chart_meta_json,
                            local_path, upload_state, created_at_ms
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                         ON CONFLICT(account_scope, media_id) DO UPDATE SET
                            message_id = excluded.message_id,
                            mime_type = excluded.mime_type,
                            sha256 = excluded.sha256,
                            size_bytes = excluded.size_bytes,
                            width = excluded.width,
                            height = excluded.height,
                            file_name = excluded.file_name,
                            chart_meta_json = excluded.chart_meta_json,
                            local_path = excluded.local_path,
                            upload_state = excluded.upload_state,
                            created_at_ms = excluded.created_at_ms",
                        params![
                            att.account_scope,
                            att.media_id,
                            att.message_id,
                            att.mime_type,
                            att.sha256,
                            att.size_bytes,
                            att.width,
                            att.height,
                            att.file_name,
                            att.chart_meta_json,
                            att.local_path,
                            att.upload_state,
                            att.created_at_ms,
                        ],
                    )
                    .map_err(|e| format!("failed to upsert ai_attachment '{}': {e}", att.media_id))?;

                    if msg.account_scope != "local" {
                        let payload_json = serde_json::to_string(upload_payload).map_err(|_| {
                            "failed to serialize media_upload outbox payload".to_string()
                        })?;
                        tx.execute(
                            "INSERT INTO sync_outbox (
                                account_scope, entity_type, entity_id, op, payload_json,
                                attempts, next_retry_at_ms, last_error, created_at_ms
                             ) VALUES (?1, 'media_upload', ?2, 'upsert', ?3, 0, 0, NULL, ?4)",
                            params![msg.account_scope, att.media_id, payload_json, ts],
                        )
                        .map_err(|e| format!("failed to enqueue media_upload outbox item: {e}"))?;
                    }
                }

                if let Some(payload_json) = msg_outbox_json {
                    tx.execute(
                        "INSERT INTO sync_outbox (
                            account_scope, entity_type, entity_id, op, payload_json,
                            attempts, next_retry_at_ms, last_error, created_at_ms
                         ) VALUES (?1, 'ai_message', ?2, 'upsert', ?3, 0, 0, NULL, ?4)",
                        params![msg.account_scope, msg.id, payload_json, ts],
                    )
                    .map_err(|e| format!("failed to enqueue ai_message outbox item: {e}"))?;
                }

                tx.commit()
                    .map_err(|e| format!("failed to commit message+media tx: {e}"))
            })
        })();

        if let Err(err) = res {
            for p in written_paths {
                let _ = std::fs::remove_file(p);
            }
            return Err(err);
        }
        if msg.account_scope != "local" {
            self.inner.refresh_pending_and_wake(&msg.account_scope);
        }
        Ok(())
    }

    /// Downloads a synced media object to `app_data_dir()/sync_media/`, verifies SHA-256,
    /// caches it atomically, and emits `CoreEvent::AiMediaReady`.
    pub async fn fetch_media_to_cache(
        &self,
        account_scope: &str,
        media_id: &str,
    ) -> Result<PathBuf, String> {
        let parsed_uuid = Uuid::parse_str(media_id).map_err(|_| "Invalid media_id".to_string())?;
        let canonical_id = parsed_uuid.hyphenated().to_string();

        if let Some(existing_path) = self
            .inner
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT local_path FROM ai_attachments WHERE account_scope = ?1 AND media_id = ?2",
                    params![account_scope, canonical_id],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()
                .map_err(|e| format!("failed to query cached media path: {e}"))
            })?
            .flatten()
        {
            let path = PathBuf::from(&existing_path);
            if path.is_file() {
                self.inner.events.emit(CoreEvent::AiMediaReady {
                    media_id: canonical_id,
                    path: path.clone(),
                });
                return Ok(path);
            }
        }

        let client = {
            let st = self.inner.lock_state();
            let active = st
                .active
                .as_ref()
                .filter(|a| a.account_scope == account_scope)
                .ok_or_else(|| "Sync session is not active for this account".to_string())?;
            active.client.clone()
        };

        let meta = client
            .get_media_metadata(&canonical_id)
            .await
            .map_err(|e| e.to_string())?;
        let ext = mime_to_ext(&meta.mime_type)?;
        let bytes = client
            .download_media_bytes(&meta.download_url)
            .await
            .map_err(|e| e.to_string())?;
        if bytes.len() > MAX_MEDIA_BYTES {
            return Err(format!("Downloaded media exceeds {MAX_MEDIA_BYTES} bytes"));
        }
        let actual_sha = sha256_hex(&bytes);
        if !actual_sha.eq_ignore_ascii_case(&meta.sha256) {
            return Err("Downloaded media SHA-256 mismatch".to_string());
        }

        let normalized = NormalizedImage {
            bytes,
            mime_type: meta.mime_type.clone(),
            ext,
            width: meta.width.unwrap_or(0),
            height: meta.height.unwrap_or(0),
            sha256: actual_sha.clone(),
        };
        let path = save_normalized_media_to_cache(
            &self
                .inner
                .media_cache_dir
                .join(sha256_hex(account_scope.as_bytes())),
            &canonical_id,
            &normalized,
        )?;
        let chart_meta_json = meta
            .chart_meta
            .as_ref()
            .map(|c| {
                serde_json::to_string(c)
                    .map_err(|_| "failed to serialize chart metadata".to_string())
            })
            .transpose()?;

        let att_path = path.to_string_lossy().into_owned();
        let ts = now_ms();
        self.inner.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO ai_attachments (
                    account_scope, media_id, message_id, mime_type, sha256,
                    size_bytes, width, height, file_name, chart_meta_json,
                    local_path, upload_state, created_at_ms
                 ) VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9, 'uploaded', ?10)
                 ON CONFLICT(account_scope, media_id) DO UPDATE SET
                    mime_type = excluded.mime_type,
                    sha256 = excluded.sha256,
                    size_bytes = excluded.size_bytes,
                    width = excluded.width,
                    height = excluded.height,
                    chart_meta_json = COALESCE(excluded.chart_meta_json, ai_attachments.chart_meta_json),
                    local_path = excluded.local_path,
                    upload_state = 'uploaded'",
                params![
                    account_scope,
                    canonical_id,
                    meta.mime_type,
                    actual_sha,
                    normalized.bytes.len() as i64,
                    meta.width.map(i64::from),
                    meta.height.map(i64::from),
                    chart_meta_json,
                    att_path,
                    ts,
                ],
            )
            .map_err(|e| format!("failed to persist cached media record: {e}"))?;
            Ok(())
        })?;

        self.inner.events.emit(CoreEvent::AiMediaReady {
            media_id: canonical_id,
            path: path.clone(),
        });
        Ok(path)
    }

    /// Creates a new E2EE vault, uploads it to the server, caches the DEK, and returns
    /// the formatted one-time Recovery Key. Runs PBKDF2/HKDF on `spawn_blocking`.
    pub async fn setup_vault(
        &self,
        passphrase: String,
        import_local_ai_key: bool,
    ) -> Result<String, String> {
        let scope = self.active_account_scope();
        let epoch = self.vault_session_epoch(&scope);
        self.setup_vault_for_session(&scope, epoch, passphrase, import_local_ai_key)
            .await
    }

    pub async fn setup_vault_for_session(
        &self,
        account_scope: &str,
        session_epoch: Option<u64>,
        passphrase: String,
        import_local_ai_key: bool,
    ) -> Result<String, String> {
        let passphrase = Zeroizing::new(passphrase);
        let _guard = self.inner.vault_op_lock.lock().await;
        let (epoch, vault_epoch, scope, client, device_id, server_user_id) = self
            .ensure_active_session_and_user_id_for(Some((account_scope, session_epoch)))
            .await?;

        let mut payload = VaultPayload {
            schema_version: 1,
            active_entry_id: None,
            active_entry_updated_at_ms: 0,
            entries: Vec::new(),
        };

        if import_local_ai_key {
            if let Some(entry) = self.build_imported_local_entry()? {
                payload.active_entry_id = Some(entry.id.clone());
                payload.active_entry_updated_at_ms = entry.updated_at_ms;
                payload.entries.push(entry);
            }
        }

        let user_id_bg = server_user_id.clone();
        let pass_bg = Zeroizing::new(passphrase.as_str().to_string());
        let payload_bg = payload.clone();
        let ts = now_ms();
        let (envelope, dek, recovery_key) = tokio::task::spawn_blocking(move || {
            create_vault_envelope(&user_id_bg, &pass_bg, &payload_bg, ts)
        })
        .await
        .map_err(|_| "Vault creation task failed".to_string())?
        .map_err(|e| redact_secret_text(&e, &[passphrase.as_str()]))?;

        self.inner.ensure_epochs(epoch, vault_epoch)?;
        let recovery_formatted = Zeroizing::new(recovery_key.format());
        let resp = client
            .put_vault(&PutVaultRequest {
                expected_version: 0,
                envelope,
                origin_device_id: device_id,
            })
            .await
            .map_err(|e| {
                redact_secret_text(
                    &e.to_string(),
                    &[passphrase.as_str(), recovery_formatted.as_str()],
                )
            })?;

        self.persist_vault_unlocked(&scope, epoch, vault_epoch, dek, resp.envelope, payload)?;
        Ok(recovery_formatted.as_str().to_string())
    }

    /// Unlocks the remote E2EE vault using the user's passphrase on `spawn_blocking`.
    pub async fn unlock_vault_with_passphrase(&self, passphrase: String) -> Result<(), String> {
        let scope = self.active_account_scope();
        let epoch = self.vault_session_epoch(&scope);
        self.unlock_vault_with_passphrase_for_session(&scope, epoch, passphrase)
            .await
    }

    pub async fn unlock_vault_with_passphrase_for_session(
        &self,
        account_scope: &str,
        session_epoch: Option<u64>,
        passphrase: String,
    ) -> Result<(), String> {
        let passphrase = Zeroizing::new(passphrase);
        let _guard = self.inner.vault_op_lock.lock().await;
        let (epoch, vault_epoch, scope, client, _device_id, server_user_id) = self
            .ensure_active_session_and_user_id_for(Some((account_scope, session_epoch)))
            .await?;

        let status = client.get_vault().await.map_err(|e| e.to_string())?;
        let Some(envelope) = status.vault else {
            self.inner.clear_and_set_vault_state(
                &scope,
                epoch,
                vault_epoch,
                None,
                VaultState::NotInitialized,
                true,
            );
            return Err("Vault is not initialized".to_string());
        };

        let user_id_bg = server_user_id.clone();
        let env_bg = envelope.clone();
        let pass_bg = Zeroizing::new(passphrase.as_str().to_string());
        let (dek, payload) = tokio::task::spawn_blocking(move || {
            unlock_with_passphrase(&user_id_bg, &env_bg, &pass_bg)
        })
        .await
        .map_err(|_| "Vault unlock task failed".to_string())?
        .map_err(|e| redact_secret_text(&e, &[passphrase.as_str()]))?;

        self.persist_vault_unlocked(&scope, epoch, vault_epoch, dek, envelope, payload)?;
        Ok(())
    }

    /// Unlocks the remote E2EE vault using the one-time Recovery Key on `spawn_blocking`.
    pub async fn unlock_vault_with_recovery_key(&self, recovery_key: String) -> Result<(), String> {
        let scope = self.active_account_scope();
        let epoch = self.vault_session_epoch(&scope);
        self.unlock_vault_with_recovery_key_for_session(&scope, epoch, recovery_key)
            .await
    }

    pub async fn unlock_vault_with_recovery_key_for_session(
        &self,
        account_scope: &str,
        session_epoch: Option<u64>,
        recovery_key: String,
    ) -> Result<(), String> {
        let recovery_raw = Zeroizing::new(recovery_key);
        let _guard = self.inner.vault_op_lock.lock().await;
        let (epoch, vault_epoch, scope, client, _device_id, server_user_id) = self
            .ensure_active_session_and_user_id_for(Some((account_scope, session_epoch)))
            .await?;

        let status = client.get_vault().await.map_err(|e| e.to_string())?;
        let Some(envelope) = status.vault else {
            self.inner.clear_and_set_vault_state(
                &scope,
                epoch,
                vault_epoch,
                None,
                VaultState::NotInitialized,
                true,
            );
            return Err("Vault is not initialized".to_string());
        };

        let user_id_bg = server_user_id.clone();
        let env_bg = envelope.clone();
        let rec_bg = Zeroizing::new(recovery_raw.as_str().to_string());
        let (dek, payload) = tokio::task::spawn_blocking(move || {
            let parsed = RecoveryKey::parse(&rec_bg)?;
            unlock_with_recovery_key(&user_id_bg, &env_bg, &parsed)
        })
        .await
        .map_err(|_| "Vault recovery task failed".to_string())?
        .map_err(|e| redact_secret_text(&e, &[recovery_raw.as_str()]))?;

        self.persist_vault_unlocked(&scope, epoch, vault_epoch, dek, envelope, payload)?;
        Ok(())
    }

    /// Inserts or updates a `VaultEntry` in the encrypted remote vault, checking the latest
    /// remote envelope first (defends against reset+recreate v1 DEK swaps) and handling
    /// `409 Conflict` merges with up to 3 retries.
    pub async fn upsert_vault_entry(
        &self,
        entry: VaultEntry,
        set_active: bool,
    ) -> Result<(), String> {
        let scope = self.active_account_scope();
        let epoch = self.vault_session_epoch(&scope);
        self.upsert_vault_entry_for_session(&scope, epoch, entry, set_active)
            .await
    }

    pub async fn upsert_vault_entry_for_session(
        &self,
        account_scope: &str,
        session_epoch: Option<u64>,
        entry: VaultEntry,
        set_active: bool,
    ) -> Result<(), String> {
        self.upsert_vault_entry_inner(entry, set_active, true, account_scope, session_epoch)
            .await
    }

    /// Like [`Self::upsert_vault_entry`], starting optimistically from the locally cached
    /// vault envelope so callers/tests can exercise the real `409 Conflict` merge + retry path.
    #[doc(hidden)]
    pub async fn upsert_vault_entry_from_cached(
        &self,
        entry: VaultEntry,
        set_active: bool,
    ) -> Result<(), String> {
        let scope = self.active_account_scope();
        let epoch = self.vault_session_epoch(&scope);
        self.upsert_vault_entry_inner(entry, set_active, false, &scope, epoch)
            .await
    }

    async fn upsert_vault_entry_inner(
        &self,
        mut entry: VaultEntry,
        set_active: bool,
        preflight_get: bool,
        account_scope: &str,
        session_epoch: Option<u64>,
    ) -> Result<(), String> {
        validate_vault_entry_fields(&entry)?;
        let api_key_secret = Zeroizing::new(entry.api_key.clone());
        let _guard = self.inner.vault_op_lock.lock().await;
        let (epoch, vault_epoch, scope, client, device_id, server_user_id) = self
            .ensure_active_session_and_user_id_for(Some((account_scope, session_epoch)))
            .await?;

        if entry.updated_at_ms <= 0 {
            entry.updated_at_ms = now_ms();
        }

        let (cached_dek, cached_env, cached_payload) = {
            let st = self.inner.lock_state();
            let dek = st
                .vault_dek
                .as_ref()
                .map(|d| Zeroizing::new(**d))
                .or_else(|| {
                    self.inner
                        .keystore
                        .load_dek(&scope)
                        .ok()
                        .flatten()
                        .map(Zeroizing::new)
                });
            (dek, st.vault_envelope.clone(), st.vault_payload.clone())
        };

        let Some(dek) = cached_dek else {
            if let Ok(status) = client.get_vault().await {
                match status.vault {
                    Some(remote_env) => {
                        self.inner.clear_and_set_vault_state(
                            &scope,
                            epoch,
                            vault_epoch,
                            Some(remote_env),
                            VaultState::Locked,
                            false,
                        );
                        return Err("Vault is locked".to_string());
                    }
                    None => {
                        self.inner.clear_and_set_vault_state(
                            &scope,
                            epoch,
                            vault_epoch,
                            None,
                            VaultState::NotInitialized,
                            false,
                        );
                        return Err("Vault is not initialized".to_string());
                    }
                }
            }
            return Err("Vault is locked".to_string());
        };

        let (mut current_env, mut base_payload) =
            if preflight_get || cached_env.is_none() || cached_payload.is_none() {
                let status = client
                    .get_vault()
                    .await
                    .map_err(|e| redact_secret_text(&e.to_string(), &[api_key_secret.as_str()]))?;
                let Some(remote_env) = status.vault else {
                    self.inner.clear_and_set_vault_state(
                        &scope,
                        epoch,
                        vault_epoch,
                        None,
                        VaultState::NotInitialized,
                        true,
                    );
                    return Err("Vault is not initialized".to_string());
                };
                match decrypt_payload_with_dek(&server_user_id, &dek, &remote_env) {
                    Ok(payload) => (remote_env, payload),
                    Err(_) => {
                        self.inner.clear_and_set_vault_state(
                            &scope,
                            epoch,
                            vault_epoch,
                            Some(remote_env),
                            VaultState::Locked,
                            true,
                        );
                        return Err(
                            "Vault key changed on another device; vault is now locked".to_string()
                        );
                    }
                }
            } else {
                (
                    cached_env.expect("checked"),
                    cached_payload.expect("checked"),
                )
            };

        apply_entry_to_payload(&mut base_payload, &entry, set_active);
        let mut candidate_payload = base_payload;

        for attempt in 0..=MAX_VAULT_CONFLICT_RETRIES {
            self.inner.ensure_epochs(epoch, vault_epoch)?;
            let next_version = current_env
                .vault_version
                .checked_add(1)
                .ok_or_else(|| "Vault version overflow".to_string())?;
            let sealed = seal_payload_with_dek(
                &server_user_id,
                next_version,
                &dek,
                &current_env,
                &candidate_payload,
                now_ms(),
            )
            .map_err(|e| redact_secret_text(&e, &[api_key_secret.as_str()]))?;

            match client
                .put_vault(&PutVaultRequest {
                    expected_version: current_env.vault_version,
                    envelope: sealed,
                    origin_device_id: device_id.clone(),
                })
                .await
            {
                Ok(resp) => {
                    self.persist_vault_unlocked(
                        &scope,
                        epoch,
                        vault_epoch,
                        dek,
                        resp.envelope,
                        candidate_payload,
                    )?;
                    return Ok(());
                }
                Err(SyncClientError::VaultConflict { remote }) => {
                    match decrypt_payload_with_dek(&server_user_id, &dek, &remote) {
                        Ok(remote_payload) => {
                            if attempt == MAX_VAULT_CONFLICT_RETRIES {
                                return Err(
                                    "Vault conflict persisted after maximum retries".to_string()
                                );
                            }
                            candidate_payload =
                                merge_vault_payloads(&candidate_payload, &remote_payload);
                            current_env = *remote;
                        }
                        Err(_) => {
                            self.inner.clear_and_set_vault_state(
                                &scope,
                                epoch,
                                vault_epoch,
                                Some(*remote),
                                VaultState::Locked,
                                true,
                            );
                            return Err("Vault key changed on another device; vault is now locked"
                                .to_string());
                        }
                    }
                }
                Err(err) => {
                    return Err(redact_secret_text(
                        &err.to_string(),
                        &[api_key_secret.as_str()],
                    ));
                }
            }
        }

        Err("Vault conflict persisted after maximum retries".to_string())
    }

    /// Re-wraps the vault DEK under a new passphrase (and optionally rotates the recovery key).
    /// Runs all PBKDF2/HKDF work strictly on `tokio::task::spawn_blocking`.
    pub async fn change_vault_passphrase(
        &self,
        current_passphrase_or_recovery: String,
        new_passphrase: String,
        rotate_recovery: bool,
    ) -> Result<Option<String>, String> {
        let scope = self.active_account_scope();
        let epoch = self.vault_session_epoch(&scope);
        self.change_vault_passphrase_for_session(
            &scope,
            epoch,
            current_passphrase_or_recovery,
            new_passphrase,
            rotate_recovery,
        )
        .await
    }

    pub async fn change_vault_passphrase_for_session(
        &self,
        account_scope: &str,
        session_epoch: Option<u64>,
        current_passphrase_or_recovery: String,
        new_passphrase: String,
        rotate_recovery: bool,
    ) -> Result<Option<String>, String> {
        let current = Zeroizing::new(current_passphrase_or_recovery);
        let new_pass = Zeroizing::new(new_passphrase);
        let _guard = self.inner.vault_op_lock.lock().await;
        let (epoch, vault_epoch, scope, client, device_id, server_user_id) = self
            .ensure_active_session_and_user_id_for(Some((account_scope, session_epoch)))
            .await?;

        let status = client.get_vault().await.map_err(|e| e.to_string())?;
        let Some(mut current_env) = status.vault else {
            self.inner.clear_and_set_vault_state(
                &scope,
                epoch,
                vault_epoch,
                None,
                VaultState::NotInitialized,
                true,
            );
            return Err("Vault is not initialized".to_string());
        };

        for attempt in 0..=MAX_VAULT_CONFLICT_RETRIES {
            self.inner.ensure_epochs(epoch, vault_epoch)?;
            let user_id_bg = server_user_id.clone();
            let env_bg = current_env.clone();
            let cur_bg = Zeroizing::new(current.as_str().to_string());
            let new_bg = Zeroizing::new(new_pass.as_str().to_string());
            let ts = now_ms();

            let (dek, payload, rewrapped, maybe_new_recovery) =
                tokio::task::spawn_blocking(move || {
                    let (dek, payload) = match RecoveryKey::parse(&cur_bg) {
                        Ok(rk) => unlock_with_recovery_key(&user_id_bg, &env_bg, &rk)
                            .or_else(|_| unlock_with_passphrase(&user_id_bg, &env_bg, &cur_bg))?,
                        Err(_) => unlock_with_passphrase(&user_id_bg, &env_bg, &cur_bg)?,
                    };
                    let (rewrapped, new_rk) = rewrap_passphrase_slot(
                        &user_id_bg,
                        &dek,
                        &env_bg,
                        &new_bg,
                        rotate_recovery,
                        ts,
                    )?;
                    Ok::<_, String>((dek, payload, rewrapped, new_rk))
                })
                .await
                .map_err(|_| "Vault passphrase change task failed".to_string())?
                .map_err(|e| redact_secret_text(&e, &[current.as_str(), new_pass.as_str()]))?;

            self.inner.ensure_epochs(epoch, vault_epoch)?;
            let new_recovery_str = maybe_new_recovery
                .as_ref()
                .map(|k| Zeroizing::new(k.format()));
            match client
                .put_vault(&PutVaultRequest {
                    expected_version: current_env.vault_version,
                    envelope: rewrapped,
                    origin_device_id: device_id.clone(),
                })
                .await
            {
                Ok(resp) => {
                    self.persist_vault_unlocked(
                        &scope,
                        epoch,
                        vault_epoch,
                        dek,
                        resp.envelope,
                        payload,
                    )?;
                    return Ok(new_recovery_str.map(|s| s.as_str().to_string()));
                }
                Err(SyncClientError::VaultConflict { remote }) => {
                    if attempt == MAX_VAULT_CONFLICT_RETRIES {
                        return Err("Vault conflict persisted after maximum retries".to_string());
                    }
                    current_env = *remote;
                }
                Err(err) => {
                    return Err(redact_secret_text(
                        &err.to_string(),
                        &[current.as_str(), new_pass.as_str()],
                    ));
                }
            }
        }

        Err("Vault conflict persisted after maximum retries".to_string())
    }

    /// Zeroizes the in-memory DEK, clears cached vault keyring slots, and transitions to `Locked`.
    pub fn lock_vault(&self) {
        let _ = self.lock_vault_inner(None);
    }

    pub fn lock_vault_for_session(&self, scope: &str, epoch: Option<u64>) -> Result<(), String> {
        self.lock_vault_inner(Some((scope, epoch)))
    }

    fn lock_vault_inner(&self, expected: Option<(&str, Option<u64>)>) -> Result<(), String> {
        let next_state = {
            let _commit = self.inner.lock_commit();
            let mut st = self.inner.lock_state();
            if let Some((scope, epoch)) = expected {
                if !st.active.as_ref().is_some_and(|active| {
                    active.account_scope == scope && Some(active.epoch) == epoch
                }) {
                    return Err("Account session changed before vault lock".to_string());
                }
            }
            st.vault_epoch = st.vault_epoch.wrapping_add(1);
            st.clear_vault_memory();
            let scope = st.active.as_ref().map(|a| a.account_scope.clone());
            if let Some(ref scope) = scope {
                let _ = self.inner.keystore.clear_session(scope);
            }
            let next = if st.vault_envelope.is_some() || scope.is_some() {
                VaultState::Locked
            } else {
                VaultState::NotInitialized
            };
            st.vault_state = next.clone();
            next
        };
        self.inner
            .events
            .emit(CoreEvent::VaultStateChanged(next_state));
        Ok(())
    }

    /// Captures the current session for an account-scoped UI action.
    pub fn vault_session_epoch(&self, account_scope: &str) -> Option<u64> {
        self.inner
            .lock_state()
            .active
            .as_ref()
            .filter(|active| active.account_scope == account_scope)
            .map(|active| active.epoch)
    }

    /// Deletes the remote vault envelope and clears local cached vault keys.
    pub async fn reset_remote_vault(&self) -> Result<(), String> {
        let scope = self.active_account_scope();
        let epoch = self.vault_session_epoch(&scope);
        self.reset_remote_vault_for_session(&scope, epoch).await
    }

    /// Rejects a confirmation from a different sign-in session before sending a reset.
    pub async fn reset_remote_vault_for_session(
        &self,
        account_scope: &str,
        session_epoch: Option<u64>,
    ) -> Result<(), String> {
        let _guard = self.inner.vault_op_lock.lock().await;
        let (epoch, vault_epoch, scope, client) = {
            let st = self.inner.lock_state();
            let active = st
                .active
                .as_ref()
                .ok_or_else(|| "Sign in before managing the vault".to_string())?;
            if active.account_scope != account_scope || Some(active.epoch) != session_epoch {
                return Err("Account session changed before vault reset".to_string());
            }
            (
                active.epoch,
                st.vault_epoch,
                active.account_scope.clone(),
                active.client.clone(),
            )
        };

        client.delete_vault().await.map_err(|e| e.to_string())?;
        {
            let _commit = self.inner.lock_commit();
            let st = self.inner.lock_state();
            if st.session_epoch != epoch || st.vault_epoch != vault_epoch {
                return Err("Vault state changed during operation".to_string());
            }
            let _ = self.inner.db.set_sync_vault_version_meta(&scope, 0);
        }
        self.inner.clear_and_set_vault_state(
            &scope,
            epoch,
            vault_epoch,
            None,
            VaultState::NotInitialized,
            true,
        );
        Ok(())
    }

    async fn ensure_active_session_and_user_id_for(
        &self,
        expected: Option<(&str, Option<u64>)>,
    ) -> Result<(u64, u64, String, SyncHttpClient, String, String), String> {
        let (epoch, vault_epoch, scope, client, device_id, user_id) = {
            let st = self.inner.lock_state();
            let active = st
                .active
                .as_ref()
                .ok_or_else(|| "Sign in before managing the vault".to_string())?;
            if expected.is_some_and(|(scope, epoch)| {
                scope != active.account_scope || epoch != Some(active.epoch)
            }) {
                return Err("Account session changed before the vault operation".to_string());
            }
            (
                active.epoch,
                st.vault_epoch,
                active.account_scope.clone(),
                active.client.clone(),
                active.device_id.clone(),
                active.server_user_id.clone(),
            )
        };

        if let Some(uid) = user_id {
            return Ok((epoch, vault_epoch, scope, client, device_id, uid));
        }

        if let Ok(meta) = self.inner.db.get_or_create_sync_meta(&scope) {
            if let Some(uid) = meta.server_user_id {
                let mut st = self.inner.lock_state();
                if st.session_epoch == epoch {
                    if let Some(active) = st.active.as_mut() {
                        active.server_user_id = Some(uid.clone());
                    }
                    return Ok((epoch, st.vault_epoch, scope, client, device_id, uid));
                }
                return Err("Sync session ended".to_string());
            }
        }

        let _sync_guard = self.inner.sync_op_lock.lock().await;
        self.inner.ensure_epoch(epoch)?;
        run_bootstrap(&self.inner, epoch, &scope, &client)
            .await
            .map_err(|e| e.to_string())?;
        let vault_epoch_after = {
            let st = self.inner.lock_state();
            if st.session_epoch != epoch {
                return Err("Sync session ended".to_string());
            }
            st.vault_epoch
        };
        let meta = self.inner.db.get_or_create_sync_meta(&scope)?;
        let uid = meta
            .server_user_id
            .ok_or_else(|| "Sync bootstrap did not return a user ID".to_string())?;
        Ok((epoch, vault_epoch_after, scope, client, device_id, uid))
    }

    fn persist_vault_unlocked(
        &self,
        scope: &str,
        epoch: u64,
        vault_epoch: u64,
        dek: Zeroizing<[u8; 32]>,
        envelope: VaultEnvelope,
        payload: VaultPayload,
    ) -> Result<(), String> {
        let next_state = VaultState::Unlocked {
            version: envelope.vault_version,
            entry_count: payload.entries.len(),
        };
        let should_emit = {
            let _commit = self.inner.lock_commit();
            let mut st = self.inner.lock_state();
            if st.session_epoch != epoch || st.vault_epoch != vault_epoch {
                return Err("Vault state changed during operation".to_string());
            }
            self.inner.keystore.save_dek(scope, &dek)?;
            sync_active_entry_to_keystore(self.inner.keystore.as_ref(), scope, &payload)?;
            let _ = self
                .inner
                .db
                .set_sync_vault_version_meta(scope, envelope.vault_version as i64);

            let changed = st.vault_state != next_state;
            st.vault_dek = Some(dek);
            st.vault_envelope = Some(envelope);
            st.vault_payload = Some(payload);
            st.vault_state = next_state.clone();
            changed
        };
        if should_emit {
            self.inner
                .events
                .emit(CoreEvent::VaultStateChanged(next_state));
        }
        Ok(())
    }

    fn build_imported_local_entry(&self) -> Result<Option<VaultEntry>, String> {
        let Some(raw_creds) = self.inner.keystore.load_local_ai_provider()? else {
            return Ok(None);
        };
        let raw_creds = Zeroizing::new(raw_creds);
        let parsed: serde_json::Value = serde_json::from_str(&raw_creds)
            .map_err(|_| "Invalid local AI provider credentials".to_string())?;
        let api_key = parsed
            .get("apiKey")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let base_url = parsed
            .get("baseUrl")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if api_key.is_empty() || base_url.is_empty() {
            return Ok(None);
        }

        let local_cfg_json = self
            .inner
            .db
            .get_sync_kv("local", AI_CONFIG_KEY)
            .ok()
            .flatten()
            .map(|kv| kv.value_json)
            .or_else(|| self.inner.db.get_setting(AI_CONFIG_KEY).ok().flatten());
        let (model, protocol) = local_cfg_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
            .map(|v| {
                let model = v
                    .get("model")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let proto = v
                    .get("protocol")
                    .and_then(serde_json::Value::as_str)
                    .map(|p| p.trim().to_ascii_lowercase())
                    .filter(|p| matches!(p.as_str(), "chat" | "responses"))
                    .unwrap_or_else(|| "chat".to_string());
                (model, proto)
            })
            .unwrap_or_else(|| (String::new(), "chat".to_string()));

        let entry = VaultEntry {
            id: Uuid::new_v4().to_string(),
            label: "Imported Local".to_string(),
            base_url,
            api_key,
            model,
            protocol,
            updated_at_ms: now_ms(),
        };
        validate_vault_entry_fields(&entry)?;
        Ok(Some(entry))
    }
}

impl SyncInner {
    fn lock_commit(&self) -> std::sync::MutexGuard<'_, ()> {
        self.commit_lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, MutableSyncState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn ensure_epoch(&self, epoch: u64) -> Result<(), String> {
        if self.lock_state().session_epoch != epoch {
            return Err("Sync session ended".to_string());
        }
        Ok(())
    }

    fn ensure_epochs(&self, session_epoch: u64, vault_epoch: u64) -> Result<(), String> {
        let st = self.lock_state();
        if st.session_epoch != session_epoch || st.vault_epoch != vault_epoch {
            return Err("Vault state changed during operation".to_string());
        }
        Ok(())
    }

    fn set_status_error(&self, sync_base_url: String, err: String) {
        let status_ev = {
            let mut st = self.lock_state();
            st.status.sync_base_url = sync_base_url;
            st.status.state = SyncConnectionState::Error;
            st.status.last_error = Some(redact_secret_text(&err, &[]));
            st.status.clone()
        };
        self.events.emit(CoreEvent::SyncStatusChanged(status_ev));
    }

    fn update_status_for_epoch(
        &self,
        epoch: u64,
        state: SyncConnectionState,
        pending_outbox: usize,
        last_synced_at_ms: Option<i64>,
        last_error: Option<String>,
    ) {
        let status_ev = {
            let mut st = self.lock_state();
            if st.session_epoch != epoch {
                return;
            }
            let next = SyncStatusSnapshot {
                state,
                pending_outbox,
                last_synced_at_ms: last_synced_at_ms.or(st.status.last_synced_at_ms),
                last_error,
                sync_base_url: st.status.sync_base_url.clone(),
            };
            if st.status == next {
                return;
            }
            st.status = next.clone();
            next
        };
        self.events.emit(CoreEvent::SyncStatusChanged(status_ev));
    }

    fn refresh_pending_and_wake(&self, account_scope: &str) {
        let pending = self
            .db
            .count_pending_outbox(account_scope)
            .unwrap_or(0)
            .max(0) as usize;
        let maybe_status = {
            let mut st = self.lock_state();
            let Some(active) = st.active.as_ref() else {
                return;
            };
            if active.account_scope != account_scope {
                return;
            }
            active.wake.notify_one();
            if st.status.pending_outbox != pending {
                st.status.pending_outbox = pending;
                Some(st.status.clone())
            } else {
                None
            }
        };
        if let Some(status_ev) = maybe_status {
            self.events.emit(CoreEvent::SyncStatusChanged(status_ev));
        }
    }

    fn clear_and_set_vault_state(
        &self,
        account_scope: &str,
        epoch: u64,
        vault_epoch: u64,
        envelope: Option<VaultEnvelope>,
        next_state: VaultState,
        clear_keystore: bool,
    ) -> Option<u64> {
        let (emit, new_vault_epoch) = {
            let _commit = self.lock_commit();
            let mut st = self.lock_state();
            if st.session_epoch != epoch || st.vault_epoch != vault_epoch {
                return None;
            }
            if clear_keystore {
                st.vault_epoch = st.vault_epoch.wrapping_add(1);
                let _ = self.keystore.clear_session(account_scope);
            }
            if let Some(ref env) = envelope {
                let _ = self
                    .db
                    .set_sync_vault_version_meta(account_scope, env.vault_version as i64);
            } else if matches!(next_state, VaultState::NotInitialized) {
                let _ = self.db.set_sync_vault_version_meta(account_scope, 0);
            }
            st.clear_vault_memory();
            st.vault_envelope = envelope;
            let changed = st.vault_state != next_state;
            st.vault_state = next_state.clone();
            (changed, st.vault_epoch)
        };
        if emit {
            self.events.emit(CoreEvent::VaultStateChanged(next_state));
        }
        Some(new_vault_epoch)
    }

    fn reconcile_remote_vault(
        &self,
        account_scope: &str,
        epoch: u64,
        vault_epoch: u64,
        server_user_id: &str,
        remote: Option<VaultEnvelope>,
    ) -> Option<u64> {
        let Some(env) = remote else {
            return self.clear_and_set_vault_state(
                account_scope,
                epoch,
                vault_epoch,
                None,
                VaultState::NotInitialized,
                true,
            );
        };

        let candidate_dek = {
            let st = self.lock_state();
            if st.session_epoch != epoch || st.vault_epoch != vault_epoch {
                return None;
            }
            st.vault_dek
                .as_ref()
                .map(|d| Zeroizing::new(**d))
                .or_else(|| {
                    self.keystore
                        .load_dek(account_scope)
                        .ok()
                        .flatten()
                        .map(Zeroizing::new)
                })
        };

        let Some(dek) = candidate_dek else {
            return self.clear_and_set_vault_state(
                account_scope,
                epoch,
                vault_epoch,
                Some(env),
                VaultState::Locked,
                false,
            );
        };

        match decrypt_payload_with_dek(server_user_id, &dek, &env) {
            Ok(payload) => {
                let next_state = VaultState::Unlocked {
                    version: env.vault_version,
                    entry_count: payload.entries.len(),
                };
                let (emit, current_vault_epoch) = {
                    let _commit = self.lock_commit();
                    let mut st = self.lock_state();
                    if st.session_epoch != epoch || st.vault_epoch != vault_epoch {
                        return None;
                    }
                    let _ = sync_active_entry_to_keystore(
                        self.keystore.as_ref(),
                        account_scope,
                        &payload,
                    );
                    let _ = self
                        .db
                        .set_sync_vault_version_meta(account_scope, env.vault_version as i64);
                    let changed = st.vault_state != next_state;
                    st.vault_dek = Some(dek);
                    st.vault_envelope = Some(env);
                    st.vault_payload = Some(payload);
                    st.vault_state = next_state.clone();
                    (changed, st.vault_epoch)
                };
                if emit {
                    self.events.emit(CoreEvent::VaultStateChanged(next_state));
                }
                Some(current_vault_epoch)
            }
            Err(_) => self.clear_and_set_vault_state(
                account_scope,
                epoch,
                vault_epoch,
                Some(env),
                VaultState::Locked,
                true,
            ),
        }
    }
}

async fn run_worker_loop(
    inner: Arc<SyncInner>,
    epoch: u64,
    account_scope: String,
    client: SyncHttpClient,
    device_id: String,
    wake: Arc<Notify>,
    mut cancel_rx: watch::Receiver<bool>,
) {
    loop {
        if *cancel_rx.borrow() {
            return;
        }

        let _guard = inner.sync_op_lock.lock().await;
        if *cancel_rx.borrow() || inner.lock_state().session_epoch != epoch {
            return;
        }

        let meta = match inner.db.get_or_create_sync_meta(&account_scope) {
            Ok(m) => m,
            Err(err) => {
                let pending = count_pending_usize(&inner.db, &account_scope);
                inner.update_status_for_epoch(
                    epoch,
                    SyncConnectionState::Error,
                    pending,
                    None,
                    Some(err),
                );
                drop(_guard);
                if wait_for_wake_or_cancel(&wake, &mut cancel_rx, Duration::from_secs(5)).await {
                    return;
                }
                continue;
            }
        };

        let pending_before = count_pending_usize(&inner.db, &account_scope);
        inner.update_status_for_epoch(
            epoch,
            SyncConnectionState::Syncing,
            pending_before,
            meta.last_synced_at_ms,
            None,
        );

        let pull_res = if meta.server_user_id.is_none() {
            run_bootstrap(&inner, epoch, &account_scope, &client).await
        } else {
            run_delta_pull(&inner, epoch, &account_scope, &client, &device_id).await
        };

        if *cancel_rx.borrow() || inner.lock_state().session_epoch != epoch {
            return;
        }

        let mut cycle_error: Option<SyncClientError> = pull_res.err();
        if cycle_error.is_none() {
            if let Err(err) = drain_outbox(&inner, epoch, &account_scope, &client, &cancel_rx).await
            {
                cycle_error = Some(err);
            }
        }

        let pending_after = count_pending_usize(&inner.db, &account_scope);
        let synced_at = inner
            .db
            .get_or_create_sync_meta(&account_scope)
            .ok()
            .and_then(|m| m.last_synced_at_ms);

        match cycle_error {
            None => {
                inner.update_status_for_epoch(
                    epoch,
                    SyncConnectionState::Idle,
                    pending_after,
                    synced_at,
                    None,
                );
            }
            Some(err) if err.is_offline() => {
                inner.update_status_for_epoch(
                    epoch,
                    SyncConnectionState::Offline,
                    pending_after,
                    synced_at,
                    Some(err.to_string()),
                );
            }
            Some(err) => {
                inner.update_status_for_epoch(
                    epoch,
                    SyncConnectionState::Error,
                    pending_after,
                    synced_at,
                    Some(err.to_string()),
                );
            }
        }
        drop(_guard);

        let sleep_dur = next_worker_sleep_duration(&inner.db, &account_scope);
        if wait_for_wake_or_cancel(&wake, &mut cancel_rx, sleep_dur).await {
            return;
        }
    }
}

async fn run_ws_loop(
    inner: Arc<SyncInner>,
    epoch: u64,
    client: SyncHttpClient,
    device_id: String,
    wake: Arc<Notify>,
    mut cancel_rx: watch::Receiver<bool>,
) {
    let mut attempt: i64 = 0;

    loop {
        if *cancel_rx.borrow() || inner.lock_state().session_epoch != epoch {
            return;
        }

        let connect_res = tokio::select! {
            biased;
            _ = cancel_rx.changed() => return,
            res = client.connect_ws() => res,
        };

        let mut ws = match connect_res {
            Ok(stream) => {
                attempt = 0;
                wake.notify_one();
                stream
            }
            Err(_) => {
                let delay = Duration::from_millis(backoff_delay_ms(attempt) as u64);
                attempt = attempt.saturating_add(1);
                if wait_for_cancel_sleep(&mut cancel_rx, delay).await {
                    return;
                }
                continue;
            }
        };

        loop {
            tokio::select! {
                biased;
                _ = cancel_rx.changed() => {
                    let _ = ws.close(None).await;
                    return;
                }
                msg = ws.next() => {
                    match msg {
                        Some(Ok(WsMessage::Text(text))) => {
                            if let Ok(SyncWsEvent::SyncChanged { origin_device_id, .. }) =
                                serde_json::from_str::<SyncWsEvent>(&text)
                            {
                                if origin_device_id != device_id {
                                    wake.notify_one();
                                }
                            }
                        }
                        Some(Ok(WsMessage::Ping(payload))) => {
                            if ws.send(WsMessage::Pong(payload)).await.is_err() {
                                break;
                            }
                        }
                        Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => {
                            break;
                        }
                        Some(Ok(_)) => {}
                    }
                }
            }
        }

        let delay = Duration::from_millis(backoff_delay_ms(attempt) as u64);
        attempt = attempt.saturating_add(1);
        if wait_for_cancel_sleep(&mut cancel_rx, delay).await {
            return;
        }
    }
}

fn seed_missing_cloud_settings(
    db: &Database,
    account_scope: &str,
    cloud: &[UpsertSettingResponse],
) -> Result<(), SyncClientError> {
    let meta = db
        .get_or_create_sync_meta(account_scope)
        .map_err(SyncClientError::Server)?;
    for key in orca_sync_protocol::SETTINGS_ALLOWLIST {
        if cloud.iter().any(|setting| setting.key == key) {
            continue;
        }
        let local = db
            .get_sync_kv("local", key)
            .map_err(SyncClientError::Server)?;
        let Some(local) = local else {
            continue;
        };
        let value = if key == AI_CONFIG_KEY {
            match sanitize_ai_config_for_sync(&local.value_json) {
                Ok(value) => value,
                Err(_) => continue,
            }
        } else {
            local.value_json
        };
        if validate_setting_payload(key, &value).is_err() {
            continue;
        }
        // A seed must lose to any cloud edit made after the bootstrap snapshot.
        let payload = serde_json::json!({
            "key": key, "valueJson": value, "updatedAtMs": 0, "originDeviceId": meta.device_id,
        })
        .to_string();
        db.with_conn(|conn| {
            let tx = conn.transaction().map_err(|e| format!("failed to start settings seed: {e}"))?;
            let inserted = tx.execute(
                "INSERT OR IGNORE INTO sync_kv_state (account_scope, key, value_json, updated_at_ms)
                 VALUES (?1, ?2, ?3, 0)",
                params![account_scope, key, value],
            ).map_err(|e| format!("failed to seed setting: {e}"))?;
            if inserted != 0 {
                tx.execute(
                    "INSERT INTO sync_outbox (account_scope, entity_type, entity_id, op, payload_json, created_at_ms)
                     VALUES (?1, 'setting', ?2, 'upsert', ?3, ?4)",
                    params![account_scope, key, payload, now_ms()],
                ).map_err(|e| format!("failed to queue settings seed: {e}"))?;
            }
            tx.commit().map_err(|e| format!("failed to commit settings seed: {e}"))
        }).map_err(SyncClientError::Server)?;
    }
    Ok(())
}

async fn run_bootstrap(
    inner: &Arc<SyncInner>,
    epoch: u64,
    account_scope: &str,
    client: &SyncHttpClient,
) -> Result<(), SyncClientError> {
    let vault_epoch = {
        let st = inner.lock_state();
        if st.session_epoch != epoch {
            return Ok(());
        }
        st.vault_epoch
    };

    let resp = client.bootstrap(Some(BOOTSTRAP_MESSAGE_LIMIT)).await?;
    let vault_version = resp
        .vault
        .as_ref()
        .map(|v| v.vault_version as i64)
        .unwrap_or(0);
    let had_threads_or_msgs = !resp.ai_threads.is_empty() || !resp.ai_messages.is_empty();
    let mut applied_keys = Vec::new();
    let committed = {
        let _commit = inner.lock_commit();
        let mut st = inner.lock_state();
        if st.session_epoch != epoch {
            return Ok(());
        }

        let first_bootstrap = inner
            .db
            .get_or_create_sync_meta(account_scope)
            .map_err(SyncClientError::Server)?
            .server_user_id
            .is_none();
        let can_seed_from_local = first_bootstrap
            && !inner
                .db
                .has_other_account_state(account_scope)
                .map_err(SyncClientError::Server)?
            && !inner
                .db
                .has_synced_account_state(account_scope)
                .map_err(SyncClientError::Server)?;
        for setting in &resp.settings {
            if validate_setting_payload(&setting.key, &setting.value_json).is_err() {
                continue;
            }
            // Cloud wins on initial bootstrap.
            let kv = StoredSyncKv {
                account_scope: account_scope.to_string(),
                key: setting.key.clone(),
                value_json: setting.value_json.clone(),
                updated_at_ms: setting.updated_at_ms,
                server_version: setting.version as i64,
                server_seq: setting.server_seq as i64,
            };
            inner
                .db
                .upsert_sync_kv(&kv)
                .map_err(SyncClientError::Server)?;
            applied_keys.push(setting.key.clone());
        }

        if can_seed_from_local {
            seed_missing_cloud_settings(&inner.db, account_scope, &resp.settings)?;
        }
        if first_bootstrap {
            applied_keys = orca_sync_protocol::SETTINGS_ALLOWLIST
                .iter()
                .map(|key| (*key).to_owned())
                .collect();
        }
        for t in &resp.ai_threads {
            inner
                .db
                .upsert_ai_thread(&thread_dto_to_stored(account_scope, t))
                .map_err(SyncClientError::Server)?;
        }
        for m in &resp.ai_messages {
            inner
                .db
                .upsert_ai_message(&message_dto_to_stored(account_scope, m))
                .map_err(SyncClientError::Server)?;
        }

        inner
            .db
            .apply_account_settings_projection(account_scope)
            .map_err(SyncClientError::Server)?;

        if let Err(err) = inner.db.set_sync_bootstrap_meta(
            account_scope,
            &resp.user_id,
            resp.latest_seq as i64,
            now_ms(),
            vault_version,
        ) {
            return Err(SyncClientError::Server(err));
        }

        if let Some(active) = st.active.as_mut() {
            active.server_user_id = Some(resp.user_id.clone());
        }
        true
    };

    if !committed {
        return Ok(());
    }

    inner.reconcile_remote_vault(account_scope, epoch, vault_epoch, &resp.user_id, resp.vault);

    if !applied_keys.is_empty() {
        inner
            .events
            .emit(CoreEvent::SyncSettingsApplied { keys: applied_keys });
    }
    if had_threads_or_msgs {
        inner.events.emit(CoreEvent::AiThreadsUpdated);
    }
    Ok(())
}

async fn run_delta_pull(
    inner: &Arc<SyncInner>,
    epoch: u64,
    account_scope: &str,
    client: &SyncHttpClient,
    local_device_id: &str,
) -> Result<(), SyncClientError> {
    let mut meta = inner
        .db
        .get_or_create_sync_meta(account_scope)
        .map_err(SyncClientError::Server)?;
    let Some(server_user_id) = meta.server_user_id.clone() else {
        return run_bootstrap(inner, epoch, account_scope, client).await;
    };

    let mut reconcile_vault_epoch = {
        let st = inner.lock_state();
        if st.session_epoch != epoch {
            return Ok(());
        }
        st.vault_epoch
    };

    let mut since_seq = meta.last_seq.max(0) as u64;
    let mut any_settings_written = false;
    let mut remote_setting_keys: Vec<String> = Vec::new();
    let mut remote_threads_changed = false;

    for _ in 0..MAX_CHANGES_PAGES_PER_CYCLE {
        let resp = match client.get_changes(since_seq, CHANGES_PAGE_LIMIT).await {
            Ok(r) => r,
            Err(SyncClientError::ResyncRequired { .. }) => {
                return run_bootstrap(inner, epoch, account_scope, client).await;
            }
            Err(err) => return Err(err),
        };
        if inner.lock_state().session_epoch != epoch {
            return Ok(());
        }

        let mut max_seq = since_seq;
        for item in resp.changes {
            let seq = item.seq;
            let is_remote = item.origin_device_id != local_device_id;
            apply_change_item(
                inner,
                epoch,
                &mut reconcile_vault_epoch,
                account_scope,
                &server_user_id,
                item,
                &mut meta,
                is_remote,
                &mut any_settings_written,
                &mut remote_setting_keys,
                &mut remote_threads_changed,
            )
            .map_err(SyncClientError::Server)?;
            max_seq = max_seq.max(seq);
        }

        if !resp.has_more {
            since_seq = resp.latest_seq.max(max_seq);
            break;
        }
        if max_seq <= since_seq {
            break;
        }
        since_seq = max_seq;
    }

    let committed = {
        let _commit = inner.lock_commit();
        let st = inner.lock_state();
        if st.session_epoch != epoch {
            return Ok(());
        }
        if any_settings_written {
            inner
                .db
                .apply_account_settings_projection(account_scope)
                .map_err(SyncClientError::Server)?;
        }
        if let Err(err) = inner
            .db
            .set_sync_cursor_meta(account_scope, since_seq as i64, now_ms())
        {
            return Err(SyncClientError::Server(err));
        }
        true
    };

    if committed {
        if !remote_setting_keys.is_empty() {
            remote_setting_keys.sort();
            remote_setting_keys.dedup();
            inner.events.emit(CoreEvent::SyncSettingsApplied {
                keys: remote_setting_keys,
            });
        }
        if remote_threads_changed {
            inner.events.emit(CoreEvent::AiThreadsUpdated);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn apply_change_item(
    inner: &Arc<SyncInner>,
    epoch: u64,
    reconcile_vault_epoch: &mut u64,
    account_scope: &str,
    server_user_id: &str,
    item: SyncChangeItem,
    meta: &mut SyncMeta,
    is_remote: bool,
    any_settings_written: &mut bool,
    remote_setting_keys: &mut Vec<String>,
    remote_threads_changed: &mut bool,
) -> Result<(), String> {
    match (item.entity_type, item.op, item.data) {
        (SyncEntityType::Vault, SyncOp::Delete, _) => {
            meta.vault_version = 0;
            if let Some(next_ve) = inner.reconcile_remote_vault(
                account_scope,
                epoch,
                *reconcile_vault_epoch,
                server_user_id,
                None,
            ) {
                *reconcile_vault_epoch = next_ve;
            }
        }
        (SyncEntityType::Vault, SyncOp::Upsert, Some(val)) => {
            if let Ok(env) = serde_json::from_value::<VaultEnvelope>(val) {
                meta.vault_version = env.vault_version as i64;
                if let Some(next_ve) = inner.reconcile_remote_vault(
                    account_scope,
                    epoch,
                    *reconcile_vault_epoch,
                    server_user_id,
                    Some(env),
                ) {
                    *reconcile_vault_epoch = next_ve;
                }
            }
        }
        (SyncEntityType::Setting, _, Some(val)) => {
            if let Ok(s) = serde_json::from_value::<UpsertSettingResponse>(val) {
                if validate_setting_payload(&s.key, &s.value_json).is_ok() {
                    let should_apply = inner
                        .db
                        .get_sync_kv(account_scope, &s.key)?
                        .map(|cur| {
                            s.server_seq as i64 >= cur.server_seq
                                && s.updated_at_ms >= cur.updated_at_ms
                        })
                        .unwrap_or(true);
                    if should_apply {
                        let kv = StoredSyncKv {
                            account_scope: account_scope.to_string(),
                            key: s.key.clone(),
                            value_json: s.value_json,
                            updated_at_ms: s.updated_at_ms,
                            server_version: s.version as i64,
                            server_seq: s.server_seq as i64,
                        };
                        inner.db.upsert_sync_kv(&kv)?;
                        *any_settings_written = true;
                        if is_remote {
                            remote_setting_keys.push(s.key);
                        }
                    }
                }
            }
        }
        (SyncEntityType::AiThread, _, Some(val)) => {
            if let Ok(t) = serde_json::from_value::<AiThreadDto>(val) {
                inner
                    .db
                    .upsert_ai_thread(&thread_dto_to_stored(account_scope, &t))?;
                *remote_threads_changed |= is_remote;
            }
        }
        (SyncEntityType::AiMessage, _, Some(val)) => {
            if let Ok(m) = serde_json::from_value::<AiMessageDto>(val) {
                inner
                    .db
                    .upsert_ai_message(&message_dto_to_stored(account_scope, &m))?;
                *remote_threads_changed |= is_remote;
            }
        }
        (SyncEntityType::Media, _, Some(val)) => {
            if let Ok(m) = serde_json::from_value::<MediaChangePayload>(val) {
                let chart_meta_json = m
                    .chart_meta
                    .as_ref()
                    .and_then(|c| serde_json::to_string(c).ok());
                inner.db.with_conn(|conn| {
                    conn.execute(
                        "INSERT INTO ai_attachments (
                            account_scope, media_id, message_id, mime_type, sha256,
                            size_bytes, width, height, file_name, chart_meta_json,
                            local_path, upload_state, created_at_ms
                         ) VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, ?7, NULL, ?8, NULL, 'uploaded', ?9)
                         ON CONFLICT(account_scope, media_id) DO UPDATE SET
                            mime_type = excluded.mime_type,
                            sha256 = excluded.sha256,
                            size_bytes = excluded.size_bytes,
                            width = excluded.width,
                            height = excluded.height,
                            chart_meta_json = COALESCE(excluded.chart_meta_json, ai_attachments.chart_meta_json),
                            upload_state = 'uploaded'",
                        params![
                            account_scope,
                            m.media_id,
                            m.mime_type,
                            m.sha256,
                            m.size_bytes as i64,
                            m.width.map(i64::from),
                            m.height.map(i64::from),
                            chart_meta_json,
                            item.created_at_ms,
                        ],
                    )
                    .map_err(|e| format!("failed to apply media metadata: {e}"))?;
                    Ok(())
                })?;
                if is_remote {
                    *remote_threads_changed = true;
                }
            }
        }
        // Pointer-only superseded upsert (`data: None`): tolerate gracefully and advance seq.
        (_, _, None) => {}
    }
    Ok(())
}

async fn drain_outbox(
    inner: &Arc<SyncInner>,
    epoch: u64,
    account_scope: &str,
    client: &SyncHttpClient,
    cancel_rx: &watch::Receiver<bool>,
) -> Result<(), SyncClientError> {
    let ts = now_ms();
    let items = inner
        .db
        .list_pending_outbox(account_scope, ts, OUTBOX_BATCH_LIMIT)
        .map_err(SyncClientError::Server)?;
    if items.is_empty() {
        return Ok(());
    }

    let mut blocked_media_ids: HashSet<String> = HashSet::new();
    let mut blocked_thread_ids: HashSet<String> = HashSet::new();
    let mut first_non_fatal_err: Option<SyncClientError> = None;

    for item in items {
        if *cancel_rx.borrow() || inner.lock_state().session_epoch != epoch {
            return Ok(());
        }

        match process_outbox_item(
            inner,
            epoch,
            account_scope,
            client,
            &item,
            &mut blocked_media_ids,
            &mut blocked_thread_ids,
        )
        .await
        {
            Ok(()) => {}
            Err(OutboxOutcome::Deferred) => continue,
            Err(OutboxOutcome::Failed(err)) => {
                if err.is_offline()
                    || matches!(
                        err,
                        SyncClientError::Unauthorized(_) | SyncClientError::RateLimited { .. }
                    )
                {
                    record_outbox_failure(&inner.db, &item, &err);
                    return Err(err);
                }
                record_outbox_failure(&inner.db, &item, &err);
                if first_non_fatal_err.is_none() {
                    first_non_fatal_err = Some(err);
                }
            }
        }
    }

    if let Some(err) = first_non_fatal_err {
        return Err(err);
    }
    Ok(())
}

enum OutboxOutcome {
    Deferred,
    Failed(SyncClientError),
}

async fn process_outbox_item(
    inner: &Arc<SyncInner>,
    epoch: u64,
    account_scope: &str,
    client: &SyncHttpClient,
    item: &SyncOutboxItem,
    blocked_media_ids: &mut HashSet<String>,
    blocked_thread_ids: &mut HashSet<String>,
) -> Result<(), OutboxOutcome> {
    match item.entity_type.as_str() {
        "setting" => {
            if item.op == "delete" {
                let _ = inner.db.mark_outbox_done(item.seq);
                return Ok(());
            }
            let wrapper: SettingOutboxWrapper =
                serde_json::from_str(&item.payload_json).map_err(|_| {
                    OutboxOutcome::Failed(SyncClientError::BadRequest {
                        code: "invalid_outbox".to_string(),
                        message: "Invalid setting outbox payload".to_string(),
                    })
                })?;
            validate_setting_payload(&item.entity_id, &wrapper.value_json).map_err(|msg| {
                OutboxOutcome::Failed(SyncClientError::BadRequest {
                    code: "invalid_setting".to_string(),
                    message: msg,
                })
            })?;
            let req = UpsertSettingRequest {
                value_json: wrapper.value_json,
                updated_at_ms: wrapper
                    .updated_at_ms
                    .filter(|value| *value >= 0)
                    .unwrap_or(item.created_at_ms),
                origin_device_id: if wrapper.origin_device_id.trim().is_empty() {
                    client.device_id().to_string()
                } else {
                    wrapper.origin_device_id
                },
            };
            let resp = client
                .upsert_setting(&item.entity_id, &req)
                .await
                .map_err(OutboxOutcome::Failed)?;
            let emit_key = {
                let _commit = inner.lock_commit();
                let st = inner.lock_state();
                let has_newer =
                    has_newer_setting_outbox(&inner.db, account_scope, &item.entity_id, item.seq)
                        .unwrap_or(true);
                if st.session_epoch == epoch && !has_newer {
                    let _ = inner.db.upsert_sync_kv(&StoredSyncKv {
                        account_scope: account_scope.to_string(),
                        key: resp.key.clone(),
                        value_json: resp.value_json,
                        updated_at_ms: resp.updated_at_ms,
                        server_version: resp.version as i64,
                        server_seq: resp.server_seq as i64,
                    });
                    if !resp.applied {
                        let _ = inner.db.apply_account_settings_projection(account_scope);
                        Some(resp.key)
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(key) = emit_key {
                inner
                    .events
                    .emit(CoreEvent::SyncSettingsApplied { keys: vec![key] });
            }
            let _ = inner.db.mark_outbox_done(item.seq);
            Ok(())
        }
        "ai_thread" => {
            let req: UpsertAiThreadRequest =
                serde_json::from_str(&item.payload_json).map_err(|_| {
                    OutboxOutcome::Failed(SyncClientError::BadRequest {
                        code: "invalid_outbox".to_string(),
                        message: "Invalid ai_thread outbox payload".to_string(),
                    })
                })?;
            let resp = match client.upsert_thread(&req).await {
                Ok(r) => r,
                Err(err) => {
                    blocked_thread_ids.insert(req.id);
                    return Err(OutboxOutcome::Failed(err));
                }
            };
            let _ = inner
                .db
                .upsert_ai_thread(&thread_dto_to_stored(account_scope, &resp));
            let _ = inner.db.mark_outbox_done(item.seq);
            Ok(())
        }
        "media_upload" => {
            let payload: MediaUploadOutboxPayload = serde_json::from_str(&item.payload_json)
                .map_err(|_| {
                    blocked_media_ids.insert(item.entity_id.clone());
                    OutboxOutcome::Failed(SyncClientError::BadRequest {
                        code: "invalid_outbox".to_string(),
                        message: "Invalid media_upload outbox payload".to_string(),
                    })
                })?;
            let media_id = payload.media_id.clone();
            let bytes = match std::fs::read(&payload.local_path) {
                Ok(b) => b,
                Err(_) => {
                    blocked_media_ids.insert(media_id.clone());
                    let _ = inner.db.update_ai_attachment_upload_state(
                        account_scope,
                        &media_id,
                        "failed",
                    );
                    return Err(OutboxOutcome::Failed(SyncClientError::BadRequest {
                        code: "missing_media_file".to_string(),
                        message: "Local normalized media file is missing".to_string(),
                    }));
                }
            };
            if sha256_hex(&bytes) != payload.sha256.to_ascii_lowercase() {
                blocked_media_ids.insert(media_id.clone());
                let _ =
                    inner
                        .db
                        .update_ai_attachment_upload_state(account_scope, &media_id, "failed");
                return Err(OutboxOutcome::Failed(SyncClientError::BadRequest {
                    code: "sha256_mismatch".to_string(),
                    message: "Local media file checksum mismatch".to_string(),
                }));
            }

            let _ =
                inner
                    .db
                    .update_ai_attachment_upload_state(account_scope, &media_id, "uploading");

            let presign = match client
                .presign_upload(&PresignUploadRequest {
                    media_id: media_id.clone(),
                    mime_type: payload.mime_type,
                    size_bytes: bytes.len() as u64,
                    sha256: payload.sha256,
                    width: payload.width,
                    height: payload.height,
                    visibility: payload.visibility,
                    chart_meta: payload.chart_meta,
                })
                .await
            {
                Ok(p) => p,
                Err(err) => {
                    blocked_media_ids.insert(media_id.clone());
                    let _ = inner.db.update_ai_attachment_upload_state(
                        account_scope,
                        &media_id,
                        "failed",
                    );
                    return Err(OutboxOutcome::Failed(err));
                }
            };

            match client.upload_presigned(&presign, bytes).await {
                Ok(()) | Err(SyncClientError::MediaImmutable(_)) => {}
                Err(err) => {
                    blocked_media_ids.insert(media_id.clone());
                    let _ = inner.db.update_ai_attachment_upload_state(
                        account_scope,
                        &media_id,
                        "failed",
                    );
                    return Err(OutboxOutcome::Failed(err));
                }
            }

            if let Err(err) = client.commit_media(&media_id).await {
                blocked_media_ids.insert(media_id.clone());
                let _ =
                    inner
                        .db
                        .update_ai_attachment_upload_state(account_scope, &media_id, "failed");
                return Err(OutboxOutcome::Failed(err));
            }

            let _ =
                inner
                    .db
                    .update_ai_attachment_upload_state(account_scope, &media_id, "uploaded");
            let _ = inner.db.mark_outbox_done(item.seq);
            Ok(())
        }
        "ai_message" => {
            if item.op == "delete" {
                match client.delete_message(&item.entity_id).await {
                    Ok(_) | Err(SyncClientError::NotFound(_)) => {
                        let _ = inner.db.mark_outbox_done(item.seq);
                        return Ok(());
                    }
                    Err(err) => return Err(OutboxOutcome::Failed(err)),
                }
            }
            let req: AppendAiMessageRequest =
                serde_json::from_str(&item.payload_json).map_err(|_| {
                    OutboxOutcome::Failed(SyncClientError::BadRequest {
                        code: "invalid_outbox".to_string(),
                        message: "Invalid ai_message outbox payload".to_string(),
                    })
                })?;

            // Block dependent message until thread and ALL referenced media_upload outbox items commit.
            // Fail closed on SQLite errors so dependent messages never fire prematurely.
            if blocked_thread_ids.contains(&req.thread_id) {
                return Err(OutboxOutcome::Deferred);
            }
            match has_pending_outbox_dependency(
                &inner.db,
                account_scope,
                "ai_thread",
                &req.thread_id,
            ) {
                Ok(false) => {}
                Ok(true) | Err(_) => return Err(OutboxOutcome::Deferred),
            }
            for att in &req.attachments {
                if blocked_media_ids.contains(&att.media_id) {
                    return Err(OutboxOutcome::Deferred);
                }
                match has_pending_outbox_dependency(
                    &inner.db,
                    account_scope,
                    "media_upload",
                    &att.media_id,
                ) {
                    Ok(false) => {}
                    Ok(true) | Err(_) => return Err(OutboxOutcome::Deferred),
                }
            }

            let resp = client
                .append_message(&req)
                .await
                .map_err(OutboxOutcome::Failed)?;
            let _ = inner
                .db
                .upsert_ai_message(&message_dto_to_stored(account_scope, &resp));
            let _ = inner.db.mark_outbox_done(item.seq);
            Ok(())
        }
        "vault" => {
            let _ = inner.db.mark_outbox_done(item.seq);
            Ok(())
        }
        _ => {
            let _ = inner.db.mark_outbox_done(item.seq);
            Ok(())
        }
    }
}

fn has_pending_outbox_dependency(
    db: &Database,
    account_scope: &str,
    entity_type: &str,
    entity_id: &str,
) -> Result<bool, String> {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT 1 FROM sync_outbox
             WHERE account_scope = ?1 AND entity_type = ?2 AND entity_id = ?3
             LIMIT 1",
            params![account_scope, entity_type, entity_id],
            |_| Ok(()),
        )
        .optional()
        .map_err(|e| format!("failed to check outbox dependency: {e}"))
    })
    .map(|opt| opt.is_some())
}

fn has_newer_setting_outbox(
    db: &Database,
    account_scope: &str,
    key: &str,
    seq: i64,
) -> Result<bool, String> {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT 1 FROM sync_outbox
             WHERE account_scope = ?1 AND entity_type = 'setting' AND entity_id = ?2 AND seq > ?3
             LIMIT 1",
            params![account_scope, key, seq],
            |_| Ok(()),
        )
        .optional()
        .map_err(|e| format!("failed to check newer setting outbox item: {e}"))
    })
    .map(|opt| opt.is_some())
}

fn record_outbox_failure(db: &Database, item: &SyncOutboxItem, err: &SyncClientError) {
    let now = now_ms();
    let delay_ms = match err {
        SyncClientError::RateLimited {
            retry_after_secs, ..
        } => (*retry_after_secs as i64)
            .saturating_mul(1000)
            .clamp(1_000, 300_000),
        SyncClientError::BadRequest { .. } => POISON_RETRY_DELAY_MS,
        _ => backoff_delay_ms(item.attempts),
    };
    let next_retry = now.saturating_add(delay_ms);
    let _ = db.mark_outbox_retry(item.seq, next_retry, &err.to_string());
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MessageDepsOnly {
    thread_id: String,
    #[serde(default)]
    attachments: Vec<AttachmentIdOnly>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AttachmentIdOnly {
    media_id: String,
}

fn next_worker_sleep_duration(db: &Database, account_scope: &str) -> Duration {
    let rows: Vec<(String, String, String, i64, String)> = db
        .with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT entity_type, entity_id, op, next_retry_at_ms,
                            CASE WHEN entity_type = 'ai_message' AND op = 'upsert'
                                 THEN payload_json ELSE '' END
                     FROM sync_outbox
                     WHERE account_scope = ?1",
                )
                .map_err(|e| format!("failed to prepare next_worker_sleep_duration: {e}"))?;
            let iter = stmt
                .query_map(params![account_scope], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                })
                .map_err(|e| format!("failed to query sync_outbox retries: {e}"))?;
            let mut out = Vec::new();
            for item in iter {
                out.push(item.map_err(|e| format!("failed to read sync_outbox retry row: {e}"))?);
            }
            Ok(out)
        })
        .unwrap_or_default();

    if rows.is_empty() {
        return WORKER_IDLE_POLL;
    }

    let mut thread_retry: HashMap<&str, i64> = HashMap::new();
    let mut media_retry: HashMap<&str, i64> = HashMap::new();
    for (entity_type, entity_id, _op, next_retry_at_ms, _) in &rows {
        match entity_type.as_str() {
            "ai_thread" => {
                thread_retry
                    .entry(entity_id.as_str())
                    .and_modify(|v| *v = (*v).max(*next_retry_at_ms))
                    .or_insert(*next_retry_at_ms);
            }
            "media_upload" => {
                media_retry
                    .entry(entity_id.as_str())
                    .and_modify(|v| *v = (*v).max(*next_retry_at_ms))
                    .or_insert(*next_retry_at_ms);
            }
            _ => {}
        }
    }

    let mut min_ready: Option<i64> = None;
    for (entity_type, _entity_id, op, next_retry_at_ms, payload_json) in &rows {
        let mut effective = *next_retry_at_ms;
        if entity_type == "ai_message" && op == "upsert" {
            if let Ok(deps) = serde_json::from_str::<MessageDepsOnly>(payload_json) {
                if let Some(&t_retry) = thread_retry.get(deps.thread_id.as_str()) {
                    effective = effective.max(t_retry);
                }
                for att in &deps.attachments {
                    if let Some(&m_retry) = media_retry.get(att.media_id.as_str()) {
                        effective = effective.max(m_retry);
                    }
                }
            }
        }
        min_ready = Some(match min_ready {
            Some(cur) => cur.min(effective),
            None => effective,
        });
    }

    let Some(target_ms) = min_ready else {
        return WORKER_IDLE_POLL;
    };
    let diff = target_ms.saturating_sub(now_ms());
    if diff <= 0 {
        Duration::from_millis(50)
    } else {
        Duration::from_millis((diff as u64).clamp(50, MAX_BACKOFF_MS as u64))
    }
}

fn backoff_delay_ms(attempts: i64) -> i64 {
    let shift = attempts.clamp(0, 6) as u32;
    let base = (MIN_BACKOFF_MS.saturating_mul(1i64 << shift)).min(MAX_BACKOFF_MS);
    // Jitter in [75%, 125%] derived from OS-seeded UUIDv4 bytes.
    let rnd = (Uuid::new_v4().as_u128() & 0xFFFF) as i64;
    let factor_bp = 7500 + (rnd % 5001);
    ((base * factor_bp) / 10_000).clamp(100, MAX_BACKOFF_MS)
}

async fn wait_for_wake_or_cancel(
    wake: &Notify,
    cancel_rx: &mut watch::Receiver<bool>,
    duration: Duration,
) -> bool {
    tokio::select! {
        biased;
        _ = cancel_rx.changed() => *cancel_rx.borrow(),
        _ = wake.notified() => false,
        _ = tokio::time::sleep(duration) => false,
    }
}

async fn wait_for_cancel_sleep(cancel_rx: &mut watch::Receiver<bool>, duration: Duration) -> bool {
    tokio::select! {
        biased;
        _ = cancel_rx.changed() => *cancel_rx.borrow(),
        _ = tokio::time::sleep(duration) => false,
    }
}

fn count_pending_usize(db: &Database, account_scope: &str) -> usize {
    db.count_pending_outbox(account_scope).unwrap_or(0).max(0) as usize
}

fn thread_dto_to_stored(account_scope: &str, dto: &AiThreadDto) -> StoredAiThread {
    StoredAiThread {
        account_scope: account_scope.to_string(),
        id: dto.id.clone(),
        title: dto.title.clone(),
        symbol_hint: dto.symbol_hint.clone(),
        timeframe_hint: dto.timeframe_hint.clone(),
        archived_at_ms: dto.archived_at_ms,
        deleted_at_ms: dto.deleted_at_ms,
        created_at_ms: dto.created_at_ms,
        updated_at_ms: dto.updated_at_ms,
        server_seq: dto.server_seq as i64,
    }
}

fn message_dto_to_stored(account_scope: &str, dto: &AiMessageDto) -> StoredAiMessage {
    StoredAiMessage {
        account_scope: account_scope.to_string(),
        id: dto.id.clone(),
        thread_id: dto.thread_id.clone(),
        role: dto.role.clone(),
        content: dto.content.clone(),
        thought: dto.thought.clone(),
        calls_json: serde_json::to_string(&dto.calls).unwrap_or_else(|_| "[]".to_string()),
        attachments_json: serde_json::to_string(&dto.attachments)
            .unwrap_or_else(|_| "[]".to_string()),
        deleted_at_ms: dto.deleted_at_ms,
        created_at_ms: dto.created_at_ms,
        server_seq: dto.server_seq as i64,
    }
}

fn apply_entry_to_payload(payload: &mut VaultPayload, entry: &VaultEntry, set_active: bool) {
    if let Some(existing) = payload.entries.iter_mut().find(|e| e.id == entry.id) {
        if entry.updated_at_ms >= existing.updated_at_ms {
            *existing = entry.clone();
        }
    } else {
        payload.entries.push(entry.clone());
    }
    if set_active {
        payload.active_entry_id = Some(entry.id.clone());
        payload.active_entry_updated_at_ms = entry.updated_at_ms.max(now_ms());
    }
}

fn validate_vault_entry_fields(entry: &VaultEntry) -> Result<(), String> {
    if entry.id.trim().is_empty() {
        return Err("Vault entry ID must not be empty".to_string());
    }
    let entry_json = Zeroizing::new(
        serde_json::to_string(entry).map_err(|_| "Failed to serialize vault entry".to_string())?,
    );
    ai_credentials::validate_vault_active_entry(&entry_json)
}

fn sync_active_entry_to_keystore(
    keystore: &dyn VaultKeyStore,
    account_scope: &str,
    payload: &VaultPayload,
) -> Result<(), String> {
    let active_entry = payload
        .active_entry_id
        .as_deref()
        .and_then(|id| payload.entries.iter().find(|e| e.id == id));
    match active_entry {
        Some(entry) => {
            let entry_json = Zeroizing::new(
                serde_json::to_string(entry)
                    .map_err(|_| "Failed to serialize active vault entry".to_string())?,
            );
            keystore.save_active_entry(account_scope, &entry_json)
        }
        None => keystore.clear_active_entry(account_scope),
    }
}

fn mime_to_ext(mime: &str) -> Result<&'static str, String> {
    match mime {
        "image/webp" => Ok("webp"),
        "image/png" => Ok("png"),
        "image/jpeg" => Ok("jpg"),
        _ => Err("Unsupported media MIME type".to_string()),
    }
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

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

/// Ensures cached media path lookup helper stays unused-free for future UI integration.
#[allow(dead_code)]
pub(crate) fn media_cache_path_for(cache_dir: &Path, media_id: &str, ext: &str) -> PathBuf {
    cache_dir.join(format!("{media_id}.{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct TestKeyStore {
        deks: Mutex<HashMap<String, [u8; 32]>>,
        active: Mutex<HashMap<String, String>>,
    }

    impl VaultKeyStore for TestKeyStore {
        fn save_dek(&self, account_scope: &str, dek: &[u8; 32]) -> Result<(), String> {
            self.deks
                .lock()
                .unwrap()
                .insert(account_scope.to_string(), *dek);
            Ok(())
        }

        fn load_dek(&self, account_scope: &str) -> Result<Option<[u8; 32]>, String> {
            Ok(self.deks.lock().unwrap().get(account_scope).copied())
        }

        fn clear_dek(&self, account_scope: &str) -> Result<(), String> {
            self.deks.lock().unwrap().remove(account_scope);
            Ok(())
        }

        fn save_active_entry(&self, account_scope: &str, entry_json: &str) -> Result<(), String> {
            self.active
                .lock()
                .unwrap()
                .insert(account_scope.to_string(), entry_json.to_string());
            Ok(())
        }

        fn load_active_entry(&self, account_scope: &str) -> Result<Option<String>, String> {
            Ok(self.active.lock().unwrap().get(account_scope).cloned())
        }

        fn clear_active_entry(&self, account_scope: &str) -> Result<(), String> {
            self.active.lock().unwrap().remove(account_scope);
            Ok(())
        }

        fn clear_session(&self, account_scope: &str) -> Result<(), String> {
            self.clear_dek(account_scope)?;
            self.clear_active_entry(account_scope)
        }

        fn load_local_ai_provider(&self) -> Result<Option<String>, String> {
            Ok(None)
        }
    }

    #[test]
    fn vault_reset_rejects_stale_session_before_sending_request() {
        let dir = std::env::temp_dir().join(format!("orca-reset-session-{}", Uuid::new_v4()));
        let paths = AppPaths::from_data_dir(dir.clone());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let svc = SyncService::new_with_keystore(
            Arc::new(Database::open_isolated(&paths).unwrap()),
            &paths,
            rt.handle().clone(),
            EventSink::new_for_test(Arc::new(|| {})),
            Arc::new(TestKeyStore::default()),
        );
        let scope = "acct:fixture";
        {
            let mut st = svc.inner.lock_state();
            st.session_epoch = 2;
            st.active = Some(ActiveSession {
                epoch: 2,
                account_scope: scope.to_owned(),
                client: SyncHttpClient::new("http://127.0.0.1:1", "fixture-token", "device")
                    .unwrap(),
                fallback_base_url: "http://127.0.0.1:1".into(),
                device_id: "device".into(),
                server_user_id: None,
                cancel_tx: watch::channel(false).0,
                wake: Arc::new(Notify::new()),
                worker_handle: None,
                ws_handle: None,
            });
        }
        assert_eq!(svc.vault_session_epoch(scope), Some(2));
        for (confirmed_scope, epoch) in [(scope, Some(1)), ("acct:other", Some(2)), (scope, None)] {
            assert_eq!(
                rt.block_on(svc.reset_remote_vault_for_session(confirmed_scope, epoch)),
                Err("Account session changed before vault reset".to_string()),
            );
        }
        drop(svc);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn test_stale_vault_epoch_cannot_undo_lock_or_sign_out() {
        let dir = std::env::temp_dir().join(format!("orca-engine-epoch-{}", Uuid::new_v4()));
        let paths = AppPaths::from_data_dir(dir.clone());
        let db = Arc::new(Database::open_isolated(&paths).expect("open temp db"));
        let ks = Arc::new(TestKeyStore::default());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build runtime");
        let events = EventSink::new_for_test(Arc::new(|| {}));
        let svc = SyncService::new_with_keystore(
            Arc::clone(&db),
            &paths,
            rt.handle().clone(),
            events,
            Arc::clone(&ks) as Arc<dyn VaultKeyStore>,
        );

        let scope = "acct:deadbeef";
        let payload = VaultPayload {
            schema_version: 1,
            active_entry_id: Some("e1".into()),
            active_entry_updated_at_ms: 100,
            entries: vec![VaultEntry {
                id: "e1".into(),
                label: "Key".into(),
                base_url: "https://api.openai.com/v1".into(),
                api_key: "sk-test-epoch".into(),
                model: "gpt-4.1".into(),
                protocol: "responses".into(),
                updated_at_ms: 100,
            }],
        };
        let (env, dek, _rk) =
            create_vault_envelope("user-1", "long-passphrase-1234", &payload, 100)
                .expect("create envelope");

        // Record stale epochs BEFORE lock_vault().
        let (stale_session_epoch, stale_vault_epoch) = {
            let mut st = svc.inner.lock_state();
            st.vault_dek = Some(Zeroizing::new(*dek));
            st.vault_envelope = Some(env.clone());
            st.vault_state = VaultState::Unlocked {
                version: 1,
                entry_count: 1,
            };
            ks.save_dek(scope, &dek).unwrap();
            sync_active_entry_to_keystore(ks.as_ref(), scope, &payload).unwrap();
            (st.session_epoch, st.vault_epoch)
        };

        // Simulate user locking vault while an unlock/reconcile is in flight.
        svc.lock_vault();
        let _ = ks.clear_session(scope);
        assert_eq!(svc.vault_state(), VaultState::Locked);
        assert!(ks.load_dek(scope).unwrap().is_none());
        assert!(ks.load_active_entry(scope).unwrap().is_none());

        // Stale persist_vault_unlocked MUST reject and leave keystore empty + Locked.
        let res = svc.persist_vault_unlocked(
            scope,
            stale_session_epoch,
            stale_vault_epoch,
            Zeroizing::new(*dek),
            env.clone(),
            payload.clone(),
        );
        assert!(res.is_err());
        assert_eq!(svc.vault_state(), VaultState::Locked);
        assert!(ks.load_dek(scope).unwrap().is_none());
        assert!(ks.load_active_entry(scope).unwrap().is_none());

        // Stale reconcile_remote_vault MUST also reject and leave keystore empty + Locked.
        let reconciled = svc.inner.reconcile_remote_vault(
            scope,
            stale_session_epoch,
            stale_vault_epoch,
            "user-1",
            Some(env),
        );
        assert!(reconciled.is_none());
        assert_eq!(svc.vault_state(), VaultState::Locked);
        assert!(ks.load_dek(scope).unwrap().is_none());
        assert!(ks.load_active_entry(scope).unwrap().is_none());

        // After stop_and_sign_out, stale epochs remain rejected and state stays NotInitialized.
        svc.stop_and_sign_out(scope);
        assert_eq!(svc.vault_state(), VaultState::NotInitialized);
        assert!(svc
            .persist_vault_unlocked(
                scope,
                stale_session_epoch,
                stale_vault_epoch,
                dek,
                VaultEnvelope {
                    envelope_version: 1,
                    vault_version: 1,
                    cipher: "aes-256-gcm".into(),
                    payload_nonce_b64: String::new(),
                    payload_ciphertext_b64: String::new(),
                    passphrase_slot: orca_sync_protocol::dto::KdfSlot {
                        kdf: "pbkdf2-hmac-sha256".into(),
                        iterations: Some(600_000),
                        salt_b64: String::new(),
                        nonce_b64: String::new(),
                        wrapped_dek_b64: String::new(),
                    },
                    recovery_slot: orca_sync_protocol::dto::KdfSlot {
                        kdf: "hkdf-sha256".into(),
                        iterations: None,
                        salt_b64: String::new(),
                        nonce_b64: String::new(),
                        wrapped_dek_b64: String::new(),
                    },
                    updated_at_ms: 100,
                },
                payload,
            )
            .is_err());
        assert_eq!(svc.vault_state(), VaultState::NotInitialized);
        assert!(ks.load_dek(scope).unwrap().is_none());

        drop(svc);
        drop(rt);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_next_worker_sleep_duration_respects_blocker_backoff() {
        let dir = std::env::temp_dir().join(format!("orca-engine-sleep-{}", Uuid::new_v4()));
        let paths = AppPaths::from_data_dir(dir.clone());
        let db = Database::open_isolated(&paths).expect("open temp db");
        let scope = "acct:sleep";
        let now = now_ms();

        let media_id = Uuid::new_v4().to_string();
        let thread_id = Uuid::new_v4().to_string();
        let media_seq = db
            .enqueue_sync_outbox(scope, "media_upload", &media_id, "upsert", "{}", now)
            .unwrap();
        db.mark_outbox_retry(media_seq, now + 5_000, "temporary 503")
            .unwrap();

        let msg_payload = serde_json::json!({
            "id": Uuid::new_v4().to_string(),
            "threadId": thread_id,
            "role": "user",
            "content": "hello",
            "attachments": [{
                "mediaId": media_id,
                "mimeType": "image/webp",
                "sizeBytes": 100
            }],
            "createdAtMs": now,
            "originDeviceId": "dev-1"
        })
        .to_string();
        db.enqueue_sync_outbox(scope, "ai_message", "m1", "upsert", &msg_payload, now)
            .unwrap();

        // Dependent ai_message has next_retry_at_ms == 0, but blocker media_upload backs off ~5s.
        let dur = next_worker_sleep_duration(&db, scope);
        assert!(
            dur >= Duration::from_millis(3_000) && dur <= Duration::from_millis(5_500),
            "expected sleep near blocker backoff (~5s), got {dur:?}"
        );

        // Poisoned blocker (300s) clamps to MAX_BACKOFF_MS (30s), never 50ms busy-loop.
        db.mark_outbox_retry(media_seq, now + POISON_RETRY_DELAY_MS, "400 bad")
            .unwrap();
        let poisoned_dur = next_worker_sleep_duration(&db, scope);
        assert_eq!(poisoned_dur, Duration::from_millis(MAX_BACKOFF_MS as u64));

        // Unrelated ready item wakes immediately (50ms).
        db.enqueue_sync_outbox(
            scope,
            "setting",
            "orca_theme",
            "upsert",
            r#"{"key":"orca_theme","valueJson":"\"dark\"","updatedAtMs":10,"originDeviceId":"dev-1"}"#,
            now,
        )
        .unwrap();
        assert_eq!(
            next_worker_sleep_duration(&db, scope),
            Duration::from_millis(50)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_has_pending_outbox_dependency_fails_closed_and_detects_newer_setting() {
        let dir = std::env::temp_dir().join(format!("orca-engine-dep-{}", Uuid::new_v4()));
        let paths = AppPaths::from_data_dir(dir.clone());
        let db = Database::open_isolated(&paths).expect("open temp db");
        let scope = "acct:dep";

        let s1 = db
            .enqueue_sync_outbox(
                scope,
                "setting",
                "orca_theme",
                "upsert",
                r#"{"key":"orca_theme","valueJson":"\"dark\"","updatedAtMs":10,"originDeviceId":"d"}"#,
                10,
            )
            .unwrap();
        assert!(!has_newer_setting_outbox(&db, scope, "orca_theme", s1).unwrap());
        let _s2 = db
            .enqueue_sync_outbox(
                scope,
                "setting",
                "orca_theme",
                "upsert",
                r#"{"key":"orca_theme","valueJson":"\"light\"","updatedAtMs":20,"originDeviceId":"d"}"#,
                20,
            )
            .unwrap();
        assert!(has_newer_setting_outbox(&db, scope, "orca_theme", s1).unwrap());

        assert!(!has_pending_outbox_dependency(&db, scope, "media_upload", "missing").unwrap());
        db.enqueue_sync_outbox(scope, "media_upload", "m-pending", "upsert", "{}", 30)
            .unwrap();
        assert!(has_pending_outbox_dependency(&db, scope, "media_upload", "m-pending").unwrap());

        // Dropping sync_outbox forces a SQLite error -> must return Err (fail-closed).
        db.with_conn(|conn| {
            conn.execute("DROP TABLE sync_outbox", [])
                .map_err(|e| e.to_string())
        })
        .unwrap();
        assert!(has_pending_outbox_dependency(&db, scope, "media_upload", "m-pending").is_err());
        assert!(has_newer_setting_outbox(&db, scope, "orca_theme", s1).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
