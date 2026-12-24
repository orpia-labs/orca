use std::path::Path;
use std::sync::{Arc, Mutex};

use orca_sync_protocol::dto::{
    AiMessageDto, AiThreadDto, AppendAiMessageRequest, BootstrapResponse, ChangesResponse,
    ChartSnapshotMeta, ChatAttachmentDto, CommitMediaResponse, DeleteAiMessageResponse,
    MediaStatus, MediaVisibility, PutVaultResponse, SyncChangeItem, SyncEntityType, SyncOp,
    UpsertAiThreadRequest, UpsertSettingResponse, VaultEnvelope,
};
use orca_sync_protocol::settings::validate_setting_payload;
use orca_sync_protocol::MAX_VAULT_ENVELOPE_BYTES;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::Value;

use crate::auth::VerifiedUser;
use crate::store::{
    AppendMessageResult, BoxFuture, CommitMediaInput, CommitMediaResult, CreatePendingMediaInput,
    DeleteVaultResult, MediaAssetRecord, StoreError, SyncStore, UpsertThreadResult,
};

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS sync_users (
    user_id TEXT PRIMARY KEY,
    email TEXT,
    display_name TEXT,
    avatar_url TEXT,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS sync_seq_counters (
    user_id TEXT PRIMARY KEY REFERENCES sync_users(user_id),
    latest_seq INTEGER NOT NULL DEFAULT 0,
    min_retained_seq INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS sync_changelog (
    user_id TEXT NOT NULL REFERENCES sync_users(user_id),
    seq INTEGER NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    op TEXT NOT NULL,
    origin_device_id TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    PRIMARY KEY (user_id, seq)
);

CREATE TABLE IF NOT EXISTS user_vaults (
    user_id TEXT PRIMARY KEY REFERENCES sync_users(user_id),
    vault_version INTEGER NOT NULL,
    envelope_version INTEGER NOT NULL,
    envelope_json TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    server_seq INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS user_settings (
    user_id TEXT NOT NULL REFERENCES sync_users(user_id),
    key TEXT NOT NULL,
    value_json TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    version INTEGER NOT NULL,
    server_seq INTEGER NOT NULL,
    PRIMARY KEY (user_id, key)
);

CREATE TABLE IF NOT EXISTS ai_threads (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES sync_users(user_id),
    title TEXT NOT NULL,
    symbol_hint TEXT,
    timeframe_hint TEXT,
    archived_at_ms INTEGER,
    deleted_at_ms INTEGER,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    server_seq INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_ai_threads_user_updated ON ai_threads (user_id, updated_at_ms DESC);

CREATE TABLE IF NOT EXISTS ai_messages (
    id TEXT PRIMARY KEY,
    thread_id TEXT NOT NULL REFERENCES ai_threads(id),
    user_id TEXT NOT NULL REFERENCES sync_users(user_id),
    role TEXT NOT NULL,
    content TEXT NOT NULL,
    thought TEXT,
    calls_json TEXT NOT NULL DEFAULT '[]',
    attachments_json TEXT NOT NULL DEFAULT '[]',
    deleted_at_ms INTEGER,
    created_at_ms INTEGER NOT NULL,
    server_seq INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_ai_messages_thread_order ON ai_messages (thread_id, created_at_ms ASC, server_seq ASC);
CREATE INDEX IF NOT EXISTS idx_ai_messages_user_seq ON ai_messages (user_id, server_seq ASC);

CREATE TABLE IF NOT EXISTS media_assets (
    id TEXT PRIMARY KEY,
    owner_user_id TEXT NOT NULL REFERENCES sync_users(user_id),
    visibility TEXT NOT NULL DEFAULT 'private',
    status TEXT NOT NULL DEFAULT 'pending',
    object_key TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    width INTEGER,
    height INTEGER,
    chart_meta_json TEXT,
    created_at_ms INTEGER NOT NULL,
    committed_at_ms INTEGER
);
CREATE INDEX IF NOT EXISTS idx_media_owner_status ON media_assets (owner_user_id, status);
"#;

#[derive(Clone)]
pub struct SqliteSyncStore {
    conn: Arc<Mutex<Connection>>,
}

impl SqliteSyncStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path = path.as_ref();
        if path.as_os_str() != ":memory:" {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent).map_err(|e| {
                        StoreError::Internal(format!("Failed to create SQLite directory: {e}"))
                    })?;
                }
            }
        }
        let conn = Connection::open(path)
            .map_err(|e| StoreError::Internal(format!("Failed to open SQLite database: {e}")))?;
        Self::init_connection(conn)
    }

    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory().map_err(|e| {
            StoreError::Internal(format!("Failed to open in-memory SQLite database: {e}"))
        })?;
        Self::init_connection(conn)
    }

    fn init_connection(conn: Connection) -> Result<Self, StoreError> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA synchronous = NORMAL;",
        )
        .map_err(|e| StoreError::Internal(format!("Failed to apply SQLite PRAGMAs: {e}")))?;
        conn.execute_batch(SCHEMA_SQL)
            .map_err(|e| StoreError::Internal(format!("Failed to initialize sync schema: {e}")))?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    async fn run_blocking<T, F>(&self, op: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, StoreError> + Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let mut guard = conn.lock().unwrap_or_else(|e| e.into_inner());
            op(&mut guard)
        })
        .await
        .map_err(|e| StoreError::Internal(format!("Store worker task failed: {e}")))?
    }
}

impl SyncStore for SqliteSyncStore {
    fn ensure_user<'a>(
        &'a self,
        user: &'a VerifiedUser,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<(), StoreError>> {
        let user = user.clone();
        Box::pin(async move {
            self.run_blocking(move |conn| {
                if user.user_id.trim().is_empty() {
                    return Err(StoreError::InvalidInput(
                        "user_id must not be empty".to_string(),
                    ));
                }
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(map_db_err)?;
                tx.execute(
                    "INSERT INTO sync_users (user_id, email, display_name, avatar_url, created_at_ms, updated_at_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?5)
                     ON CONFLICT(user_id) DO UPDATE SET
                         email = COALESCE(excluded.email, sync_users.email),
                         display_name = COALESCE(excluded.display_name, sync_users.display_name),
                         avatar_url = COALESCE(excluded.avatar_url, sync_users.avatar_url),
                         updated_at_ms = excluded.updated_at_ms",
                    params![
                        user.user_id,
                        user.email,
                        user.display_name,
                        user.avatar_url,
                        now_ms
                    ],
                )
                .map_err(map_db_err)?;
                tx.execute(
                    "INSERT INTO sync_seq_counters (user_id, latest_seq, min_retained_seq)
                     VALUES (?1, 0, 0)
                     ON CONFLICT(user_id) DO NOTHING",
                    params![user.user_id],
                )
                .map_err(map_db_err)?;
                tx.commit().map_err(map_db_err)?;
                Ok(())
            })
            .await
        })
    }

    fn bootstrap<'a>(
        &'a self,
        user_id: &'a str,
    ) -> BoxFuture<'a, Result<BootstrapResponse, StoreError>> {
        let user_id = user_id.to_string();
        Box::pin(async move {
            self.run_blocking(move |conn| {
                let tx = conn.transaction().map_err(map_db_err)?;
                let response = {
                    let latest_seq = read_counters(&tx, &user_id)?.0;
                    let vault = read_vault(&tx, &user_id)?;

                    let mut settings_stmt = tx
                        .prepare(
                            "SELECT key, value_json, updated_at_ms, version, server_seq
                             FROM user_settings
                             WHERE user_id = ?1
                             ORDER BY key ASC",
                        )
                        .map_err(map_db_err)?;
                    let settings = settings_stmt
                        .query_map(params![user_id], |row| {
                            Ok(UpsertSettingResponse {
                                applied: true,
                                key: row.get(0)?,
                                value_json: row.get(1)?,
                                updated_at_ms: row.get(2)?,
                                version: i64_to_u64(row.get(3)?),
                                server_seq: i64_to_u64(row.get(4)?),
                            })
                        })
                        .map_err(map_db_err)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(map_db_err)?;

                    let mut threads_stmt = tx
                        .prepare(
                            "SELECT id, title, symbol_hint, timeframe_hint, archived_at_ms,
                                    deleted_at_ms, created_at_ms, updated_at_ms, server_seq
                             FROM ai_threads
                             WHERE user_id = ?1
                             ORDER BY updated_at_ms DESC, server_seq DESC",
                        )
                        .map_err(map_db_err)?;
                    let ai_threads = threads_stmt
                        .query_map(params![user_id], row_to_thread)
                        .map_err(map_db_err)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(map_db_err)?;

                    let mut msgs_stmt = tx
                        .prepare(
                            "SELECT id, thread_id, role, content, thought, calls_json,
                                    attachments_json, deleted_at_ms, created_at_ms, server_seq
                             FROM ai_messages
                             WHERE user_id = ?1
                             ORDER BY created_at_ms ASC, server_seq ASC",
                        )
                        .map_err(map_db_err)?;
                    let ai_messages = msgs_stmt
                        .query_map(params![user_id], row_to_message)
                        .map_err(map_db_err)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(map_db_err)?;

                    BootstrapResponse {
                        user_id,
                        latest_seq,
                        vault,
                        settings,
                        ai_threads,
                        ai_messages,
                    }
                };
                tx.commit().map_err(map_db_err)?;
                Ok(response)
            })
            .await
        })
    }

    fn get_changes<'a>(
        &'a self,
        user_id: &'a str,
        since_seq: u64,
        limit: u32,
    ) -> BoxFuture<'a, Result<ChangesResponse, StoreError>> {
        let user_id = user_id.to_string();
        Box::pin(async move {
            self.run_blocking(move |conn| {
                let tx = conn.transaction().map_err(map_db_err)?;
                let response = {
                    let (latest_seq, min_retained_seq) = read_counters(&tx, &user_id)?;
                    if since_seq < min_retained_seq {
                        return Err(StoreError::ResyncRequired {
                            min_retained_seq,
                            latest_seq,
                        });
                    }
                    let effective_limit = limit.clamp(1, 500) as usize;
                    let fetch_limit = (effective_limit + 1) as i64;
                    let since_i64 = u64_to_i64(since_seq, "since_seq")?;

                    let mut stmt = tx
                        .prepare(
                            "SELECT seq, entity_type, entity_id, op, origin_device_id, created_at_ms
                             FROM sync_changelog
                             WHERE user_id = ?1 AND seq > ?2
                             ORDER BY seq ASC
                             LIMIT ?3",
                        )
                        .map_err(map_db_err)?;
                    let raw_rows = stmt
                        .query_map(params![user_id, since_i64, fetch_limit], |row| {
                            Ok((
                                i64_to_u64(row.get(0)?),
                                row.get::<_, String>(1)?,
                                row.get::<_, String>(2)?,
                                row.get::<_, String>(3)?,
                                row.get::<_, String>(4)?,
                                row.get::<_, i64>(5)?,
                            ))
                        })
                        .map_err(map_db_err)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(map_db_err)?;

                    let has_more = raw_rows.len() > effective_limit;
                    let mut changes = Vec::with_capacity(raw_rows.len().min(effective_limit));
                    for (seq, entity_type_s, entity_id, op_s, origin_device_id, created_at_ms) in
                        raw_rows.into_iter().take(effective_limit)
                    {
                        let entity_type = parse_entity_type(&entity_type_s)?;
                        let op = parse_sync_op(&op_s)?;
                        let data = hydrate_change_data(&tx, &user_id, entity_type, &entity_id, op)?;
                        changes.push(SyncChangeItem {
                            seq,
                            entity_type,
                            entity_id,
                            op,
                            origin_device_id,
                            created_at_ms,
                            data,
                        });
                    }

                    ChangesResponse {
                        latest_seq,
                        has_more,
                        changes,
                    }
                };
                tx.commit().map_err(map_db_err)?;
                Ok(response)
            })
            .await
        })
    }

    fn get_vault<'a>(
        &'a self,
        user_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<VaultEnvelope>, StoreError>> {
        let user_id = user_id.to_string();
        Box::pin(async move { self.run_blocking(move |conn| read_vault(conn, &user_id)).await })
    }

    fn put_vault<'a>(
        &'a self,
        user_id: &'a str,
        expected_version: u64,
        envelope: VaultEnvelope,
        origin_device_id: &'a str,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<PutVaultResponse, StoreError>> {
        let user_id = user_id.to_string();
        let origin_device_id = origin_device_id.to_string();
        Box::pin(async move {
            self.run_blocking(move |conn| {
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(map_db_err)?;

                let existing: Option<(i64, String)> = tx
                    .query_row(
                        "SELECT vault_version, envelope_json FROM user_vaults WHERE user_id = ?1",
                        params![user_id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()
                    .map_err(map_db_err)?;

                let existing_version = match &existing {
                    Some((v, _)) => i64_to_u64(*v),
                    None => 0,
                };

                if expected_version != existing_version {
                    if let Some((_, current_json)) = existing {
                        let current: VaultEnvelope = serde_json::from_str(&current_json)
                            .map_err(|_| {
                                StoreError::Internal("Stored vault envelope is invalid".to_string())
                            })?;
                        return Err(StoreError::Conflict(Box::new(current)));
                    }
                    return Err(StoreError::NotFound("Vault does not exist".to_string()));
                }

                let new_version = existing_version
                    .checked_add(1)
                    .ok_or_else(|| StoreError::InvalidInput("vault_version overflow".to_string()))?;
                if envelope.vault_version != new_version {
                    return Err(StoreError::InvalidInput(format!(
                        "Envelope vaultVersion must equal expectedVersion + 1 ({new_version})"
                    )));
                }

                let envelope_json = serde_json::to_string(&envelope).map_err(|_| {
                    StoreError::InvalidInput("Failed to serialize vault envelope".to_string())
                })?;
                if envelope_json.len() > MAX_VAULT_ENVELOPE_BYTES {
                    return Err(StoreError::InvalidInput(format!(
                        "Vault envelope exceeds maximum size of {MAX_VAULT_ENVELOPE_BYTES} bytes"
                    )));
                }

                let server_seq = next_seq_and_log(
                    &tx,
                    &user_id,
                    SyncEntityType::Vault,
                    "vault",
                    SyncOp::Upsert,
                    &origin_device_id,
                    now_ms,
                )?;
                tx.execute(
                    "INSERT INTO user_vaults (
                         user_id, vault_version, envelope_version, envelope_json, updated_at_ms, server_seq
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(user_id) DO UPDATE SET
                         vault_version = excluded.vault_version,
                         envelope_version = excluded.envelope_version,
                         envelope_json = excluded.envelope_json,
                         updated_at_ms = excluded.updated_at_ms,
                         server_seq = excluded.server_seq",
                    params![
                        user_id,
                        u64_to_i64(new_version, "vault_version")?,
                        i64::from(envelope.envelope_version),
                        envelope_json,
                        envelope.updated_at_ms,
                        u64_to_i64(server_seq, "server_seq")?
                    ],
                )
                .map_err(map_db_err)?;
                tx.commit().map_err(map_db_err)?;

                Ok(PutVaultResponse {
                    vault_version: new_version,
                    server_seq,
                    envelope,
                })
            })
            .await
        })
    }

    fn delete_vault<'a>(
        &'a self,
        user_id: &'a str,
        origin_device_id: &'a str,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<DeleteVaultResult, StoreError>> {
        let user_id = user_id.to_string();
        let origin_device_id = origin_device_id.to_string();
        Box::pin(async move {
            self.run_blocking(move |conn| {
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(map_db_err)?;
                let deleted_rows = tx
                    .execute("DELETE FROM user_vaults WHERE user_id = ?1", params![user_id])
                    .map_err(map_db_err)?;
                let result = if deleted_rows > 0 {
                    let server_seq = next_seq_and_log(
                        &tx,
                        &user_id,
                        SyncEntityType::Vault,
                        "vault",
                        SyncOp::Delete,
                        &origin_device_id,
                        now_ms,
                    )?;
                    DeleteVaultResult {
                        deleted: true,
                        server_seq,
                    }
                } else {
                    let latest_seq = read_counters(&tx, &user_id)?.0;
                    DeleteVaultResult {
                        deleted: false,
                        server_seq: latest_seq,
                    }
                };
                tx.commit().map_err(map_db_err)?;
                Ok(result)
            })
            .await
        })
    }

    fn upsert_setting<'a>(
        &'a self,
        user_id: &'a str,
        key: &'a str,
        value_json: &'a str,
        updated_at_ms: i64,
        origin_device_id: &'a str,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<UpsertSettingResponse, StoreError>> {
        let user_id = user_id.to_string();
        let key = key.to_string();
        let value_json = value_json.to_string();
        let origin_device_id = origin_device_id.to_string();
        Box::pin(async move {
            self.run_blocking(move |conn| {
                validate_setting_payload(&key, &value_json).map_err(StoreError::InvalidInput)?;

                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(map_db_err)?;

                let existing: Option<(String, i64, i64, i64)> = tx
                    .query_row(
                        "SELECT value_json, updated_at_ms, version, server_seq
                         FROM user_settings
                         WHERE user_id = ?1 AND key = ?2",
                        params![user_id, key],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                    )
                    .optional()
                    .map_err(map_db_err)?;

                if let Some((ex_val, ex_ts, ex_ver, ex_seq)) = existing {
                    if ex_ts >= updated_at_ms {
                        return Ok(UpsertSettingResponse {
                            applied: false,
                            key,
                            value_json: ex_val,
                            updated_at_ms: ex_ts,
                            version: i64_to_u64(ex_ver),
                            server_seq: i64_to_u64(ex_seq),
                        });
                    }
                    let new_ver = i64_to_u64(ex_ver)
                        .checked_add(1)
                        .ok_or_else(|| StoreError::InvalidInput("setting version overflow".to_string()))?;
                    let server_seq = next_seq_and_log(
                        &tx,
                        &user_id,
                        SyncEntityType::Setting,
                        &key,
                        SyncOp::Upsert,
                        &origin_device_id,
                        now_ms,
                    )?;
                    tx.execute(
                        "UPDATE user_settings
                         SET value_json = ?1, updated_at_ms = ?2, version = ?3, server_seq = ?4
                         WHERE user_id = ?5 AND key = ?6",
                        params![
                            value_json,
                            updated_at_ms,
                            u64_to_i64(new_ver, "version")?,
                            u64_to_i64(server_seq, "server_seq")?,
                            user_id,
                            key
                        ],
                    )
                    .map_err(map_db_err)?;
                    tx.commit().map_err(map_db_err)?;
                    return Ok(UpsertSettingResponse {
                        applied: true,
                        key,
                        value_json,
                        updated_at_ms,
                        version: new_ver,
                        server_seq,
                    });
                }

                let server_seq = next_seq_and_log(
                    &tx,
                    &user_id,
                    SyncEntityType::Setting,
                    &key,
                    SyncOp::Upsert,
                    &origin_device_id,
                    now_ms,
                )?;
                tx.execute(
                    "INSERT INTO user_settings (user_id, key, value_json, updated_at_ms, version, server_seq)
                     VALUES (?1, ?2, ?3, ?4, 1, ?5)",
                    params![
                        user_id,
                        key,
                        value_json,
                        updated_at_ms,
                        u64_to_i64(server_seq, "server_seq")?
                    ],
                )
                .map_err(map_db_err)?;
                tx.commit().map_err(map_db_err)?;

                Ok(UpsertSettingResponse {
                    applied: true,
                    key,
                    value_json,
                    updated_at_ms,
                    version: 1,
                    server_seq,
                })
            })
            .await
        })
    }

    fn upsert_thread<'a>(
        &'a self,
        user_id: &'a str,
        req: &'a UpsertAiThreadRequest,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<UpsertThreadResult, StoreError>> {
        let user_id = user_id.to_string();
        let req = req.clone();
        Box::pin(async move {
            self.run_blocking(move |conn| {
                if req.id.trim().is_empty() {
                    return Err(StoreError::InvalidInput(
                        "thread id must not be empty".to_string(),
                    ));
                }
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(map_db_err)?;

                let existing: Option<(String, AiThreadDto)> = tx
                    .query_row(
                        "SELECT user_id, id, title, symbol_hint, timeframe_hint, archived_at_ms,
                                deleted_at_ms, created_at_ms, updated_at_ms, server_seq
                         FROM ai_threads
                         WHERE id = ?1",
                        params![req.id],
                        |row| {
                            let owner: String = row.get(0)?;
                            let dto = AiThreadDto {
                                id: row.get(1)?,
                                title: row.get(2)?,
                                symbol_hint: row.get(3)?,
                                timeframe_hint: row.get(4)?,
                                archived_at_ms: row.get(5)?,
                                deleted_at_ms: row.get(6)?,
                                created_at_ms: row.get(7)?,
                                updated_at_ms: row.get(8)?,
                                server_seq: i64_to_u64(row.get(9)?),
                            };
                            Ok((owner, dto))
                        },
                    )
                    .optional()
                    .map_err(map_db_err)?;

                let created_at_ms = match existing {
                    Some((owner, dto)) => {
                        if owner != user_id {
                            return Err(StoreError::Forbidden(
                                "Thread belongs to another user".to_string(),
                            ));
                        }
                        if dto.updated_at_ms >= req.updated_at_ms {
                            return Ok(UpsertThreadResult {
                                thread: dto,
                                applied: false,
                            });
                        }
                        dto.created_at_ms
                    }
                    None => req.created_at_ms,
                };

                let op = if req.deleted_at_ms.is_some() {
                    SyncOp::Delete
                } else {
                    SyncOp::Upsert
                };
                let server_seq = next_seq_and_log(
                    &tx,
                    &user_id,
                    SyncEntityType::AiThread,
                    &req.id,
                    op,
                    &req.origin_device_id,
                    now_ms,
                )?;

                tx.execute(
                    "INSERT INTO ai_threads (
                         id, user_id, title, symbol_hint, timeframe_hint, archived_at_ms,
                         deleted_at_ms, created_at_ms, updated_at_ms, server_seq
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                     ON CONFLICT(id) DO UPDATE SET
                         title = excluded.title,
                         symbol_hint = excluded.symbol_hint,
                         timeframe_hint = excluded.timeframe_hint,
                         archived_at_ms = excluded.archived_at_ms,
                         deleted_at_ms = excluded.deleted_at_ms,
                         updated_at_ms = excluded.updated_at_ms,
                         server_seq = excluded.server_seq",
                    params![
                        req.id,
                        user_id,
                        req.title,
                        req.symbol_hint,
                        req.timeframe_hint,
                        req.archived_at_ms,
                        req.deleted_at_ms,
                        created_at_ms,
                        req.updated_at_ms,
                        u64_to_i64(server_seq, "server_seq")?
                    ],
                )
                .map_err(map_db_err)?;
                tx.commit().map_err(map_db_err)?;

                Ok(UpsertThreadResult {
                    thread: AiThreadDto {
                        id: req.id,
                        title: req.title,
                        symbol_hint: req.symbol_hint,
                        timeframe_hint: req.timeframe_hint,
                        archived_at_ms: req.archived_at_ms,
                        deleted_at_ms: req.deleted_at_ms,
                        created_at_ms,
                        updated_at_ms: req.updated_at_ms,
                        server_seq,
                    },
                    applied: true,
                })
            })
            .await
        })
    }

    fn list_thread_messages<'a>(
        &'a self,
        user_id: &'a str,
        thread_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<AiMessageDto>, StoreError>> {
        let user_id = user_id.to_string();
        let thread_id = thread_id.to_string();
        Box::pin(async move {
            self.run_blocking(move |conn| {
                verify_thread_owner(conn, &user_id, &thread_id)?;
                let mut stmt = conn
                    .prepare(
                        "SELECT id, thread_id, role, content, thought, calls_json,
                                attachments_json, deleted_at_ms, created_at_ms, server_seq
                         FROM ai_messages
                         WHERE user_id = ?1 AND thread_id = ?2
                         ORDER BY created_at_ms ASC, server_seq ASC",
                    )
                    .map_err(map_db_err)?;
                let msgs = stmt
                    .query_map(params![user_id, thread_id], row_to_message)
                    .map_err(map_db_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(map_db_err)?;
                Ok(msgs)
            })
            .await
        })
    }

    fn append_message<'a>(
        &'a self,
        user_id: &'a str,
        req: &'a AppendAiMessageRequest,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<AppendMessageResult, StoreError>> {
        let user_id = user_id.to_string();
        let req = req.clone();
        Box::pin(async move {
            self.run_blocking(move |conn| {
                if req.id.trim().is_empty() || req.thread_id.trim().is_empty() {
                    return Err(StoreError::InvalidInput(
                        "message id and thread_id must not be empty".to_string(),
                    ));
                }
                if !matches!(req.role.as_str(), "user" | "assistant" | "system") {
                    return Err(StoreError::InvalidInput(
                        "message role must be user, assistant, or system".to_string(),
                    ));
                }

                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(map_db_err)?;

                verify_thread_owner(&tx, &user_id, &req.thread_id)?;

                let existing: Option<(String, AiMessageDto)> = tx
                    .query_row(
                        "SELECT user_id, id, thread_id, role, content, thought, calls_json,
                                attachments_json, deleted_at_ms, created_at_ms, server_seq
                         FROM ai_messages
                         WHERE id = ?1",
                        params![req.id],
                        |row| {
                            let owner: String = row.get(0)?;
                            let dto = row_to_message_with_offset(row, 1)?;
                            Ok((owner, dto))
                        },
                    )
                    .optional()
                    .map_err(map_db_err)?;

                if let Some((owner, dto)) = existing {
                    if owner != user_id {
                        return Err(StoreError::Forbidden(
                            "Message belongs to another user".to_string(),
                        ));
                    }
                    return Ok(AppendMessageResult {
                        message: dto,
                        inserted: false,
                    });
                }

                for att in &req.attachments {
                    let media_row: Option<(String, String)> = tx
                        .query_row(
                            "SELECT owner_user_id, status FROM media_assets WHERE id = ?1",
                            params![att.media_id],
                            |row| Ok((row.get(0)?, row.get(1)?)),
                        )
                        .optional()
                        .map_err(map_db_err)?;
                    match media_row {
                        Some((owner, status)) if owner == user_id && status == "ready" => {}
                        _ => {
                            return Err(StoreError::MediaNotReady(
                                "Referenced attachment media is not ready".to_string(),
                            ));
                        }
                    }
                }

                let calls_json = serde_json::to_string(&req.calls).map_err(|_| {
                    StoreError::InvalidInput("Failed to serialize message calls".to_string())
                })?;
                let attachments_json = serde_json::to_string(&req.attachments).map_err(|_| {
                    StoreError::InvalidInput("Failed to serialize message attachments".to_string())
                })?;

                let server_seq = next_seq_and_log(
                    &tx,
                    &user_id,
                    SyncEntityType::AiMessage,
                    &req.id,
                    SyncOp::Upsert,
                    &req.origin_device_id,
                    now_ms,
                )?;
                tx.execute(
                    "INSERT INTO ai_messages (
                         id, thread_id, user_id, role, content, thought, calls_json,
                         attachments_json, deleted_at_ms, created_at_ms, server_seq
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?10)
                     ON CONFLICT(id) DO NOTHING",
                    params![
                        req.id,
                        req.thread_id,
                        user_id,
                        req.role,
                        req.content,
                        req.thought,
                        calls_json,
                        attachments_json,
                        req.created_at_ms,
                        u64_to_i64(server_seq, "server_seq")?
                    ],
                )
                .map_err(map_db_err)?;
                tx.commit().map_err(map_db_err)?;

                Ok(AppendMessageResult {
                    message: AiMessageDto {
                        id: req.id,
                        thread_id: req.thread_id,
                        role: req.role,
                        content: req.content,
                        thought: req.thought,
                        calls: req.calls,
                        attachments: req.attachments,
                        deleted_at_ms: None,
                        created_at_ms: req.created_at_ms,
                        server_seq,
                    },
                    inserted: true,
                })
            })
            .await
        })
    }

    fn delete_message<'a>(
        &'a self,
        user_id: &'a str,
        message_id: &'a str,
        origin_device_id: &'a str,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<DeleteAiMessageResponse, StoreError>> {
        let user_id = user_id.to_string();
        let message_id = message_id.to_string();
        let origin_device_id = origin_device_id.to_string();
        Box::pin(async move {
            self.run_blocking(move |conn| {
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(map_db_err)?;
                let existing: Option<(String, Option<i64>, i64)> = tx
                    .query_row(
                        "SELECT user_id, deleted_at_ms, server_seq FROM ai_messages WHERE id = ?1",
                        params![message_id],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()
                    .map_err(map_db_err)?;

                let Some((owner, deleted_at_ms, existing_seq)) = existing else {
                    return Err(StoreError::NotFound("Message not found".to_string()));
                };
                if owner != user_id {
                    return Err(StoreError::Forbidden(
                        "Message belongs to another user".to_string(),
                    ));
                }
                if let Some(ts) = deleted_at_ms {
                    return Ok(DeleteAiMessageResponse {
                        id: message_id,
                        deleted_at_ms: ts,
                        server_seq: i64_to_u64(existing_seq),
                    });
                }

                let server_seq = next_seq_and_log(
                    &tx,
                    &user_id,
                    SyncEntityType::AiMessage,
                    &message_id,
                    SyncOp::Delete,
                    &origin_device_id,
                    now_ms,
                )?;
                tx.execute(
                    "UPDATE ai_messages SET deleted_at_ms = ?1, server_seq = ?2 WHERE id = ?3 AND user_id = ?4",
                    params![
                        now_ms,
                        u64_to_i64(server_seq, "server_seq")?,
                        message_id,
                        user_id
                    ],
                )
                .map_err(map_db_err)?;
                tx.commit().map_err(map_db_err)?;

                Ok(DeleteAiMessageResponse {
                    id: message_id,
                    deleted_at_ms: now_ms,
                    server_seq,
                })
            })
            .await
        })
    }

    fn create_pending_media<'a>(
        &'a self,
        input: &'a CreatePendingMediaInput,
    ) -> BoxFuture<'a, Result<MediaAssetRecord, StoreError>> {
        let input = input.clone();
        Box::pin(async move {
            self.run_blocking(move |conn| {
                if input.id.trim().is_empty() || input.owner_user_id.trim().is_empty() {
                    return Err(StoreError::InvalidInput(
                        "media id and owner_user_id must not be empty".to_string(),
                    ));
                }
                let sha256_lower = input.sha256.to_ascii_lowercase();
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(map_db_err)?;

                if let Some(existing) = read_media(&tx, &input.id)? {
                    if existing.owner_user_id != input.owner_user_id {
                        return Err(StoreError::Forbidden(
                            "Media belongs to another user".to_string(),
                        ));
                    }
                    if existing.sha256 == sha256_lower && existing.mime_type == input.mime_type {
                        return Ok(existing);
                    }
                    return Err(StoreError::InvalidInput(
                        "Media ID already exists with different metadata".to_string(),
                    ));
                }

                let chart_meta_json = input
                    .chart_meta
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()
                    .map_err(|_| {
                        StoreError::InvalidInput("Failed to serialize chart metadata".to_string())
                    })?;

                tx.execute(
                    "INSERT INTO media_assets (
                         id, owner_user_id, visibility, status, object_key, mime_type,
                         sha256, size_bytes, width, height, chart_meta_json, created_at_ms, committed_at_ms
                     ) VALUES (?1, ?2, ?3, 'pending', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL)",
                    params![
                        input.id,
                        input.owner_user_id,
                        input.visibility.as_str(),
                        input.object_key,
                        input.mime_type,
                        sha256_lower,
                        u64_to_i64(input.size_bytes, "size_bytes")?,
                        input.width.map(i64::from),
                        input.height.map(i64::from),
                        chart_meta_json,
                        input.created_at_ms
                    ],
                )
                .map_err(map_db_err)?;
                tx.commit().map_err(map_db_err)?;

                Ok(MediaAssetRecord {
                    id: input.id,
                    owner_user_id: input.owner_user_id,
                    visibility: input.visibility,
                    status: MediaStatus::Pending,
                    object_key: input.object_key,
                    mime_type: input.mime_type,
                    sha256: sha256_lower,
                    size_bytes: input.size_bytes,
                    width: input.width,
                    height: input.height,
                    chart_meta: input.chart_meta,
                    created_at_ms: input.created_at_ms,
                    committed_at_ms: None,
                })
            })
            .await
        })
    }

    fn get_media<'a>(
        &'a self,
        media_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<MediaAssetRecord>, StoreError>> {
        let media_id = media_id.to_string();
        Box::pin(async move { self.run_blocking(move |conn| read_media(conn, &media_id)).await })
    }

    fn commit_media_ready<'a>(
        &'a self,
        input: &'a CommitMediaInput,
    ) -> BoxFuture<'a, Result<CommitMediaResult, StoreError>> {
        let input = input.clone();
        Box::pin(async move {
            self.run_blocking(move |conn| {
                let sha256_lower = input.sha256.to_ascii_lowercase();
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(map_db_err)?;

                let Some(existing) = read_media(&tx, &input.media_id)? else {
                    return Err(StoreError::NotFound("Media not found".to_string()));
                };
                if existing.owner_user_id != input.user_id {
                    return Err(StoreError::Forbidden(
                        "Media belongs to another user".to_string(),
                    ));
                }
                if existing.sha256 != sha256_lower {
                    return Err(StoreError::InvalidInput("Media SHA-256 mismatch".to_string()));
                }

                if existing.status == MediaStatus::Ready {
                    let prev_seq: u64 = tx
                        .query_row(
                            "SELECT seq FROM sync_changelog
                             WHERE user_id = ?1 AND entity_type = 'media' AND entity_id = ?2
                             ORDER BY seq DESC
                             LIMIT 1",
                            params![input.user_id, input.media_id],
                            |row| row.get::<_, i64>(0),
                        )
                        .optional()
                        .map_err(map_db_err)?
                        .map(i64_to_u64)
                        .unwrap_or(0);
                    return Ok(CommitMediaResult {
                        response: CommitMediaResponse {
                            media_id: existing.id,
                            status: MediaStatus::Ready,
                            mime_type: existing.mime_type,
                            size_bytes: existing.size_bytes,
                            width: existing.width.unwrap_or(input.width),
                            height: existing.height.unwrap_or(input.height),
                            sha256: existing.sha256,
                            server_seq: prev_seq,
                        },
                        applied: false,
                    });
                }

                let server_seq = next_seq_and_log(
                    &tx,
                    &input.user_id,
                    SyncEntityType::Media,
                    &input.media_id,
                    SyncOp::Upsert,
                    &input.origin_device_id,
                    input.now_ms,
                )?;
                tx.execute(
                    "UPDATE media_assets
                     SET status = 'ready', width = ?1, height = ?2, size_bytes = ?3, committed_at_ms = ?4
                     WHERE id = ?5 AND owner_user_id = ?6",
                    params![
                        i64::from(input.width),
                        i64::from(input.height),
                        u64_to_i64(input.size_bytes, "size_bytes")?,
                        input.now_ms,
                        input.media_id,
                        input.user_id
                    ],
                )
                .map_err(map_db_err)?;
                tx.commit().map_err(map_db_err)?;

                Ok(CommitMediaResult {
                    response: CommitMediaResponse {
                        media_id: existing.id,
                        status: MediaStatus::Ready,
                        mime_type: existing.mime_type,
                        size_bytes: input.size_bytes,
                        width: input.width,
                        height: input.height,
                        sha256: existing.sha256,
                        server_seq,
                    },
                    applied: true,
                })
            })
            .await
        })
    }

    fn compact_changelog_for_user<'a>(
        &'a self,
        user_id: &'a str,
        retain_last: u64,
    ) -> BoxFuture<'a, Result<u64, StoreError>> {
        let user_id = user_id.to_string();
        Box::pin(async move {
            self.run_blocking(move |conn| {
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(map_db_err)?;
                let (latest_seq, min_retained_seq) = read_counters(&tx, &user_id)?;
                let new_min = latest_seq.saturating_sub(retain_last);
                if new_min > min_retained_seq {
                    tx.execute(
                        "DELETE FROM sync_changelog WHERE user_id = ?1 AND seq <= ?2",
                        params![user_id, u64_to_i64(new_min, "new_min")?],
                    )
                    .map_err(map_db_err)?;
                    tx.execute(
                        "UPDATE sync_seq_counters SET min_retained_seq = ?1 WHERE user_id = ?2",
                        params![u64_to_i64(new_min, "new_min")?, user_id],
                    )
                    .map_err(map_db_err)?;
                    tx.commit().map_err(map_db_err)?;
                    return Ok(new_min);
                }
                Ok(min_retained_seq)
            })
            .await
        })
    }
}

fn read_counters(conn: &Connection, user_id: &str) -> Result<(u64, u64), StoreError> {
    let row: Option<(i64, i64)> = conn
        .query_row(
            "SELECT latest_seq, min_retained_seq FROM sync_seq_counters WHERE user_id = ?1",
            params![user_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(map_db_err)?;
    Ok(match row {
        Some((latest, min_ret)) => (i64_to_u64(latest), i64_to_u64(min_ret)),
        None => (0, 0),
    })
}

fn next_seq_and_log(
    tx: &Transaction<'_>,
    user_id: &str,
    entity_type: SyncEntityType,
    entity_id: &str,
    op: SyncOp,
    origin_device_id: &str,
    created_at_ms: i64,
) -> Result<u64, StoreError> {
    tx.execute(
        "INSERT INTO sync_seq_counters (user_id, latest_seq, min_retained_seq)
         VALUES (?1, 0, 0)
         ON CONFLICT(user_id) DO NOTHING",
        params![user_id],
    )
    .map_err(map_db_err)?;
    tx.execute(
        "UPDATE sync_seq_counters SET latest_seq = latest_seq + 1 WHERE user_id = ?1",
        params![user_id],
    )
    .map_err(map_db_err)?;
    let seq_i64: i64 = tx
        .query_row(
            "SELECT latest_seq FROM sync_seq_counters WHERE user_id = ?1",
            params![user_id],
            |row| row.get(0),
        )
        .map_err(map_db_err)?;
    tx.execute(
        "INSERT INTO sync_changelog (
             user_id, seq, entity_type, entity_id, op, origin_device_id, created_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            user_id,
            seq_i64,
            entity_type.as_str(),
            entity_id,
            op.as_str(),
            origin_device_id,
            created_at_ms
        ],
    )
    .map_err(map_db_err)?;
    Ok(i64_to_u64(seq_i64))
}

fn read_vault(conn: &Connection, user_id: &str) -> Result<Option<VaultEnvelope>, StoreError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT envelope_json FROM user_vaults WHERE user_id = ?1",
            params![user_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_db_err)?;
    raw.map(|json| {
        serde_json::from_str(&json)
            .map_err(|_| StoreError::Internal("Stored vault envelope is invalid".to_string()))
    })
    .transpose()
}

fn read_media(conn: &Connection, media_id: &str) -> Result<Option<MediaAssetRecord>, StoreError> {
    let row = conn
        .query_row(
            "SELECT id, owner_user_id, visibility, status, object_key, mime_type,
                    sha256, size_bytes, width, height, chart_meta_json, created_at_ms, committed_at_ms
             FROM media_assets
             WHERE id = ?1",
            params![media_id],
            |row| {
                let visibility_s: String = row.get(2)?;
                let status_s: String = row.get(3)?;
                let width: Option<i64> = row.get(8)?;
                let height: Option<i64> = row.get(9)?;
                let chart_meta_json: Option<String> = row.get(10)?;
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    visibility_s,
                    status_s,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, i64>(7)?,
                    width,
                    height,
                    chart_meta_json,
                    row.get::<_, i64>(11)?,
                    row.get::<_, Option<i64>>(12)?,
                ))
            },
        )
        .optional()
        .map_err(map_db_err)?;

    let Some((
        id,
        owner_user_id,
        visibility_s,
        status_s,
        object_key,
        mime_type,
        sha256,
        size_bytes,
        width,
        height,
        chart_meta_json,
        created_at_ms,
        committed_at_ms,
    )) = row
    else {
        return Ok(None);
    };

    let visibility = match visibility_s.as_str() {
        "private" => MediaVisibility::Private,
        "community" => MediaVisibility::Community,
        _ => return Err(StoreError::Internal("Invalid stored media visibility".to_string())),
    };
    let status = match status_s.as_str() {
        "pending" => MediaStatus::Pending,
        "ready" => MediaStatus::Ready,
        _ => return Err(StoreError::Internal("Invalid stored media status".to_string())),
    };
    let chart_meta: Option<ChartSnapshotMeta> = chart_meta_json
        .map(|s| serde_json::from_str(&s))
        .transpose()
        .map_err(|_| StoreError::Internal("Invalid stored chart_meta_json".to_string()))?;

    Ok(Some(MediaAssetRecord {
        id,
        owner_user_id,
        visibility,
        status,
        object_key,
        mime_type,
        sha256,
        size_bytes: i64_to_u64(size_bytes),
        width: width.and_then(|v| u32::try_from(v).ok()),
        height: height.and_then(|v| u32::try_from(v).ok()),
        chart_meta,
        created_at_ms,
        committed_at_ms,
    }))
}

fn verify_thread_owner(conn: &Connection, user_id: &str, thread_id: &str) -> Result<(), StoreError> {
    let owner: Option<String> = conn
        .query_row(
            "SELECT user_id FROM ai_threads WHERE id = ?1",
            params![thread_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_db_err)?;
    match owner {
        None => Err(StoreError::NotFound("Thread not found".to_string())),
        Some(o) if o != user_id => Err(StoreError::Forbidden(
            "Thread belongs to another user".to_string(),
        )),
        Some(_) => Ok(()),
    }
}

fn hydrate_change_data(
    conn: &Connection,
    user_id: &str,
    entity_type: SyncEntityType,
    entity_id: &str,
    op: SyncOp,
) -> Result<Option<Value>, StoreError> {
    match (entity_type, op) {
        (SyncEntityType::Vault, SyncOp::Delete) => Ok(None),
        (SyncEntityType::Vault, SyncOp::Upsert) => read_vault(conn, user_id)?
            .map(serde_json::to_value)
            .transpose()
            .map_err(|_| StoreError::Internal("Failed to serialize vault change".to_string())),
        (SyncEntityType::Setting, _) => {
            let setting: Option<UpsertSettingResponse> = conn
                .query_row(
                    "SELECT key, value_json, updated_at_ms, version, server_seq
                     FROM user_settings
                     WHERE user_id = ?1 AND key = ?2",
                    params![user_id, entity_id],
                    |row| {
                        Ok(UpsertSettingResponse {
                            applied: true,
                            key: row.get(0)?,
                            value_json: row.get(1)?,
                            updated_at_ms: row.get(2)?,
                            version: i64_to_u64(row.get(3)?),
                            server_seq: i64_to_u64(row.get(4)?),
                        })
                    },
                )
                .optional()
                .map_err(map_db_err)?;
            setting
                .map(serde_json::to_value)
                .transpose()
                .map_err(|_| StoreError::Internal("Failed to serialize setting change".to_string()))
        }
        (SyncEntityType::AiThread, _) => {
            let thread: Option<AiThreadDto> = conn
                .query_row(
                    "SELECT id, title, symbol_hint, timeframe_hint, archived_at_ms,
                            deleted_at_ms, created_at_ms, updated_at_ms, server_seq
                     FROM ai_threads
                     WHERE user_id = ?1 AND id = ?2",
                    params![user_id, entity_id],
                    row_to_thread,
                )
                .optional()
                .map_err(map_db_err)?;
            thread
                .map(serde_json::to_value)
                .transpose()
                .map_err(|_| StoreError::Internal("Failed to serialize thread change".to_string()))
        }
        (SyncEntityType::AiMessage, _) => {
            let msg: Option<AiMessageDto> = conn
                .query_row(
                    "SELECT id, thread_id, role, content, thought, calls_json,
                            attachments_json, deleted_at_ms, created_at_ms, server_seq
                     FROM ai_messages
                     WHERE user_id = ?1 AND id = ?2",
                    params![user_id, entity_id],
                    row_to_message,
                )
                .optional()
                .map_err(map_db_err)?;
            msg.map(serde_json::to_value)
                .transpose()
                .map_err(|_| StoreError::Internal("Failed to serialize message change".to_string()))
        }
        (SyncEntityType::Media, _) => {
            let media = read_media(conn, entity_id)?;
            match media {
                Some(rec) if rec.owner_user_id == user_id => Ok(Some(serde_json::json!({
                    "mediaId": rec.id,
                    "status": rec.status,
                    "mimeType": rec.mime_type,
                    "sizeBytes": rec.size_bytes,
                    "width": rec.width,
                    "height": rec.height,
                    "sha256": rec.sha256,
                    "chartMeta": rec.chart_meta,
                }))),
                _ => Ok(None),
            }
        }
    }
}

fn row_to_thread(row: &rusqlite::Row<'_>) -> rusqlite::Result<AiThreadDto> {
    Ok(AiThreadDto {
        id: row.get(0)?,
        title: row.get(1)?,
        symbol_hint: row.get(2)?,
        timeframe_hint: row.get(3)?,
        archived_at_ms: row.get(4)?,
        deleted_at_ms: row.get(5)?,
        created_at_ms: row.get(6)?,
        updated_at_ms: row.get(7)?,
        server_seq: i64_to_u64(row.get(8)?),
    })
}

fn row_to_message(row: &rusqlite::Row<'_>) -> rusqlite::Result<AiMessageDto> {
    row_to_message_with_offset(row, 0)
}

fn row_to_message_with_offset(
    row: &rusqlite::Row<'_>,
    offset: usize,
) -> rusqlite::Result<AiMessageDto> {
    let calls_json: String = row.get(offset + 5)?;
    let attachments_json: String = row.get(offset + 6)?;
    let calls: Vec<Value> = serde_json::from_str(&calls_json).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            offset + 5,
            rusqlite::types::Type::Text,
            Box::new(e),
        )
    })?;
    let attachments: Vec<ChatAttachmentDto> = serde_json::from_str(&attachments_json).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            offset + 6,
            rusqlite::types::Type::Text,
            Box::new(e),
        )
    })?;
    Ok(AiMessageDto {
        id: row.get(offset)?,
        thread_id: row.get(offset + 1)?,
        role: row.get(offset + 2)?,
        content: row.get(offset + 3)?,
        thought: row.get(offset + 4)?,
        calls,
        attachments,
        deleted_at_ms: row.get(offset + 7)?,
        created_at_ms: row.get(offset + 8)?,
        server_seq: i64_to_u64(row.get(offset + 9)?),
    })
}

fn parse_entity_type(s: &str) -> Result<SyncEntityType, StoreError> {
    match s {
        "vault" => Ok(SyncEntityType::Vault),
        "setting" => Ok(SyncEntityType::Setting),
        "ai_thread" => Ok(SyncEntityType::AiThread),
        "ai_message" => Ok(SyncEntityType::AiMessage),
        "media" => Ok(SyncEntityType::Media),
        _ => Err(StoreError::Internal(
            "Invalid stored changelog entity_type".to_string(),
        )),
    }
}

fn parse_sync_op(s: &str) -> Result<SyncOp, StoreError> {
    match s {
        "upsert" => Ok(SyncOp::Upsert),
        "delete" => Ok(SyncOp::Delete),
        _ => Err(StoreError::Internal(
            "Invalid stored changelog op".to_string(),
        )),
    }
}

fn i64_to_u64(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

fn u64_to_i64(v: u64, name: &str) -> Result<i64, StoreError> {
    i64::try_from(v).map_err(|_| StoreError::InvalidInput(format!("{name} out of range")))
}

fn map_db_err(err: rusqlite::Error) -> StoreError {
    StoreError::Internal(format!("Database error: {err}"))
}
