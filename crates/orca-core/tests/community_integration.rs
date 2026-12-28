use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::SinkExt;
use orca_core::community::{
    CommunityClient, CommunityComment, CommunityIdea, CommunityRoomMessage, CreateCommentRequest,
    CreateIdeaRequest, IdeaBias, IdeaReactionSummary, PostRoomMessageRequest, RelationshipAction,
    ReportKind, ReportRequest, UpdateIdeaRequest, MARKET_ROOMS,
};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;

#[derive(Default)]
struct State {
    ideas: Vec<CommunityIdea>,
    comments: Vec<CommunityComment>,
    reactions: HashSet<(String, String)>,
    bookmarks: HashSet<(String, String)>,
    rooms: HashMap<String, Vec<CommunityRoomMessage>>,
    room_seq: HashMap<String, i64>,
    blocks: HashSet<(String, String)>,
    mutes: HashSet<(String, String)>,
    reports: Vec<ReportRequest>,
    media_records: HashMap<String, (String, String, String, u32, u32, Vec<u8>)>,
    media_ready: HashSet<String>,
    room_tx: Option<broadcast::Sender<(String, CommunityRoomMessage)>>,
    next_ts: i64,
}

impl State {
    fn hidden_authors(&self, user: &str) -> HashSet<String> {
        let mut hidden = HashSet::new();
        for (u, t) in &self.mutes {
            if u == user {
                hidden.insert(t.clone());
            }
        }
        for (u, t) in &self.blocks {
            if u == user {
                hidden.insert(t.clone());
            }
            if t == user {
                hidden.insert(u.clone());
            }
        }
        hidden
    }
}

fn user_for_auth(auth_header: Option<&str>) -> Option<&'static str> {
    match auth_header {
        Some("Bearer tok-alice") => Some("11111111-1111-4111-8111-111111111111"),
        Some("Bearer tok-bob") => Some("22222222-2222-4222-8222-222222222222"),
        _ => None,
    }
}

fn profile_for_user(user: &str) -> (Option<String>, Option<String>) {
    if user == "11111111-1111-4111-8111-111111111111" {
        (
            Some("Alice Trader".to_string()),
            Some("https://example.invalid/alice.png".to_string()),
        )
    } else {
        (Some("bob.desk".to_string()), None)
    }
}

fn split_query(target: &str) -> (&str, HashMap<String, String>) {
    let mut parts = target.splitn(2, '?');
    let path = parts.next().unwrap_or("/");
    let mut params = HashMap::new();
    if let Some(q) = parts.next() {
        for kv in q.split('&') {
            if let Some((k, v)) = kv.split_once('=') {
                params.insert(k.to_string(), v.replace("%3A", ":"));
            }
        }
    }
    (path, params)
}

async fn write_bytes_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    payload: &[u8],
) {
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    let _ = stream.write_all(header.as_bytes()).await;
    if !payload.is_empty() {
        let _ = stream.write_all(payload).await;
    }
    let _ = stream.shutdown().await;
}

async fn write_response(stream: &mut TcpStream, status: u16, reason: &str, body: Option<Value>) {
    let payload = body
        .map(|v| serde_json::to_vec(&v).unwrap())
        .unwrap_or_default();
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    let _ = stream.write_all(header.as_bytes()).await;
    if !payload.is_empty() {
        let _ = stream.write_all(&payload).await;
    }
    let _ = stream.shutdown().await;
}

async fn spawn_community_server() -> (String, Arc<Mutex<State>>, tokio::task::JoinHandle<()>) {
    let (tx, _) = broadcast::channel(64);
    let state = Arc::new(Mutex::new(State {
        room_tx: Some(tx),
        next_ts: 1_700_000_000_000,
        ..Default::default()
    }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let shared = Arc::clone(&state);
    let handle = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let st = Arc::clone(&shared);
            tokio::spawn(async move {
                handle_conn(stream, st).await;
            });
        }
    });
    (format!("http://{addr}"), state, handle)
}

async fn handle_conn(mut stream: TcpStream, state: Arc<Mutex<State>>) {
    let mut buf = vec![0u8; 65536];
    let mut filled = 0usize;
    let header_end = loop {
        let n = match stream.read(&mut buf[filled..]).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        filled += n;
        if let Some(pos) = buf[..filled].windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if filled == buf.len() {
            return;
        }
    };
    let head_str = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head_str.split("\r\n");
    let req_line = lines.next().unwrap_or("");
    let mut req_parts = req_line.split_whitespace();
    let method = req_parts.next().unwrap_or("").to_string();
    let target = req_parts.next().unwrap_or("/").to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let content_len = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    while filled < header_end + content_len {
        let n = match stream.read(&mut buf[filled..]).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        filled += n;
    }
    let body = &buf[header_end..header_end + content_len];
    let (path, params) = split_query(&target);
    let host = headers
        .get("host")
        .cloned()
        .unwrap_or_else(|| "127.0.0.1".to_string());

    if method == "PUT" {
        if let Some(media_id) = path.strip_prefix("/media-upload/") {
            let stored = {
                let mut st = state.lock().unwrap();
                if let Some(rec) = st.media_records.get_mut(media_id) {
                    rec.5 = body.to_vec();
                    true
                } else {
                    false
                }
            };
            if stored {
                write_response(
                    &mut stream,
                    200,
                    "OK",
                    Some(json!({"uploaded": true, "mediaId": media_id})),
                )
                .await;
            } else {
                write_response(&mut stream, 404, "Not Found", Some(json!({"error": "not_found"}))).await;
            }
            return;
        }
    }

    if method == "GET" {
        if let Some(media_id) = path.strip_prefix("/media-download/") {
            let found = {
                let st = state.lock().unwrap();
                if st.media_ready.contains(media_id) {
                    st.media_records
                        .get(media_id)
                        .map(|r| (r.1.clone(), r.5.clone()))
                } else {
                    None
                }
            };
            if let Some((mime, bytes)) = found {
                write_bytes_response(&mut stream, 200, "OK", &mime, &bytes).await;
            } else {
                write_response(&mut stream, 404, "Not Found", Some(json!({"error": "not_found"}))).await;
            }
            return;
        }
    }

    if path == "/api/v1/community/ws"
        && headers
            .get("upgrade")
            .is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
    {
        let auth = headers.get("authorization").cloned();
        let Some(user) = user_for_auth(auth.as_deref()) else {
            write_response(&mut stream, 401, "Unauthorized", Some(json!({"error": "unauthorized"}))).await;
            return;
        };
        let room = params.get("room").cloned().unwrap_or_default();
        let after = params.get("after").and_then(|v| v.parse::<i64>().ok());
        let ws_key = headers.get("sec-websocket-key").cloned().unwrap_or_default();
        let accept = tokio_tungstenite::tungstenite::handshake::derive_accept_key(ws_key.as_bytes());
        let resp = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        if stream.write_all(resp.as_bytes()).await.is_err() {
            return;
        }
        let mut ws = tokio_tungstenite::WebSocketStream::from_raw_socket(
            stream,
            tokio_tungstenite::tungstenite::protocol::Role::Server,
            None,
        )
        .await;
        let (initial, mut rx) = {
            let st = state.lock().unwrap();
            let hidden = st.hidden_authors(user);
            let msgs: Vec<_> = st
                .rooms
                .get(&room)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|m| after.is_none_or(|a| m.seq > a) && !hidden.contains(&m.author_id))
                .collect();
            (msgs, st.room_tx.as_ref().unwrap().subscribe())
        };
        if !initial.is_empty() {
            let _ = ws
                .send(Message::Text(serde_json::to_string(&initial).unwrap().into()))
                .await;
        }
        while let Ok((msg_room, msg)) = rx.recv().await {
            if msg_room != room {
                continue;
            }
            let hidden = state.lock().unwrap().hidden_authors(user);
            if hidden.contains(&msg.author_id) {
                continue;
            }
            if ws
                .send(Message::Text(serde_json::to_string(&vec![msg]).unwrap().into()))
                .await
                .is_err()
            {
                break;
            }
        }
        return;
    }

    let Some(user) = user_for_auth(headers.get("authorization").map(String::as_str)) else {
        write_response(
            &mut stream,
            401,
            "Unauthorized",
            Some(json!({"error": "unauthorized"})),
        )
        .await;
        return;
    };

    if method == "POST" && path == "/api/v1/media/presign-upload" {
        let req: Value = serde_json::from_slice(body).unwrap();
        let media_id = req["mediaId"].as_str().unwrap().to_string();
        let mime_type = req["mimeType"].as_str().unwrap().to_string();
        let sha256 = req["sha256"].as_str().unwrap().to_string();
        let width = req["width"].as_u64().unwrap_or(1) as u32;
        let height = req["height"].as_u64().unwrap_or(1) as u32;
        state.lock().unwrap().media_records.insert(
            media_id.clone(),
            (user.to_string(), mime_type.clone(), sha256, width, height, Vec::new()),
        );
        write_response(
            &mut stream,
            200,
            "OK",
            Some(json!({
                "mediaId": media_id,
                "uploadUrl": format!("http://{host}/media-upload/{media_id}"),
                "uploadMethod": "PUT",
                "uploadHeaders": { "content-type": mime_type },
                "expiresAtMs": 9_999_999_999_000_i64
            })),
        )
        .await;
        return;
    }

    if let Some(rest) = path.strip_prefix("/api/v1/media/") {
        if let Some(media_id) = rest.strip_suffix("/commit") {
            if method == "POST" {
                let result = {
                    let mut st = state.lock().unwrap();
                    match st.media_records.get(media_id).cloned() {
                        None => Err((404, "Not Found", json!({"error": "not_found"}))),
                        Some((owner, _, _, _, _, _)) if owner != user => {
                            Err((403, "Forbidden", json!({"error": "forbidden"})))
                        }
                        Some((_, mime, sha256, width, height, bytes)) => {
                            st.media_ready.insert(media_id.to_string());
                            st.next_ts += 1;
                            Ok(json!({
                                "mediaId": media_id,
                                "status": "ready",
                                "mimeType": mime,
                                "sizeBytes": bytes.len(),
                                "width": width,
                                "height": height,
                                "sha256": sha256,
                                "serverSeq": st.next_ts
                            }))
                        }
                    }
                };
                match result {
                    Ok(resp_body) => write_response(&mut stream, 200, "OK", Some(resp_body)).await,
                    Err((code, reason, err)) => write_response(&mut stream, code, reason, Some(err)).await,
                }
                return;
            }
        } else if method == "GET" && !rest.contains('/') {
            let media_id = rest;
            let resp_body = {
                let st = state.lock().unwrap();
                if st.media_ready.contains(media_id) {
                    st.media_records.get(media_id).map(|(_, mime, sha256, w, h, bytes)| {
                        json!({
                            "mediaId": media_id,
                            "mimeType": mime,
                            "sizeBytes": bytes.len(),
                            "width": w,
                            "height": h,
                            "sha256": sha256,
                            "chartMeta": null,
                            "downloadUrl": format!("http://{host}/media-download/{media_id}"),
                            "expiresAtMs": 9_999_999_999_000_i64
                        })
                    })
                } else {
                    None
                }
            };
            if let Some(body) = resp_body {
                write_response(&mut stream, 200, "OK", Some(body)).await;
            } else {
                write_response(&mut stream, 404, "Not Found", Some(json!({"error": "not_found"}))).await;
            }
            return;
        }
    }

    if method == "GET" && path == "/api/v1/community/rooms" {
        write_response(&mut stream, 200, "OK", Some(json!(MARKET_ROOMS))).await;
        return;
    }

    if method == "GET" && path == "/api/v1/community/ideas" {
        let sym_filter = params.get("symbol").map(|s| s.to_ascii_uppercase());
        let list: Vec<_> = {
            let st = state.lock().unwrap();
            let hidden = st.hidden_authors(user);
            st.ideas
                .iter()
                .filter(|i| !hidden.contains(&i.author_id))
                .filter(|i| sym_filter.as_deref().is_none_or(|s| i.symbol == s))
                .cloned()
                .map(|mut i| {
                    i.is_owner = i.author_id == user;
                    i
                })
                .collect()
        };
        write_response(&mut stream, 200, "OK", Some(json!(list))).await;
        return;
    }

    if method == "POST" && path == "/api/v1/community/ideas" {
        let req: CreateIdeaRequest = serde_json::from_slice(body).unwrap();
        let idea = {
            let mut st = state.lock().unwrap();
            st.next_ts += 1;
            let (author_name, author_avatar_url) = profile_for_user(user);
            let idea = CommunityIdea {
                id: req.id,
                author_id: user.to_string(),
                author_name,
                author_avatar_url,
                is_owner: true,
                symbol: req.symbol.to_ascii_uppercase(),
                timeframe: req.timeframe,
                bias: match req.bias {
                    IdeaBias::Long => "long",
                    IdeaBias::Short => "short",
                    IdeaBias::Neutral => "neutral",
                }
                .to_string(),
                title: req.title,
                body: req.body,
                created_at_ms: st.next_ts,
                news_card: None,
                chart_media_id: req.chart_media_id,
            };
            st.ideas.insert(0, idea.clone());
            idea
        };
        write_response(&mut stream, 200, "OK", Some(json!(idea))).await;
        return;
    }

    if method == "GET" && path == "/api/v1/community/bookmarks" {
        let list: Vec<_> = {
            let st = state.lock().unwrap();
            st.ideas
                .iter()
                .filter(|i| st.bookmarks.contains(&(user.to_string(), i.id.clone())))
                .cloned()
                .map(|mut i| {
                    i.is_owner = i.author_id == user;
                    i
                })
                .collect()
        };
        write_response(&mut stream, 200, "OK", Some(json!(list))).await;
        return;
    }

    if let Some(rest) = path.strip_prefix("/api/v1/community/ideas/") {
        let segs: Vec<_> = rest.split('/').collect();
        if segs.len() == 1 && method == "PATCH" {
            let idea_id = segs[0];
            let req: UpdateIdeaRequest = serde_json::from_slice(body).unwrap();
            let result = {
                let mut st = state.lock().unwrap();
                match st.ideas.iter_mut().find(|i| i.id == idea_id) {
                    None => Err((404, "Not Found", json!({"error": "not_found"}))),
                    Some(existing) if existing.author_id != user => {
                        Err((403, "Forbidden", json!({"error": "forbidden"})))
                    }
                    Some(existing) => {
                        existing.symbol = req.symbol.to_ascii_uppercase();
                        existing.timeframe = req.timeframe;
                        existing.bias = match req.bias {
                            IdeaBias::Long => "long",
                            IdeaBias::Short => "short",
                            IdeaBias::Neutral => "neutral",
                        }
                        .to_string();
                        existing.title = req.title;
                        existing.body = req.body;
                        if req.clear_chart_media {
                            existing.chart_media_id = None;
                        } else if let Some(media_id) = req.chart_media_id {
                            existing.chart_media_id = Some(media_id);
                        }
                        let mut out = existing.clone();
                        out.is_owner = true;
                        Ok(out)
                    }
                }
            };
            match result {
                Ok(updated) => write_response(&mut stream, 200, "OK", Some(json!(updated))).await,
                Err((code, reason, err)) => {
                    write_response(&mut stream, code, reason, Some(err)).await
                }
            }
            return;
        }
        if segs.len() == 1 && method == "DELETE" {
            let idea_id = segs[0];
            let result = {
                let mut st = state.lock().unwrap();
                match st.ideas.iter().position(|i| i.id == idea_id) {
                    None => Err((404, "Not Found", json!({"error": "not_found"}))),
                    Some(idx) if st.ideas[idx].author_id != user => {
                        Err((403, "Forbidden", json!({"error": "forbidden"})))
                    }
                    Some(idx) => {
                        st.ideas.remove(idx);
                        Ok(())
                    }
                }
            };
            match result {
                Ok(()) => write_response(&mut stream, 204, "No Content", None).await,
                Err((code, reason, err)) => {
                    write_response(&mut stream, code, reason, Some(err)).await
                }
            }
            return;
        }
        if segs.len() == 2 && segs[1] == "comments" {
            let idea_id = segs[0].to_string();
            if method == "GET" {
                let list: Vec<_> = {
                    let st = state.lock().unwrap();
                    let hidden = st.hidden_authors(user);
                    st.comments
                        .iter()
                        .filter(|c| c.idea_id == idea_id && !hidden.contains(&c.author_id))
                        .cloned()
                        .collect()
                };
                write_response(&mut stream, 200, "OK", Some(json!(list))).await;
                return;
            }
            if method == "POST" {
                let req: CreateCommentRequest = serde_json::from_slice(body).unwrap();
                let comment = {
                    let mut st = state.lock().unwrap();
                    st.next_ts += 1;
                    let (author_name, author_avatar_url) = profile_for_user(user);
                    let comment = CommunityComment {
                        id: req.id,
                        idea_id,
                        author_id: user.to_string(),
                        author_name,
                        author_avatar_url,
                        reply_to: req.reply_to,
                        body: req.body,
                        created_at_ms: st.next_ts,
                    };
                    st.comments.push(comment.clone());
                    comment
                };
                write_response(&mut stream, 200, "OK", Some(json!(comment))).await;
                return;
            }
        }
        if segs.len() == 2 && segs[1] == "reaction" {
            let idea_id = segs[0].to_string();
            if method == "GET" {
                let summary = {
                    let st = state.lock().unwrap();
                    let reaction_count =
                        st.reactions.iter().filter(|(_, id)| id == &idea_id).count() as i64;
                    IdeaReactionSummary {
                        reaction_count,
                        reacted: st.reactions.contains(&(user.to_string(), idea_id.clone())),
                        bookmarked: st.bookmarks.contains(&(user.to_string(), idea_id)),
                    }
                };
                write_response(&mut stream, 200, "OK", Some(json!(summary))).await;
                return;
            }
            {
                let mut st = state.lock().unwrap();
                if method == "PUT" {
                    st.reactions.insert((user.to_string(), idea_id));
                } else {
                    st.reactions.remove(&(user.to_string(), idea_id));
                }
            }
            write_response(&mut stream, 204, "No Content", None).await;
            return;
        }
        if segs.len() == 2 && segs[1] == "bookmark" {
            let idea_id = segs[0].to_string();
            {
                let mut st = state.lock().unwrap();
                if method == "PUT" {
                    st.bookmarks.insert((user.to_string(), idea_id));
                } else {
                    st.bookmarks.remove(&(user.to_string(), idea_id));
                }
            }
            write_response(&mut stream, 204, "No Content", None).await;
            return;
        }
    }

    if let Some(rest) = path.strip_prefix("/api/v1/community/rooms/") {
        if let Some(room) = rest.strip_suffix("/messages") {
            if method == "GET" {
                let after = params.get("after").and_then(|v| v.parse::<i64>().ok());
                let msgs: Vec<_> = {
                    let st = state.lock().unwrap();
                    let hidden = st.hidden_authors(user);
                    st.rooms
                        .get(room)
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|m| after.is_none_or(|a| m.seq > a) && !hidden.contains(&m.author_id))
                        .collect()
                };
                write_response(&mut stream, 200, "OK", Some(json!(msgs))).await;
                return;
            }
            if method == "POST" {
                let req: PostRoomMessageRequest = serde_json::from_slice(body).unwrap();
                let (msg, tx) = {
                    let mut st = state.lock().unwrap();
                    if let Some(existing) = st
                        .rooms
                        .get(room)
                        .and_then(|v| v.iter().find(|m| m.id == req.id))
                    {
                        (existing.clone(), None)
                    } else {
                        st.next_ts += 1;
                        let next_seq = st.room_seq.entry(room.to_string()).or_insert(0);
                        *next_seq += 1;
                        let seq = *next_seq;
                        let ts = st.next_ts;
                        let (author_name, author_avatar_url) = profile_for_user(user);
                        let msg = CommunityRoomMessage {
                            room_slug: room.to_string(),
                            seq,
                            id: req.id,
                            author_id: user.to_string(),
                            author_name,
                            author_avatar_url,
                            reply_to: req.reply_to,
                            body: req.body,
                            created_at_ms: ts,
                            news_card: None,
                        };
                        st.rooms.entry(room.to_string()).or_default().push(msg.clone());
                        (msg, st.room_tx.clone())
                    }
                };
                if let Some(tx) = tx {
                    let _ = tx.send((room.to_string(), msg.clone()));
                }
                write_response(&mut stream, 200, "OK", Some(json!(msg))).await;
                return;
            }
        }
    }

    if method == "POST" && path == "/api/v1/community/reports" {
        let req: ReportRequest = serde_json::from_slice(body).unwrap();
        state.lock().unwrap().reports.push(req);
        write_response(&mut stream, 204, "No Content", None).await;
        return;
    }

    if let Some(rest) = path.strip_prefix("/api/v1/community/people/") {
        let segs: Vec<_> = rest.split('/').collect();
        if segs.len() == 2 {
            let target_id = segs[0].to_string();
            {
                let mut st = state.lock().unwrap();
                let set = if segs[1] == "block" {
                    &mut st.blocks
                } else {
                    &mut st.mutes
                };
                if method == "PUT" {
                    set.insert((user.to_string(), target_id));
                } else {
                    set.remove(&(user.to_string(), target_id));
                }
            }
            write_response(&mut stream, 204, "No Content", None).await;
            return;
        }
    }

    write_response(&mut stream, 404, "Not Found", Some(json!({"error": "not_found"}))).await;
}

#[tokio::test]
async fn two_account_community_ideas_rooms_ws_reports_and_blocking() {
    let (base, state, handle) = spawn_community_server().await;
    let client = CommunityClient::new();
    let alice = "tok-alice";
    let bob = "tok-bob";
    let alice_id = "11111111-1111-4111-8111-111111111111";

    let idea = client
        .create_idea(
            &base,
            alice,
            &CreateIdeaRequest {
                id: uuid::Uuid::new_v4().to_string(),
                symbol: "btcusdt".to_string(),
                timeframe: "1h".to_string(),
                bias: IdeaBias::Long,
                title: "Breakout setup".to_string(),
                body: "Watching retest above range high.".to_string(),
                news_id: None,
                chart_media_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(idea.symbol, "BTCUSDT");
    assert_eq!(idea.author_name.as_deref(), Some("Alice Trader"));
    assert_eq!(
        idea.author_avatar_url.as_deref(),
        Some("https://example.invalid/alice.png")
    );

    let img = image::RgbaImage::from_pixel(16, 16, image::Rgba([0x5b, 0x9c, 0xf6, 0xff]));
    let mut png_bytes = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .unwrap();
    let (media_id, uploaded_bytes) = client
        .upload_chart_snapshot(&base, alice, "test-device", &png_bytes, None)
        .await
        .unwrap();
    let media_idea = client
        .create_idea(
            &base,
            alice,
            &CreateIdeaRequest {
                id: uuid::Uuid::new_v4().to_string(),
                symbol: "XAUUSD".to_string(),
                timeframe: "4h".to_string(),
                bias: IdeaBias::Short,
                title: "Gold resistance snapshot".to_string(),
                body: "Attached chart screenshot.".to_string(),
                news_id: None,
                chart_media_id: Some(media_id.clone()),
            },
        )
        .await
        .unwrap();
    assert_eq!(media_idea.chart_media_id.as_deref(), Some(media_id.as_str()));
    let bob_feed = client
        .list_ideas(&base, bob, Some("XAUUSD"), None, 10)
        .await
        .unwrap();
    assert_eq!(bob_feed.len(), 1);
    assert_eq!(bob_feed[0].chart_media_id.as_deref(), Some(media_id.as_str()));
    let downloaded = client
        .download_chart_snapshot(&base, bob, "bob-device", &media_id)
        .await
        .unwrap();
    assert_eq!(downloaded, uploaded_bytes);

    let filtered = client
        .list_ideas(&base, bob, Some("BTCUSDT"), None, 20)
        .await
        .unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].id, idea.id);
    assert!(!filtered[0].is_owner);

    let alice_filtered = client
        .list_ideas(&base, alice, Some("BTCUSDT"), None, 20)
        .await
        .unwrap();
    assert!(alice_filtered[0].is_owner);

    let temp_idea = client
        .create_idea(
            &base,
            alice,
            &CreateIdeaRequest {
                id: uuid::Uuid::new_v4().to_string(),
                symbol: "EURUSD".to_string(),
                timeframe: "15m".to_string(),
                bias: IdeaBias::Neutral,
                title: "Temp setup".to_string(),
                body: "Initial thesis.".to_string(),
                news_id: None,
                chart_media_id: None,
            },
        )
        .await
        .unwrap();
    let edit_req = UpdateIdeaRequest {
        symbol: "USDJPY".to_string(),
        timeframe: "4h".to_string(),
        bias: IdeaBias::Short,
        title: "Edited setup".to_string(),
        body: "Revised thesis.".to_string(),
        chart_media_id: None,
        clear_chart_media: false,
    };
    assert!(client
        .update_idea(&base, bob, &temp_idea.id, &edit_req)
        .await
        .is_err());
    assert!(client.delete_idea(&base, bob, &temp_idea.id).await.is_err());
    let edited = client
        .update_idea(&base, alice, &temp_idea.id, &edit_req)
        .await
        .unwrap();
    assert_eq!(edited.symbol, "USDJPY");
    assert_eq!(edited.timeframe, "4h");
    assert_eq!(edited.bias, "short");
    assert_eq!(edited.title, "Edited setup");
    assert!(edited.is_owner);
    client
        .delete_idea(&base, alice, &temp_idea.id)
        .await
        .unwrap();
    assert!(client
        .list_ideas(&base, alice, Some("USDJPY"), None, 10)
        .await
        .unwrap()
        .is_empty());

    let root_comment = client
        .create_comment(
            &base,
            bob,
            &idea.id,
            &CreateCommentRequest {
                id: uuid::Uuid::new_v4().to_string(),
                reply_to: None,
                body: "Clean level.".to_string(),
            },
        )
        .await
        .unwrap();
    let reply = client
        .create_comment(
            &base,
            alice,
            &idea.id,
            &CreateCommentRequest {
                id: uuid::Uuid::new_v4().to_string(),
                reply_to: Some(root_comment.id.clone()),
                body: "Agreed, waiting for confirmation.".to_string(),
            },
        )
        .await
        .unwrap();
    assert_eq!(reply.reply_to.as_deref(), Some(root_comment.id.as_str()));
    assert_eq!(root_comment.author_name.as_deref(), Some("bob.desk"));
    assert!(root_comment.author_avatar_url.is_none());
    assert_eq!(reply.author_name.as_deref(), Some("Alice Trader"));

    client.set_reaction(&base, bob, &idea.id, true).await.unwrap();
    client.set_bookmark(&base, bob, &idea.id, true).await.unwrap();
    let summary = client
        .get_reaction_summary(&base, bob, &idea.id)
        .await
        .unwrap();
    assert_eq!(summary.reaction_count, 1);
    assert!(summary.reacted);
    assert!(summary.bookmarked);
    let bookmarks = client.list_bookmarks(&base, bob, None, 20).await.unwrap();
    assert_eq!(bookmarks.len(), 1);

    let mut ws = client
        .connect_room_ws(&base, bob, "crypto", None)
        .await
        .unwrap();
    let msg_id = uuid::Uuid::new_v4().to_string();
    let first = client
        .post_room_message(
            &base,
            alice,
            "crypto",
            &PostRoomMessageRequest {
                id: msg_id.clone(),
                body: "BTC volume picking up".to_string(),
                reply_to: None,
                news_id: None,
            },
        )
        .await
        .unwrap();
    let retry = client
        .post_room_message(
            &base,
            alice,
            "crypto",
            &PostRoomMessageRequest {
                id: msg_id,
                body: "BTC volume picking up".to_string(),
                reply_to: None,
                news_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(first.seq, retry.seq);

    let batch = tokio::time::timeout(
        Duration::from_secs(3),
        CommunityClient::read_room_ws_batch(&mut ws),
    )
    .await
    .unwrap()
    .unwrap()
    .unwrap();
    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].id, first.id);
    assert_eq!(batch[0].author_name.as_deref(), Some("Alice Trader"));
    assert_eq!(
        batch[0].author_avatar_url.as_deref(),
        Some("https://example.invalid/alice.png")
    );

    client
        .report_content(
            &base,
            bob,
            &ReportRequest {
                kind: ReportKind::Idea,
                target_id: idea.id.clone(),
                room: None,
                reason: "Test report".to_string(),
            },
        )
        .await
        .unwrap();
    assert_eq!(state.lock().unwrap().reports.len(), 1);

    client
        .set_relationship(&base, bob, alice_id, RelationshipAction::Block, true)
        .await
        .unwrap();
    assert!(client
        .list_ideas(&base, bob, None, None, 20)
        .await
        .unwrap()
        .is_empty());
    assert!(client
        .list_room_messages(&base, bob, "crypto", None, 20)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        client
            .list_comments(&base, bob, &idea.id, None, 20)
            .await
            .unwrap()
            .len(),
        1
    );

    client
        .set_relationship(&base, bob, alice_id, RelationshipAction::Block, false)
        .await
        .unwrap();
    assert_eq!(
        client
            .list_ideas(&base, bob, None, None, 20)
            .await
            .unwrap()
            .len(),
        2
    );
    handle.abort();
}
