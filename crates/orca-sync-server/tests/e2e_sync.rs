use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use orca_sync_protocol::dto::{
    AiMessageDto, AiThreadDto, AppendAiMessageRequest, BootstrapResponse, ChangesResponse,
    ChatAttachmentDto, CommitMediaResponse, DeleteAiMessageResponse, HealthResponse, KdfSlot,
    MediaMetadataResponse, MediaStatus, MediaVisibility, PresignUploadRequest,
    PresignUploadResponse, PutVaultRequest, PutVaultResponse, SyncEntityType, SyncWsEvent,
    UpsertAiThreadRequest, UpsertSettingRequest, UpsertSettingResponse, VaultEnvelope,
    VaultStatusResponse,
};
use orca_sync_protocol::{MAX_MEDIA_BYTES, MAX_SETTINGS_BYTES, PROTOCOL_VERSION};
use orca_sync_server::auth::VerifiedUser;
use orca_sync_server::broker::memory::MemorySyncBroker;
use orca_sync_server::broker::SyncBroker;
use orca_sync_server::config::{
    AuthMode, ServerConfig, DEFAULT_MAX_CHANGELOG_ROWS, DEFAULT_RATE_LIMIT_GENERAL_PER_MIN,
    DEFAULT_RATE_LIMIT_MEDIA_PER_MIN, DEFAULT_RATE_LIMIT_VAULT_PER_MIN,
};
use orca_sync_server::media::local::LocalMediaStore;
use orca_sync_server::media::{BoxFuture, MediaStore, MediaStoreError, MediaUrlOp, SignedUrl};
use orca_sync_server::routes::ws::WsConfig;
use orca_sync_server::{
    build_app_state, spawn_test_server, spawn_test_server_with_state, AppState,
};
use reqwest::header::{CACHE_CONTROL, CONTENT_TYPE, RETRY_AFTER, X_CONTENT_TYPE_OPTIONS};
use reqwest::{Client, StatusCode};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::{oneshot, Notify};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use uuid::Uuid;
use zeroize::Zeroizing;

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn test_config(dir: &std::path::Path) -> ServerConfig {
    let mut tokens = BTreeMap::new();
    tokens.insert(
        "tok-user-1".to_string(),
        VerifiedUser {
            user_id: "user-1".to_string(),
            email: Some("one@orca.dev".to_string()),
            display_name: Some("User One".to_string()),
            avatar_url: None,
        },
    );
    tokens.insert(
        "tok-user-2".to_string(),
        VerifiedUser {
            user_id: "user-2".to_string(),
            email: Some("two@orca.dev".to_string()),
            display_name: Some("User Two".to_string()),
            avatar_url: None,
        },
    );

    ServerConfig {
        bind_addr: "127.0.0.1:0".to_string(),
        sqlite_path: dir.join("sync.db"),
        media_dir: dir.join("media"),
        media_signing_secret: Zeroizing::new("test-media-signing-secret-0123456789".to_string()),
        auth_mode: AuthMode::StaticDevTokens { tokens },
        allow_dev_tokens: true,
        max_changelog_rows: DEFAULT_MAX_CHANGELOG_ROWS,
        rate_limit_vault_per_min: DEFAULT_RATE_LIMIT_VAULT_PER_MIN,
        rate_limit_media_per_min: DEFAULT_RATE_LIMIT_MEDIA_PER_MIN,
        rate_limit_general_per_min: DEFAULT_RATE_LIMIT_GENERAL_PER_MIN,
    }
}

fn sample_envelope(vault_version: u64, updated_at_ms: i64, marker: &str) -> VaultEnvelope {
    VaultEnvelope {
        envelope_version: 1,
        vault_version,
        cipher: "aes-256-gcm".to_string(),
        payload_nonce_b64: "AAAAAAAAAAAAAAAA".to_string(),
        payload_ciphertext_b64: format!("cipher-{marker}"),
        passphrase_slot: KdfSlot {
            kdf: "pbkdf2-hmac-sha256".to_string(),
            iterations: Some(600_000),
            salt_b64: "BBBBBBBBBBBBBBBBBBBBBA".to_string(),
            nonce_b64: "CCCCCCCCCCCCCCCC".to_string(),
            wrapped_dek_b64: "DDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD"
                .to_string(),
        },
        recovery_slot: KdfSlot {
            kdf: "hkdf-sha256".to_string(),
            iterations: None,
            salt_b64: "EEEEEEEEEEEEEEEEEEEEEA".to_string(),
            nonce_b64: "FFFFFFFFFFFFFFFF".to_string(),
            wrapped_dek_b64: "GGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGG"
                .to_string(),
        },
        updated_at_ms,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn png_chunk(chunk_type: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + data.len());
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    // Test CRC placeholder (server checks container structure & metadata chunk types).
    out.extend_from_slice(&0u32.to_be_bytes());
    out
}

fn build_png(width: u32, height: u32, extra_chunk: Option<(&[u8; 4], &[u8])>) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
    bytes.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
    if let Some((ct, data)) = extra_chunk {
        bytes.extend_from_slice(&png_chunk(ct, data));
    }
    bytes.extend_from_slice(&png_chunk(b"IDAT", &[0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01]));
    bytes.extend_from_slice(&png_chunk(b"IEND", &[]));
    bytes
}

fn build_jpeg(width: u16, height: u16, include_app1_exif: bool) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xD8];
    if include_app1_exif {
        let exif = b"Exif\0\0MM\0*\0\0\0\x08";
        let len = (2 + exif.len()) as u16;
        bytes.extend_from_slice(&[0xFF, 0xE1]);
        bytes.extend_from_slice(&len.to_be_bytes());
        bytes.extend_from_slice(exif);
    }
    // SOF0 baseline DCT: len=11, precision=8, height, width, 1 component (id=1, samp=0x11, q=0)
    bytes.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08]);
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&[0x01, 0x01, 0x11, 0x00]);
    // Minimal SOS + EOI
    bytes.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00]);
    bytes.extend_from_slice(&[0x00, 0xFF, 0xD9]);
    bytes
}

fn webp_chunk(fourcc: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + data.len() + (data.len() & 1));
    out.extend_from_slice(fourcc);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() & 1 == 1 {
        out.push(0);
    }
    out
}

fn build_webp_lossless(width: u32, height: u32, extra_chunk: Option<(&[u8; 4], &[u8])>) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(b"WEBP");
    let w = (width - 1) & 0x3FFF;
    let h = (height - 1) & 0x3FFF;
    let bits = w | (h << 14);
    let mut vp8l = Vec::with_capacity(5);
    vp8l.push(0x2F);
    vp8l.extend_from_slice(&bits.to_le_bytes());
    body.extend_from_slice(&webp_chunk(b"VP8L", &vp8l));
    if let Some((fourcc, data)) = extra_chunk {
        body.extend_from_slice(&webp_chunk(fourcc, data));
    }
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn abs_url(base_url: &str, path_or_url: &str) -> String {
    if path_or_url.starts_with('/') {
        format!("{base_url}{path_or_url}")
    } else {
        path_or_url.to_string()
    }
}

async fn recv_ws_event<S>(ws: &mut S) -> SyncWsEvent
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match ws.next().await {
                Some(Ok(WsMessage::Text(text))) => {
                    return serde_json::from_str::<SyncWsEvent>(&text)
                        .expect("WS frame must be valid SyncWsEvent JSON");
                }
                Some(Ok(WsMessage::Ping(_))) | Some(Ok(WsMessage::Pong(_))) => continue,
                other => panic!("unexpected WS message: {other:?}"),
            }
        }
    })
    .await
    .expect("timed out waiting for WS SyncWsEvent")
}

#[tokio::test]
async fn test_two_device_vault_settings_ai_delta_and_ws() {
    let temp = TempDirGuard::new("orca-e2e-sync");
    let cfg = test_config(temp.path());
    let server = spawn_test_server(cfg).await.expect("spawn test server");
    let base = server.base_url.clone();
    let client = Client::new();

    // 1. Health check.
    let health: HealthResponse = client
        .get(format!("{base}/healthz"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health.status, "ok");
    assert_eq!(health.store, "sqlite");
    assert_eq!(health.media, "local");
    assert_eq!(health.broker, "memory");
    assert_eq!(health.protocol_version, PROTOCOL_VERSION);

    // Confirm file-backed SQLite database exists on disk (not in-memory).
    assert!(temp.path().join("sync.db").exists());

    // Unauthenticated WS upgrade is rejected with 401.
    let unauth_ws = connect_async(server.ws_url()).await;
    assert!(unauth_ws.is_err(), "unauthenticated WS upgrade must fail");

    // Connect Device A (Authorization header) and Device B (?ticket= query).
    let mut ws_a_req = server.ws_url().into_client_request().unwrap();
    ws_a_req.headers_mut().insert(
        "authorization",
        "Bearer tok-user-1".parse().unwrap(),
    );
    let (mut ws_a, _) = connect_async(ws_a_req).await.expect("Device A WS connects");
    let (mut ws_b, _) = connect_async(format!("{}?ticket=tok-user-1", server.ws_url()))
        .await
        .expect("Device B WS connects via ?ticket=");

    // 2. Vault create / fetch / 409 conflict / update / delete.
    let empty_vault: VaultStatusResponse = client
        .get(format!("{base}/api/v1/sync/vault"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!empty_vault.exists);
    assert!(empty_vault.vault.is_none());

    let env_v1 = sample_envelope(1, 1000, "v1");
    let put_v1_resp = client
        .put(format!("{base}/api/v1/sync/vault"))
        .bearer_auth("tok-user-1")
        .json(&PutVaultRequest {
            expected_version: 0,
            envelope: env_v1.clone(),
            origin_device_id: "device-a".to_string(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(put_v1_resp.status(), StatusCode::OK);
    let put_v1: PutVaultResponse = put_v1_resp.json().await.unwrap();
    assert_eq!(put_v1.vault_version, 1);
    assert_eq!(put_v1.server_seq, 1);

    let SyncWsEvent::SyncChanged {
        seq,
        entity_type,
        origin_device_id,
        ..
    } = recv_ws_event(&mut ws_b).await;
    assert_eq!(seq, 1);
    assert_eq!(entity_type, SyncEntityType::Vault);
    assert_eq!(origin_device_id, "device-a");
    let _ = recv_ws_event(&mut ws_a).await;

    // Device B fetches v1.
    let got_v1: VaultStatusResponse = client
        .get(format!("{base}/api/v1/sync/vault"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(got_v1.exists);
    assert_eq!(got_v1.vault.as_ref(), Some(&env_v1));

    // Device B stale PUT (expected_version = 0) gets 409 with remote v1 envelope.
    let conflict_resp = client
        .put(format!("{base}/api/v1/sync/vault"))
        .bearer_auth("tok-user-1")
        .json(&PutVaultRequest {
            expected_version: 0,
            envelope: sample_envelope(1, 1001, "stale"),
            origin_device_id: "device-b".to_string(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(conflict_resp.status(), StatusCode::CONFLICT);
    let conflict_json: Value = conflict_resp.json().await.unwrap();
    let remote_env: VaultEnvelope = serde_json::from_value(conflict_json["vault"].clone()).unwrap();
    assert_eq!(remote_env, env_v1);

    // Delete vault -> 200.
    let del_vault_resp = client
        .delete(format!("{base}/api/v1/sync/vault"))
        .bearer_auth("tok-user-1")
        .header("x-orca-device-id", "device-a")
        .send()
        .await
        .unwrap();
    assert_eq!(del_vault_resp.status(), StatusCode::OK);
    let del_vault: Value = del_vault_resp.json().await.unwrap();
    assert_eq!(del_vault["deleted"], true);
    assert_eq!(del_vault["serverSeq"], 2);
    let ev2 = recv_ws_event(&mut ws_b).await;
    assert!(matches!(ev2, SyncWsEvent::SyncChanged { seq: 2, entity_type: SyncEntityType::Vault, .. }));

    // 3. Settings LWW + secret rejection (400) + oversize value (413) + non-allowlisted (400).
    let s1: UpsertSettingResponse = client
        .put(format!("{base}/api/v1/sync/settings/orca_theme"))
        .bearer_auth("tok-user-1")
        .json(&UpsertSettingRequest {
            value_json: "\"dark\"".to_string(),
            updated_at_ms: 2000,
            origin_device_id: "device-a".to_string(),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(s1.applied);
    assert_eq!(s1.server_seq, 3);
    let _ = recv_ws_event(&mut ws_b).await;

    // Older timestamp does not overwrite.
    let s_old: UpsertSettingResponse = client
        .put(format!("{base}/api/v1/sync/settings/orca_theme"))
        .bearer_auth("tok-user-1")
        .json(&UpsertSettingRequest {
            value_json: "\"light\"".to_string(),
            updated_at_ms: 1500,
            origin_device_id: "device-b".to_string(),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!s_old.applied);
    assert_eq!(s_old.value_json, "\"dark\"");

    // Secret field rejected (400).
    let secret_resp = client
        .put(format!("{base}/api/v1/sync/settings/orca_ai_agent_config_v1"))
        .bearer_auth("tok-user-1")
        .json(&UpsertSettingRequest {
            value_json: r#"{"apiKey":"sk-never-sync"}"#.to_string(),
            updated_at_ms: 2100,
            origin_device_id: "device-a".to_string(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(secret_resp.status(), StatusCode::BAD_REQUEST);

    // Non-allowlisted key rejected (400).
    let non_allow = client
        .put(format!("{base}/api/v1/sync/settings/not_allowed_key"))
        .bearer_auth("tok-user-1")
        .json(&UpsertSettingRequest {
            value_json: "\"x\"".to_string(),
            updated_at_ms: 2100,
            origin_device_id: "device-a".to_string(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(non_allow.status(), StatusCode::BAD_REQUEST);

    // Setting value > 64 KiB rejected (413).
    let big_val = format!("\"{}\"", "a".repeat(MAX_SETTINGS_BYTES + 1));
    let big_setting = client
        .put(format!("{base}/api/v1/sync/settings/orca_watchlist_groups_v1"))
        .bearer_auth("tok-user-1")
        .json(&UpsertSettingRequest {
            value_json: big_val,
            updated_at_ms: 2100,
            origin_device_id: "device-a".to_string(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(big_setting.status(), StatusCode::PAYLOAD_TOO_LARGE);

    // 4. Thread + duplicate message idempotency + tombstone.
    let thread_id = Uuid::new_v4().to_string();
    let thread_resp = client
        .post(format!("{base}/api/v1/sync/ai/threads"))
        .bearer_auth("tok-user-1")
        .json(&UpsertAiThreadRequest {
            id: thread_id.clone(),
            title: "ETH Breakout".to_string(),
            symbol_hint: Some("ETHUSDT".to_string()),
            timeframe_hint: Some("4h".to_string()),
            archived_at_ms: None,
            deleted_at_ms: None,
            created_at_ms: 3000,
            updated_at_ms: 3000,
            origin_device_id: "device-a".to_string(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(thread_resp.status(), StatusCode::OK);
    let thread_dto: AiThreadDto = thread_resp.json().await.unwrap();
    assert_eq!(thread_dto.server_seq, 4);
    let _ = recv_ws_event(&mut ws_b).await;

    let msg_id = Uuid::new_v4().to_string();
    let msg_req = AppendAiMessageRequest {
        id: msg_id.clone(),
        thread_id: thread_id.clone(),
        role: "user".to_string(),
        content: "Breakout confirmation?".to_string(),
        thought: None,
        calls: vec![],
        attachments: vec![],
        created_at_ms: 3001,
        origin_device_id: "device-a".to_string(),
    };
    let m1_resp = client
        .post(format!("{base}/api/v1/sync/ai/messages"))
        .bearer_auth("tok-user-1")
        .json(&msg_req)
        .send()
        .await
        .unwrap();
    assert!(m1_resp.status() == StatusCode::CREATED || m1_resp.status() == StatusCode::OK);
    let m1: AiMessageDto = m1_resp.json().await.unwrap();
    assert_eq!(m1.server_seq, 5);
    let ev_msg = recv_ws_event(&mut ws_b).await;
    assert!(matches!(
        ev_msg,
        SyncWsEvent::SyncChanged {
            seq: 5,
            entity_type: SyncEntityType::AiMessage,
            ref entity_id,
            ..
        } if entity_id == &msg_id
    ));

    // Duplicate message UUID is idempotent.
    let m2: AiMessageDto = client
        .post(format!("{base}/api/v1/sync/ai/messages"))
        .bearer_auth("tok-user-1")
        .json(&msg_req)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(m2.server_seq, 5);
    assert_eq!(m2.id, msg_id);

    // List thread messages.
    let list_msgs: Value = client
        .get(format!("{base}/api/v1/sync/ai/threads/{thread_id}/messages"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list_msgs["messages"].as_array().unwrap().len(), 1);
    assert_eq!(list_msgs["hasMore"], false);

    // Delete message -> tombstone.
    let del_msg: DeleteAiMessageResponse = client
        .delete(format!("{base}/api/v1/sync/ai/messages/{msg_id}"))
        .bearer_auth("tok-user-1")
        .header("x-orca-device-id", "device-b")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(del_msg.id, msg_id);
    assert!(del_msg.deleted_at_ms > 0);
    assert_eq!(del_msg.server_seq, 6);
    let _ = recv_ws_event(&mut ws_b).await;

    // 5. Delta changes feed (superseded vault upsert at seq=1 has data: None).
    let changes: ChangesResponse = client
        .get(format!("{base}/api/v1/sync/changes?since_seq=0&limit=50"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(changes.latest_seq, 6);
    assert!(!changes.has_more);
    assert_eq!(changes.changes.len(), 6);
    assert!(changes.changes[0].data.is_none());
    assert!(changes.changes[5].data.is_some());

    // 6. Compact changelog -> 409 resync_required -> bootstrap recovery.
    let min_ret = server
        .state
        .store
        .compact_changelog_for_user("user-1", 2)
        .await
        .unwrap();
    assert!(min_ret >= 4);

    let resync_resp = client
        .get(format!("{base}/api/v1/sync/changes?since_seq=0"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap();
    assert_eq!(resync_resp.status(), StatusCode::CONFLICT);
    let resync_body: Value = resync_resp.json().await.unwrap();
    assert_eq!(resync_body["error"], "resync_required");

    let boot: BootstrapResponse = client
        .get(format!("{base}/api/v1/sync/bootstrap"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(boot.user_id, "user-1");
    assert_eq!(boot.latest_seq, 6);
    assert!(boot.vault.is_none());
    assert_eq!(boot.settings.len(), 1);
    assert_eq!(boot.ai_threads.len(), 1);
    assert_eq!(boot.ai_messages.len(), 1);
    assert!(boot.ai_messages[0].deleted_at_ms.is_some());

    server.shutdown().await;
}

#[tokio::test]
async fn test_media_commit_rejects_exif_spoofed_magic_oversize_and_idor() {
    let temp = TempDirGuard::new("orca-e2e-media");
    let cfg = test_config(temp.path());
    let server = spawn_test_server(cfg).await.expect("spawn test server");
    let base = server.base_url.clone();
    let client = Client::new();

    // Helper: presign -> PUT.
    struct UploadSpec<'a> {
        token: &'a str,
        media_id: &'a str,
        mime: &'a str,
        declared_sha: &'a str,
        bytes: &'a [u8],
        visibility: MediaVisibility,
    }
    async fn presign_and_put(
        client: &Client,
        base: &str,
        spec: UploadSpec<'_>,
    ) -> PresignUploadResponse {
        let presign_resp = client
            .post(format!("{base}/api/v1/media/presign-upload"))
            .bearer_auth(spec.token)
            .json(&PresignUploadRequest {
                media_id: spec.media_id.to_string(),
                mime_type: spec.mime.to_string(),
                size_bytes: spec.bytes.len() as u64,
                sha256: spec.declared_sha.to_string(),
                width: Some(1),
                height: Some(1),
                visibility: spec.visibility,
                chart_meta: None,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(
            presign_resp.status(),
            StatusCode::OK,
            "presign should succeed for {}",
            spec.media_id
        );
        let presign: PresignUploadResponse = presign_resp.json().await.unwrap();
        let put_resp = client
            .put(abs_url(base, &presign.upload_url))
            .header(CONTENT_TYPE, spec.mime)
            .body(spec.bytes.to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(
            put_resp.status(),
            StatusCode::OK,
            "PUT upload should succeed for {}",
            spec.media_id
        );
        presign
    }

    // 1. Valid stripped PNG upload / commit / download + headers.
    let valid_png = build_png(1, 1, None);
    let valid_png_id = Uuid::new_v4().to_string();
    let valid_png_sha = sha256_hex(&valid_png);
    presign_and_put(
        &client,
        &base,
        UploadSpec {
            token: "tok-user-1",
            media_id: &valid_png_id,
            mime: "image/png",
            declared_sha: &valid_png_sha,
            bytes: &valid_png,
            visibility: MediaVisibility::Private,
        },
    )
    .await;

    // Message referencing pending media before commit -> 409 media_not_ready.
    let thread_id = Uuid::new_v4().to_string();
    let t_resp = client
        .post(format!("{base}/api/v1/sync/ai/threads"))
        .bearer_auth("tok-user-1")
        .json(&UpsertAiThreadRequest {
            id: thread_id.clone(),
            title: "Chart".to_string(),
            symbol_hint: None,
            timeframe_hint: None,
            archived_at_ms: None,
            deleted_at_ms: None,
            created_at_ms: 1000,
            updated_at_ms: 1000,
            origin_device_id: "device-a".to_string(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(t_resp.status(), StatusCode::OK);

    let pending_msg_resp = client
        .post(format!("{base}/api/v1/sync/ai/messages"))
        .bearer_auth("tok-user-1")
        .json(&AppendAiMessageRequest {
            id: Uuid::new_v4().to_string(),
            thread_id: thread_id.clone(),
            role: "user".to_string(),
            content: "Look at chart".to_string(),
            thought: None,
            calls: vec![],
            attachments: vec![ChatAttachmentDto {
                media_id: valid_png_id.clone(),
                mime_type: "image/png".to_string(),
                width: Some(1),
                height: Some(1),
                size_bytes: valid_png.len() as u64,
                file_name: Some("chart.png".to_string()),
                chart_meta: None,
            }],
            created_at_ms: 1001,
            origin_device_id: "device-a".to_string(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(pending_msg_resp.status(), StatusCode::CONFLICT);
    let pending_err: Value = pending_msg_resp.json().await.unwrap();
    assert_eq!(pending_err["error"], "media_not_ready");

    // Cross-user IDOR on pending media (commit & get metadata) -> 403.
    let idor_commit = client
        .post(format!("{base}/api/v1/media/{valid_png_id}/commit"))
        .bearer_auth("tok-user-2")
        .send()
        .await
        .unwrap();
    assert_eq!(idor_commit.status(), StatusCode::FORBIDDEN);
    let idor_get = client
        .get(format!("{base}/api/v1/media/{valid_png_id}"))
        .bearer_auth("tok-user-2")
        .send()
        .await
        .unwrap();
    assert_eq!(idor_get.status(), StatusCode::FORBIDDEN);

    // Owner commits valid PNG -> 200.
    let commit_resp = client
        .post(format!("{base}/api/v1/media/{valid_png_id}/commit"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap();
    assert_eq!(commit_resp.status(), StatusCode::OK);
    let committed: CommitMediaResponse = commit_resp.json().await.unwrap();
    assert_eq!(committed.status, MediaStatus::Ready);
    assert_eq!(committed.width, 1);
    assert_eq!(committed.height, 1);
    assert_eq!(committed.sha256, valid_png_sha);

    // Fetch metadata & download private bytes.
    let meta: MediaMetadataResponse = client
        .get(format!("{base}/api/v1/media/{valid_png_id}"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let dl_resp = client
        .get(abs_url(&base, &meta.download_url))
        .send()
        .await
        .unwrap();
    assert_eq!(dl_resp.status(), StatusCode::OK);
    assert_eq!(
        dl_resp.headers().get(X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );
    assert_eq!(
        dl_resp.headers().get(CACHE_CONTROL).unwrap(),
        "private, max-age=3600"
    );
    assert_eq!(dl_resp.bytes().await.unwrap().as_ref(), valid_png.as_slice());

    // Tampered HMAC signature on download URL -> 403.
    let flipped = if meta.download_url.ends_with('0') {
        '1'
    } else {
        '0'
    };
    let tampered_dl = format!(
        "{}{flipped}",
        &meta.download_url[..meta.download_url.len() - 1]
    );
    let tampered_resp = client
        .get(abs_url(&base, &tampered_dl))
        .send()
        .await
        .unwrap();
    assert_eq!(tampered_resp.status(), StatusCode::FORBIDDEN);

    // 2. Spoofed JPEG bytes declared as image/webp -> 400.
    let clean_jpeg = build_jpeg(2, 2, false);
    let spoof_id = Uuid::new_v4().to_string();
    presign_and_put(
        &client,
        &base,
        UploadSpec {
            token: "tok-user-1",
            media_id: &spoof_id,
            mime: "image/webp",
            declared_sha: &sha256_hex(&clean_jpeg),
            bytes: &clean_jpeg,
            visibility: MediaVisibility::Private,
        },
    )
    .await;
    let spoof_commit = client
        .post(format!("{base}/api/v1/media/{spoof_id}/commit"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap();
    assert_eq!(spoof_commit.status(), StatusCode::BAD_REQUEST);

    // 3. PNG containing tEXt chunk -> 400 metadata_not_stripped.
    let png_text = build_png(1, 1, Some((b"tEXt", b"Comment\0secret-note")));
    let png_text_id = Uuid::new_v4().to_string();
    presign_and_put(
        &client,
        &base,
        UploadSpec {
            token: "tok-user-1",
            media_id: &png_text_id,
            mime: "image/png",
            declared_sha: &sha256_hex(&png_text),
            bytes: &png_text,
            visibility: MediaVisibility::Private,
        },
    )
    .await;
    let png_text_commit = client
        .post(format!("{base}/api/v1/media/{png_text_id}/commit"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap();
    assert_eq!(png_text_commit.status(), StatusCode::BAD_REQUEST);
    let png_text_err: Value = png_text_commit.json().await.unwrap();
    assert_eq!(png_text_err["error"], "metadata_not_stripped");

    // 4. JPEG containing APP1 EXIF -> 400 metadata_not_stripped.
    let jpeg_exif = build_jpeg(2, 2, true);
    let jpeg_exif_id = Uuid::new_v4().to_string();
    presign_and_put(
        &client,
        &base,
        UploadSpec {
            token: "tok-user-1",
            media_id: &jpeg_exif_id,
            mime: "image/jpeg",
            declared_sha: &sha256_hex(&jpeg_exif),
            bytes: &jpeg_exif,
            visibility: MediaVisibility::Private,
        },
    )
    .await;
    let jpeg_exif_commit = client
        .post(format!("{base}/api/v1/media/{jpeg_exif_id}/commit"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap();
    assert_eq!(jpeg_exif_commit.status(), StatusCode::BAD_REQUEST);
    let jpeg_exif_err: Value = jpeg_exif_commit.json().await.unwrap();
    assert_eq!(jpeg_exif_err["error"], "metadata_not_stripped");

    // 5. WebP containing EXIF chunk -> 400 metadata_not_stripped.
    let webp_exif = build_webp_lossless(2, 2, Some((b"EXIF", b"Exif\0\0data")));
    let webp_exif_id = Uuid::new_v4().to_string();
    presign_and_put(
        &client,
        &base,
        UploadSpec {
            token: "tok-user-1",
            media_id: &webp_exif_id,
            mime: "image/webp",
            declared_sha: &sha256_hex(&webp_exif),
            bytes: &webp_exif,
            visibility: MediaVisibility::Private,
        },
    )
    .await;
    let webp_exif_commit = client
        .post(format!("{base}/api/v1/media/{webp_exif_id}/commit"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap();
    assert_eq!(webp_exif_commit.status(), StatusCode::BAD_REQUEST);
    let webp_exif_err: Value = webp_exif_commit.json().await.unwrap();
    assert_eq!(webp_exif_err["error"], "metadata_not_stripped");

    // 6. WebP containing XMP chunk -> 400 metadata_not_stripped.
    let webp_xmp = build_webp_lossless(2, 2, Some((b"XMP ", b"<x:xmpmeta/>")));
    let webp_xmp_id = Uuid::new_v4().to_string();
    presign_and_put(
        &client,
        &base,
        UploadSpec {
            token: "tok-user-1",
            media_id: &webp_xmp_id,
            mime: "image/webp",
            declared_sha: &sha256_hex(&webp_xmp),
            bytes: &webp_xmp,
            visibility: MediaVisibility::Private,
        },
    )
    .await;
    let webp_xmp_commit = client
        .post(format!("{base}/api/v1/media/{webp_xmp_id}/commit"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap();
    assert_eq!(webp_xmp_commit.status(), StatusCode::BAD_REQUEST);
    let webp_xmp_err: Value = webp_xmp_commit.json().await.unwrap();
    assert_eq!(webp_xmp_err["error"], "metadata_not_stripped");

    // 7. Wrong SHA-256 -> 400.
    let wrong_sha_id = Uuid::new_v4().to_string();
    presign_and_put(
        &client,
        &base,
        UploadSpec {
            token: "tok-user-1",
            media_id: &wrong_sha_id,
            mime: "image/png",
            declared_sha: &"0".repeat(64),
            bytes: &valid_png,
            visibility: MediaVisibility::Private,
        },
    )
    .await;
    let wrong_sha_commit = client
        .post(format!("{base}/api/v1/media/{wrong_sha_id}/commit"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_sha_commit.status(), StatusCode::BAD_REQUEST);

    // 8. > 5 MiB body -> 413 on presign AND PUT.
    let oversize_presign = client
        .post(format!("{base}/api/v1/media/presign-upload"))
        .bearer_auth("tok-user-1")
        .json(&PresignUploadRequest {
            media_id: Uuid::new_v4().to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: (MAX_MEDIA_BYTES + 1) as u64,
            sha256: "a".repeat(64),
            width: Some(10),
            height: Some(10),
            visibility: MediaVisibility::Private,
            chart_meta: None,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(oversize_presign.status(), StatusCode::PAYLOAD_TOO_LARGE);

    let put_limit_id = Uuid::new_v4().to_string();
    let presign_ok: PresignUploadResponse = client
        .post(format!("{base}/api/v1/media/presign-upload"))
        .bearer_auth("tok-user-1")
        .json(&PresignUploadRequest {
            media_id: put_limit_id,
            mime_type: "image/png".to_string(),
            size_bytes: valid_png.len() as u64,
            sha256: valid_png_sha.clone(),
            width: Some(1),
            height: Some(1),
            visibility: MediaVisibility::Private,
            chart_meta: None,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let oversize_put = client
        .put(abs_url(&base, &presign_ok.upload_url))
        .header(CONTENT_TYPE, "image/png")
        .body(vec![0u8; MAX_MEDIA_BYTES + 1])
        .send()
        .await
        .unwrap();
    assert_eq!(oversize_put.status(), StatusCode::PAYLOAD_TOO_LARGE);

    // 9. Community media download serves Cache-Control: public, immutable.
    let comm_webp = build_webp_lossless(2, 2, None);
    let comm_id = Uuid::new_v4().to_string();
    presign_and_put(
        &client,
        &base,
        UploadSpec {
            token: "tok-user-1",
            media_id: &comm_id,
            mime: "image/webp",
            declared_sha: &sha256_hex(&comm_webp),
            bytes: &comm_webp,
            visibility: MediaVisibility::Community,
        },
    )
    .await;
    let comm_commit = client
        .post(format!("{base}/api/v1/media/{comm_id}/commit"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap();
    assert_eq!(comm_commit.status(), StatusCode::OK);
    let comm_meta: MediaMetadataResponse = client
        .get(format!("{base}/api/v1/media/{comm_id}"))
        .bearer_auth("tok-user-2")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let comm_dl = client
        .get(abs_url(&base, &comm_meta.download_url))
        .send()
        .await
        .unwrap();
    assert_eq!(comm_dl.status(), StatusCode::OK);
    assert_eq!(
        comm_dl.headers().get(CACHE_CONTROL).unwrap(),
        "public, immutable"
    );
    assert_eq!(
        comm_dl.headers().get(X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );

    // 10. Non-UUID media_id rejected (anti path-traversal).
    let bad_id_resp = client
        .get(format!("{base}/api/v1/media/..%2Fsecret"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap();
    assert!(
        bad_id_resp.status() == StatusCode::BAD_REQUEST
            || bad_id_resp.status() == StatusCode::NOT_FOUND
    );

    server.shutdown().await;
}

#[tokio::test]
async fn test_rate_limiter_returns_429_with_retry_after() {
    let temp = TempDirGuard::new("orca-e2e-ratelimit");
    let cfg = test_config(temp.path());
    let server = spawn_test_server(cfg).await.expect("spawn test server");
    let base = server.base_url.clone();
    let client = Client::new();

    for i in 0..DEFAULT_RATE_LIMIT_VAULT_PER_MIN {
        let resp = client
            .delete(format!("{base}/api/v1/sync/vault"))
            .bearer_auth("tok-user-1")
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "call {i} within limit should succeed"
        );
    }

    let throttled = client
        .delete(format!("{base}/api/v1/sync/vault"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap();
    assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);
    let retry_after = throttled
        .headers()
        .get(RETRY_AFTER)
        .expect("429 response must include Retry-After header")
        .to_str()
        .unwrap()
        .parse::<u64>()
        .expect("Retry-After must be unsigned integer seconds");
    assert!(retry_after >= 1);

    // Different user has independent quota.
    let user2_resp = client
        .delete(format!("{base}/api/v1/sync/vault"))
        .bearer_auth("tok-user-2")
        .send()
        .await
        .unwrap();
    assert_eq!(user2_resp.status(), StatusCode::OK);

    server.shutdown().await;
}

struct GateMediaStore {
    inner: LocalMediaStore,
    entered_read: Arc<Notify>,
    release_read: Mutex<Option<oneshot::Receiver<()>>>,
}

impl MediaStore for GateMediaStore {
    fn store_name(&self) -> &'static str {
        self.inner.store_name()
    }

    fn build_object_key(
        &self,
        visibility: MediaVisibility,
        owner_user_id: &str,
        media_id: &str,
        mime_type: &str,
    ) -> Result<String, MediaStoreError> {
        self.inner
            .build_object_key(visibility, owner_user_id, media_id, mime_type)
    }

    fn sign_upload_url(
        &self,
        media_id: &str,
        ttl_secs: u64,
        now_secs: i64,
    ) -> Result<SignedUrl, MediaStoreError> {
        self.inner.sign_upload_url(media_id, ttl_secs, now_secs)
    }

    fn sign_download_url(
        &self,
        media_id: &str,
        ttl_secs: u64,
        now_secs: i64,
    ) -> Result<SignedUrl, MediaStoreError> {
        self.inner.sign_download_url(media_id, ttl_secs, now_secs)
    }

    fn verify_signed_url(
        &self,
        op: MediaUrlOp,
        media_id: &str,
        exp: i64,
        sig: &str,
        now_secs: i64,
    ) -> Result<(), MediaStoreError> {
        self.inner
            .verify_signed_url(op, media_id, exp, sig, now_secs)
    }

    fn write_object<'a>(
        &'a self,
        object_key: &'a str,
        bytes: &'a [u8],
    ) -> BoxFuture<'a, Result<(), MediaStoreError>> {
        self.inner.write_object(object_key, bytes)
    }

    fn read_object<'a>(
        &'a self,
        object_key: &'a str,
    ) -> BoxFuture<'a, Result<Vec<u8>, MediaStoreError>> {
        let gate = self.release_read.lock().unwrap().take();
        let entered = Arc::clone(&self.entered_read);
        let fut = self.inner.read_object(object_key);
        Box::pin(async move {
            let bytes = fut.await?;
            if let Some(rx) = gate {
                entered.notify_waiters();
                let _ = rx.await;
            }
            Ok(bytes)
        })
    }

    fn delete_object<'a>(
        &'a self,
        object_key: &'a str,
    ) -> BoxFuture<'a, Result<(), MediaStoreError>> {
        self.inner.delete_object(object_key)
    }
}

#[tokio::test]
async fn test_media_upload_commit_are_serialized_per_id() {
    let temp = TempDirGuard::new("orca-e2e-media-lock");
    let cfg = test_config(temp.path());
    let base_state = build_app_state(cfg.clone()).expect("build base state");
    let entered_read = Arc::new(Notify::new());
    let (release_tx, release_rx) = oneshot::channel();
    let gated_media: Arc<dyn MediaStore> = Arc::new(GateMediaStore {
        inner: LocalMediaStore::new(&cfg.media_dir, cfg.media_signing_secret.as_bytes().to_vec())
            .expect("create local media store"),
        entered_read: Arc::clone(&entered_read),
        release_read: Mutex::new(Some(release_rx)),
    });
    let state = Arc::new(AppState {
        config: base_state.config.clone(),
        auth: Arc::clone(&base_state.auth),
        store: Arc::clone(&base_state.store),
        media: gated_media,
        media_locks: Arc::clone(&base_state.media_locks),
        broker: Arc::clone(&base_state.broker),
        rate_limiter: Arc::clone(&base_state.rate_limiter),
        ws_config: base_state.ws_config,
    });
    let server = spawn_test_server_with_state(Arc::clone(&state))
        .await
        .expect("spawn gated test server");
    let base = server.base_url.clone();
    let client = Client::new();

    let clean_png = build_png(2, 2, None);
    let clean_sha = sha256_hex(&clean_png);
    let dirty_png = build_png(2, 2, Some((b"tEXt", b"Comment\0poisoned")));
    let media_id = Uuid::new_v4().to_string();

    let presign: PresignUploadResponse = client
        .post(format!("{base}/api/v1/media/presign-upload"))
        .bearer_auth("tok-user-1")
        .json(&PresignUploadRequest {
            media_id: media_id.clone(),
            mime_type: "image/png".to_string(),
            size_bytes: clean_png.len() as u64,
            sha256: clean_sha.clone(),
            width: Some(2),
            height: Some(2),
            visibility: MediaVisibility::Private,
            chart_meta: None,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let upload_url = abs_url(&base, &presign.upload_url);

    let put_clean = client
        .put(&upload_url)
        .header(CONTENT_TYPE, "image/png")
        .body(clean_png.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(put_clean.status(), StatusCode::OK);

    let commit_client = client.clone();
    let commit_url = format!("{base}/api/v1/media/{media_id}/commit");
    let commit_task = tokio::spawn(async move {
        commit_client
            .post(commit_url)
            .bearer_auth("tok-user-1")
            .send()
            .await
            .unwrap()
    });

    // Wait until commit_media has read the object and is paused before commit_media_ready.
    tokio::time::timeout(Duration::from_secs(5), entered_read.notified())
        .await
        .expect("commit_media should reach gated read_object");

    let overwrite_client = client.clone();
    let overwrite_url = upload_url.clone();
    let mut overwrite_task = tokio::spawn(async move {
        overwrite_client
            .put(overwrite_url)
            .header(CONTENT_TYPE, "image/png")
            .body(dirty_png)
            .send()
            .await
            .unwrap()
    });

    // Concurrent PUT must remain blocked while commit_media holds the per-media_id lock.
    assert!(
        tokio::time::timeout(Duration::from_millis(150), &mut overwrite_task)
            .await
            .is_err(),
        "concurrent PUT must wait for in-flight commit_media lock"
    );

    release_tx.send(()).expect("release gated commit_media");

    let commit_resp = commit_task.await.unwrap();
    assert_eq!(commit_resp.status(), StatusCode::OK);
    let committed: CommitMediaResponse = commit_resp.json().await.unwrap();
    assert_eq!(committed.status, MediaStatus::Ready);
    assert_eq!(committed.sha256, clean_sha);

    let overwrite_resp = overwrite_task.await.unwrap();
    assert_eq!(overwrite_resp.status(), StatusCode::CONFLICT);
    let overwrite_err: Value = overwrite_resp.json().await.unwrap();
    assert_eq!(overwrite_err["error"], "media_immutable");

    // Stored bytes must still match the validated clean PNG exactly.
    let meta: MediaMetadataResponse = client
        .get(format!("{base}/api/v1/media/{media_id}"))
        .bearer_auth("tok-user-1")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let downloaded = client
        .get(abs_url(&base, &meta.download_url))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(sha256_hex(&downloaded), clean_sha);
    assert_eq!(downloaded.as_ref(), clean_png.as_slice());
    assert_eq!(
        state.media_locks.active_count(),
        0,
        "idle per-media_id lock entries must be cleaned up"
    );

    server.shutdown().await;
}

#[tokio::test]
async fn test_ws_closes_on_lagged_subscriber() {
    let temp = TempDirGuard::new("orca-e2e-ws-lag");
    let cfg = test_config(temp.path());
    let base_state = build_app_state(cfg).expect("build base state");
    let broker = Arc::new(MemorySyncBroker::with_capacity(2));
    let state = Arc::new(AppState {
        config: base_state.config.clone(),
        auth: Arc::clone(&base_state.auth),
        store: Arc::clone(&base_state.store),
        media: Arc::clone(&base_state.media),
        media_locks: Arc::clone(&base_state.media_locks),
        broker: broker.clone(),
        rate_limiter: Arc::clone(&base_state.rate_limiter),
        ws_config: base_state.ws_config,
    });
    let server = spawn_test_server_with_state(state)
        .await
        .expect("spawn test server");

    let (mut ws, _) = connect_async(format!("{}?ticket=tok-user-1", server.ws_url()))
        .await
        .expect("WS connects");

    // Wait until handle_ws has subscribed before overflowing the capacity-2 channel.
    tokio::time::timeout(Duration::from_secs(2), async {
        while broker.active_user_count() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("WS handler must subscribe to broker");

    // Overflow the capacity-2 broadcast channel before the WS reader catches up.
    for seq in 1..=10 {
        broker.publish(
            "user-1",
            SyncWsEvent::SyncChanged {
                seq,
                entity_type: SyncEntityType::Setting,
                entity_id: "orca_theme".to_string(),
                origin_device_id: "device-a".to_string(),
                created_at_ms: 1000 + seq as i64,
            },
        );
    }

    let close_frame = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match ws.next().await {
                Some(Ok(WsMessage::Close(frame))) => return frame,
                Some(Ok(WsMessage::Text(_)))
                | Some(Ok(WsMessage::Ping(_)))
                | Some(Ok(WsMessage::Pong(_))) => continue,
                other => panic!("expected Close frame on lag, got {other:?}"),
            }
        }
    })
    .await
    .expect("timed out waiting for lagged WS close");

    let frame = close_frame.expect("close frame must include code and reason");
    assert_eq!(u16::from(frame.code), 1013);
    assert_eq!(frame.reason.as_str(), "lagged_resync");

    server.shutdown().await;
}

#[tokio::test]
async fn test_ws_closes_unresponsive_peer_and_keeps_pong_peer_alive() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    let temp = TempDirGuard::new("orca-e2e-ws-pong");
    let cfg = test_config(temp.path());
    let base_state = build_app_state(cfg).expect("build base state");
    let broker = Arc::new(MemorySyncBroker::new());
    let state = Arc::new(AppState {
        config: base_state.config.clone(),
        auth: Arc::clone(&base_state.auth),
        store: Arc::clone(&base_state.store),
        media: Arc::clone(&base_state.media),
        media_locks: Arc::clone(&base_state.media_locks),
        broker: broker.clone(),
        rate_limiter: Arc::clone(&base_state.rate_limiter),
        ws_config: WsConfig {
            ping_interval: Duration::from_millis(50),
            pong_timeout: Duration::from_millis(120),
        },
    });
    let server = spawn_test_server_with_state(Arc::clone(&state))
        .await
        .expect("spawn test server");

    // Unresponsive peer using raw TCP WS upgrade so no automatic Pong is ever written.
    let mut dead_tcp = TcpStream::connect(server.addr)
        .await
        .expect("dead TCP connects");
    let upgrade_req = format!(
        "GET /api/v1/sync/ws?ticket=tok-user-1 HTTP/1.1\r\n\
         Host: {}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n",
        server.addr
    );
    dead_tcp.write_all(upgrade_req.as_bytes()).await.unwrap();
    let mut hdr_buf = Vec::new();
    let mut byte = [0u8; 1];
    while !hdr_buf.ends_with(b"\r\n\r\n") {
        let n = dead_tcp.read(&mut byte).await.unwrap();
        assert!(n > 0, "unexpected EOF during WS handshake");
        hdr_buf.push(byte[0]);
    }
    let hdr_text = String::from_utf8_lossy(&hdr_buf);
    assert!(
        hdr_text.starts_with("HTTP/1.1 101"),
        "expected 101 Switching Protocols, got {hdr_text}"
    );

    // Responsive peer: actively poll so tungstenite answers every server Ping with Pong.
    let (mut live_ws, _) = connect_async(format!("{}?ticket=tok-user-2", server.ws_url()))
        .await
        .expect("live WS connects");

    let mut saw_ping = false;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(320);
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, live_ws.next()).await {
            Ok(Some(Ok(WsMessage::Ping(_)))) => saw_ping = true,
            Ok(Some(Ok(_))) => {}
            Ok(None) | Ok(Some(Err(_))) => panic!("responsive peer must stay connected"),
            Err(_) => break,
        }
    }
    assert!(saw_ping, "server must send heartbeat Ping frames");

    // Responsive peer still receives live events well past ping_interval + pong_timeout.
    state.broker.publish(
        "user-2",
        SyncWsEvent::SyncChanged {
            seq: 42,
            entity_type: SyncEntityType::Vault,
            entity_id: "vault".to_string(),
            origin_device_id: "device-b".to_string(),
            created_at_ms: 9999,
        },
    );
    let ev = recv_ws_event(&mut live_ws).await;
    assert!(matches!(ev, SyncWsEvent::SyncChanged { seq: 42, .. }));

    // Parse raw WS frames sent to the unresponsive peer: expect Ping(s) then Close(1001, "pong_timeout").
    let mut dead_saw_ping = false;
    let mut close_parsed: Option<(u16, String)> = None;
    let read_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < read_deadline {
        let mut frame_hdr = [0u8; 2];
        let remaining = read_deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, dead_tcp.read_exact(&mut frame_hdr)).await {
            Ok(Ok(_)) => {
                let opcode = frame_hdr[0] & 0x0F;
                let len = (frame_hdr[1] & 0x7F) as usize;
                let mut payload = vec![0u8; len];
                if len > 0 {
                    dead_tcp.read_exact(&mut payload).await.unwrap();
                }
                match opcode {
                    0x09 => dead_saw_ping = true,
                    0x08 => {
                        assert!(payload.len() >= 2, "close frame payload too short");
                        let code = u16::from_be_bytes([payload[0], payload[1]]);
                        let reason = String::from_utf8_lossy(&payload[2..]).to_string();
                        close_parsed = Some((code, reason));
                        break;
                    }
                    _ => {}
                }
            }
            Ok(Err(e)) => panic!("unexpected error reading dead WS frames: {e}"),
            Err(_) => panic!("timed out waiting for unresponsive peer close frame"),
        }
    }
    assert!(dead_saw_ping, "unresponsive peer must receive server Ping");
    assert_eq!(
        close_parsed,
        Some((1001, "pong_timeout".to_string())),
        "unresponsive peer must receive Close(1001, pong_timeout)"
    );

    // Dead user-1 subscription must be cleaned up while live user-2 stays subscribed.
    tokio::time::timeout(Duration::from_secs(1), async {
        while broker.active_user_count() != 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("dead peer subscription must drop cleanly while live peer stays active");

    server.shutdown().await;
}
