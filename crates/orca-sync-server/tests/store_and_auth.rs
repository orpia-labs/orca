use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use axum::http::{HeaderMap, HeaderValue};
use axum::routing::get;
use axum::{Json, Router};
use orca_sync_protocol::dto::{
    AppendAiMessageRequest, ChatAttachmentDto, KdfSlot, MediaStatus, MediaVisibility,
    SyncEntityType, SyncOp, SyncWsEvent, UpsertAiThreadRequest, VaultEnvelope,
};
use orca_sync_server::auth::{
    AuthError, AuthVerifier, GatewaySignedHeaderVerifier, StaticDevTokensVerifier,
    UpstreamIntrospectVerifier, VerifiedUser,
};
use orca_sync_server::broker::memory::MemorySyncBroker;
use orca_sync_server::broker::SyncBroker;
use orca_sync_server::config::{AuthMode, ServerConfig};
use orca_sync_server::store::sqlite::SqliteSyncStore;
use orca_sync_server::store::{
    CommitMediaInput, CreatePendingMediaInput, StoreError, SyncStore,
};
use serde_json::json;
use tokio::net::TcpListener;
use zeroize::Zeroizing;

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

fn gateway_headers(
    secret: &[u8],
    ts: i64,
    method: &str,
    path: &str,
    user_id: &str,
    email: &str,
) -> HeaderMap {
    let sig = GatewaySignedHeaderVerifier::sign_request(secret, ts, method, path, user_id, email);
    let mut headers = HeaderMap::new();
    headers.insert("x-orca-user-id", HeaderValue::from_str(user_id).unwrap());
    headers.insert("x-orca-user-email", HeaderValue::from_str(email).unwrap());
    headers.insert(
        "x-orca-timestamp",
        HeaderValue::from_str(&ts.to_string()).unwrap(),
    );
    headers.insert("x-orca-signature", HeaderValue::from_str(&sig).unwrap());
    headers
}

#[test]
fn test_gateway_hmac_verifies_canonical_string_and_rejects_skew_or_tamper() {
    let secret = b"unit-test-gateway-hmac-secret-012345";
    let verifier = GatewaySignedHeaderVerifier::new(secret.to_vec());
    let now = 1_798_086_000i64;

    let headers = gateway_headers(
        secret,
        now,
        "GET",
        "/api/v1/sync/changes?since_seq=10&limit=50",
        "usr_01",
        "trader@orca.dev",
    );

    // Exact canonical string ignores query string and verifies cleanly at boundary skew (300s).
    let verified = verifier
        .verify_request_at(
            "GET",
            "/api/v1/sync/changes?since_seq=999",
            &headers,
            now + 300,
        )
        .expect("signature should verify at 300s skew boundary");
    assert_eq!(verified.user_id, "usr_01");
    assert_eq!(verified.email.as_deref(), Some("trader@orca.dev"));

    // Confirm canonical string format matches spec verbatim.
    let expected_sig = GatewaySignedHeaderVerifier::sign_request(
        secret,
        now,
        "GET",
        "/api/v1/sync/changes",
        "usr_01",
        "trader@orca.dev",
    );
    assert_eq!(
        headers.get("x-orca-signature").unwrap().to_str().unwrap(),
        expected_sig
    );

    // Tampered path fails.
    assert!(matches!(
        verifier.verify_request_at("GET", "/api/v1/sync/bootstrap", &headers, now),
        Err(AuthError::InvalidCredentials(_))
    ));

    // Tampered method fails.
    assert!(matches!(
        verifier.verify_request_at("POST", "/api/v1/sync/changes", &headers, now),
        Err(AuthError::InvalidCredentials(_))
    ));

    // Tampered email fails.
    let mut bad_email = headers.clone();
    bad_email.insert(
        "x-orca-user-email",
        HeaderValue::from_static("evil@orca.dev"),
    );
    assert!(matches!(
        verifier.verify_request_at("GET", "/api/v1/sync/changes", &bad_email, now),
        Err(AuthError::InvalidCredentials(_))
    ));

    // Uppercase hex signature is rejected (must be lowercase hex).
    let mut upper_sig = headers.clone();
    let upper = expected_sig.to_ascii_uppercase();
    upper_sig.insert("x-orca-signature", HeaderValue::from_str(&upper).unwrap());
    assert!(matches!(
        verifier.verify_request_at("GET", "/api/v1/sync/changes", &upper_sig, now),
        Err(AuthError::InvalidCredentials(_))
    ));

    // Timestamp skew > 300s fails (both past and future).
    assert!(matches!(
        verifier.verify_request_at("GET", "/api/v1/sync/changes", &headers, now + 301),
        Err(AuthError::ExpiredTimestamp)
    ));
    assert!(matches!(
        verifier.verify_request_at("GET", "/api/v1/sync/changes", &headers, now - 301),
        Err(AuthError::ExpiredTimestamp)
    ));

    // Missing signature fails.
    let mut no_sig = headers.clone();
    no_sig.remove("x-orca-signature");
    assert!(matches!(
        verifier.verify_request_at("GET", "/api/v1/sync/changes", &no_sig, now),
        Err(AuthError::InvalidCredentials(_))
    ));

    // No headers at all returns MissingCredentials.
    assert!(matches!(
        verifier.verify_request_at("GET", "/api/v1/sync/changes", &HeaderMap::new(), now),
        Err(AuthError::MissingCredentials)
    ));
}

#[tokio::test]
async fn test_upstream_introspect_caches_by_sha256_and_skips_failures() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_handler = Arc::clone(&calls);

    let app = Router::new().route(
        "/me",
        get(move |headers: HeaderMap| {
            let calls = Arc::clone(&calls_handler);
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                let auth = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if auth == "Bearer valid-tok-123" {
                    (
                        axum::http::StatusCode::OK,
                        Json(json!({
                            "data": { "uid": "uid-custom-42" },
                            "email": "alice@orca.dev",
                            "name": "Alice",
                            "avatarUrl": "https://cdn.orca.dev/a.png"
                        })),
                    )
                } else {
                    (
                        axum::http::StatusCode::UNAUTHORIZED,
                        Json(json!({ "error": "unauthorized" })),
                    )
                }
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let verifier = UpstreamIntrospectVerifier::new(
        format!("http://{addr}/me"),
        "/data/uid".to_string(),
    )
    .expect("verifier should construct");

    let mut valid_headers = HeaderMap::new();
    valid_headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer valid-tok-123"),
    );

    let u1 = verifier
        .verify_request("GET", "/api/v1/sync/bootstrap", &valid_headers, None)
        .await
        .expect("first valid call succeeds");
    let u2 = verifier
        .verify_request("GET", "/api/v1/sync/changes", &valid_headers, None)
        .await
        .expect("second valid call hits cache");
    assert_eq!(u1.user_id, "uid-custom-42");
    assert_eq!(u1.email.as_deref(), Some("alice@orca.dev"));
    assert_eq!(u1.display_name.as_deref(), Some("Alice"));
    assert_eq!(u1, u2);
    assert_eq!(calls.load(Ordering::SeqCst), 1, "valid token must be cached");

    // Failed 401 call must NOT be cached.
    let mut bad_headers = HeaderMap::new();
    bad_headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer bad-tok-999"),
    );
    let err1 = verifier
        .verify_request("GET", "/api/v1/sync/bootstrap", &bad_headers, None)
        .await
        .expect_err("bad token must fail");
    let err2 = verifier
        .verify_request("GET", "/api/v1/sync/bootstrap", &bad_headers, None)
        .await
        .expect_err("bad token must not be cached");
    assert!(matches!(err1, AuthError::InvalidCredentials(_)));
    assert!(matches!(err2, AuthError::InvalidCredentials(_)));
    assert!(!err1.to_string().contains("bad-tok-999"));
    assert_eq!(
        calls.load(Ordering::SeqCst),
        3,
        "401 failures must hit upstream each time"
    );

    // WS ?ticket= fallback also works and shares the SHA-256 token cache.
    let u3 = verifier
        .verify_request("GET", "/api/v1/sync/ws", &HeaderMap::new(), Some("valid-tok-123"))
        .await
        .expect("ticket should hit cache");
    assert_eq!(u3.user_id, "uid-custom-42");
    assert_eq!(calls.load(Ordering::SeqCst), 3);

    server.abort();
}

#[tokio::test]
async fn test_upstream_introspect_custom_pointer_does_not_fallback_to_id() {
    let app = Router::new().route(
        "/me",
        get(|headers: HeaderMap| async move {
            let auth = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            match auth {
                "Bearer missing-custom" => (
                    axum::http::StatusCode::OK,
                    Json(json!({ "id": "top-level-fallback" })),
                ),
                "Bearer blank-custom" => (
                    axum::http::StatusCode::OK,
                    Json(json!({ "data": { "uid": "   " }, "id": "top-level-fallback" })),
                ),
                "Bearer default-missing-user-id" => (
                    axum::http::StatusCode::OK,
                    Json(json!({ "id": "top-level-ok" })),
                ),
                "Bearer default-blank-user-id" => (
                    axum::http::StatusCode::OK,
                    Json(json!({ "user": { "id": "   " }, "id": "top-level-after-blank" })),
                ),
                _ => (
                    axum::http::StatusCode::UNAUTHORIZED,
                    Json(json!({ "error": "unauthorized" })),
                ),
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let custom = UpstreamIntrospectVerifier::new(
        format!("http://{addr}/me"),
        "/data/uid".to_string(),
    )
    .expect("custom verifier constructs");

    let mut missing_custom = HeaderMap::new();
    missing_custom.insert(
        "authorization",
        HeaderValue::from_static("Bearer missing-custom"),
    );
    assert!(
        matches!(
            custom
                .verify_request("GET", "/api/v1/sync/bootstrap", &missing_custom, None)
                .await,
            Err(AuthError::InvalidCredentials(_))
        ),
        "custom pointer must not fall back to top-level /id"
    );

    let mut blank_custom = HeaderMap::new();
    blank_custom.insert(
        "authorization",
        HeaderValue::from_static("Bearer blank-custom"),
    );
    assert!(
        matches!(
            custom
                .verify_request("GET", "/api/v1/sync/bootstrap", &blank_custom, None)
                .await,
            Err(AuthError::InvalidCredentials(_))
        ),
        "custom pointer with blank value must not fall back to top-level /id"
    );

    let default = UpstreamIntrospectVerifier::new(
        format!("http://{addr}/me"),
        "/user/id".to_string(),
    )
    .expect("default verifier constructs");

    let mut default_missing = HeaderMap::new();
    default_missing.insert(
        "authorization",
        HeaderValue::from_static("Bearer default-missing-user-id"),
    );
    let u_ok = default
        .verify_request("GET", "/api/v1/sync/bootstrap", &default_missing, None)
        .await
        .expect("default /user/id pointer falls back to /id");
    assert_eq!(u_ok.user_id, "top-level-ok");

    let mut default_blank = HeaderMap::new();
    default_blank.insert(
        "authorization",
        HeaderValue::from_static("Bearer default-blank-user-id"),
    );
    let u_blank = default
        .verify_request("GET", "/api/v1/sync/bootstrap", &default_blank, None)
        .await
        .expect("default /user/id pointer trims blank value and falls back to /id");
    assert_eq!(u_blank.user_id, "top-level-after-blank");

    server.abort();
}

#[test]
fn test_allow_dev_tokens_env_requires_exact_one() {
    struct EnvGuard(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl EnvGuard {
        fn set(vars: &[(&'static str, &'static str)]) -> Self {
            let prev = vars
                .iter()
                .map(|(k, v)| {
                    let old = std::env::var_os(k);
                    std::env::set_var(k, v);
                    (*k, old)
                })
                .collect();
            Self(prev)
        }
    }
    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (k, old) in self.0.drain(..) {
                match old {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
    }

    for rejected in ["true", "TRUE", "yes", "0", ""] {
        let _guard = EnvGuard::set(&[
            ("SYNC_MEDIA_SIGNING_SECRET", "signing-secret-123456"),
            ("SYNC_AUTH_MODE", "static_dev_tokens"),
            (
                "SYNC_DEV_TOKENS_JSON",
                r#"{"tok":{"userId":"dev-1","email":"dev@orca.local"}}"#,
            ),
            ("SYNC_ALLOW_DEV_TOKENS", rejected),
        ]);
        assert!(
            ServerConfig::from_env().is_err(),
            "SYNC_ALLOW_DEV_TOKENS={rejected:?} must not enable static dev tokens"
        );
    }

    let _guard = EnvGuard::set(&[
        ("SYNC_MEDIA_SIGNING_SECRET", "signing-secret-123456"),
        ("SYNC_AUTH_MODE", "static_dev_tokens"),
        (
            "SYNC_DEV_TOKENS_JSON",
            r#"{"tok":{"userId":"dev-1","email":"dev@orca.local"}}"#,
        ),
        ("SYNC_ALLOW_DEV_TOKENS", "1"),
    ]);
    let cfg = ServerConfig::from_env().expect("SYNC_ALLOW_DEV_TOKENS=1 enables static dev tokens");
    assert!(cfg.allow_dev_tokens);
}

#[tokio::test]
async fn test_static_dev_tokens_disabled_unless_opted_in() {
    let mut tokens = BTreeMap::new();
    tokens.insert(
        "dev-secret-token".to_string(),
        VerifiedUser {
            user_id: "dev-user-1".to_string(),
            email: Some("dev@orca.local".to_string()),
            display_name: Some("Dev".to_string()),
            avatar_url: None,
        },
    );

    let cfg = ServerConfig {
        bind_addr: "127.0.0.1:0".to_string(),
        sqlite_path: PathBuf::from(":memory:"),
        media_dir: PathBuf::from("./media"),
        media_signing_secret: Zeroizing::new("signing-secret-123456".to_string()),
        auth_mode: AuthMode::StaticDevTokens {
            tokens: tokens.clone(),
        },
        allow_dev_tokens: false,
        max_changelog_rows: 1000,
        rate_limit_vault_per_min: 20,
        rate_limit_media_per_min: 30,
        rate_limit_general_per_min: 120,
    };

    assert!(
        cfg.validate().is_err(),
        "ServerConfig must reject StaticDevTokens when allow_dev_tokens == false"
    );
    assert!(matches!(
        StaticDevTokensVerifier::new(tokens.clone(), false),
        Err(AuthError::Disabled(_))
    ));

    // Debug output must redact secrets and tokens.
    let dbg = format!("{cfg:?}");
    assert!(!dbg.contains("signing-secret-123456"));
    assert!(!dbg.contains("dev-secret-token"));

    let mut allowed_cfg = cfg;
    allowed_cfg.allow_dev_tokens = true;
    allowed_cfg.validate().expect("dev tokens allowed when opted in");

    let verifier = StaticDevTokensVerifier::new(tokens, true).expect("dev verifier enabled");
    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer dev-secret-token"),
    );
    let user = verifier
        .verify_request("GET", "/api/v1/sync/bootstrap", &headers, None)
        .await
        .expect("dev token should authenticate");
    assert_eq!(user.user_id, "dev-user-1");
}

#[tokio::test]
async fn test_sqlite_store_monotonic_seq_conflicts_lww_and_idempotency() {
    let store = SqliteSyncStore::open_in_memory().expect("in-memory sqlite store opens");
    let user1 = VerifiedUser {
        user_id: "user-1".to_string(),
        email: Some("one@orca.dev".to_string()),
        display_name: Some("One".to_string()),
        avatar_url: None,
    };
    let user2 = VerifiedUser {
        user_id: "user-2".to_string(),
        email: Some("two@orca.dev".to_string()),
        display_name: Some("Two".to_string()),
        avatar_url: None,
    };
    store.ensure_user(&user1, 1000).await.unwrap();
    store.ensure_user(&user2, 1000).await.unwrap();

    // 1. Vault create, conflict returning remote envelope, and versioned update.
    let env_v1 = sample_envelope(1, 1001, "v1");
    let put1 = store
        .put_vault("user-1", 0, env_v1.clone(), "dev-a", 1001)
        .await
        .expect("first vault put succeeds");
    assert_eq!(put1.vault_version, 1);
    assert_eq!(put1.server_seq, 1);

    let env_conflict = sample_envelope(1, 1002, "stale");
    match store
        .put_vault("user-1", 0, env_conflict, "dev-b", 1002)
        .await
    {
        Err(StoreError::Conflict(remote)) => {
            assert_eq!(*remote, env_v1);
        }
        other => panic!("expected StoreError::Conflict with v1 envelope, got {other:?}"),
    }

    let env_v2 = sample_envelope(2, 1003, "v2");
    let put2 = store
        .put_vault("user-1", 1, env_v2.clone(), "dev-a", 1003)
        .await
        .expect("second vault put succeeds");
    assert_eq!(put2.vault_version, 2);
    assert_eq!(put2.server_seq, 2);

    // 2. Settings LWW + secret rejection.
    let s1 = store
        .upsert_setting("user-1", "orca_theme", "\"dark\"", 2000, "dev-a", 2000)
        .await
        .unwrap();
    assert!(s1.applied);
    assert_eq!(s1.version, 1);
    assert_eq!(s1.server_seq, 3);

    // Older timestamp returns existing with applied = false and does not bump seq.
    let s_old = store
        .upsert_setting("user-1", "orca_theme", "\"light\"", 1500, "dev-b", 2001)
        .await
        .unwrap();
    assert!(!s_old.applied);
    assert_eq!(s_old.value_json, "\"dark\"");
    assert_eq!(s_old.server_seq, 3);

    // Equal timestamp returns existing with applied = false.
    let s_eq = store
        .upsert_setting("user-1", "orca_theme", "\"light\"", 2000, "dev-b", 2002)
        .await
        .unwrap();
    assert!(!s_eq.applied);
    assert_eq!(s_eq.value_json, "\"dark\"");
    assert_eq!(s_eq.server_seq, 3);

    // Secret field rejected by store validation guard.
    assert!(matches!(
        store
            .upsert_setting(
                "user-1",
                "orca_ai_agent_config_v1",
                r#"{"apiKey":"sk-secret"}"#,
                3000,
                "dev-a",
                3000,
            )
            .await,
        Err(StoreError::InvalidInput(_))
    ));

    // 3. Thread LWW + tombstone propagation.
    let t1 = store
        .upsert_thread(
            "user-1",
            &UpsertAiThreadRequest {
                id: "thread-1".to_string(),
                title: "BTC Setup".to_string(),
                symbol_hint: Some("BTCUSDT".to_string()),
                timeframe_hint: Some("1h".to_string()),
                archived_at_ms: None,
                deleted_at_ms: None,
                created_at_ms: 3000,
                updated_at_ms: 3000,
                origin_device_id: "dev-a".to_string(),
            },
            3000,
        )
        .await
        .unwrap();
    assert!(t1.applied);
    assert_eq!(t1.thread.server_seq, 4);

    let t_stale = store
        .upsert_thread(
            "user-1",
            &UpsertAiThreadRequest {
                id: "thread-1".to_string(),
                title: "Old Title".to_string(),
                symbol_hint: None,
                timeframe_hint: None,
                archived_at_ms: None,
                deleted_at_ms: None,
                created_at_ms: 2500,
                updated_at_ms: 2500,
                origin_device_id: "dev-b".to_string(),
            },
            3001,
        )
        .await
        .unwrap();
    assert!(!t_stale.applied);
    assert_eq!(t_stale.thread.title, "BTC Setup");

    // Cross-user thread upsert rejected.
    assert!(matches!(
        store
            .upsert_thread(
                "user-2",
                &UpsertAiThreadRequest {
                    id: "thread-1".to_string(),
                    title: "Hijack".to_string(),
                    symbol_hint: None,
                    timeframe_hint: None,
                    archived_at_ms: None,
                    deleted_at_ms: None,
                    created_at_ms: 4000,
                    updated_at_ms: 4000,
                    origin_device_id: "dev-x".to_string(),
                },
                4000,
            )
            .await,
        Err(StoreError::Forbidden(_))
    ));

    // 4. Media pending vs ready + cross-user ownership check on append_message.
    store
        .create_pending_media(&CreatePendingMediaInput {
            id: "media-u1-pending".to_string(),
            owner_user_id: "user-1".to_string(),
            visibility: MediaVisibility::Private,
            object_key: "private/user-1/media-u1-pending.png".to_string(),
            mime_type: "image/png".to_string(),
            sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            size_bytes: 128,
            width: Some(10),
            height: Some(10),
            chart_meta: None,
            created_at_ms: 3100,
        })
        .await
        .unwrap();

    store
        .create_pending_media(&CreatePendingMediaInput {
            id: "media-u2-ready".to_string(),
            owner_user_id: "user-2".to_string(),
            visibility: MediaVisibility::Private,
            object_key: "private/user-2/media-u2-ready.png".to_string(),
            mime_type: "image/png".to_string(),
            sha256: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
            size_bytes: 256,
            width: Some(20),
            height: Some(20),
            chart_meta: None,
            created_at_ms: 3101,
        })
        .await
        .unwrap();
    let u2_commit = store
        .commit_media_ready(&CommitMediaInput {
            media_id: "media-u2-ready".to_string(),
            user_id: "user-2".to_string(),
            width: 20,
            height: 20,
            size_bytes: 256,
            sha256: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
            origin_device_id: "dev-2".to_string(),
            now_ms: 3102,
        })
        .await
        .unwrap();
    assert!(u2_commit.applied);
    assert_eq!(u2_commit.response.status, MediaStatus::Ready);

    // Unready media owned by user-1 fails.
    let pending_att = ChatAttachmentDto {
        media_id: "media-u1-pending".to_string(),
        mime_type: "image/png".to_string(),
        width: Some(10),
        height: Some(10),
        size_bytes: 128,
        file_name: Some("chart.png".to_string()),
        chart_meta: None,
    };
    assert!(matches!(
        store
            .append_message(
                "user-1",
                &AppendAiMessageRequest {
                    id: "msg-pending".to_string(),
                    thread_id: "thread-1".to_string(),
                    role: "user".to_string(),
                    content: "Analyze this".to_string(),
                    thought: None,
                    calls: vec![],
                    attachments: vec![pending_att.clone()],
                    created_at_ms: 3200,
                    origin_device_id: "dev-a".to_string(),
                },
                3200,
            )
            .await,
        Err(StoreError::MediaNotReady(_))
    ));

    // Ready media owned by user-2 fails for user-1.
    let cross_user_att = ChatAttachmentDto {
        media_id: "media-u2-ready".to_string(),
        mime_type: "image/png".to_string(),
        width: Some(20),
        height: Some(20),
        size_bytes: 256,
        file_name: Some("other.png".to_string()),
        chart_meta: None,
    };
    assert!(matches!(
        store
            .append_message(
                "user-1",
                &AppendAiMessageRequest {
                    id: "msg-cross-user".to_string(),
                    thread_id: "thread-1".to_string(),
                    role: "user".to_string(),
                    content: "Steal this".to_string(),
                    thought: None,
                    calls: vec![],
                    attachments: vec![cross_user_att],
                    created_at_ms: 3201,
                    origin_device_id: "dev-a".to_string(),
                },
                3201,
            )
            .await,
        Err(StoreError::MediaNotReady(_))
    ));

    // Commit user-1 media, then append message succeeds and duplicate UUID is idempotent.
    let commit1 = store
        .commit_media_ready(&CommitMediaInput {
            media_id: "media-u1-pending".to_string(),
            user_id: "user-1".to_string(),
            width: 10,
            height: 10,
            size_bytes: 128,
            sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            origin_device_id: "dev-a".to_string(),
            now_ms: 3250,
        })
        .await
        .unwrap();
    assert!(commit1.applied);
    assert_eq!(commit1.response.server_seq, 5);

    // Repeating commit is idempotent.
    let commit1_dup = store
        .commit_media_ready(&CommitMediaInput {
            media_id: "media-u1-pending".to_string(),
            user_id: "user-1".to_string(),
            width: 10,
            height: 10,
            size_bytes: 128,
            sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            origin_device_id: "dev-a".to_string(),
            now_ms: 3251,
        })
        .await
        .unwrap();
    assert!(!commit1_dup.applied);
    assert_eq!(commit1_dup.response.server_seq, 5);

    let msg_req = AppendAiMessageRequest {
        id: "msg-1".to_string(),
        thread_id: "thread-1".to_string(),
        role: "user".to_string(),
        content: "Analyze BTC".to_string(),
        thought: None,
        calls: vec![],
        attachments: vec![pending_att],
        created_at_ms: 3300,
        origin_device_id: "dev-a".to_string(),
    };
    let m1 = store.append_message("user-1", &msg_req, 3300).await.unwrap();
    assert!(m1.inserted);
    assert_eq!(m1.message.server_seq, 6);

    let m1_dup = store.append_message("user-1", &msg_req, 3301).await.unwrap();
    assert!(!m1_dup.inserted);
    assert_eq!(m1_dup.message.server_seq, 6);
    assert_eq!(
        store
            .list_thread_messages("user-1", "thread-1")
            .await
            .unwrap()
            .len(),
        1
    );

    // Soft-delete message and thread tombstone.
    let del_msg = store
        .delete_message("user-1", "msg-1", "dev-b", 3400)
        .await
        .unwrap();
    assert_eq!(del_msg.server_seq, 7);
    assert_eq!(del_msg.deleted_at_ms, 3400);

    let t_del = store
        .upsert_thread(
            "user-1",
            &UpsertAiThreadRequest {
                id: "thread-1".to_string(),
                title: "BTC Setup".to_string(),
                symbol_hint: Some("BTCUSDT".to_string()),
                timeframe_hint: Some("1h".to_string()),
                archived_at_ms: None,
                deleted_at_ms: Some(3500),
                created_at_ms: 3000,
                updated_at_ms: 3500,
                origin_device_id: "dev-b".to_string(),
            },
            3500,
        )
        .await
        .unwrap();
    assert!(t_del.applied);
    assert_eq!(t_del.thread.deleted_at_ms, Some(3500));
    assert_eq!(t_del.thread.server_seq, 8);

    // 5. Delta changelog ordering, pagination, tombstone op, and compaction -> ResyncRequired.
    let page1 = store.get_changes("user-1", 0, 5).await.unwrap();
    assert_eq!(page1.latest_seq, 8);
    assert!(page1.has_more);
    assert_eq!(
        page1.changes.iter().map(|c| c.seq).collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5]
    );

    let page2 = store.get_changes("user-1", 5, 5).await.unwrap();
    assert!(!page2.has_more);
    assert_eq!(
        page2.changes.iter().map(|c| c.seq).collect::<Vec<_>>(),
        vec![6, 7, 8]
    );
    assert_eq!(page2.changes[2].entity_type, SyncEntityType::AiThread);
    assert_eq!(page2.changes[2].op, SyncOp::Delete);

    let min_retained = store.compact_changelog_for_user("user-1", 2).await.unwrap();
    assert_eq!(min_retained, 6);
    assert!(matches!(
        store.get_changes("user-1", 5, 10).await,
        Err(StoreError::ResyncRequired {
            min_retained_seq: 6,
            latest_seq: 8
        })
    ));
    let tail = store.get_changes("user-1", 6, 10).await.unwrap();
    assert_eq!(
        tail.changes.iter().map(|c| c.seq).collect::<Vec<_>>(),
        vec![7, 8]
    );

    // Bootstrap still returns complete snapshot for user-1 and nothing from user-2.
    let boot = store.bootstrap("user-1").await.unwrap();
    assert_eq!(boot.user_id, "user-1");
    assert_eq!(boot.latest_seq, 8);
    assert_eq!(boot.vault, Some(env_v2));
    assert_eq!(boot.settings.len(), 1);
    assert_eq!(boot.ai_threads.len(), 1);
    assert_eq!(boot.ai_threads[0].deleted_at_ms, Some(3500));
    assert_eq!(boot.ai_messages.len(), 1);
    assert_eq!(boot.ai_messages[0].deleted_at_ms, Some(3400));

    // Delete vault removes ciphertext and advances seq; repeated delete is a no-op.
    let dv1 = store.delete_vault("user-1", "dev-a", 3600).await.unwrap();
    assert!(dv1.deleted);
    assert_eq!(dv1.server_seq, 9);
    assert_eq!(store.get_vault("user-1").await.unwrap(), None);

    let dv2 = store.delete_vault("user-1", "dev-a", 3601).await.unwrap();
    assert!(!dv2.deleted);
    assert_eq!(dv2.server_seq, 9);
}

#[tokio::test]
async fn test_memory_broker_delivers_only_to_matching_user() {
    let broker = MemorySyncBroker::new();
    assert_eq!(broker.active_user_count(), 0);

    let mut sub1 = broker.subscribe("user-1");
    let mut sub2 = broker.subscribe("user-2");
    assert_eq!(broker.active_user_count(), 2);

    let event = SyncWsEvent::SyncChanged {
        seq: 42,
        entity_type: SyncEntityType::Setting,
        entity_id: "orca_theme".to_string(),
        origin_device_id: "dev-a".to_string(),
        created_at_ms: 1_798_086_000_000,
    };
    broker.publish("user-1", event.clone());

    let got = tokio::time::timeout(std::time::Duration::from_millis(200), sub1.recv())
        .await
        .expect("user-1 should receive event promptly")
        .expect("broadcast receive succeeds");
    assert_eq!(got, event);

    let user2_res = tokio::time::timeout(std::time::Duration::from_millis(50), sub2.recv()).await;
    assert!(user2_res.is_err(), "user-2 must not receive user-1 event");

    // Dropping receivers automatically cleans up per-user broadcast channels.
    drop(sub1);
    assert_eq!(broker.active_user_count(), 1);
    drop(sub2);
    assert_eq!(broker.active_user_count(), 0);
}
