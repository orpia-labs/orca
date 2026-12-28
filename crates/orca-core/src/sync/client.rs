use std::fmt;
use std::time::Duration;

use orca_sync_protocol::dto::{
    AiMessageDto, AiThreadDto, AppendAiMessageRequest, BootstrapResponse, ChangesResponse,
    CommitMediaResponse, DeleteAiMessageResponse, MediaMetadataResponse, PresignUploadRequest,
    PresignUploadResponse, PutVaultRequest, PutVaultResponse, UpsertAiThreadRequest,
    UpsertSettingRequest, UpsertSettingResponse, VaultEnvelope, VaultStatusResponse,
};
use orca_sync_protocol::MAX_MEDIA_BYTES;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, RETRY_AFTER};
use reqwest::{Client, Response, StatusCode};
use serde::Deserialize;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};
use url::Url;
use zeroize::Zeroizing;

pub const HEADER_DEVICE_ID: &str = "x-orca-device-id";
const MAX_ERROR_MESSAGE_CHARS: usize = 256;
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub type SyncWsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartDrawingsSyncDto {
    #[serde(default)]
    pub exists: bool,
    pub symbol: String,
    pub drawings_json: Option<serde_json::Value>,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub version: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncClientError {
    Unauthorized(String),
    VaultConflict {
        remote: Box<VaultEnvelope>,
    },
    ResyncRequired {
        min_retained_seq: u64,
        latest_seq: u64,
    },
    MediaNotReady(String),
    MediaImmutable(String),
    RateLimited {
        retry_after_secs: u64,
        message: String,
    },
    BadRequest {
        code: String,
        message: String,
    },
    NotFound(String),
    Network(String),
    Server(String),
}

impl SyncClientError {
    pub fn is_offline(&self) -> bool {
        matches!(self, Self::Network(_))
    }

    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::Network(_) | Self::Server(_) | Self::RateLimited { .. } | Self::MediaNotReady(_)
        )
    }
}

impl fmt::Display for SyncClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unauthorized(msg)
            | Self::MediaNotReady(msg)
            | Self::MediaImmutable(msg)
            | Self::NotFound(msg)
            | Self::Network(msg)
            | Self::Server(msg) => f.write_str(msg),
            Self::VaultConflict { .. } => f.write_str("Vault version conflict"),
            Self::ResyncRequired { .. } => f.write_str("Full sync resync required"),
            Self::RateLimited {
                retry_after_secs,
                message,
            } => write!(f, "{message} (retry after {retry_after_secs}s)"),
            Self::BadRequest { code, message } => write!(f, "{code}: {message}"),
        }
    }
}

impl std::error::Error for SyncClientError {}

/// Scrubs any occurrences of sensitive substrings and bounds message length.
pub fn redact_secret_text(text: &str, secrets: &[&str]) -> String {
    let mut out = text.to_string();
    for secret in secrets {
        if !secret.is_empty() && secret.len() >= 4 {
            out = out.replace(secret, "[REDACTED]");
        }
    }
    if out.chars().count() > MAX_ERROR_MESSAGE_CHARS {
        let mut truncated: String = out.chars().take(MAX_ERROR_MESSAGE_CHARS).collect();
        truncated.push_str("...");
        truncated
    } else {
        out
    }
}

/// Validates and normalizes an HTTP(S) sync server base URL (no userinfo, query, or fragment).
pub fn validate_sync_base_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed).map_err(|_| "Invalid sync server URL".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err("Invalid sync server URL".to_string());
    }
    Ok(trimmed.trim_end_matches('/').to_string())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ErrorEnvelope {
    #[serde(default)]
    error: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    vault: Option<VaultEnvelope>,
    #[serde(default)]
    min_retained_seq: Option<u64>,
    #[serde(default)]
    latest_seq: Option<u64>,
    #[serde(default)]
    retry_after_secs: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteVaultResponse {
    deleted: bool,
    server_seq: u64,
}

#[derive(Clone)]
pub struct SyncHttpClient {
    http: Client,
    base_url: String,
    base_parsed: Url,
    bearer_token: Zeroizing<String>,
    device_id: String,
}

impl fmt::Debug for SyncHttpClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncHttpClient")
            .field("base_url", &self.base_url)
            .field("device_id", &self.device_id)
            .field("bearer_token", &"[REDACTED]")
            .finish()
    }
}

impl SyncHttpClient {
    pub fn new(base_url: &str, bearer_token: &str, device_id: &str) -> Result<Self, String> {
        crate::tls::initialize();
        let normalized_base = validate_sync_base_url(base_url)?;
        let base_parsed =
            Url::parse(&normalized_base).map_err(|_| "Invalid sync server URL".to_string())?;
        if bearer_token.trim().is_empty()
            || bearer_token.contains('\r')
            || bearer_token.contains('\n')
        {
            return Err("Invalid sync session token".to_string());
        }
        if device_id.trim().is_empty() || device_id.contains('\r') || device_id.contains('\n') {
            return Err("Invalid sync device ID".to_string());
        }
        let http = Client::builder()
            .use_rustls_tls()
            .connect_timeout(HTTP_CONNECT_TIMEOUT)
            .timeout(HTTP_TIMEOUT)
            .build()
            .map_err(|_| "Failed to initialize sync HTTP client".to_string())?;

        Ok(Self {
            http,
            base_url: normalized_base,
            base_parsed,
            bearer_token: Zeroizing::new(bearer_token.trim().to_string()),
            device_id: device_id.trim().to_string(),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    pub(crate) fn with_base_url(&self, base_url: &str) -> Result<Self, String> {
        Self::new(base_url, self.bearer_token.as_str(), &self.device_id)
    }

    pub fn ws_url(&self) -> Result<String, SyncClientError> {
        let mut ws = self.base_parsed.clone();
        let ws_scheme = match ws.scheme() {
            "https" => "wss",
            "http" => "ws",
            _ => {
                return Err(SyncClientError::BadRequest {
                    code: "invalid_url".to_string(),
                    message: "Unsupported sync server scheme".to_string(),
                });
            }
        };
        ws.set_scheme(ws_scheme)
            .map_err(|_| SyncClientError::BadRequest {
                code: "invalid_url".to_string(),
                message: "Failed to construct WebSocket URL".to_string(),
            })?;
        {
            let mut segs = ws
                .path_segments_mut()
                .map_err(|_| SyncClientError::BadRequest {
                    code: "invalid_url".to_string(),
                    message: "Invalid sync server base URL".to_string(),
                })?;
            segs.pop_if_empty();
            segs.extend(["api", "v1", "sync", "ws"]);
        }
        ws.set_query(None);
        ws.set_fragment(None);
        Ok(ws.to_string())
    }

    /// Connects the sync WebSocket using `Authorization: Bearer` header (never query params).
    pub async fn connect_ws(&self) -> Result<SyncWsStream, SyncClientError> {
        let ws_url = self.ws_url()?;
        let mut req = ws_url
            .into_client_request()
            .map_err(|e| SyncClientError::Network(self.redact(&e.to_string())))?;
        let auth_value = Zeroizing::new(format!("Bearer {}", self.bearer_token.as_str()));
        let auth_header =
            HeaderValue::from_str(&auth_value).map_err(|_| SyncClientError::BadRequest {
                code: "invalid_header".to_string(),
                message: "Invalid authorization header".to_string(),
            })?;
        let device_header =
            HeaderValue::from_str(&self.device_id).map_err(|_| SyncClientError::BadRequest {
                code: "invalid_header".to_string(),
                message: "Invalid device ID header".to_string(),
            })?;
        req.headers_mut().insert(AUTHORIZATION, auth_header);
        req.headers_mut().insert(HEADER_DEVICE_ID, device_header);

        let (stream, _) = connect_async(req)
            .await
            .map_err(|e| SyncClientError::Network(self.redact(&e.to_string())))?;
        Ok(stream)
    }

    pub async fn bootstrap(
        &self,
        message_limit: Option<usize>,
    ) -> Result<BootstrapResponse, SyncClientError> {
        let mut url = self.endpoint(&["api", "v1", "sync", "bootstrap"])?;
        if let Some(limit) = message_limit {
            url.query_pairs_mut()
                .append_pair("messageLimit", &limit.to_string());
        }
        let resp = self
            .with_auth(self.http.get(url))
            .send()
            .await
            .map_err(|e| self.map_reqwest_err(e))?;
        self.decode_json(resp).await
    }

    pub async fn get_changes(
        &self,
        since_seq: u64,
        limit: u32,
    ) -> Result<ChangesResponse, SyncClientError> {
        let mut url = self.endpoint(&["api", "v1", "sync", "changes"])?;
        {
            let mut qp = url.query_pairs_mut();
            qp.append_pair("since_seq", &since_seq.to_string());
            qp.append_pair("limit", &limit.to_string());
        }
        let resp = self
            .with_auth(self.http.get(url))
            .send()
            .await
            .map_err(|e| self.map_reqwest_err(e))?;
        self.decode_json(resp).await
    }

    pub async fn get_vault(&self) -> Result<VaultStatusResponse, SyncClientError> {
        let url = self.endpoint(&["api", "v1", "sync", "vault"])?;
        let resp = self
            .with_auth(self.http.get(url))
            .send()
            .await
            .map_err(|e| self.map_reqwest_err(e))?;
        self.decode_json(resp).await
    }

    pub async fn put_vault(
        &self,
        req: &PutVaultRequest,
    ) -> Result<PutVaultResponse, SyncClientError> {
        let url = self.endpoint(&["api", "v1", "sync", "vault"])?;
        let resp = self
            .with_auth(self.http.put(url))
            .json(req)
            .send()
            .await
            .map_err(|e| self.map_reqwest_err(e))?;
        self.decode_json(resp).await
    }

    pub async fn delete_vault(&self) -> Result<(bool, u64), SyncClientError> {
        let mut url = self.endpoint(&["api", "v1", "sync", "vault"])?;
        url.query_pairs_mut()
            .append_pair("origin_device_id", &self.device_id);
        let resp = self
            .with_auth(self.http.delete(url))
            .send()
            .await
            .map_err(|e| self.map_reqwest_err(e))?;
        let decoded: DeleteVaultResponse = self.decode_json(resp).await?;
        Ok((decoded.deleted, decoded.server_seq))
    }

    pub async fn upsert_setting(
        &self,
        key: &str,
        req: &UpsertSettingRequest,
    ) -> Result<UpsertSettingResponse, SyncClientError> {
        let url = self.endpoint(&["api", "v1", "sync", "settings", key])?;
        let resp = self
            .with_auth(self.http.put(url))
            .json(req)
            .send()
            .await
            .map_err(|e| self.map_reqwest_err(e))?;
        self.decode_json(resp).await
    }

    pub async fn get_chart_drawings(
        &self,
        symbol: &str,
    ) -> Result<ChartDrawingsSyncDto, SyncClientError> {
        let clean = symbol.trim().to_ascii_uppercase();
        let url = self.endpoint(&["api", "v1", "sync", "drawings", &clean])?;
        let resp = self
            .with_auth(self.http.get(url))
            .send()
            .await
            .map_err(|e| self.map_reqwest_err(e))?;
        self.decode_json(resp).await
    }

    pub async fn put_chart_drawings(
        &self,
        symbol: &str,
        drawings_json: &serde_json::Value,
        updated_at_ms: i64,
    ) -> Result<ChartDrawingsSyncDto, SyncClientError> {
        let clean = symbol.trim().to_ascii_uppercase();
        let url = self.endpoint(&["api", "v1", "sync", "drawings", &clean])?;
        let body = serde_json::json!({
            "drawingsJson": drawings_json,
            "updatedAtMs": updated_at_ms,
            "originDeviceId": self.device_id,
        });
        let resp = self
            .with_auth(self.http.put(url))
            .json(&body)
            .send()
            .await
            .map_err(|e| self.map_reqwest_err(e))?;
        self.decode_json(resp).await
    }

    pub async fn upsert_thread(
        &self,
        req: &UpsertAiThreadRequest,
    ) -> Result<AiThreadDto, SyncClientError> {
        let url = self.endpoint(&["api", "v1", "sync", "ai", "threads"])?;
        let resp = self
            .with_auth(self.http.post(url))
            .json(req)
            .send()
            .await
            .map_err(|e| self.map_reqwest_err(e))?;
        self.decode_json(resp).await
    }

    pub async fn append_message(
        &self,
        req: &AppendAiMessageRequest,
    ) -> Result<AiMessageDto, SyncClientError> {
        let url = self.endpoint(&["api", "v1", "sync", "ai", "messages"])?;
        let resp = self
            .with_auth(self.http.post(url))
            .json(req)
            .send()
            .await
            .map_err(|e| self.map_reqwest_err(e))?;
        self.decode_json(resp).await
    }

    pub async fn delete_message(
        &self,
        message_id: &str,
    ) -> Result<DeleteAiMessageResponse, SyncClientError> {
        let mut url = self.endpoint(&["api", "v1", "sync", "ai", "messages", message_id])?;
        url.query_pairs_mut()
            .append_pair("origin_device_id", &self.device_id);
        let resp = self
            .with_auth(self.http.delete(url))
            .send()
            .await
            .map_err(|e| self.map_reqwest_err(e))?;
        self.decode_json(resp).await
    }

    pub async fn presign_upload(
        &self,
        req: &PresignUploadRequest,
    ) -> Result<PresignUploadResponse, SyncClientError> {
        let url = self.endpoint(&["api", "v1", "media", "presign-upload"])?;
        let resp = self
            .with_auth(self.http.post(url))
            .json(req)
            .send()
            .await
            .map_err(|e| self.map_reqwest_err(e))?;
        self.decode_json(resp).await
    }

    /// Uploads normalized media bytes to a presigned URL without forwarding bearer tokens.
    pub async fn upload_presigned(
        &self,
        presign: &PresignUploadResponse,
        bytes: Vec<u8>,
    ) -> Result<(), SyncClientError> {
        let url = self.resolve_media_url(&presign.upload_url)?;
        let mut req = self.http.put(url).body(bytes);
        for (name, value) in &presign.upload_headers {
            if name.eq_ignore_ascii_case("authorization") {
                continue;
            }
            if name.eq_ignore_ascii_case("content-type") {
                req = req.header(CONTENT_TYPE, value);
            } else {
                req = req.header(name.as_str(), value.as_str());
            }
        }
        let resp = req.send().await.map_err(|e| self.map_reqwest_err(e))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(self.parse_error_response(resp).await)
        }
    }

    pub async fn commit_media(
        &self,
        media_id: &str,
    ) -> Result<CommitMediaResponse, SyncClientError> {
        let mut url = self.endpoint(&["api", "v1", "media", media_id, "commit"])?;
        url.query_pairs_mut()
            .append_pair("origin_device_id", &self.device_id);
        let resp = self
            .with_auth(self.http.post(url))
            .send()
            .await
            .map_err(|e| self.map_reqwest_err(e))?;
        self.decode_json(resp).await
    }

    pub async fn get_media_metadata(
        &self,
        media_id: &str,
    ) -> Result<MediaMetadataResponse, SyncClientError> {
        let url = self.endpoint(&["api", "v1", "media", media_id])?;
        let resp = self
            .with_auth(self.http.get(url))
            .send()
            .await
            .map_err(|e| self.map_reqwest_err(e))?;
        self.decode_json(resp).await
    }

    /// Downloads media bytes from a signed URL, enforcing `MAX_MEDIA_BYTES`.
    pub async fn download_media_bytes(
        &self,
        download_url: &str,
    ) -> Result<Vec<u8>, SyncClientError> {
        let url = self.resolve_media_url(download_url)?;
        let mut resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| self.map_reqwest_err(e))?;
        if !resp.status().is_success() {
            return Err(self.parse_error_response(resp).await);
        }
        if let Some(len) = resp.content_length() {
            if len > MAX_MEDIA_BYTES as u64 {
                return Err(SyncClientError::BadRequest {
                    code: "payload_too_large".to_string(),
                    message: format!(
                        "Downloaded media exceeds maximum size of {MAX_MEDIA_BYTES} bytes"
                    ),
                });
            }
        }
        let mut out = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| self.map_reqwest_err(e))? {
            if out.len().saturating_add(chunk.len()) > MAX_MEDIA_BYTES {
                return Err(SyncClientError::BadRequest {
                    code: "payload_too_large".to_string(),
                    message: format!(
                        "Downloaded media exceeds maximum size of {MAX_MEDIA_BYTES} bytes"
                    ),
                });
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }

    fn endpoint(&self, segments: &[&str]) -> Result<Url, SyncClientError> {
        let mut url = self.base_parsed.clone();
        {
            let mut segs = url
                .path_segments_mut()
                .map_err(|_| SyncClientError::BadRequest {
                    code: "invalid_url".to_string(),
                    message: "Invalid sync server base URL".to_string(),
                })?;
            segs.pop_if_empty();
            segs.extend(segments.iter().copied());
        }
        url.set_query(None);
        url.set_fragment(None);
        Ok(url)
    }

    fn resolve_media_url(&self, raw: &str) -> Result<Url, SyncClientError> {
        let resolved =
            self.base_parsed
                .join(raw.trim())
                .map_err(|_| SyncClientError::BadRequest {
                    code: "invalid_media_url".to_string(),
                    message: "Invalid signed media URL".to_string(),
                })?;
        if !matches!(resolved.scheme(), "http" | "https") {
            return Err(SyncClientError::BadRequest {
                code: "invalid_media_url".to_string(),
                message: "Unsupported media URL scheme".to_string(),
            });
        }
        if self.base_parsed.scheme() == "https" && resolved.scheme() != "https" {
            return Err(SyncClientError::BadRequest {
                code: "insecure_media_url".to_string(),
                message: "Refusing insecure HTTP media URL from HTTPS sync server".to_string(),
            });
        }
        Ok(resolved)
    }

    fn with_auth(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        builder
            .bearer_auth(self.bearer_token.as_str())
            .header(HEADER_DEVICE_ID, &self.device_id)
    }

    fn redact(&self, text: &str) -> String {
        redact_secret_text(text, &[self.bearer_token.as_str()])
    }

    fn map_reqwest_err(&self, err: reqwest::Error) -> SyncClientError {
        let raw = if err.is_timeout() {
            "Sync request timed out".to_string()
        } else if err.is_connect() {
            "Unable to reach sync server".to_string()
        } else {
            self.redact(&err.to_string())
        };
        SyncClientError::Network(raw)
    }

    async fn decode_json<T: serde::de::DeserializeOwned>(
        &self,
        resp: Response,
    ) -> Result<T, SyncClientError> {
        if !resp.status().is_success() {
            return Err(self.parse_error_response(resp).await);
        }
        resp.json::<T>()
            .await
            .map_err(|e| SyncClientError::Server(self.redact(&format!("Invalid server JSON: {e}"))))
    }

    async fn parse_error_response(&self, resp: Response) -> SyncClientError {
        let status = resp.status();
        let retry_after_hdr = resp
            .headers()
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());

        let parsed = resp.json::<ErrorEnvelope>().await.ok();
        let code = parsed
            .as_ref()
            .map(|e| e.error.as_str())
            .unwrap_or("")
            .to_string();
        let message = parsed
            .as_ref()
            .filter(|e| !e.message.trim().is_empty())
            .map(|e| self.redact(e.message.trim()))
            .unwrap_or_else(|| format!("Sync server returned HTTP {}", status.as_u16()));

        match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                SyncClientError::Unauthorized(message)
            }
            StatusCode::NOT_FOUND => SyncClientError::NotFound(message),
            StatusCode::CONFLICT => {
                if code == "vault_conflict" {
                    if let Some(vault) = parsed.as_ref().and_then(|e| e.vault.clone()) {
                        return SyncClientError::VaultConflict {
                            remote: Box::new(vault),
                        };
                    }
                }
                if code == "resync_required" {
                    return SyncClientError::ResyncRequired {
                        min_retained_seq: parsed
                            .as_ref()
                            .and_then(|e| e.min_retained_seq)
                            .unwrap_or(0),
                        latest_seq: parsed.as_ref().and_then(|e| e.latest_seq).unwrap_or(0),
                    };
                }
                if code == "media_not_ready" {
                    return SyncClientError::MediaNotReady(message);
                }
                if code == "media_immutable" {
                    return SyncClientError::MediaImmutable(message);
                }
                SyncClientError::BadRequest {
                    code: if code.is_empty() {
                        "conflict".to_string()
                    } else {
                        code
                    },
                    message,
                }
            }
            StatusCode::TOO_MANY_REQUESTS => {
                let retry_after_secs = retry_after_hdr
                    .or_else(|| parsed.and_then(|e| e.retry_after_secs))
                    .unwrap_or(5)
                    .clamp(1, 300);
                SyncClientError::RateLimited {
                    retry_after_secs,
                    message,
                }
            }
            s if s.is_server_error() => SyncClientError::Server(message),
            _ => SyncClientError::BadRequest {
                code: if code.is_empty() {
                    format!("http_{}", status.as_u16())
                } else {
                    code
                },
                message,
            },
        }
    }
}
