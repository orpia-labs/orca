use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub mod ai_agent;
pub mod ai_credentials;
pub mod alert_delivery;
pub mod audio;
pub mod auth;
pub mod chart_history;
pub mod community;
pub mod daily_change;
pub mod db;
pub mod discord_rpc;
pub mod econ;
pub mod econ_store;
pub mod ffmpeg;
pub mod flights;
pub mod footprint;
pub mod maritime;
pub mod market_fallback;
pub mod market_ipc;
pub mod news_reader;
pub mod paths;
pub mod pia;
pub mod piascript;
pub mod private_analytics;
pub mod sentiment;
pub mod sync;
pub mod tls;
pub mod treasury;
pub mod updater;
pub mod us_liquidity;
pub mod ytdlp;

pub use auth::AuthProfile;
pub use db::Database;
pub use market_fallback::MarketFallback;
pub use market_ipc::TickHub;
pub use paths::AppPaths;
pub use pia::PiaService;

/// Repaint hook invoked whenever background core state changes require a UI frame.
pub type RepaintHook = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct CatalogSymbol {
    pub symbol: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub asset_type: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub exchange: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub icon_hash: Option<String>,
}

/// High-level events pushed from [`CoreServices`] to the frontend shell.
#[derive(Debug, Clone, PartialEq)]
pub enum CoreEvent {
    AuthChanged(Option<AuthProfile>),
    RealtimeConnected(bool),
    TicksUpdated,
    CandlesLoaded {
        symbol: String,
        timeframe: String,
        bars: Vec<serde_json::Value>,
        source: String,
    },
    SymbolsLoaded(Vec<String>),
    SymbolCatalogLoaded(Vec<CatalogSymbol>),
    PricesLoaded(serde_json::Value),
    OrderbookLoaded {
        symbol: String,
        result: Result<market_ipc::OrderBookSnapshot, String>,
    },
    NewsLoaded(serde_json::Value),
    SocialPostsLoaded(serde_json::Value),
    CalendarLoaded(serde_json::Value),
    UsLiquidityLoaded(serde_json::Value),
    FearGreedLoaded(serde_json::Value),
    TreasuryLoaded(crate::treasury::TreasuryQuote),
    MaritimeLoaded(Result<serde_json::Value, String>),
    FlightsLoaded(Result<serde_json::Value, String>),
    FootprintLoaded {
        symbol: String,
        resolution: String,
        payload: serde_json::Value,
    },
    DailyChangeLoaded {
        symbol: String,
        baseline_close: Option<f64>,
        spark_closes: Vec<f64>,
        ok: bool,
    },
    MediaRuntimeReady {
        ffmpeg: Option<std::path::PathBuf>,
        ffplay: Option<std::path::PathBuf>,
        ytdlp: Option<std::path::PathBuf>,
        error: Option<String>,
    },
    LocaleDetected(crate::news_reader::DetectedLocale),
    NewsArticleFetched {
        article_id: String,
        result: Result<crate::news_reader::FetchedArticle, String>,
    },
    NewsArticleTranslated {
        article_id: String,
        target_lang: String,
        title: Result<crate::news_reader::TranslateResponse, String>,
        body: Result<crate::news_reader::TranslateResponse, String>,
    },
    DiscordStatusUpdated(crate::discord_rpc::DiscordRpcStatus),
    AiConnectionTested {
        ok: bool,
        latency_ms: u64,
        message: String,
    },
    AiAgentProgress {
        run_id: u64,
        status: String,
        calls: Vec<crate::ai_agent::AgentToolCallTrace>,
    },
    AiAgentChartCommand {
        run_id: u64,
        slot: Option<usize>,
        command: crate::ai_agent::AiChartCommand,
    },
    AiPromptSaved {
        run_id: u64,
        message: Box<crate::ai_agent::AgentChatMessage>,
    },
    AiPromptSaveFailed {
        run_id: u64,
        prompt: String,
    },
    AiReplySaveFinished {
        run_id: u64,
        message_id: String,
        saved: bool,
    },
    AiAgentCompleted {
        run_id: u64,
        content: String,
        thought: Option<String>,
        calls: Vec<crate::ai_agent::AgentToolCallTrace>,
    },
    AiAgentFailed {
        run_id: u64,
        error: String,
    },
    ResearchLoaded {
        request_key: String,
        result: Result<serde_json::Value, String>,
    },
    UpdateChecked {
        silent: bool,
        result: Result<crate::updater::UpdateCheckResult, String>,
    },
    UpdateDownloadProgress {
        downloaded: u64,
        total: Option<u64>,
    },
    UpdateDownloadFinished(Result<std::path::PathBuf, String>),
    AlertDeliveryFinished {
        summary: String,
        ok: bool,
    },
    EconUpdated(econ::EconEvent),
    EconSeriesUpdated {
        request: u64,
        event: econ::EconEvent,
    },
    SyncStatusChanged(crate::sync::SyncStatusSnapshot),
    VaultStateChanged(crate::sync::VaultState),
    SyncSettingsApplied {
        keys: Vec<String>,
    },
    AiThreadsUpdated,
    AiMediaReady {
        media_id: String,
        path: std::path::PathBuf,
    },
    CommunityIdeasLoaded {
        ideas: Vec<community::CommunityIdea>,
        bookmarks_only: bool,
    },
    CommunityIdeaPublished(community::CommunityIdea),
    CommunityIdeaUpdated(community::CommunityIdea),
    CommunityIdeaDeleted(String),
    CommunityMediaLoaded {
        media_id: String,
        bytes: Result<Vec<u8>, String>,
    },
    CommunityCommentsLoaded {
        idea_id: String,
        comments: Vec<community::CommunityComment>,
        summary: Option<community::IdeaReactionSummary>,
    },
    CommunityCommentPosted(community::CommunityComment),
    CommunityReactionUpdated {
        idea_id: String,
        summary: community::IdeaReactionSummary,
    },
    CommunityRoomMessagesLoaded {
        room: String,
        messages: Vec<community::CommunityRoomMessage>,
    },
    CommunityRoomMessagePosted(community::CommunityRoomMessage),
    CommunityRoomStreamBatch {
        room: String,
        messages: Vec<community::CommunityRoomMessage>,
    },
    CommunityRoomStreamStatus {
        room: String,
        state: community::CommunityStreamState,
    },
    CommunityNotice(String),
    CommunityError(String),
    ChartDrawingsSynced {
        symbol: String,
        drawings_json: String,
        updated_at_ms: i64,
    },
    Error(String),
}

fn push_event(
    events: &Mutex<Vec<CoreEvent>>,
    repaint: &(dyn Fn() + Send + Sync),
    event: CoreEvent,
) {
    {
        let mut guard = match events.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.push(event);
    }
    repaint();
}

/// Cloneable handle for pushing [`CoreEvent`] items without owning [`CoreServices`] or its Tokio runtime.
#[derive(Clone)]
pub struct EventSink {
    events: Arc<Mutex<Vec<CoreEvent>>>,
    repaint: RepaintHook,
}

impl EventSink {
    fn new(repaint: RepaintHook) -> Self {
        Self {
            events: Arc::new(Mutex::new(Vec::new())),
            repaint,
        }
    }

    #[doc(hidden)]
    pub fn new_for_test(repaint: RepaintHook) -> Self {
        Self::new(repaint)
    }

    /// Enqueues a [`CoreEvent`] and notifies the UI repaint hook.
    pub fn emit(&self, event: CoreEvent) {
        push_event(&self.events, &*self.repaint, event);
    }

    /// Drains all queued [`CoreEvent`] items in FIFO order.
    pub fn drain(&self) -> Vec<CoreEvent> {
        let mut guard = match self.events.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        std::mem::take(&mut *guard)
    }
}

fn map_realtime_event(event: &pia::RealtimeEvent) -> Option<CoreEvent> {
    match event {
        pia::RealtimeEvent::Connected => Some(CoreEvent::RealtimeConnected(true)),
        pia::RealtimeEvent::Disconnected(_) => Some(CoreEvent::RealtimeConnected(false)),
        pia::RealtimeEvent::TickBatch { ticks, .. } if !ticks.is_empty() => {
            Some(CoreEvent::TicksUpdated)
        }
        pia::RealtimeEvent::Orderbook(book) => {
            let symbol = book.symbol.trim();
            if symbol.is_empty() {
                return None;
            }
            Some(CoreEvent::OrderbookLoaded {
                symbol: symbol.to_string(),
                result: Ok(book.clone()),
            })
        }
        pia::RealtimeEvent::TickBatch { .. } | pia::RealtimeEvent::Status(_) => None,
    }
}

/// Unified pure-Rust backend services facade shared by UI shells.
pub struct CoreServices {
    paths: AppPaths,
    runtime: Mutex<Option<tokio::runtime::Runtime>>,
    runtime_handle: tokio::runtime::Handle,
    cancel: Arc<AtomicBool>,
    db: Arc<Database>,
    pia: Arc<PiaService>,
    ticks: Arc<TickHub>,
    fallback: Arc<MarketFallback>,
    treasury: Arc<treasury::TreasuryFeed>,
    discord: Arc<discord_rpc::DiscordRpc>,
    econ: Arc<econ::EconService>,
    sync: Arc<sync::SyncService>,
    community_ws_cancel: Mutex<Option<Arc<AtomicBool>>>,
    events: EventSink,
}

impl CoreServices {
    /// Initializes TLS, isolated SQLite storage, the Tokio runtime, and all backend services.
    pub fn new(paths: AppPaths, repaint: RepaintHook) -> Result<Self, String> {
        tls::initialize();

        let db = if std::env::var("ORCA_DB_TAKEOVER").as_deref() == Ok("1") {
            Arc::new(Database::takeover_legacy_with_backup(&paths)?)
        } else {
            Arc::new(Database::open_isolated(&paths)?)
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("orca-core-rt")
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        let runtime_handle = runtime.handle().clone();

        let ticks = Arc::new(TickHub::new(Arc::clone(&repaint)));
        let pia = Arc::new(PiaService::new(Arc::clone(&ticks)));
        let events = EventSink::new(repaint);
        let cancel = Arc::new(AtomicBool::new(false));

        let listener_sink = events.clone();
        pia.add_listener(Arc::new(move |realtime_event| {
            if let Some(core_event) = map_realtime_event(realtime_event) {
                listener_sink.emit(core_event);
            }
        }));

        let fallback = Arc::new(MarketFallback::new());
        let treasury = Arc::new(treasury::TreasuryFeed::new());
        let discord = Arc::new(discord_rpc::DiscordRpc::new());
        let econ = Arc::new(econ::EconService::new(Arc::clone(&db), &paths));
        let sync = Arc::new(sync::SyncService::new(
            Arc::clone(&db),
            &paths,
            runtime_handle.clone(),
            events.clone(),
        ));

        Ok(Self {
            paths,
            runtime: Mutex::new(Some(runtime)),
            runtime_handle,
            cancel,
            db,
            pia,
            ticks,
            fallback,
            treasury,
            discord,
            econ,
            sync,
            community_ws_cancel: Mutex::new(None),
            events,
        })
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn runtime_handle(&self) -> tokio::runtime::Handle {
        self.runtime_handle.clone()
    }

    pub fn event_sink(&self) -> EventSink {
        self.events.clone()
    }

    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// Spawns an asynchronous task on the core runtime if it has not been shut down.
    pub fn spawn<F>(&self, future: F) -> Option<tokio::task::JoinHandle<F::Output>>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        if self.is_cancelled() {
            return None;
        }
        let guard = match self.runtime.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.as_ref().map(|rt| rt.spawn(future))
    }

    /// Spawns a blocking task on the core runtime if it has not been shut down.
    pub fn spawn_blocking<F, R>(&self, func: F) -> Option<tokio::task::JoinHandle<R>>
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        if self.is_cancelled() {
            return None;
        }
        let guard = match self.runtime.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.as_ref().map(|rt| rt.spawn_blocking(func))
    }

    /// Runs a future to completion on the core runtime if it has not been shut down.
    pub fn block_on<F: Future>(&self, future: F) -> Result<F::Output, String> {
        if self.is_cancelled() {
            return Err("CoreServices is shut down".into());
        }
        {
            let guard = match self.runtime.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            if guard.is_none() {
                return Err("CoreServices runtime is shut down".into());
            }
        }
        Ok(self.runtime_handle.block_on(future))
    }

    pub fn db(&self) -> &Arc<Database> {
        &self.db
    }

    pub fn pia(&self) -> &Arc<PiaService> {
        &self.pia
    }

    pub fn ticks(&self) -> &Arc<TickHub> {
        &self.ticks
    }

    pub fn fallback(&self) -> &Arc<MarketFallback> {
        &self.fallback
    }

    pub fn treasury(&self) -> &Arc<treasury::TreasuryFeed> {
        &self.treasury
    }

    pub fn discord(&self) -> &Arc<discord_rpc::DiscordRpc> {
        &self.discord
    }

    pub fn econ(&self) -> &Arc<econ::EconService> {
        &self.econ
    }

    pub fn sync(&self) -> &Arc<sync::SyncService> {
        &self.sync
    }

    pub fn stop_community_room_stream(&self) {
        let mut guard = match self.community_ws_cancel.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(flag) = guard.take() {
            flag.store(true, Ordering::SeqCst);
        }
    }

    pub fn fetch_community_ideas(
        &self,
        base_url: String,
        token: String,
        symbol: Option<String>,
        bookmarks_only: bool,
    ) {
        let sink = self.events.clone();
        self.spawn(async move {
            let client = community::CommunityClient::new();
            let result = if bookmarks_only {
                client.list_bookmarks(&base_url, &token, None, 50).await
            } else {
                client
                    .list_ideas(&base_url, &token, symbol.as_deref(), None, 50)
                    .await
            };
            match result {
                Ok(ideas) => sink.emit(CoreEvent::CommunityIdeasLoaded {
                    ideas,
                    bookmarks_only,
                }),
                Err(err) => sink.emit(CoreEvent::CommunityError(err)),
            }
        });
    }

    pub fn publish_community_idea(
        &self,
        base_url: String,
        token: String,
        mut req: community::CreateIdeaRequest,
        chart_snapshot: Option<(Vec<u8>, Option<orca_sync_protocol::dto::ChartSnapshotMeta>)>,
    ) {
        let sink = self.events.clone();
        let cache_dir = self.paths.app_data_dir().join("cache").join("community-media");
        self.spawn(async move {
            let client = community::CommunityClient::new();
            if let Some((raw_bytes, chart_meta)) = chart_snapshot {
                match client
                    .upload_chart_snapshot(
                        &base_url,
                        &token,
                        "orca-desktop-community",
                        &raw_bytes,
                        chart_meta,
                    )
                    .await
                {
                    Ok((media_id, norm_bytes)) => {
                        let _ = std::fs::create_dir_all(&cache_dir);
                        let cache_path = cache_dir.join(format!("{media_id}.img"));
                        let _ = std::fs::write(&cache_path, &norm_bytes);
                        req.chart_media_id = Some(media_id.clone());
                        sink.emit(CoreEvent::CommunityMediaLoaded {
                            media_id,
                            bytes: Ok(norm_bytes),
                        });
                    }
                    Err(err) => {
                        sink.emit(CoreEvent::CommunityError(err));
                        return;
                    }
                }
            }
            match client.create_idea(&base_url, &token, &req).await {
                Ok(idea) => sink.emit(CoreEvent::CommunityIdeaPublished(idea)),
                Err(err) => sink.emit(CoreEvent::CommunityError(err)),
            }
        });
    }

    pub fn update_community_idea(
        &self,
        base_url: String,
        token: String,
        idea_id: String,
        mut req: community::UpdateIdeaRequest,
        chart_snapshot: Option<(Vec<u8>, Option<orca_sync_protocol::dto::ChartSnapshotMeta>)>,
    ) {
        let sink = self.events.clone();
        let cache_dir = self.paths.app_data_dir().join("cache").join("community-media");
        self.spawn(async move {
            let client = community::CommunityClient::new();
            if let Some((raw_bytes, chart_meta)) = chart_snapshot {
                match client
                    .upload_chart_snapshot(
                        &base_url,
                        &token,
                        "orca-desktop-community",
                        &raw_bytes,
                        chart_meta,
                    )
                    .await
                {
                    Ok((media_id, norm_bytes)) => {
                        let _ = std::fs::create_dir_all(&cache_dir);
                        let cache_path = cache_dir.join(format!("{media_id}.img"));
                        let _ = std::fs::write(&cache_path, &norm_bytes);
                        req.chart_media_id = Some(media_id.clone());
                        req.clear_chart_media = false;
                        sink.emit(CoreEvent::CommunityMediaLoaded {
                            media_id,
                            bytes: Ok(norm_bytes),
                        });
                    }
                    Err(err) => {
                        sink.emit(CoreEvent::CommunityError(err));
                        return;
                    }
                }
            }
            match client.update_idea(&base_url, &token, &idea_id, &req).await {
                Ok(idea) => sink.emit(CoreEvent::CommunityIdeaUpdated(idea)),
                Err(err) => sink.emit(CoreEvent::CommunityError(err)),
            }
        });
    }

    pub fn delete_community_idea(&self, base_url: String, token: String, idea_id: String) {
        let sink = self.events.clone();
        self.spawn(async move {
            match community::CommunityClient::new()
                .delete_idea(&base_url, &token, &idea_id)
                .await
            {
                Ok(()) => sink.emit(CoreEvent::CommunityIdeaDeleted(idea_id)),
                Err(err) => sink.emit(CoreEvent::CommunityError(err)),
            }
        });
    }

    pub fn fetch_community_media(&self, base_url: String, token: String, media_id: String) {
        let sink = self.events.clone();
        let cache_dir = self.paths.app_data_dir().join("cache").join("community-media");
        self.spawn(async move {
            let Ok(parsed) = uuid::Uuid::parse_str(media_id.trim()) else {
                sink.emit(CoreEvent::CommunityMediaLoaded {
                    media_id,
                    bytes: Err("Invalid chart image identifier.".to_string()),
                });
                return;
            };
            let canonical_id = parsed.hyphenated().to_string();
            let cache_path = cache_dir.join(format!("{canonical_id}.img"));
            if let Ok(meta) = std::fs::metadata(&cache_path) {
                if meta.is_file() && meta.len() <= orca_sync_protocol::MAX_MEDIA_BYTES as u64 {
                    if let Ok(bytes) = std::fs::read(&cache_path) {
                        sink.emit(CoreEvent::CommunityMediaLoaded {
                            media_id,
                            bytes: Ok(bytes),
                        });
                        return;
                    }
                }
            }
            match community::CommunityClient::new()
                .download_chart_snapshot(&base_url, &token, "orca-desktop-community", &canonical_id)
                .await
            {
                Ok(bytes) => {
                    let _ = std::fs::create_dir_all(&cache_dir);
                    let _ = std::fs::write(&cache_path, &bytes);
                    sink.emit(CoreEvent::CommunityMediaLoaded {
                        media_id,
                        bytes: Ok(bytes),
                    });
                }
                Err(err) => sink.emit(CoreEvent::CommunityMediaLoaded {
                    media_id,
                    bytes: Err(err),
                }),
            }
        });
    }

    pub fn fetch_community_idea_detail(&self, base_url: String, token: String, idea_id: String) {
        let sink = self.events.clone();
        self.spawn(async move {
            let client = community::CommunityClient::new();
            let comments = client
                .list_comments(&base_url, &token, &idea_id, None, 100)
                .await;
            let summary = client
                .get_reaction_summary(&base_url, &token, &idea_id)
                .await
                .ok();
            match comments {
                Ok(comments) => sink.emit(CoreEvent::CommunityCommentsLoaded {
                    idea_id,
                    comments,
                    summary,
                }),
                Err(err) => sink.emit(CoreEvent::CommunityError(err)),
            }
        });
    }

    pub fn post_community_comment(
        &self,
        base_url: String,
        token: String,
        idea_id: String,
        req: community::CreateCommentRequest,
    ) {
        let sink = self.events.clone();
        self.spawn(async move {
            match community::CommunityClient::new()
                .create_comment(&base_url, &token, &idea_id, &req)
                .await
            {
                Ok(comment) => sink.emit(CoreEvent::CommunityCommentPosted(comment)),
                Err(err) => sink.emit(CoreEvent::CommunityError(err)),
            }
        });
    }

    pub fn toggle_community_reaction(
        &self,
        base_url: String,
        token: String,
        idea_id: String,
        enabled: bool,
    ) {
        let sink = self.events.clone();
        self.spawn(async move {
            let client = community::CommunityClient::new();
            if let Err(err) = client
                .set_reaction(&base_url, &token, &idea_id, enabled)
                .await
            {
                sink.emit(CoreEvent::CommunityError(err));
                return;
            }
            match client
                .get_reaction_summary(&base_url, &token, &idea_id)
                .await
            {
                Ok(summary) => sink.emit(CoreEvent::CommunityReactionUpdated { idea_id, summary }),
                Err(err) => sink.emit(CoreEvent::CommunityError(err)),
            }
        });
    }

    pub fn toggle_community_bookmark(
        &self,
        base_url: String,
        token: String,
        idea_id: String,
        enabled: bool,
    ) {
        let sink = self.events.clone();
        self.spawn(async move {
            let client = community::CommunityClient::new();
            if let Err(err) = client
                .set_bookmark(&base_url, &token, &idea_id, enabled)
                .await
            {
                sink.emit(CoreEvent::CommunityError(err));
                return;
            }
            match client
                .get_reaction_summary(&base_url, &token, &idea_id)
                .await
            {
                Ok(summary) => sink.emit(CoreEvent::CommunityReactionUpdated { idea_id, summary }),
                Err(err) => sink.emit(CoreEvent::CommunityError(err)),
            }
        });
    }

    pub fn fetch_community_room_messages(
        &self,
        base_url: String,
        token: String,
        room: String,
        after: Option<i64>,
    ) {
        let sink = self.events.clone();
        self.spawn(async move {
            match community::CommunityClient::new()
                .list_room_messages(&base_url, &token, &room, after, 50)
                .await
            {
                Ok(messages) => {
                    sink.emit(CoreEvent::CommunityRoomMessagesLoaded { room, messages })
                }
                Err(err) => sink.emit(CoreEvent::CommunityError(err)),
            }
        });
    }

    pub fn post_community_room_message(
        &self,
        base_url: String,
        token: String,
        room: String,
        req: community::PostRoomMessageRequest,
    ) {
        let sink = self.events.clone();
        self.spawn(async move {
            match community::CommunityClient::new()
                .post_room_message(&base_url, &token, &room, &req)
                .await
            {
                Ok(msg) => sink.emit(CoreEvent::CommunityRoomMessagePosted(msg)),
                Err(err) => sink.emit(CoreEvent::CommunityError(err)),
            }
        });
    }

    pub fn connect_community_room_stream(
        &self,
        base_url: String,
        token: String,
        room: String,
        after: Option<i64>,
    ) {
        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut guard = match self.community_ws_cancel.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            if let Some(prev) = guard.replace(Arc::clone(&stop)) {
                prev.store(true, Ordering::SeqCst);
            }
        }
        let global_cancel = Arc::clone(&self.cancel);
        let sink = self.events.clone();
        self.spawn(async move {
            let client = community::CommunityClient::new();
            let mut cursor = after;
            let mut backoff_ms = 500u64;
            while !stop.load(Ordering::SeqCst) && !global_cancel.load(Ordering::SeqCst) {
                sink.emit(CoreEvent::CommunityRoomStreamStatus {
                    room: room.clone(),
                    state: community::CommunityStreamState::Connecting,
                });
                match client
                    .connect_room_ws(&base_url, &token, &room, cursor)
                    .await
                {
                    Ok(mut stream) => {
                        backoff_ms = 500;
                        sink.emit(CoreEvent::CommunityRoomStreamStatus {
                            room: room.clone(),
                            state: community::CommunityStreamState::Live,
                        });
                        loop {
                            if stop.load(Ordering::SeqCst) || global_cancel.load(Ordering::SeqCst) {
                                break;
                            }
                            let next = tokio::time::timeout(
                                Duration::from_millis(500),
                                community::CommunityClient::read_room_ws_batch(&mut stream),
                            )
                            .await;
                            match next {
                                Ok(Ok(Some(batch))) => {
                                    if let Some(last) = batch.last() {
                                        cursor = Some(last.seq);
                                    }
                                    if !batch.is_empty() {
                                        sink.emit(CoreEvent::CommunityRoomStreamBatch {
                                            room: room.clone(),
                                            messages: batch,
                                        });
                                    }
                                }
                                Ok(Ok(None)) => break,
                                Ok(Err(err)) => {
                                    if !stop.load(Ordering::SeqCst) {
                                        sink.emit(CoreEvent::CommunityRoomStreamStatus {
                                            room: room.clone(),
                                            state: community::CommunityStreamState::Error(err),
                                        });
                                    }
                                    break;
                                }
                                Err(_) => continue,
                            }
                        }
                    }
                    Err(err) => {
                        if stop.load(Ordering::SeqCst) || global_cancel.load(Ordering::SeqCst) {
                            break;
                        }
                        sink.emit(CoreEvent::CommunityRoomStreamStatus {
                            room: room.clone(),
                            state: community::CommunityStreamState::Error(err),
                        });
                    }
                }
                let mut waited = 0u64;
                while waited < backoff_ms
                    && !stop.load(Ordering::SeqCst)
                    && !global_cancel.load(Ordering::SeqCst)
                {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    waited += 100;
                }
                backoff_ms = (backoff_ms * 2).min(5_000);
            }
            if !stop.load(Ordering::SeqCst) {
                sink.emit(CoreEvent::CommunityRoomStreamStatus {
                    room,
                    state: community::CommunityStreamState::Disconnected,
                });
            }
        });
    }

    pub fn report_community_content(
        &self,
        base_url: String,
        token: String,
        req: community::ReportRequest,
    ) {
        let sink = self.events.clone();
        self.spawn(async move {
            match community::CommunityClient::new()
                .report_content(&base_url, &token, &req)
                .await
            {
                Ok(()) => sink.emit(CoreEvent::CommunityNotice(
                    "Report submitted for moderation review.".to_string(),
                )),
                Err(err) => sink.emit(CoreEvent::CommunityError(err)),
            }
        });
    }

    pub fn set_community_relationship(
        &self,
        base_url: String,
        token: String,
        target_user_id: String,
        action: community::RelationshipAction,
        enabled: bool,
    ) {
        let sink = self.events.clone();
        self.spawn(async move {
            let label = match (action, enabled) {
                (community::RelationshipAction::Block, true) => "User blocked.",
                (community::RelationshipAction::Block, false) => "User unblocked.",
                (community::RelationshipAction::Mute, true) => "User muted.",
                (community::RelationshipAction::Mute, false) => "User unmuted.",
            };
            match community::CommunityClient::new()
                .set_relationship(&base_url, &token, &target_user_id, action, enabled)
                .await
            {
                Ok(()) => sink.emit(CoreEvent::CommunityNotice(label.to_string())),
                Err(err) => sink.emit(CoreEvent::CommunityError(err)),
            }
        });
    }

    /// Drains all queued [`CoreEvent`] items in FIFO order.
    pub fn drain_events(&self) -> Vec<CoreEvent> {
        self.events.drain()
    }

    /// Enqueues a [`CoreEvent`] and notifies the UI repaint hook.
    pub fn emit(&self, event: CoreEvent) {
        self.events.emit(event);
    }

    /// Signals cancellation to background tasks, stops all services, and tears down the runtime cleanly.
    pub fn shutdown(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.pia.shutdown();
        self.treasury.shutdown();
        self.discord.shutdown();
        self.econ.shutdown();
        self.stop_community_room_stream();
        self.sync.shutdown();

        let runtime = {
            let mut guard = match self.runtime.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.take()
        };
        if let Some(rt) = runtime {
            if tokio::runtime::Handle::try_current().is_ok() {
                rt.shutdown_background();
            } else {
                rt.shutdown_timeout(Duration::from_millis(500));
            }
        }
    }
}

impl Drop for CoreServices {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn core_services_initializes_emits_drains_and_shuts_down_cleanly() {
        let tmp = std::env::temp_dir().join(format!("orca-core-test-{}", uuid::Uuid::new_v4()));
        let paths = paths::AppPaths::from_data_dir(tmp.clone());
        let repaints = Arc::new(AtomicUsize::new(0));
        let r = repaints.clone();
        let services = CoreServices::new(
            paths,
            Arc::new(move || {
                r.fetch_add(1, Ordering::SeqCst);
            }),
        )
        .expect("CoreServices::new should succeed");
        services.emit(CoreEvent::RealtimeConnected(true));
        let events = services.drain_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0], CoreEvent::RealtimeConnected(true));
        assert!(services.drain_events().is_empty());
        assert!(repaints.load(Ordering::SeqCst) >= 1);
        services.shutdown();
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn core_services_wires_tick_hub_db_fallback_and_realtime_event_mapping() {
        let tmp = std::env::temp_dir().join(format!("orca-core-test-{}", uuid::Uuid::new_v4()));
        let paths = paths::AppPaths::from_data_dir(tmp.clone());
        let repaints = Arc::new(AtomicUsize::new(0));
        let r = repaints.clone();
        let services = CoreServices::new(
            paths,
            Arc::new(move || {
                r.fetch_add(1, Ordering::SeqCst);
            }),
        )
        .expect("CoreServices::new should succeed");

        // TickHub shares the repaint callback and is linked to PiaService.
        assert!(Arc::ptr_eq(services.ticks(), services.pia().tick_hub()));
        services.ticks().push(market_ipc::MarketTick {
            s: "BTCUSDT_PERP".into(),
            p: 95_000.0,
            t: 1_700_000_000_000,
            v: 1.0,
            d: 1,
            ..Default::default()
        });
        assert!(repaints.load(Ordering::SeqCst) >= 1);
        let drained_ticks = services.ticks().drain();
        assert_eq!(drained_ticks.len(), 1);
        assert_eq!(drained_ticks[0].s, "BTCUSDT_PERP");

        // Database is initialized with migrations and MarketFallback responds on runtime.
        assert!(services.db().schema_version().unwrap() >= 5);
        let ping = services
            .block_on(services.fallback().request("ping", serde_json::json!({})))
            .expect("core runtime should be active")
            .expect("fallback ping should succeed");
        assert_eq!(ping["status"], "ready");

        // Realtime event mapping covers connect, disconnect, and non-empty tick batches.
        assert_eq!(
            map_realtime_event(&pia::RealtimeEvent::Connected),
            Some(CoreEvent::RealtimeConnected(true))
        );
        assert_eq!(
            map_realtime_event(&pia::RealtimeEvent::Disconnected(Some("closed".into()))),
            Some(CoreEvent::RealtimeConnected(false))
        );
        assert_eq!(
            map_realtime_event(&pia::RealtimeEvent::TickBatch {
                ticks: vec![market_ipc::MarketTick::default()],
                active_ticks: vec![],
                other_events: vec![],
            }),
            Some(CoreEvent::TicksUpdated)
        );
        assert_eq!(
            map_realtime_event(&pia::RealtimeEvent::TickBatch {
                ticks: vec![],
                active_ticks: vec![],
                other_events: vec![serde_json::json!({"event": "news.flash"})],
            }),
            None
        );
        let ob_snapshot = market_ipc::OrderBookSnapshot {
            symbol: "BTCUSDT_PERP".into(),
            ..Default::default()
        };
        assert_eq!(
            map_realtime_event(&pia::RealtimeEvent::Orderbook(ob_snapshot.clone())),
            Some(CoreEvent::OrderbookLoaded {
                symbol: "BTCUSDT_PERP".into(),
                result: Ok(ob_snapshot.clone()),
            })
        );
        assert_eq!(
            map_realtime_event(&pia::RealtimeEvent::Orderbook(
                market_ipc::OrderBookSnapshot::default()
            )),
            None
        );

        let f1_events = vec![
            CoreEvent::PricesLoaded(serde_json::json!({"items": []})),
            CoreEvent::OrderbookLoaded {
                symbol: "BTCUSDT_PERP".into(),
                result: Ok(ob_snapshot),
            },
            CoreEvent::NewsLoaded(serde_json::json!({"items": []})),
            CoreEvent::CalendarLoaded(serde_json::json!({"items": []})),
            CoreEvent::UsLiquidityLoaded(serde_json::json!({"net_liquidity": 6.1})),
            CoreEvent::FearGreedLoaded(serde_json::json!({"score": 55})),
            CoreEvent::TreasuryLoaded(treasury::TreasuryQuote::default()),
        ];
        for ev in &f1_events {
            services.emit(ev.clone());
        }
        assert_eq!(services.drain_events(), f1_events);

        services.shutdown();
        services.shutdown();
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn core_services_shutdown_cancels_spawned_tasks_and_drops_cleanly_without_deadlock() {
        let tmp = std::env::temp_dir().join(format!("orca-core-test-{}", uuid::Uuid::new_v4()));
        let paths = paths::AppPaths::from_data_dir(tmp.clone());
        let services =
            Arc::new(CoreServices::new(paths, Arc::new(|| {})).expect("CoreServices::new"));

        let sink = services.event_sink();
        let cancel = services.cancel_flag();
        let weak = Arc::downgrade(&services);
        let task_started = Arc::new(AtomicBool::new(false));
        let task_started_bg = Arc::clone(&task_started);

        let blocking_sink = sink.clone();
        let blocking_cancel = Arc::clone(&cancel);
        services
            .spawn_blocking(move || {
                task_started_bg.store(true, Ordering::SeqCst);
                while !blocking_cancel.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                blocking_sink.emit(CoreEvent::Error("blocking task cancelled".into()));
            })
            .expect("blocking task should spawn");

        let async_cancel = Arc::clone(&cancel);
        let async_weak = weak.clone();
        services
            .spawn(async move {
                while !async_cancel.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                // Confirm Weak does not keep strong CoreServices alive inside runtime tasks.
                let _ = async_weak.strong_count();
            })
            .expect("async task should spawn");

        assert_eq!(Arc::strong_count(&services), 1);

        let wait_start = std::time::Instant::now();
        while !task_started.load(Ordering::SeqCst) {
            assert!(
                wait_start.elapsed() < Duration::from_secs(2),
                "blocking task did not start in time"
            );
            std::thread::sleep(Duration::from_millis(5));
        }

        let shutdown_started = std::time::Instant::now();
        services.shutdown();
        let shutdown_elapsed = shutdown_started.elapsed();
        assert!(
            shutdown_elapsed < Duration::from_millis(500),
            "shutdown took {shutdown_elapsed:?}, expected < 500ms"
        );
        assert!(services.is_cancelled());
        assert!(services.spawn(async {}).is_none());
        assert!(services.spawn_blocking(|| {}).is_none());

        let events = sink.drain();
        assert!(events.iter().any(|ev| matches!(
            ev,
            CoreEvent::Error(msg) if msg == "blocking task cancelled"
        )));

        drop(services);
        assert_eq!(weak.strong_count(), 0);
        let _ = std::fs::remove_dir_all(tmp);
    }
}
