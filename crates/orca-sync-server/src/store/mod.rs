pub mod sqlite;

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use orca_sync_protocol::dto::{
    AiMessageDto, AiThreadDto, AppendAiMessageRequest, BootstrapResponse, ChangesResponse,
    ChartSnapshotMeta, CommitMediaResponse, DeleteAiMessageResponse, MediaStatus, MediaVisibility,
    PutVaultResponse, UpsertAiThreadRequest, UpsertSettingResponse, VaultEnvelope,
};

use crate::auth::VerifiedUser;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq)]
pub enum StoreError {
    Conflict(Box<VaultEnvelope>),
    ResyncRequired {
        min_retained_seq: u64,
        latest_seq: u64,
    },
    MediaNotReady(String),
    NotFound(String),
    Forbidden(String),
    InvalidInput(String),
    Internal(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflict(_) => f.write_str("Vault version conflict"),
            Self::ResyncRequired {
                min_retained_seq,
                latest_seq,
            } => write!(
                f,
                "Changelog compacted (min_retained_seq={min_retained_seq}, latest_seq={latest_seq}); bootstrap required"
            ),
            Self::MediaNotReady(msg) => f.write_str(msg),
            Self::NotFound(msg) => f.write_str(msg),
            Self::Forbidden(msg) => f.write_str(msg),
            Self::InvalidInput(msg) => f.write_str(msg),
            Self::Internal(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for StoreError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteVaultResult {
    pub deleted: bool,
    pub server_seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertThreadResult {
    pub thread: AiThreadDto,
    pub applied: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppendMessageResult {
    pub message: AiMessageDto,
    pub inserted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaAssetRecord {
    pub id: String,
    pub owner_user_id: String,
    pub visibility: MediaVisibility,
    pub status: MediaStatus,
    pub object_key: String,
    pub mime_type: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub chart_meta: Option<ChartSnapshotMeta>,
    pub created_at_ms: i64,
    pub committed_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatePendingMediaInput {
    pub id: String,
    pub owner_user_id: String,
    pub visibility: MediaVisibility,
    pub object_key: String,
    pub mime_type: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub chart_meta: Option<ChartSnapshotMeta>,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitMediaInput {
    pub media_id: String,
    pub user_id: String,
    pub width: u32,
    pub height: u32,
    pub size_bytes: u64,
    pub sha256: String,
    pub origin_device_id: String,
    pub now_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitMediaResult {
    pub response: CommitMediaResponse,
    pub applied: bool,
}

pub trait SyncStore: Send + Sync {
    fn ensure_user<'a>(
        &'a self,
        user: &'a VerifiedUser,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<(), StoreError>>;

    fn bootstrap<'a>(&'a self, user_id: &'a str) -> BoxFuture<'a, Result<BootstrapResponse, StoreError>>;

    fn get_changes<'a>(
        &'a self,
        user_id: &'a str,
        since_seq: u64,
        limit: u32,
    ) -> BoxFuture<'a, Result<ChangesResponse, StoreError>>;

    fn get_vault<'a>(
        &'a self,
        user_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<VaultEnvelope>, StoreError>>;

    fn put_vault<'a>(
        &'a self,
        user_id: &'a str,
        expected_version: u64,
        envelope: VaultEnvelope,
        origin_device_id: &'a str,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<PutVaultResponse, StoreError>>;

    fn delete_vault<'a>(
        &'a self,
        user_id: &'a str,
        origin_device_id: &'a str,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<DeleteVaultResult, StoreError>>;

    fn upsert_setting<'a>(
        &'a self,
        user_id: &'a str,
        key: &'a str,
        value_json: &'a str,
        updated_at_ms: i64,
        origin_device_id: &'a str,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<UpsertSettingResponse, StoreError>>;

    fn upsert_thread<'a>(
        &'a self,
        user_id: &'a str,
        req: &'a UpsertAiThreadRequest,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<UpsertThreadResult, StoreError>>;

    fn list_thread_messages<'a>(
        &'a self,
        user_id: &'a str,
        thread_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<AiMessageDto>, StoreError>>;

    fn append_message<'a>(
        &'a self,
        user_id: &'a str,
        req: &'a AppendAiMessageRequest,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<AppendMessageResult, StoreError>>;

    fn delete_message<'a>(
        &'a self,
        user_id: &'a str,
        message_id: &'a str,
        origin_device_id: &'a str,
        now_ms: i64,
    ) -> BoxFuture<'a, Result<DeleteAiMessageResponse, StoreError>>;

    fn create_pending_media<'a>(
        &'a self,
        input: &'a CreatePendingMediaInput,
    ) -> BoxFuture<'a, Result<MediaAssetRecord, StoreError>>;

    fn get_media<'a>(
        &'a self,
        media_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<MediaAssetRecord>, StoreError>>;

    fn commit_media_ready<'a>(
        &'a self,
        input: &'a CommitMediaInput,
    ) -> BoxFuture<'a, Result<CommitMediaResult, StoreError>>;

    fn compact_changelog_for_user<'a>(
        &'a self,
        user_id: &'a str,
        retain_last: u64,
    ) -> BoxFuture<'a, Result<u64, StoreError>>;
}
