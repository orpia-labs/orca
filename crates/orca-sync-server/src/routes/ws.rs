use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{interval_at, sleep_until, Instant};

use crate::routes::{authenticate, ApiError};
use crate::AppState;

pub const DEFAULT_WS_PING_INTERVAL: Duration = Duration::from_secs(30);
pub const DEFAULT_WS_PONG_TIMEOUT: Duration = Duration::from_secs(60);
const CLOSE_GOING_AWAY: u16 = 1001;
const CLOSE_TRY_AGAIN_LATER: u16 = 1013;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WsConfig {
    pub ping_interval: Duration,
    pub pong_timeout: Duration,
}

impl Default for WsConfig {
    fn default() -> Self {
        Self {
            ping_interval: DEFAULT_WS_PING_INTERVAL,
            pong_timeout: DEFAULT_WS_PONG_TIMEOUT,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct WsQuery {
    pub ticket: Option<String>,
}

pub async fn sync_ws(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<WsQuery>,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    let user = authenticate(
        &state,
        "GET",
        "/api/v1/sync/ws",
        &headers,
        query.ticket.as_deref(),
    )
    .await?;
    Ok(ws.on_upgrade(move |socket| handle_ws(socket, state, user.user_id)))
}

async fn send_close(socket: &mut WebSocket, code: u16, reason: &'static str) {
    let _ = socket
        .send(Message::Close(Some(CloseFrame {
            code,
            reason: reason.into(),
        })))
        .await;
}

async fn handle_ws(mut socket: WebSocket, state: Arc<AppState>, user_id: String) {
    let mut sub = state.broker.subscribe(&user_id);
    let ws_cfg = state.ws_config;
    let mut heartbeat = interval_at(Instant::now() + ws_cfg.ping_interval, ws_cfg.ping_interval);
    let mut pending_ping_since: Option<Instant> = None;

    loop {
        tokio::select! {
            event = sub.recv() => {
                match event {
                    Ok(ev) => {
                        let Ok(text) = serde_json::to_string(&ev) else {
                            continue;
                        };
                        if socket.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(RecvError::Lagged(_)) => {
                        send_close(&mut socket, CLOSE_TRY_AGAIN_LATER, "lagged_resync").await;
                        break;
                    }
                    Err(RecvError::Closed) => break,
                }
            }
            _ = heartbeat.tick() => {
                if pending_ping_since.is_none() {
                    pending_ping_since = Some(Instant::now());
                }
                if socket.send(Message::Ping(Bytes::new())).await.is_err() {
                    break;
                }
            }
            _ = async {
                match pending_ping_since {
                    Some(sent_at) => sleep_until(sent_at + ws_cfg.pong_timeout).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                send_close(&mut socket, CLOSE_GOING_AWAY, "pong_timeout").await;
                break;
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Pong(_))) => {
                        pending_ping_since = None;
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(_)) => continue,
                }
            }
        }
    }
}
