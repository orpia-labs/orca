use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{interval_at, Instant};

use crate::routes::{authenticate, ApiError};
use crate::AppState;

const WS_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(30);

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

async fn handle_ws(mut socket: WebSocket, state: Arc<AppState>, user_id: String) {
    let mut sub = state.broker.subscribe(&user_id);
    let mut heartbeat = interval_at(Instant::now() + WS_HEARTBEAT_INTERVAL, WS_HEARTBEAT_INTERVAL);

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
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => break,
                }
            }
            _ = heartbeat.tick() => {
                if socket.send(Message::Ping(Bytes::new())).await.is_err() {
                    break;
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(_)) => continue,
                }
            }
        }
    }
}
