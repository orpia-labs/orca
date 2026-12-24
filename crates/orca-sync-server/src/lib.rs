pub mod auth;
pub mod broker;
pub mod config;
pub mod media;
pub mod rate_limit;
pub mod routes;
pub mod store;

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::routing::{delete, get, post, put};
use axum::Router;
use orca_sync_protocol::{MAX_MEDIA_BYTES, MAX_VAULT_ENVELOPE_BYTES};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::auth::{
    AuthVerifier, GatewaySignedHeaderVerifier, StaticDevTokensVerifier, UpstreamIntrospectVerifier,
};
use crate::broker::memory::MemorySyncBroker;
use crate::broker::SyncBroker;
use crate::config::{AuthMode, ServerConfig};
use crate::media::local::LocalMediaStore;
use crate::media::MediaStore;
use crate::rate_limit::RateLimiter;
use crate::routes::media::MediaLockMap;
use crate::routes::ws::WsConfig;
use crate::store::sqlite::SqliteSyncStore;
use crate::store::SyncStore;

pub struct AppState {
    pub config: ServerConfig,
    pub auth: Arc<dyn AuthVerifier>,
    pub store: Arc<dyn SyncStore>,
    pub media: Arc<dyn MediaStore>,
    pub media_locks: Arc<MediaLockMap>,
    pub broker: Arc<dyn SyncBroker>,
    pub rate_limiter: Arc<RateLimiter>,
    pub ws_config: WsConfig,
}

pub fn build_app_state(config: ServerConfig) -> Result<Arc<AppState>, String> {
    config.validate().map_err(|e| e.to_string())?;

    let auth: Arc<dyn AuthVerifier> = match &config.auth_mode {
        AuthMode::GatewaySignedHeader { hmac_secret } => Arc::new(
            GatewaySignedHeaderVerifier::new(hmac_secret.as_bytes().to_vec()),
        ),
        AuthMode::UpstreamIntrospect {
            introspect_url,
            user_id_pointer,
        } => Arc::new(
            UpstreamIntrospectVerifier::new(introspect_url.clone(), user_id_pointer.clone())
                .map_err(|e| e.to_string())?,
        ),
        AuthMode::StaticDevTokens { tokens } => Arc::new(
            StaticDevTokensVerifier::new(tokens.clone(), config.allow_dev_tokens)
                .map_err(|e| e.to_string())?,
        ),
    };

    let store: Arc<dyn SyncStore> = if config.sqlite_path.as_os_str() == ":memory:" {
        Arc::new(SqliteSyncStore::open_in_memory().map_err(|e| e.to_string())?)
    } else {
        Arc::new(SqliteSyncStore::open(&config.sqlite_path).map_err(|e| e.to_string())?)
    };

    let media: Arc<dyn MediaStore> = Arc::new(
        LocalMediaStore::new(
            &config.media_dir,
            config.media_signing_secret.as_bytes().to_vec(),
        )
        .map_err(|e| e.to_string())?,
    );

    let broker: Arc<dyn SyncBroker> = Arc::new(MemorySyncBroker::new());
    let rate_limiter = Arc::new(RateLimiter::new(
        config.rate_limit_vault_per_min,
        config.rate_limit_media_per_min,
        config.rate_limit_general_per_min,
    ));

    Ok(Arc::new(AppState {
        config,
        auth,
        store,
        media,
        media_locks: Arc::new(MediaLockMap::new()),
        broker,
        rate_limiter,
        ws_config: WsConfig::default(),
    }))
}

pub fn build_router(state: Arc<AppState>) -> Router {
    let vault_routes = Router::new()
        .route(
            "/api/v1/sync/vault",
            get(routes::vault::get_vault)
                .put(routes::vault::put_vault)
                .delete(routes::vault::delete_vault),
        )
        .layer(DefaultBodyLimit::max(MAX_VAULT_ENVELOPE_BYTES));

    let settings_routes = Router::new()
        .route(
            "/api/v1/sync/settings/{key}",
            put(routes::settings::upsert_setting),
        )
        .layer(DefaultBodyLimit::max(MAX_VAULT_ENVELOPE_BYTES));

    let media_upload_routes = Router::new()
        .route(
            "/api/v1/media/upload/{media_id}",
            put(routes::media::upload_media),
        )
        .layer(DefaultBodyLimit::max(MAX_MEDIA_BYTES));

    let general_routes = Router::new()
        .route("/healthz", get(routes::sync::healthz))
        .route("/api/v1/sync/bootstrap", get(routes::sync::bootstrap))
        .route("/api/v1/sync/changes", get(routes::sync::changes))
        .route("/api/v1/sync/ai/threads", post(routes::ai::upsert_thread))
        .route(
            "/api/v1/sync/ai/threads/{id}/messages",
            get(routes::ai::list_thread_messages),
        )
        .route("/api/v1/sync/ai/messages", post(routes::ai::append_message))
        .route(
            "/api/v1/sync/ai/messages/{id}",
            delete(routes::ai::delete_message),
        )
        .route(
            "/api/v1/media/presign-upload",
            post(routes::media::presign_upload),
        )
        .route(
            "/api/v1/media/{media_id}/commit",
            post(routes::media::commit_media),
        )
        .route(
            "/api/v1/media/{media_id}",
            get(routes::media::get_media_metadata),
        )
        .route(
            "/api/v1/media/download/{media_id}",
            get(routes::media::download_media),
        )
        .route("/api/v1/sync/ws", get(routes::ws::sync_ws))
        .layer(DefaultBodyLimit::max(routes::GENERAL_BODY_LIMIT));

    Router::new()
        .merge(vault_routes)
        .merge(settings_routes)
        .merge(media_upload_routes)
        .merge(general_routes)
        .with_state(state)
}

pub struct TestServer {
    pub addr: SocketAddr,
    pub base_url: String,
    pub state: Arc<AppState>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

impl TestServer {
    pub fn ws_url(&self) -> String {
        format!("ws://{}/api/v1/sync/ws", self.addr)
    }

    pub async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

pub async fn spawn_test_server(config: ServerConfig) -> Result<TestServer, String> {
    let state = build_app_state(config)?;
    spawn_test_server_with_state(state).await
}

pub async fn spawn_test_server_with_state(state: Arc<AppState>) -> Result<TestServer, String> {
    let listener = TcpListener::bind(&state.config.bind_addr)
        .await
        .map_err(|e| format!("Failed to bind test server listener: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("Failed to read test server address: {e}"))?;
    let router = build_router(Arc::clone(&state));
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await;
    });

    Ok(TestServer {
        addr,
        base_url: format!("http://{addr}"),
        state,
        shutdown_tx: Some(shutdown_tx),
        task: Some(task),
    })
}
