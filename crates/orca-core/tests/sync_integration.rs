use std::collections::{BTreeMap, HashMap};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use image::{ImageBuffer, ImageFormat, Rgba};
use orca_core::db::{Database, StoredAiAttachment, StoredAiMessage, StoredAiThread, StoredSyncKv};
use orca_core::paths::AppPaths;
use orca_core::sync::{
    account_scope_for_email, resolve_sync_base_url, SyncConnectionState, SyncService,
    VaultKeyStore, VaultState,
};
use orca_core::{CoreEvent, CoreServices, EventSink};
use orca_sync_protocol::dto::{ChatAttachmentDto, VaultEntry, VaultPayload};
use orca_sync_protocol::vault::{create_vault_envelope, unlock_with_passphrase};
mod support;

use support::sync_test_server::{
    spawn_test_server, AuthMode, ServerConfig, TestServer, VerifiedUser,
    DEFAULT_MAX_CHANGELOG_ROWS, DEFAULT_RATE_LIMIT_GENERAL_PER_MIN,
    DEFAULT_RATE_LIMIT_MEDIA_PER_MIN, DEFAULT_RATE_LIMIT_VAULT_PER_MIN,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zeroize::Zeroizing;

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct InMemoryVaultKeyStore {
    deks: Mutex<HashMap<String, [u8; 32]>>,
    active_entries: Mutex<HashMap<String, String>>,
    local_ai_provider: Mutex<Option<String>>,
}

impl InMemoryVaultKeyStore {
    fn has_dek(&self, account_scope: &str) -> bool {
        self.deks.lock().unwrap().contains_key(account_scope)
    }

    fn has_active_entry(&self, account_scope: &str) -> bool {
        self.active_entries
            .lock()
            .unwrap()
            .contains_key(account_scope)
    }

    fn set_local_ai_provider(&self, json: Option<String>) {
        *self.local_ai_provider.lock().unwrap() = json;
    }

    fn get_local_ai_provider(&self) -> Option<String> {
        self.local_ai_provider.lock().unwrap().clone()
    }
}

impl VaultKeyStore for InMemoryVaultKeyStore {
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
        if let Some(mut d) = self.deks.lock().unwrap().remove(account_scope) {
            d.fill(0);
        }
        Ok(())
    }

    fn save_active_entry(&self, account_scope: &str, entry_json: &str) -> Result<(), String> {
        self.active_entries
            .lock()
            .unwrap()
            .insert(account_scope.to_string(), entry_json.to_string());
        Ok(())
    }

    fn load_active_entry(&self, account_scope: &str) -> Result<Option<String>, String> {
        Ok(self
            .active_entries
            .lock()
            .unwrap()
            .get(account_scope)
            .cloned())
    }

    fn clear_active_entry(&self, account_scope: &str) -> Result<(), String> {
        let _ = self.active_entries.lock().unwrap().remove(account_scope);
        Ok(())
    }

    fn clear_session(&self, account_scope: &str) -> Result<(), String> {
        self.clear_dek(account_scope)?;
        self.clear_active_entry(account_scope)?;
        Ok(())
    }

    fn load_local_ai_provider(&self) -> Result<Option<String>, String> {
        Ok(self.local_ai_provider.lock().unwrap().clone())
    }
}

struct TestDevice {
    _dir: TempDirGuard,
    paths: AppPaths,
    db: Arc<Database>,
    keystore: Arc<InMemoryVaultKeyStore>,
    events: EventSink,
    sync: Arc<SyncService>,
}

impl TestDevice {
    fn new(name: &str, handle: tokio::runtime::Handle) -> Self {
        let dir = TempDirGuard::new(name);
        let paths = AppPaths::from_data_dir(dir.path().to_path_buf());
        let db = Arc::new(Database::open_isolated(&paths).expect("open device db"));
        let keystore = Arc::new(InMemoryVaultKeyStore::default());
        let events = EventSink::new_for_test(Arc::new(|| {}));
        let sync = Arc::new(SyncService::new_with_keystore(
            Arc::clone(&db),
            &paths,
            handle,
            events.clone(),
            Arc::clone(&keystore) as Arc<dyn VaultKeyStore>,
        ));
        Self {
            _dir: dir,
            paths,
            db,
            keystore,
            events,
            sync,
        }
    }
}

impl Drop for TestDevice {
    fn drop(&mut self) {
        self.sync.shutdown();
    }
}

async fn start_sync_server(dir: &Path) -> TestServer {
    let mut tokens = BTreeMap::new();
    tokens.insert(
        "tok-user-a".to_string(),
        VerifiedUser {
            user_id: "user-a".to_string(),
            email: Some("alice@orca.dev".to_string()),
            display_name: Some("Alice".to_string()),
            avatar_url: None,
        },
    );
    tokens.insert(
        "tok-user-b".to_string(),
        VerifiedUser {
            user_id: "user-b".to_string(),
            email: Some("bob@orca.dev".to_string()),
            display_name: Some("Bob".to_string()),
            avatar_url: None,
        },
    );

    let cfg = ServerConfig {
        bind_addr: "127.0.0.1:0".to_string(),
        sqlite_path: dir.join("server-sync.db"),
        media_dir: dir.join("server-media"),
        media_signing_secret: Zeroizing::new("integration-test-signing-secret-012345".to_string()),
        auth_mode: AuthMode::StaticDevTokens { tokens },
        allow_dev_tokens: true,
        max_changelog_rows: DEFAULT_MAX_CHANGELOG_ROWS,
        rate_limit_vault_per_min: DEFAULT_RATE_LIMIT_VAULT_PER_MIN,
        rate_limit_media_per_min: DEFAULT_RATE_LIMIT_MEDIA_PER_MIN,
        rate_limit_general_per_min: DEFAULT_RATE_LIMIT_GENERAL_PER_MIN,
    };
    spawn_test_server(cfg)
        .await
        .expect("spawn in-process sync server")
}

async fn wait_until<F>(timeout: Duration, desc: &str, mut cond: F)
where
    F: FnMut() -> bool,
{
    let start = Instant::now();
    while !cond() {
        assert!(start.elapsed() < timeout, "timed out waiting for: {desc}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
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

fn make_entry(id: &str, label: &str, model: &str, api_key: &str, updated_at_ms: i64) -> VaultEntry {
    VaultEntry {
        id: id.to_string(),
        label: label.to_string(),
        base_url: "https://api.openai.com/v1".to_string(),
        api_key: api_key.to_string(),
        model: model.to_string(),
        protocol: "responses".to_string(),
        updated_at_ms,
    }
}

fn make_png_with_text_chunk() -> Vec<u8> {
    let img = ImageBuffer::from_fn(24, 16, |x, y| {
        Rgba([(x * 10) as u8, (y * 14) as u8, 128, 255])
    });
    let mut png = Vec::new();
    img.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .expect("encode png");

    // Inject tEXt metadata before IEND to confirm normalization strips it before upload.
    let iend_offset = png.len() - 12;
    let data = b"Comment\0should-be-stripped";
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in b"tEXt".iter().chain(data.iter()) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if (crc & 1) != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    crc = !crc;

    let mut out = Vec::with_capacity(png.len() + 12 + data.len());
    out.extend_from_slice(&png[..iend_offset]);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(b"tEXt");
    out.extend_from_slice(data);
    out.extend_from_slice(&crc.to_be_bytes());
    out.extend_from_slice(&png[iend_offset..]);
    out
}

#[tokio::test]
async fn test_vault_409_conflict_merges_and_converges() {
    let server_dir = TempDirGuard::new("orca-sync-srv-vault409");
    let server = start_sync_server(server_dir.path()).await;
    let handle = tokio::runtime::Handle::current();

    let acct_a = account_scope_for_email(Some("Alice@Orca.Dev"));
    let dev_a = TestDevice::new("dev-a-vault409", handle.clone());
    let dev_b = TestDevice::new("dev-b-vault409", handle);

    dev_a.sync.start_for_account(
        acct_a.clone(),
        "tok-user-a".into(),
        Some(server.base_url.clone()),
    );
    dev_b.sync.start_for_account(
        acct_a.clone(),
        "tok-user-a".into(),
        Some(server.base_url.clone()),
    );

    wait_until(Duration::from_secs(5), "bootstrap complete", || {
        dev_a.sync.status().last_synced_at_ms.is_some()
            && dev_b.sync.status().last_synced_at_ms.is_some()
    })
    .await;

    let passphrase = "correct-horse-battery-staple".to_string();
    let recovery = dev_a
        .sync
        .setup_vault(passphrase.clone(), false)
        .await
        .expect("Device A creates vault");
    assert!(recovery.starts_with("ORCA-"));

    let t0 = now_ms();
    dev_a
        .sync
        .upsert_vault_entry(
            make_entry("entry-1", "Primary", "gpt-4.1", "sk-entry1-v1", t0),
            true,
        )
        .await
        .expect("Device A adds entry-1");

    // Device B unlocks at v2 containing [entry-1 v1].
    dev_b
        .sync
        .unlock_vault_with_passphrase(passphrase.clone())
        .await
        .expect("Device B unlocks vault");
    assert!(matches!(
        dev_b.sync.vault_state(),
        VaultState::Unlocked {
            version: 2,
            entry_count: 1
        }
    ));

    // Device A concurrently updates entry-1 -> v3 while Device B still caches v2.
    dev_a
        .sync
        .upsert_vault_entry(
            make_entry(
                "entry-1",
                "Primary Updated",
                "gpt-4.1-mini",
                "sk-entry1-v2",
                t0 + 100,
            ),
            true,
        )
        .await
        .expect("Device A edits entry-1 to v3");

    // Device B pushes entry-2 from stale cached v2 -> hits real 409 Conflict, merges, retries -> v4.
    dev_b
        .sync
        .upsert_vault_entry_from_cached(
            make_entry("entry-2", "Secondary", "gpt-4o", "sk-entry2-v1", t0 + 50),
            false,
        )
        .await
        .expect("Device B merges 409 conflict and converges");

    assert!(matches!(
        dev_b.sync.vault_state(),
        VaultState::Unlocked {
            version: 4,
            entry_count: 2
        }
    ));

    // Verify server envelope directly unlocks with both merged entries intact.
    let remote = server
        .state
        .store
        .get_vault("user-a")
        .await
        .expect("read remote vault")
        .expect("remote vault exists");
    assert_eq!(remote.vault_version, 4);
    let (_dek, payload) = unlock_with_passphrase("user-a", &remote, &passphrase)
        .expect("remote vault decrypts cleanly");
    assert_eq!(payload.entries.len(), 2);

    let e1 = payload
        .entries
        .iter()
        .find(|e| e.id == "entry-1")
        .expect("entry-1 preserved");
    let e2 = payload
        .entries
        .iter()
        .find(|e| e.id == "entry-2")
        .expect("entry-2 preserved");
    assert_eq!(e1.label, "Primary Updated");
    assert_eq!(e1.model, "gpt-4.1-mini");
    assert_eq!(e1.api_key, "sk-entry1-v2");
    assert_eq!(e2.label, "Secondary");
    assert_eq!(e2.model, "gpt-4o");
    assert_eq!(e2.api_key, "sk-entry2-v1");

    // Device A receives v4 delta via WS/sync and converges to both entries too.
    dev_a.sync.sync_now();
    wait_until(Duration::from_secs(5), "Device A converges to v4", || {
        matches!(
            dev_a.sync.vault_state(),
            VaultState::Unlocked {
                version: 4,
                entry_count: 2
            }
        )
    })
    .await;

    server.shutdown().await;
}

#[tokio::test]
async fn test_vault_rotated_dek_transitions_to_locked() {
    let server_dir = TempDirGuard::new("orca-sync-srv-rotdek");
    let server = start_sync_server(server_dir.path()).await;
    let handle = tokio::runtime::Handle::current();

    let acct_a = account_scope_for_email(Some("alice@orca.dev"));
    let dev_a = TestDevice::new("dev-a-rotdek", handle.clone());
    let dev_b = TestDevice::new("dev-b-rotdek", handle);

    dev_a.sync.start_for_account(
        acct_a.clone(),
        "tok-user-a".into(),
        Some(server.base_url.clone()),
    );
    dev_b.sync.start_for_account(
        acct_a.clone(),
        "tok-user-a".into(),
        Some(server.base_url.clone()),
    );

    wait_until(Duration::from_secs(5), "bootstrap complete", || {
        dev_a.sync.status().last_synced_at_ms.is_some()
            && dev_b.sync.status().last_synced_at_ms.is_some()
    })
    .await;

    let pass_1 = "first-vault-passphrase-1111".to_string();
    let pass_2 = "second-vault-passphrase-2222".to_string();
    let pass_3 = "third-vault-passphrase-3333".to_string();
    let pass_4 = "fourth-vault-passphrase-4444".to_string();

    dev_a
        .sync
        .setup_vault(pass_1.clone(), false)
        .await
        .expect("setup vault 1");
    dev_b
        .sync
        .unlock_vault_with_passphrase(pass_1.clone())
        .await
        .expect("Device B unlocks vault 1");
    assert!(dev_b.keystore.has_dek(&acct_a));

    // Helper: atomically swap the server vault envelope with a fresh DEK so WS delete cannot
    // race ahead of PBKDF2 envelope creation and mask the stale-DEK path.
    async fn rotate_server_vault(
        server: &TestServer,
        passphrase: String,
        entries: Vec<VaultEntry>,
    ) {
        let ts = now_ms();
        let active_entry_id = entries.first().map(|e| e.id.clone());
        let active_entry_updated_at_ms = if active_entry_id.is_some() { ts } else { 0 };
        let payload = VaultPayload {
            schema_version: 1,
            active_entry_id,
            active_entry_updated_at_ms,
            entries,
        };
        let (env, _dek, _rk) = tokio::task::spawn_blocking(move || {
            create_vault_envelope("user-a", &passphrase, &payload, ts)
        })
        .await
        .expect("spawn_blocking vault create")
        .expect("create rotated vault envelope");

        server
            .state
            .store
            .delete_vault("user-a", "dev-rot", ts)
            .await
            .expect("delete old vault");
        server
            .state
            .store
            .put_vault("user-a", 0, env, "dev-rot", ts + 1)
            .await
            .expect("store rotated vault v1");
    }

    // Case 1: Reset + recreate at v1 with brand-new DEK while Device B still holds DEK_1.
    // Device B preflight GET must detect DEK mismatch, lock, clear keystore, and never overwrite.
    rotate_server_vault(&server, pass_2.clone(), vec![]).await;

    let err = dev_b
        .sync
        .upsert_vault_entry(
            make_entry(
                "bad-1",
                "Should Fail",
                "gpt-4.1",
                "sk-should-not-write",
                now_ms(),
            ),
            false,
        )
        .await
        .expect_err("stale DEK must refuse write");
    assert!(!err.contains("sk-should-not-write"));
    assert_eq!(dev_b.sync.vault_state(), VaultState::Locked);
    assert!(!dev_b.keystore.has_dek(&acct_a));

    let remote_after_1 = server
        .state
        .store
        .get_vault("user-a")
        .await
        .unwrap()
        .expect("vault 2 still intact");
    let (_d2, p2) = unlock_with_passphrase("user-a", &remote_after_1, &pass_2)
        .expect("vault 2 still unlocks with pass_2");
    assert!(p2.entries.is_empty());

    // Case 2: Device B unlocks vault 2, server rotates DEK and bumps to v2; stale 409 must lock without overwriting.
    dev_b
        .sync
        .unlock_vault_with_passphrase(pass_2.clone())
        .await
        .expect("Device B unlocks vault 2");
    rotate_server_vault(&server, pass_3.clone(), vec![]).await;
    dev_a
        .sync
        .unlock_vault_with_passphrase(pass_3.clone())
        .await
        .expect("Device A unlocks vault 3");
    dev_a
        .sync
        .upsert_vault_entry(
            make_entry("keep-3", "Keep Me", "gpt-4.1", "sk-keep-3", now_ms()),
            true,
        )
        .await
        .expect("Device A writes entry on vault 3");

    let err2 = dev_b
        .sync
        .upsert_vault_entry_from_cached(
            make_entry(
                "bad-2",
                "Bad Write",
                "gpt-4.1",
                "sk-should-not-write-2",
                now_ms(),
            ),
            false,
        )
        .await
        .expect_err("409 with rotated DEK must lock");
    assert!(!err2.contains("sk-should-not-write-2"));
    assert_eq!(dev_b.sync.vault_state(), VaultState::Locked);
    assert!(!dev_b.keystore.has_dek(&acct_a));

    let remote_after_2 = server
        .state
        .store
        .get_vault("user-a")
        .await
        .unwrap()
        .expect("vault 3 still intact");
    let (_d3, p3) = unlock_with_passphrase("user-a", &remote_after_2, &pass_3)
        .expect("vault 3 still unlocks with pass_3");
    assert_eq!(p3.entries.len(), 1);
    assert_eq!(p3.entries[0].id, "keep-3");

    // Case 3: Device B unlocks vault 3, server rotates to vault 4; Device B delta pull transitions to Locked.
    dev_b
        .sync
        .unlock_vault_with_passphrase(pass_3.clone())
        .await
        .expect("Device B unlocks vault 3");
    rotate_server_vault(&server, pass_4.clone(), vec![]).await;

    dev_b.sync.sync_now();
    wait_until(
        Duration::from_secs(5),
        "Device B delta pull locks on rotated DEK",
        || dev_b.sync.vault_state() == VaultState::Locked && !dev_b.keystore.has_dek(&acct_a),
    )
    .await;

    // Case 4: Real reset_remote_vault + setup_vault over WS reconciles to Locked on upsert attempt
    // even if WS Delete temporarily set NotInitialized before the new vault finished uploading.
    dev_a
        .sync
        .unlock_vault_with_passphrase(pass_4.clone())
        .await
        .expect("Device A unlocks vault 4");
    dev_a
        .sync
        .reset_remote_vault()
        .await
        .expect("Device A resets vault 4");
    wait_until(Duration::from_secs(5), "Device B sees delete", || {
        dev_b.sync.vault_state() == VaultState::NotInitialized
    })
    .await;
    dev_a
        .sync
        .setup_vault(pass_1.clone(), false)
        .await
        .expect("Device A creates vault 5");
    let err4 = dev_b
        .sync
        .upsert_vault_entry(
            make_entry(
                "bad-4",
                "Should Lock",
                "gpt-4.1",
                "sk-should-not-write-4",
                now_ms(),
            ),
            false,
        )
        .await
        .expect_err("locked vault refuses write");
    assert!(!err4.contains("sk-should-not-write-4"));
    assert_eq!(dev_b.sync.vault_state(), VaultState::Locked);

    server.shutdown().await;
}

#[tokio::test]
async fn test_offline_media_upload_blocks_dependent_message_until_committed() {
    let server_dir = TempDirGuard::new("orca-sync-srv-media");
    let server = start_sync_server(server_dir.path()).await;
    let handle = tokio::runtime::Handle::current();

    let acct_a = account_scope_for_email(Some("alice@orca.dev"));
    let dev_a = TestDevice::new("dev-a-media", handle.clone());
    let dev_b = TestDevice::new("dev-b-media", handle);

    // Save thread while offline, then bring online briefly or inspect order directly.
    let ts = now_ms();
    let thread = StoredAiThread {
        account_scope: acct_a.clone(),
        id: Uuid::new_v4().to_string(),
        title: "Chart Screenshot Thread".to_string(),
        symbol_hint: Some("BTCUSDT".to_string()),
        timeframe_hint: Some("1h".to_string()),
        archived_at_ms: None,
        deleted_at_ms: None,
        created_at_ms: ts,
        updated_at_ms: ts,
        server_seq: 0,
    };
    dev_a.sync.save_local_thread_and_enqueue(&thread);

    let media_id = Uuid::new_v4().to_string();
    let msg_id = Uuid::new_v4().to_string();
    let raw_png = make_png_with_text_chunk();
    let attachment = StoredAiAttachment {
        account_scope: acct_a.clone(),
        media_id: media_id.clone(),
        message_id: Some(msg_id.clone()),
        mime_type: "image/png".to_string(),
        sha256: sha256_hex(&raw_png),
        size_bytes: raw_png.len() as i64,
        width: Some(24),
        height: Some(16),
        file_name: Some("chart.png".to_string()),
        chart_meta_json: None,
        local_path: None,
        upload_state: "local_only".to_string(),
        created_at_ms: ts + 10,
    };
    let msg = StoredAiMessage {
        account_scope: acct_a.clone(),
        id: msg_id.clone(),
        thread_id: thread.id.clone(),
        role: "user".to_string(),
        content: "Analyze this BTC chart".to_string(),
        thought: None,
        calls_json: "[]".to_string(),
        attachments_json: serde_json::to_string(&vec![ChatAttachmentDto {
            media_id: media_id.clone(),
            mime_type: "image/png".to_string(),
            width: Some(24),
            height: Some(16),
            size_bytes: raw_png.len() as u64,
            file_name: Some("chart.png".to_string()),
            chart_meta: None,
        }])
        .unwrap(),
        deleted_at_ms: None,
        created_at_ms: ts + 10,
        server_seq: 0,
    };

    dev_a
        .sync
        .save_local_message_with_media_and_enqueue(&msg, vec![(attachment, raw_png)]);

    // Outbox must hold [ai_thread, media_upload, ai_message] with media_upload strictly before ai_message.
    let pending = dev_a
        .db
        .list_pending_outbox(&acct_a, now_ms() + 1_000, 10)
        .expect("list pending outbox");
    let order: Vec<&str> = pending.iter().map(|i| i.entity_type.as_str()).collect();
    assert_eq!(order, vec!["ai_thread", "media_upload", "ai_message"]);

    // Message and normalized local file must be immediately readable offline.
    let local_msgs = dev_a
        .db
        .list_ai_messages(&acct_a, &thread.id)
        .expect("list local messages");
    assert_eq!(local_msgs.len(), 1);
    let local_atts = dev_a
        .db
        .list_ai_attachments_for_message(&acct_a, &msg_id)
        .expect("list local attachments");
    assert_eq!(local_atts.len(), 1);
    let dev_a_cached_path = PathBuf::from(
        local_atts[0]
            .local_path
            .as_deref()
            .expect("normalized local path saved"),
    );
    assert!(dev_a_cached_path.starts_with(dev_a.paths.app_data_dir().join("sync_media")));
    let dev_a_bytes =
        std::fs::read(&dev_a_cached_path).expect("read Device A cached normalized file");
    assert!(
        !dev_a_bytes
            .windows(b"should-be-stripped".len())
            .any(|w| w == b"should-be-stripped"),
        "metadata must be stripped before caching/uploading"
    );

    // Bring Device A online -> media_upload commits before ai_message posts (zero 409 media_not_ready).
    dev_a.sync.start_for_account(
        acct_a.clone(),
        "tok-user-a".into(),
        Some(server.base_url.clone()),
    );

    wait_until(Duration::from_secs(5), "Device A outbox drained", || {
        dev_a.db.count_pending_outbox(&acct_a).unwrap_or(1) == 0
    })
    .await;
    assert_eq!(dev_a.sync.status().last_error, None);
    let committed_atts = dev_a
        .db
        .list_ai_attachments_for_message(&acct_a, &msg_id)
        .unwrap();
    assert_eq!(committed_atts[0].upload_state, "uploaded");

    // Device B comes online, receives thread/message, and fetches exact media bytes to cache.
    dev_b.sync.start_for_account(
        acct_a.clone(),
        "tok-user-a".into(),
        Some(server.base_url.clone()),
    );

    wait_until(Duration::from_secs(5), "Device B receives message", || {
        dev_b
            .db
            .list_ai_messages(&acct_a, &thread.id)
            .map(|m| m.len() == 1)
            .unwrap_or(false)
    })
    .await;

    let dev_b_path = dev_b
        .sync
        .fetch_media_to_cache(&acct_a, &media_id)
        .await
        .expect("Device B downloads media");
    let dev_b_bytes = std::fs::read(&dev_b_path).expect("read Device B cached bytes");
    assert_eq!(dev_b_bytes, dev_a_bytes);
    let events_b = dev_b.events.drain();
    assert!(events_b.iter().any(|ev| matches!(
        ev,
        CoreEvent::AiMediaReady { media_id: id, path } if id == &media_id && path == &dev_b_path
    )));

    server.shutdown().await;
}

#[tokio::test]
async fn test_sync_service_account_switch_no_leak() {
    let server_dir = TempDirGuard::new("orca-sync-srv-switch");
    let server = start_sync_server(server_dir.path()).await;
    let handle = tokio::runtime::Handle::current();

    let acct_a = account_scope_for_email(Some("alice@orca.dev"));
    let acct_b = account_scope_for_email(Some("bob@orca.dev"));
    assert_ne!(acct_a, acct_b);
    assert!(acct_a.starts_with("acct:"));
    assert_eq!(account_scope_for_email(None), "local");
    assert_eq!(account_scope_for_email(Some("   ")), "local");

    let dev = TestDevice::new("dev-switch", handle);

    // Seed local profile settings and local-only AI provider credential.
    let local_wl = r#"[{"name":"Local Watchlist","symbols":["BTCUSDT"]}]"#;
    let local_ai = r#"{"baseUrl":"http://127.0.0.1:11434/v1","model":"local-llm","protocol":"chat","temperature":0.1,"customSystemPrompt":"Local prompt"}"#;
    dev.db
        .upsert_sync_kv(&StoredSyncKv {
            account_scope: "local".into(),
            key: "orca_watchlist_groups_v1".into(),
            value_json: local_wl.into(),
            updated_at_ms: 10,
            server_version: 0,
            server_seq: 0,
        })
        .unwrap();
    dev.db
        .upsert_sync_kv(&StoredSyncKv {
            account_scope: "local".into(),
            key: "orca_ai_agent_config_v1".into(),
            value_json: local_ai.into(),
            updated_at_ms: 10,
            server_version: 0,
            server_seq: 0,
        })
        .unwrap();
    dev.db.apply_account_settings_projection("local").unwrap();
    let local_provider_json =
        r#"{"baseUrl":"http://127.0.0.1:11434/v1","apiKey":"sk-local-only-key"}"#;
    dev.keystore
        .set_local_ai_provider(Some(local_provider_json.to_string()));

    // Sign in Account A, save watchlist, sanitized AI config, thread, and vault entry.
    dev.sync.start_for_account(
        acct_a.clone(),
        "tok-user-a".into(),
        Some(server.base_url.clone()),
    );
    wait_until(Duration::from_secs(5), "Account A bootstrap", || {
        dev.sync.status().last_synced_at_ms.is_some()
    })
    .await;

    let wl_a = r#"[{"name":"Alice Alpha","symbols":["XAUUSD"]}]"#;
    dev.sync
        .record_local_setting_change(&acct_a, "orca_watchlist_groups_v1", wl_a)
        .expect("record Alice watchlist");
    dev.sync
        .record_local_setting_change(
            &acct_a,
            "orca_ai_agent_config_v1",
            r#"{"baseUrl":"https://secret-a.example/v1","apiKey":"sk-alice-secret","temperature":0.4,"customSystemPrompt":"Alice prompt"}"#,
        )
        .expect("sanitize and record Alice AI config");
    dev.db.apply_account_settings_projection(&acct_a).unwrap();

    let stored_ai_a = dev
        .db
        .get_sync_kv(&acct_a, "orca_ai_agent_config_v1")
        .unwrap()
        .expect("stored Alice AI config");
    assert!(!stored_ai_a.value_json.contains("sk-alice-secret"));
    assert!(!stored_ai_a.value_json.contains("baseUrl"));
    assert!(stored_ai_a.value_json.contains("Alice prompt"));

    let ts = now_ms();
    dev.sync.save_local_thread_and_enqueue(&StoredAiThread {
        account_scope: acct_a.clone(),
        id: Uuid::new_v4().to_string(),
        title: "Alice Private Thread".into(),
        symbol_hint: None,
        timeframe_hint: None,
        archived_at_ms: None,
        deleted_at_ms: None,
        created_at_ms: ts,
        updated_at_ms: ts,
        server_seq: 0,
    });

    dev.sync
        .setup_vault("alice-vault-pass-1234".into(), false)
        .await
        .expect("Alice creates vault");
    dev.sync
        .upsert_vault_entry(
            make_entry(
                "alice-key",
                "Alice Key",
                "gpt-4.1",
                "sk-alice-vault-key",
                ts,
            ),
            true,
        )
        .await
        .expect("Alice saves vault key");
    assert!(dev.keystore.has_dek(&acct_a));
    assert!(dev.keystore.has_active_entry(&acct_a));

    wait_until(Duration::from_secs(5), "Account A outbox drained", || {
        dev.db.count_pending_outbox(&acct_a).unwrap_or(1) == 0
    })
    .await;

    // Sign out Account A -> chart_settings reverts to "local" and A's keyring slots are cleared.
    dev.sync.stop_and_sign_out(&acct_a);
    assert_eq!(dev.sync.status().state, SyncConnectionState::Disabled);
    assert_eq!(dev.sync.vault_state(), VaultState::NotInitialized);
    assert!(!dev.keystore.has_dek(&acct_a));
    assert!(!dev.keystore.has_active_entry(&acct_a));
    assert_eq!(
        dev.keystore.get_local_ai_provider().as_deref(),
        Some(local_provider_json)
    );
    assert_eq!(
        dev.db
            .get_setting("orca_watchlist_groups_v1")
            .unwrap()
            .as_deref(),
        Some(local_wl)
    );
    assert_eq!(
        dev.db
            .get_setting("orca_ai_agent_config_v1")
            .unwrap()
            .as_deref(),
        Some(local_ai)
    );

    // Sign in Account B -> zero Account A watchlists, prompts, threads, or AI keys.
    dev.sync.start_for_account(
        acct_b.clone(),
        "tok-user-b".into(),
        Some(server.base_url.clone()),
    );
    wait_until(Duration::from_secs(5), "Account B bootstrap", || {
        dev.sync.status().last_synced_at_ms.is_some()
    })
    .await;

    assert_eq!(dev.sync.vault_state(), VaultState::NotInitialized);
    assert!(!dev.keystore.has_dek(&acct_b));
    assert!(!dev.keystore.has_active_entry(&acct_b));
    assert_eq!(
        dev.db.get_setting("orca_watchlist_groups_v1").unwrap(),
        None
    );
    assert_eq!(dev.db.get_setting("orca_ai_agent_config_v1").unwrap(), None);
    assert!(dev.db.list_ai_threads(&acct_b, true).unwrap().is_empty());

    server.shutdown().await;
}

#[tokio::test]
async fn test_first_sync_cloud_wins_and_ws_ignores_own_echo() {
    let server_dir = TempDirGuard::new("orca-sync-srv-ws");
    let server = start_sync_server(server_dir.path()).await;
    let handle = tokio::runtime::Handle::current();

    let acct_a = account_scope_for_email(Some("alice@orca.dev"));
    let dev_a = TestDevice::new("dev-a-ws", handle.clone());
    let dev_b = TestDevice::new("dev-b-ws", handle);

    // Verify resolve_sync_base_url priority (sync_meta -> env -> auth_base_url).
    assert_eq!(
        resolve_sync_base_url(&dev_a.db, &acct_a, "https://auth.example.com/"),
        "https://auth.example.com"
    );
    dev_a
        .sync
        .set_sync_base_url(&acct_a, Some(format!("{}/", server.base_url)));
    assert_eq!(
        resolve_sync_base_url(&dev_a.db, &acct_a, "https://auth.example.com"),
        server.base_url
    );
    dev_a.sync.set_sync_base_url(&acct_a, None);

    // Device A publishes custom watchlist to cloud.
    dev_a.sync.start_for_account(
        acct_a.clone(),
        "tok-user-a".into(),
        Some(server.base_url.clone()),
    );
    wait_until(Duration::from_secs(5), "Device A bootstrap", || {
        dev_a.sync.status().last_synced_at_ms.is_some()
    })
    .await;

    let cloud_wl = r#"[{"name":"Cloud Custom","symbols":["EURUSD","XAUUSD"]}]"#;
    dev_a
        .sync
        .record_local_setting_change(&acct_a, "orca_watchlist_groups_v1", cloud_wl)
        .expect("record cloud watchlist");
    // Update a second time so the latest LWW watchlist value wins on Device B bootstrap.
    let cloud_wl_v2 = r#"[{"name":"Cloud Custom V2","symbols":["EURUSD","XAUUSD","SPX500"]}]"#;
    dev_a
        .sync
        .record_local_setting_change(&acct_a, "orca_watchlist_groups_v1", cloud_wl_v2)
        .expect("record cloud watchlist v2");

    wait_until(Duration::from_secs(5), "Device A outbox drained", || {
        dev_a.db.count_pending_outbox(&acct_a).unwrap_or(1) == 0
    })
    .await;

    // Fresh Device B starts with local default watchlist -> cloud value must win on bootstrap.
    let local_default_wl = r#"[{"name":"Default Local","symbols":["BTCUSDT"]}]"#;
    dev_b
        .db
        .set_setting("orca_watchlist_groups_v1", local_default_wl)
        .unwrap();
    dev_b
        .db
        .upsert_sync_kv(&StoredSyncKv {
            account_scope: "local".into(),
            key: "orca_watchlist_groups_v1".into(),
            value_json: local_default_wl.into(),
            updated_at_ms: 1,
            server_version: 0,
            server_seq: 0,
        })
        .unwrap();

    dev_b.sync.start_for_account(
        acct_a.clone(),
        "tok-user-a".into(),
        Some(server.base_url.clone()),
    );
    wait_until(Duration::from_secs(5), "Device B bootstrap", || {
        dev_b.sync.status().last_synced_at_ms.is_some()
    })
    .await;

    assert_eq!(
        dev_b
            .db
            .get_setting("orca_watchlist_groups_v1")
            .unwrap()
            .as_deref(),
        Some(cloud_wl_v2)
    );
    assert_eq!(
        dev_b
            .db
            .get_sync_kv(&acct_a, "orca_watchlist_groups_v1")
            .unwrap()
            .unwrap()
            .value_json,
        cloud_wl_v2
    );

    // Allow WS subscriptions to settle, then clear event buffers.
    tokio::time::sleep(Duration::from_millis(150)).await;
    let _ = dev_a.events.drain();
    let _ = dev_b.events.drain();

    // Device A writes a theme setting and a new AI thread; Device A must ignore its own WS echo
    // while Device B receives both SyncSettingsApplied and AiThreadsUpdated.
    let ts = now_ms();
    dev_a
        .sync
        .record_local_setting_change(&acct_a, "orca_theme", r#""midnight""#)
        .expect("record theme");
    dev_a.sync.save_local_thread_and_enqueue(&StoredAiThread {
        account_scope: acct_a.clone(),
        id: Uuid::new_v4().to_string(),
        title: "Live WS Thread".into(),
        symbol_hint: Some("NVDA".into()),
        timeframe_hint: Some("15m".into()),
        archived_at_ms: None,
        deleted_at_ms: None,
        created_at_ms: ts,
        updated_at_ms: ts,
        server_seq: 0,
    });

    let mut saw_settings_b = false;
    let mut saw_threads_b = false;
    wait_until(
        Duration::from_secs(5),
        "Device B receives SyncSettingsApplied + AiThreadsUpdated via WS",
        || {
            for ev in dev_b.events.drain() {
                match ev {
                    CoreEvent::SyncSettingsApplied { keys } => {
                        if keys.iter().any(|k| k == "orca_theme") {
                            saw_settings_b = true;
                        }
                    }
                    CoreEvent::AiThreadsUpdated => {
                        saw_threads_b = true;
                    }
                    _ => {}
                }
            }
            saw_settings_b && saw_threads_b
        },
    )
    .await;

    // Wait briefly to confirm Device A never emits echoed SyncSettingsApplied / AiThreadsUpdated.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let events_a = dev_a.events.drain();
    assert!(
        !events_a
            .iter()
            .any(|ev| matches!(ev, CoreEvent::SyncSettingsApplied { .. })),
        "Device A must ignore its own setting WS echo, got: {events_a:?}"
    );
    assert!(
        !events_a
            .iter()
            .any(|ev| matches!(ev, CoreEvent::AiThreadsUpdated)),
        "Device A must ignore its own thread WS echo, got: {events_a:?}"
    );

    // Confirm CoreServices initializes cleanly when signed out / offline.
    let offline_dir = TempDirGuard::new("orca-core-offline-init");
    let services = CoreServices::new(
        AppPaths::from_data_dir(offline_dir.path().to_path_buf()),
        Arc::new(|| {}),
    )
    .expect("CoreServices::new succeeds when signed out");
    assert_eq!(
        services.sync().status().state,
        SyncConnectionState::Disabled
    );
    services.shutdown();

    server.shutdown().await;
}

#[tokio::test]
async fn test_resign_in_projects_existing_account_settings_without_new_changes() {
    let server_dir = TempDirGuard::new("orca-sync-srv-resign");
    let server = start_sync_server(server_dir.path()).await;
    let handle = tokio::runtime::Handle::current();
    let acct_a = account_scope_for_email(Some("alice@orca.dev"));
    let dev = TestDevice::new("dev-resign", handle);

    let local_wl = r#"[{"name":"Local","symbols":["BTCUSDT"]}]"#;
    let acct_wl = r#"[{"name":"Alice Synced","symbols":["XAUUSD"]}]"#;
    dev.db
        .upsert_sync_kv(&StoredSyncKv {
            account_scope: "local".into(),
            key: "orca_watchlist_groups_v1".into(),
            value_json: local_wl.into(),
            updated_at_ms: 10,
            server_version: 0,
            server_seq: 0,
        })
        .unwrap();
    dev.db.apply_account_settings_projection("local").unwrap();

    // First sign-in syncs Account A's watchlist.
    dev.sync.start_for_account(
        acct_a.clone(),
        "tok-user-a".into(),
        Some(server.base_url.clone()),
    );
    wait_until(Duration::from_secs(5), "initial bootstrap", || {
        dev.sync.status().last_synced_at_ms.is_some()
    })
    .await;
    dev.sync
        .record_local_setting_change(&acct_a, "orca_watchlist_groups_v1", acct_wl)
        .unwrap();
    wait_until(Duration::from_secs(5), "outbox drained", || {
        dev.db.count_pending_outbox(&acct_a).unwrap_or(1) == 0
    })
    .await;

    // Sign out restores "local".
    dev.sync.stop_and_sign_out(&acct_a);
    assert_eq!(
        dev.db
            .get_setting("orca_watchlist_groups_v1")
            .unwrap()
            .as_deref(),
        Some(local_wl)
    );

    // Shut down server so delta pull gets zero new changes, then re-sign in to Account A.
    // chart_settings must immediately project Account A's stored settings even while offline.
    server.shutdown().await;
    dev.sync.start_for_account(
        acct_a.clone(),
        "tok-user-a".into(),
        Some("http://127.0.0.1:9".into()),
    );
    assert_eq!(
        dev.db
            .get_setting("orca_watchlist_groups_v1")
            .unwrap()
            .as_deref(),
        Some(acct_wl)
    );
}

#[tokio::test]
async fn test_oversized_vault_entry_rejected_before_put_vault() {
    let server_dir = TempDirGuard::new("orca-sync-srv-oversize");
    let server = start_sync_server(server_dir.path()).await;
    let handle = tokio::runtime::Handle::current();
    let acct_a = account_scope_for_email(Some("alice@orca.dev"));
    let dev = TestDevice::new("dev-oversize", handle);

    dev.sync
        .start_for_account(acct_a, "tok-user-a".into(), Some(server.base_url.clone()));
    wait_until(Duration::from_secs(5), "bootstrap complete", || {
        dev.sync.status().last_synced_at_ms.is_some()
    })
    .await;

    let passphrase = "oversize-check-passphrase-123".to_string();
    dev.sync
        .setup_vault(passphrase.clone(), false)
        .await
        .expect("setup vault");

    let huge_secret = format!("sk-{}", "x".repeat(1300));
    let err = dev
        .sync
        .upsert_vault_entry(
            make_entry("huge-1", "Too Large", "gpt-4.1", &huge_secret, now_ms()),
            true,
        )
        .await
        .expect_err("oversized entry must fail locally before put_vault");
    assert!(err.to_ascii_lowercase().contains("too long"));
    assert!(!err.contains(&huge_secret));

    // Remote vault must remain untouched at v1 with zero entries.
    let remote = server
        .state
        .store
        .get_vault("user-a")
        .await
        .unwrap()
        .expect("vault still at v1");
    assert_eq!(remote.vault_version, 1);
    let (_dek, payload) = unlock_with_passphrase("user-a", &remote, &passphrase).unwrap();
    assert!(payload.entries.is_empty());

    server.shutdown().await;
}

#[tokio::test]
async fn test_delta_pull_tolerates_pointer_only_vault_data_none() {
    let server_dir = TempDirGuard::new("orca-sync-srv-datanone");
    let server = start_sync_server(server_dir.path()).await;
    let handle = tokio::runtime::Handle::current();
    let acct_a = account_scope_for_email(Some("alice@orca.dev"));
    let dev_a = TestDevice::new("dev-a-datanone", handle.clone());
    let dev_b = TestDevice::new("dev-b-datanone", handle);

    dev_a.sync.start_for_account(
        acct_a.clone(),
        "tok-user-a".into(),
        Some(server.base_url.clone()),
    );
    dev_b.sync.start_for_account(
        acct_a.clone(),
        "tok-user-a".into(),
        Some(server.base_url.clone()),
    );
    wait_until(Duration::from_secs(5), "both devices bootstrapped", || {
        dev_a.sync.status().last_synced_at_ms.is_some()
            && dev_b.sync.status().last_synced_at_ms.is_some()
    })
    .await;

    // Create and then delete the vault so the changelog contains a Vault Upsert with data: None.
    dev_a
        .sync
        .setup_vault("pointer-only-passphrase-123".into(), false)
        .await
        .expect("setup vault");
    dev_a
        .sync
        .reset_remote_vault()
        .await
        .expect("reset remote vault");

    let changes = server
        .state
        .store
        .get_changes("user-a", 0, 100)
        .await
        .expect("read server changelog");
    assert!(
        changes.changes.iter().any(|c| {
            c.entity_type == orca_sync_protocol::dto::SyncEntityType::Vault
                && c.op == orca_sync_protocol::dto::SyncOp::Upsert
                && c.data.is_none()
        }),
        "expected superseded vault upsert with data: None in changelog"
    );

    let expected_seq = changes.latest_seq as i64;
    dev_b.sync.sync_now();
    wait_until(
        Duration::from_secs(5),
        "Device B advances past pointer-only data: None entry cleanly",
        || {
            dev_b
                .db
                .get_or_create_sync_meta(&acct_a)
                .map(|m| m.last_seq >= expected_seq)
                .unwrap_or(false)
        },
    )
    .await;
    assert_eq!(dev_b.sync.status().last_error, None);
    assert_eq!(dev_b.sync.vault_state(), VaultState::NotInitialized);

    server.shutdown().await;
}

#[tokio::test]
async fn test_first_account_seeds_local_settings_and_live_base_url_switch_reconnects() {
    let server_dir = TempDirGuard::new("orca-sync-srv-seed-url");
    let handle = tokio::runtime::Handle::current();
    let acct_a = account_scope_for_email(Some("alice@orca.dev"));
    let dev = TestDevice::new("dev-seed-url", handle);

    let local_wl = r#"[{"name":"Local Seed","symbols":["BTCUSDT"]}]"#;
    let local_ai = r#"{"baseUrl":"http://127.0.0.1:11434/v1","model":"local-llm","protocol":"chat","temperature":0.25,"customSystemPrompt":"Seeded prompt"}"#;
    dev.db
        .upsert_sync_kv(&StoredSyncKv {
            account_scope: "local".into(),
            key: "orca_watchlist_groups_v1".into(),
            value_json: local_wl.into(),
            updated_at_ms: 10,
            server_version: 0,
            server_seq: 0,
        })
        .unwrap();
    dev.db
        .upsert_sync_kv(&StoredSyncKv {
            account_scope: "local".into(),
            key: "orca_ai_agent_config_v1".into(),
            value_json: local_ai.into(),
            updated_at_ms: 10,
            server_version: 0,
            server_seq: 0,
        })
        .unwrap();
    dev.db.apply_account_settings_projection("local").unwrap();

    // Start against an unreachable fallback URL; first account retains "local" settings offline.
    dev.sync.start_for_account(
        acct_a.clone(),
        "tok-user-a".into(),
        Some("http://127.0.0.1:9".into()),
    );
    assert_eq!(
        dev.db
            .get_setting("orca_watchlist_groups_v1")
            .unwrap()
            .as_deref(),
        Some(local_wl)
    );

    let server = start_sync_server(server_dir.path()).await;
    dev.sync
        .set_sync_base_url(&acct_a, Some(server.base_url.clone()));

    wait_until(
        Duration::from_secs(5),
        "bootstrap and seeded outbox drained after live base URL switch",
        || {
            dev.sync.status().last_synced_at_ms.is_some()
                && dev.db.count_pending_outbox(&acct_a).unwrap_or(1) == 0
        },
    )
    .await;
    assert_eq!(dev.sync.status().sync_base_url, server.base_url);

    let boot = server
        .state
        .store
        .bootstrap("user-a")
        .await
        .expect("read server bootstrap");
    let remote_wl = boot
        .settings
        .iter()
        .find(|s| s.key == "orca_watchlist_groups_v1")
        .expect("seeded watchlist on server");
    assert_eq!(remote_wl.value_json, local_wl);
    assert_eq!(remote_wl.updated_at_ms, 0);

    let remote_ai = boot
        .settings
        .iter()
        .find(|s| s.key == "orca_ai_agent_config_v1")
        .expect("seeded ai config on server");
    assert!(remote_ai.value_json.contains("Seeded prompt"));
    assert!(!remote_ai.value_json.contains("baseUrl"));
    assert_eq!(remote_ai.updated_at_ms, 0);

    // Subsequent real edit cleanly overwrites the updated_at_ms == 0 seed.
    let updated_wl = r#"[{"name":"Updated Watchlist","symbols":["XAUUSD"]}]"#;
    dev.sync
        .record_local_setting_change(&acct_a, "orca_watchlist_groups_v1", updated_wl)
        .unwrap();
    wait_until(Duration::from_secs(5), "updated watchlist pushed", || {
        dev.db.count_pending_outbox(&acct_a).unwrap_or(1) == 0
    })
    .await;

    let boot_after = server
        .state
        .store
        .bootstrap("user-a")
        .await
        .expect("read server bootstrap after update");
    let remote_wl_after = boot_after
        .settings
        .iter()
        .find(|s| s.key == "orca_watchlist_groups_v1")
        .expect("updated watchlist on server");
    assert_eq!(remote_wl_after.value_json, updated_wl);
    assert!(remote_wl_after.updated_at_ms > 0);

    // Clearing the override reconnects back to the fallback URL.
    dev.sync.set_sync_base_url(&acct_a, None);
    assert_eq!(dev.sync.status().sync_base_url, "http://127.0.0.1:9");

    server.shutdown().await;
}
