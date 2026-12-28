use std::fmt;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};
use url::Url;

use crate::auth::shared_http_client;
use crate::sync::client::{redact_secret_text, validate_sync_base_url};

pub const MARKET_ROOMS: [&str; 4] = ["global-macro", "crypto", "forex-gold", "idx"];
const USER_AGENT: &str = "OrcaEnterprise/3.4.7";
pub type CommunityWsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IdeaBias {
    Long,
    Short,
    #[default]
    Neutral,
}

impl IdeaBias {
    pub const ALL: [Self; 3] = [Self::Long, Self::Short, Self::Neutral];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Long => "LONG",
            Self::Short => "SHORT",
            Self::Neutral => "NEUTRAL",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct NewsCard {
    pub id: String,
    pub title: String,
    pub url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CreateIdeaRequest {
    pub id: String,
    pub symbol: String,
    pub timeframe: String,
    pub bias: IdeaBias,
    pub title: String,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub news_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chart_media_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateIdeaRequest {
    pub symbol: String,
    pub timeframe: String,
    pub bias: IdeaBias,
    pub title: String,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chart_media_id: Option<String>,
    #[serde(default)]
    pub clear_chart_media: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CommunityIdea {
    pub id: String,
    pub author_id: String,
    #[serde(default)]
    pub author_name: Option<String>,
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    #[serde(default)]
    pub is_owner: bool,
    pub symbol: String,
    pub timeframe: String,
    pub bias: String,
    pub title: String,
    pub body: String,
    pub created_at_ms: i64,
    #[serde(default)]
    pub news_card: Option<NewsCard>,
    #[serde(default)]
    pub chart_media_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CreateCommentRequest {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    pub body: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CommunityComment {
    pub id: String,
    pub idea_id: String,
    pub author_id: String,
    #[serde(default)]
    pub author_name: Option<String>,
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
    pub body: String,
    pub created_at_ms: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IdeaReactionSummary {
    pub reaction_count: i64,
    pub reacted: bool,
    pub bookmarked: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PostRoomMessageRequest {
    pub id: String,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub news_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CommunityRoomMessage {
    pub room_slug: String,
    pub seq: i64,
    pub id: String,
    pub author_id: String,
    #[serde(default)]
    pub author_name: Option<String>,
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
    pub body: String,
    pub created_at_ms: i64,
    #[serde(default)]
    pub news_card: Option<NewsCard>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReportKind {
    Idea,
    Comment,
    RoomMessage,
}

impl ReportKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Idea => "Idea",
            Self::Comment => "Comment",
            Self::RoomMessage => "Room Message",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReportRequest {
    pub kind: ReportKind,
    pub target_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RelationshipAction {
    Block,
    Mute,
}

impl RelationshipAction {
    pub const fn path_segment(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Mute => "mute",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CommunityStreamState {
    #[default]
    Disconnected,
    Connecting,
    Live,
    Error(String),
}

impl fmt::Display for CommunityStreamState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disconnected => f.write_str("OFFLINE"),
            Self::Connecting => f.write_str("CONNECTING"),
            Self::Live => f.write_str("LIVE"),
            Self::Error(_) => f.write_str("ERROR"),
        }
    }
}

#[derive(Clone, Default)]
pub struct CommunityClient;

impl CommunityClient {
    pub fn new() -> Self {
        Self
    }

    fn http_client() -> Result<&'static reqwest::Client, String> {
        shared_http_client()
    }

    fn request(
        method: reqwest::Method,
        base_url: &str,
        path: &str,
        token: &str,
    ) -> Result<reqwest::RequestBuilder, String> {
        let base = validate_sync_base_url(base_url)?;
        let token = token.trim();
        if token.is_empty() {
            return Err("Sign in required for Community".to_string());
        }
        let url = format!("{base}{path}");
        Ok(Self::http_client()?
            .request(method, url)
            .bearer_auth(token)
            .header(reqwest::header::USER_AGENT, USER_AGENT))
    }

    async fn read_json<T: for<'de> Deserialize<'de>>(
        resp: reqwest::Response,
        token: &str,
    ) -> Result<T, String> {
        let status = resp.status();
        let body = resp.text().await.map_err(|err| {
            redact_secret_text(&format!("Community network error: {err}"), &[token])
        })?;
        if !status.is_success() {
            let msg = extract_error_message(&body, status.as_u16());
            return Err(redact_secret_text(&msg, &[token]));
        }
        serde_json::from_str::<T>(&body)
            .map_err(|_| "Community server returned an unexpected response".to_string())
    }

    async fn expect_no_content(resp: reqwest::Response, token: &str) -> Result<(), String> {
        let status = resp.status();
        if status.is_success() {
            return Ok(());
        }
        let body = resp.text().await.unwrap_or_default();
        let msg = extract_error_message(&body, status.as_u16());
        Err(redact_secret_text(&msg, &[token]))
    }

    pub async fn list_ideas(
        &self,
        base_url: &str,
        token: &str,
        symbol: Option<&str>,
        before: Option<&str>,
        limit: u32,
    ) -> Result<Vec<CommunityIdea>, String> {
        let mut url = format!("/api/v1/community/ideas?limit={}", limit.clamp(1, 100));
        if let Some(sym) = symbol.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&symbol=");
            url.push_str(&percent_encode_query(sym));
        }
        if let Some(cursor) = before.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&before=");
            url.push_str(&percent_encode_query(cursor));
        }
        let resp = Self::request(reqwest::Method::GET, base_url, &url, token)?
            .send()
            .await
            .map_err(|e| redact_secret_text(&format!("Community request failed: {e}"), &[token]))?;
        Self::read_json(resp, token).await
    }

    pub async fn list_bookmarks(
        &self,
        base_url: &str,
        token: &str,
        before: Option<&str>,
        limit: u32,
    ) -> Result<Vec<CommunityIdea>, String> {
        let mut url = format!("/api/v1/community/bookmarks?limit={}", limit.clamp(1, 100));
        if let Some(cursor) = before.map(str::trim).filter(|s| !s.is_empty()) {
            url.push_str("&before=");
            url.push_str(&percent_encode_query(cursor));
        }
        let resp = Self::request(reqwest::Method::GET, base_url, &url, token)?
            .send()
            .await
            .map_err(|e| redact_secret_text(&format!("Community request failed: {e}"), &[token]))?;
        Self::read_json(resp, token).await
    }

    pub async fn upload_chart_snapshot(
        &self,
        base_url: &str,
        token: &str,
        device_id: &str,
        raw_bytes: &[u8],
        chart_meta: Option<orca_sync_protocol::dto::ChartSnapshotMeta>,
    ) -> Result<(String, Vec<u8>), String> {
        let norm = crate::sync::media::normalize_image_bytes(raw_bytes)?;
        let client = crate::sync::client::SyncHttpClient::new(base_url, token, device_id)
            .map_err(|e| redact_secret_text(&e, &[token]))?;
        let media_id = uuid::Uuid::new_v4().hyphenated().to_string();
        let presign = client
            .presign_upload(&orca_sync_protocol::dto::PresignUploadRequest {
                media_id: media_id.clone(),
                mime_type: norm.mime_type.clone(),
                size_bytes: norm.bytes.len() as u64,
                sha256: norm.sha256.clone(),
                width: Some(norm.width),
                height: Some(norm.height),
                visibility: orca_sync_protocol::dto::MediaVisibility::Community,
                chart_meta,
            })
            .await
            .map_err(|e| redact_secret_text(&format!("Chart upload presign failed: {e}"), &[token]))?;
        client
            .upload_presigned(&presign, norm.bytes.clone())
            .await
            .map_err(|e| redact_secret_text(&format!("Chart snapshot upload failed: {e}"), &[token]))?;
        client
            .commit_media(&media_id)
            .await
            .map_err(|e| redact_secret_text(&format!("Chart snapshot commit failed: {e}"), &[token]))?;
        Ok((media_id, norm.bytes))
    }

    pub async fn download_chart_snapshot(
        &self,
        base_url: &str,
        token: &str,
        device_id: &str,
        media_id: &str,
    ) -> Result<Vec<u8>, String> {
        let validated = uuid::Uuid::parse_str(media_id.trim())
            .map_err(|_| "Invalid chart media identifier".to_string())?
            .hyphenated()
            .to_string();
        let segment = validate_segment(&validated)?;
        let client = crate::sync::client::SyncHttpClient::new(base_url, token, device_id)
            .map_err(|e| redact_secret_text(&e, &[token]))?;
        let meta = client
            .get_media_metadata(segment)
            .await
            .map_err(|e| redact_secret_text(&format!("Chart metadata fetch failed: {e}"), &[token]))?;
        client
            .download_media_bytes(&meta.download_url)
            .await
            .map_err(|e| redact_secret_text(&format!("Chart image download failed: {e}"), &[token]))
    }

    pub async fn create_idea(
        &self,
        base_url: &str,
        token: &str,
        req: &CreateIdeaRequest,
    ) -> Result<CommunityIdea, String> {
        let resp = Self::request(
            reqwest::Method::POST,
            base_url,
            "/api/v1/community/ideas",
            token,
        )?
        .json(req)
        .send()
        .await
        .map_err(|e| redact_secret_text(&format!("Community publish failed: {e}"), &[token]))?;
        Self::read_json(resp, token).await
    }

    pub async fn update_idea(
        &self,
        base_url: &str,
        token: &str,
        idea_id: &str,
        req: &UpdateIdeaRequest,
    ) -> Result<CommunityIdea, String> {
        let path = format!("/api/v1/community/ideas/{}", validate_segment(idea_id)?);
        let resp = Self::request(reqwest::Method::PATCH, base_url, &path, token)?
            .json(req)
            .send()
            .await
            .map_err(|e| redact_secret_text(&format!("Community update failed: {e}"), &[token]))?;
        Self::read_json(resp, token).await
    }

    pub async fn delete_idea(
        &self,
        base_url: &str,
        token: &str,
        idea_id: &str,
    ) -> Result<(), String> {
        let path = format!("/api/v1/community/ideas/{}", validate_segment(idea_id)?);
        let resp = Self::request(reqwest::Method::DELETE, base_url, &path, token)?
            .send()
            .await
            .map_err(|e| redact_secret_text(&format!("Community delete failed: {e}"), &[token]))?;
        Self::expect_no_content(resp, token).await
    }

    pub async fn list_comments(
        &self,
        base_url: &str,
        token: &str,
        idea_id: &str,
        after: Option<&str>,
        limit: u32,
    ) -> Result<Vec<CommunityComment>, String> {
        let mut path = format!(
            "/api/v1/community/ideas/{}/comments?limit={}",
            validate_segment(idea_id)?,
            limit.clamp(1, 100)
        );
        if let Some(cursor) = after.map(str::trim).filter(|s| !s.is_empty()) {
            path.push_str("&after=");
            path.push_str(&percent_encode_query(cursor));
        }
        let resp = Self::request(reqwest::Method::GET, base_url, &path, token)?
            .send()
            .await
            .map_err(|e| redact_secret_text(&format!("Community comments failed: {e}"), &[token]))?;
        Self::read_json(resp, token).await
    }

    pub async fn create_comment(
        &self,
        base_url: &str,
        token: &str,
        idea_id: &str,
        req: &CreateCommentRequest,
    ) -> Result<CommunityComment, String> {
        let path = format!(
            "/api/v1/community/ideas/{}/comments",
            validate_segment(idea_id)?
        );
        let resp = Self::request(reqwest::Method::POST, base_url, &path, token)?
            .json(req)
            .send()
            .await
            .map_err(|e| redact_secret_text(&format!("Community comment failed: {e}"), &[token]))?;
        Self::read_json(resp, token).await
    }

    pub async fn get_reaction_summary(
        &self,
        base_url: &str,
        token: &str,
        idea_id: &str,
    ) -> Result<IdeaReactionSummary, String> {
        let path = format!(
            "/api/v1/community/ideas/{}/reaction",
            validate_segment(idea_id)?
        );
        let resp = Self::request(reqwest::Method::GET, base_url, &path, token)?
            .send()
            .await
            .map_err(|e| redact_secret_text(&format!("Community reaction failed: {e}"), &[token]))?;
        Self::read_json(resp, token).await
    }

    pub async fn set_reaction(
        &self,
        base_url: &str,
        token: &str,
        idea_id: &str,
        enabled: bool,
    ) -> Result<(), String> {
        let path = format!(
            "/api/v1/community/ideas/{}/reaction",
            validate_segment(idea_id)?
        );
        let method = if enabled {
            reqwest::Method::PUT
        } else {
            reqwest::Method::DELETE
        };
        let resp = Self::request(method, base_url, &path, token)?
            .send()
            .await
            .map_err(|e| redact_secret_text(&format!("Community reaction failed: {e}"), &[token]))?;
        Self::expect_no_content(resp, token).await
    }

    pub async fn set_bookmark(
        &self,
        base_url: &str,
        token: &str,
        idea_id: &str,
        enabled: bool,
    ) -> Result<(), String> {
        let path = format!(
            "/api/v1/community/ideas/{}/bookmark",
            validate_segment(idea_id)?
        );
        let method = if enabled {
            reqwest::Method::PUT
        } else {
            reqwest::Method::DELETE
        };
        let resp = Self::request(method, base_url, &path, token)?
            .send()
            .await
            .map_err(|e| redact_secret_text(&format!("Community bookmark failed: {e}"), &[token]))?;
        Self::expect_no_content(resp, token).await
    }

    pub async fn list_rooms(&self, base_url: &str, token: &str) -> Result<Vec<String>, String> {
        let resp = Self::request(
            reqwest::Method::GET,
            base_url,
            "/api/v1/community/rooms",
            token,
        )?
        .send()
        .await
        .map_err(|e| redact_secret_text(&format!("Community rooms failed: {e}"), &[token]))?;
        Self::read_json(resp, token).await
    }

    pub async fn list_room_messages(
        &self,
        base_url: &str,
        token: &str,
        room: &str,
        after: Option<i64>,
        limit: u32,
    ) -> Result<Vec<CommunityRoomMessage>, String> {
        let room = validate_room(room)?;
        let mut path = format!(
            "/api/v1/community/rooms/{room}/messages?limit={}",
            limit.clamp(1, 100)
        );
        if let Some(cursor) = after.filter(|c| *c >= 0) {
            path.push_str(&format!("&after={cursor}"));
        }
        let resp = Self::request(reqwest::Method::GET, base_url, &path, token)?
            .send()
            .await
            .map_err(|e| redact_secret_text(&format!("Community history failed: {e}"), &[token]))?;
        Self::read_json(resp, token).await
    }

    pub async fn post_room_message(
        &self,
        base_url: &str,
        token: &str,
        room: &str,
        req: &PostRoomMessageRequest,
    ) -> Result<CommunityRoomMessage, String> {
        let room = validate_room(room)?;
        let path = format!("/api/v1/community/rooms/{room}/messages");
        let resp = Self::request(reqwest::Method::POST, base_url, &path, token)?
            .json(req)
            .send()
            .await
            .map_err(|e| redact_secret_text(&format!("Community send failed: {e}"), &[token]))?;
        Self::read_json(resp, token).await
    }

    pub async fn report_content(
        &self,
        base_url: &str,
        token: &str,
        req: &ReportRequest,
    ) -> Result<(), String> {
        let resp = Self::request(
            reqwest::Method::POST,
            base_url,
            "/api/v1/community/reports",
            token,
        )?
        .json(req)
        .send()
        .await
        .map_err(|e| redact_secret_text(&format!("Community report failed: {e}"), &[token]))?;
        Self::expect_no_content(resp, token).await
    }

    pub async fn set_relationship(
        &self,
        base_url: &str,
        token: &str,
        target_user_id: &str,
        action: RelationshipAction,
        enabled: bool,
    ) -> Result<(), String> {
        let path = format!(
            "/api/v1/community/people/{}/{}",
            validate_segment(target_user_id)?,
            action.path_segment()
        );
        let method = if enabled {
            reqwest::Method::PUT
        } else {
            reqwest::Method::DELETE
        };
        let resp = Self::request(method, base_url, &path, token)?
            .send()
            .await
            .map_err(|e| {
                redact_secret_text(&format!("Community relationship update failed: {e}"), &[token])
            })?;
        Self::expect_no_content(resp, token).await
    }

    pub async fn connect_room_ws(
        &self,
        base_url: &str,
        token: &str,
        room: &str,
        after: Option<i64>,
    ) -> Result<CommunityWsStream, String> {
        let base = validate_sync_base_url(base_url)?;
        let room = validate_room(room)?;
        let token = token.trim();
        if token.is_empty() {
            return Err("Sign in required for Community".to_string());
        }
        let mut parsed = Url::parse(&base).map_err(|_| "Invalid Community server URL".to_string())?;
        let ws_scheme = match parsed.scheme() {
            "https" => "wss",
            "http" => "ws",
            _ => return Err("Unsupported Community URL scheme".to_string()),
        };
        parsed
            .set_scheme(ws_scheme)
            .map_err(|_| "Invalid Community WebSocket scheme".to_string())?;
        parsed.set_path("/api/v1/community/ws");
        {
            let mut pairs = parsed.query_pairs_mut();
            pairs.append_pair("room", room);
            if let Some(seq) = after.filter(|s| *s >= 0) {
                pairs.append_pair("after", &seq.to_string());
            }
        }
        let mut req = parsed
            .as_str()
            .into_client_request()
            .map_err(|_| "Invalid Community WebSocket request".to_string())?;
        let auth_value = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| "Invalid authorization token".to_string())?;
        req.headers_mut()
            .insert(tokio_tungstenite::tungstenite::http::header::AUTHORIZATION, auth_value);
        req.headers_mut().insert(
            tokio_tungstenite::tungstenite::http::header::USER_AGENT,
            HeaderValue::from_static(USER_AGENT),
        );
        let (stream, _) = connect_async(req)
            .await
            .map_err(|e| redact_secret_text(&format!("Community stream failed: {e}"), &[token]))?;
        Ok(stream)
    }

    pub async fn read_room_ws_batch(
        stream: &mut CommunityWsStream,
    ) -> Result<Option<Vec<CommunityRoomMessage>>, String> {
        loop {
            match stream.next().await {
                Some(Ok(Message::Text(text))) => {
                    let batch = serde_json::from_str::<Vec<CommunityRoomMessage>>(&text)
                        .map_err(|_| "Invalid Community stream frame".to_string())?;
                    return Ok(Some(batch));
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                Some(Ok(Message::Close(_))) | None => return Ok(None),
                Some(Ok(_)) => continue,
                Some(Err(err)) => return Err(format!("Community stream error: {err}")),
            }
        }
    }
}

fn validate_room(room: &str) -> Result<&str, String> {
    let trimmed = room.trim();
    if MARKET_ROOMS.contains(&trimmed) {
        Ok(trimmed)
    } else {
        Err(format!("Unsupported market room: {trimmed}"))
    }
}

fn validate_segment(raw: &str) -> Result<&str, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("Invalid Community identifier".to_string());
    }
    Ok(trimmed)
}

fn percent_encode_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push_str(&format!("{byte:02X}"));
        }
    }
    out
}

fn extract_error_message(body: &str, status: u16) -> String {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(msg) = value.get("message").and_then(|v| v.as_str()) {
            return format!("Community HTTP {status}: {msg}");
        }
        if let Some(err) = value.get("error").and_then(|v| v.as_str()) {
            return format!("Community HTTP {status}: {err}");
        }
    }
    format!("Community HTTP {status}")
}
