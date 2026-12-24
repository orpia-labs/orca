use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aws_lc_rs::hmac::{self, Key, HMAC_SHA256};
use axum::http::HeaderMap;
use chrono::Utc;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub const DEFAULT_GATEWAY_MAX_SKEW_SECS: i64 = 300;
pub const DEFAULT_INTROSPECT_CACHE_TTL_SECS: u64 = 60;
pub const DEFAULT_INTROSPECT_CACHE_MAX_ENTRIES: usize = 1024;
const INTROSPECT_TIMEOUT_SECS: u64 = 10;

pub const HEADER_USER_ID: &str = "x-orca-user-id";
pub const HEADER_USER_EMAIL: &str = "x-orca-user-email";
pub const HEADER_TIMESTAMP: &str = "x-orca-timestamp";
pub const HEADER_SIGNATURE: &str = "x-orca-signature";

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedUser {
    #[serde(alias = "user_id")]
    pub user_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "display_name")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "avatar_url")]
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    MissingCredentials,
    InvalidCredentials(String),
    ExpiredTimestamp,
    Disabled(String),
    UpstreamUnavailable(String),
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingCredentials => f.write_str("Missing authentication credentials"),
            Self::InvalidCredentials(msg) => f.write_str(msg),
            Self::ExpiredTimestamp => f.write_str("Request timestamp is outside allowed skew"),
            Self::Disabled(msg) => f.write_str(msg),
            Self::UpstreamUnavailable(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for AuthError {}

pub trait AuthVerifier: Send + Sync {
    fn verify_request<'a>(
        &'a self,
        method: &'a str,
        path: &'a str,
        headers: &'a HeaderMap,
        ticket: Option<&'a str>,
    ) -> BoxFuture<'a, Result<VerifiedUser, AuthError>>;
}

pub struct GatewaySignedHeaderVerifier {
    secret: Zeroizing<Vec<u8>>,
    max_skew_secs: i64,
}

impl fmt::Debug for GatewaySignedHeaderVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GatewaySignedHeaderVerifier")
            .field("secret", &"[REDACTED]")
            .field("max_skew_secs", &self.max_skew_secs)
            .finish()
    }
}

impl GatewaySignedHeaderVerifier {
    pub fn new(secret: Vec<u8>) -> Self {
        Self {
            secret: Zeroizing::new(secret),
            max_skew_secs: DEFAULT_GATEWAY_MAX_SKEW_SECS,
        }
    }

    pub fn with_max_skew(mut self, max_skew_secs: i64) -> Self {
        self.max_skew_secs = max_skew_secs.max(0);
        self
    }

    pub fn canonical_string(
        timestamp: i64,
        method: &str,
        path: &str,
        user_id: &str,
        email: &str,
    ) -> String {
        let method_upper = method.to_ascii_uppercase();
        let clean_path = path.split('?').next().unwrap_or(path);
        format!("{timestamp}\n{method_upper}\n{clean_path}\n{user_id}\n{email}")
    }

    pub fn sign_request(
        secret: &[u8],
        timestamp: i64,
        method: &str,
        path: &str,
        user_id: &str,
        email: &str,
    ) -> String {
        let canonical = Self::canonical_string(timestamp, method, path, user_id, email);
        let key = Key::new(HMAC_SHA256, secret);
        let tag = hmac::sign(&key, canonical.as_bytes());
        hex::encode(tag.as_ref())
    }

    pub fn verify_request_at(
        &self,
        method: &str,
        path: &str,
        headers: &HeaderMap,
        now_secs: i64,
    ) -> Result<VerifiedUser, AuthError> {
        let has_any = headers.contains_key(HEADER_USER_ID)
            || headers.contains_key(HEADER_USER_EMAIL)
            || headers.contains_key(HEADER_TIMESTAMP)
            || headers.contains_key(HEADER_SIGNATURE);
        if !has_any {
            return Err(AuthError::MissingCredentials);
        }

        let user_id = header_str(headers, HEADER_USER_ID)?
            .filter(|v| !v.is_empty())
            .ok_or_else(|| AuthError::InvalidCredentials("Missing X-Orca-User-Id".to_string()))?;
        reject_crlf(user_id, "X-Orca-User-Id")?;

        let email = header_str(headers, HEADER_USER_EMAIL)?.unwrap_or("");
        reject_crlf(email, "X-Orca-User-Email")?;

        let ts_raw = header_str(headers, HEADER_TIMESTAMP)?
            .filter(|v| !v.is_empty())
            .ok_or_else(|| AuthError::InvalidCredentials("Missing X-Orca-Timestamp".to_string()))?;
        if !ts_raw.bytes().all(|b| b.is_ascii_digit()) {
            return Err(AuthError::InvalidCredentials(
                "Invalid X-Orca-Timestamp".to_string(),
            ));
        }
        let ts = ts_raw
            .parse::<i64>()
            .map_err(|_| AuthError::InvalidCredentials("Invalid X-Orca-Timestamp".to_string()))?;
        let skew = (i128::from(now_secs) - i128::from(ts)).abs();
        if skew > i128::from(self.max_skew_secs) {
            return Err(AuthError::ExpiredTimestamp);
        }

        let sig_raw = header_str(headers, HEADER_SIGNATURE)?
            .filter(|v| !v.is_empty())
            .ok_or_else(|| AuthError::InvalidCredentials("Missing X-Orca-Signature".to_string()))?;
        if sig_raw.len() != 64 || !sig_raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(AuthError::InvalidCredentials(
                "Invalid X-Orca-Signature format".to_string(),
            ));
        }
        let provided_sig = hex::decode(sig_raw)
            .map_err(|_| AuthError::InvalidCredentials("Invalid X-Orca-Signature".to_string()))?;

        let canonical = Self::canonical_string(ts, method, path, user_id, email);
        let key = Key::new(HMAC_SHA256, &self.secret);
        let expected_tag = hmac::sign(&key, canonical.as_bytes());
        if !bool::from(provided_sig.as_slice().ct_eq(expected_tag.as_ref())) {
            return Err(AuthError::InvalidCredentials(
                "Invalid gateway signature".to_string(),
            ));
        }

        let email_opt = if email.is_empty() {
            None
        } else {
            Some(email.to_ascii_lowercase())
        };

        Ok(VerifiedUser {
            user_id: user_id.to_string(),
            email: email_opt,
            display_name: None,
            avatar_url: None,
        })
    }
}

impl AuthVerifier for GatewaySignedHeaderVerifier {
    fn verify_request<'a>(
        &'a self,
        method: &'a str,
        path: &'a str,
        headers: &'a HeaderMap,
        _ticket: Option<&'a str>,
    ) -> BoxFuture<'a, Result<VerifiedUser, AuthError>> {
        let now_secs = Utc::now().timestamp();
        let result = self.verify_request_at(method, path, headers, now_secs);
        Box::pin(async move { result })
    }
}

struct CachedTokenEntry {
    user: VerifiedUser,
    inserted_at: Instant,
}

pub struct UpstreamIntrospectVerifier {
    client: Client,
    introspect_url: String,
    user_id_pointer: String,
    cache_ttl: Duration,
    cache_max_entries: usize,
    cache: Arc<Mutex<HashMap<[u8; 32], CachedTokenEntry>>>,
}

impl fmt::Debug for UpstreamIntrospectVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpstreamIntrospectVerifier")
            .field("introspect_url", &self.introspect_url)
            .field("user_id_pointer", &self.user_id_pointer)
            .field("cache_ttl", &self.cache_ttl)
            .field("cache_max_entries", &self.cache_max_entries)
            .finish()
    }
}

impl UpstreamIntrospectVerifier {
    pub fn new(introspect_url: String, user_id_pointer: String) -> Result<Self, AuthError> {
        let client = Client::builder()
            .timeout(Duration::from_secs(INTROSPECT_TIMEOUT_SECS))
            .build()
            .map_err(|_| {
                AuthError::UpstreamUnavailable("Failed to initialize HTTP auth client".to_string())
            })?;
        Ok(Self {
            client,
            introspect_url,
            user_id_pointer,
            cache_ttl: Duration::from_secs(DEFAULT_INTROSPECT_CACHE_TTL_SECS),
            cache_max_entries: DEFAULT_INTROSPECT_CACHE_MAX_ENTRIES,
            cache: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn with_cache_config(mut self, ttl: Duration, max_entries: usize) -> Self {
        self.cache_ttl = ttl;
        self.cache_max_entries = max_entries.max(1);
        self
    }

    fn cache_get(&self, key: &[u8; 32]) -> Option<VerifiedUser> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = cache.get(key) {
            if entry.inserted_at.elapsed() < self.cache_ttl {
                return Some(entry.user.clone());
            }
            cache.remove(key);
        }
        None
    }

    fn cache_insert(&self, key: [u8; 32], user: VerifiedUser) {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let ttl = self.cache_ttl;
        cache.retain(|_, entry| entry.inserted_at.elapsed() < ttl);
        if cache.len() >= self.cache_max_entries && !cache.contains_key(&key) {
            if let Some(oldest_key) = cache
                .iter()
                .min_by_key(|(_, entry)| entry.inserted_at)
                .map(|(k, _)| *k)
            {
                cache.remove(&oldest_key);
            }
        }
        cache.insert(
            key,
            CachedTokenEntry {
                user,
                inserted_at: Instant::now(),
            },
        );
    }

    fn extract_user(&self, body: &Value) -> Result<VerifiedUser, AuthError> {
        let user_id = body
            .pointer(&self.user_id_pointer)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                if self.user_id_pointer == crate::config::DEFAULT_INTROSPECT_USER_ID_POINTER {
                    body.pointer("/id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                } else {
                    None
                }
            })
            .ok_or_else(|| {
                AuthError::InvalidCredentials(
                    "Upstream auth response missing user identifier".to_string(),
                )
            })?;

        let email = first_non_empty_str(body, &["/user/email", "/email"]);
        let display_name = first_non_empty_str(
            body,
            &[
                "/user/displayName",
                "/user/display_name",
                "/user/name",
                "/displayName",
                "/display_name",
                "/name",
            ],
        );
        let avatar_url = first_non_empty_str(
            body,
            &[
                "/user/avatarUrl",
                "/user/avatar_url",
                "/avatarUrl",
                "/avatar_url",
            ],
        );

        Ok(VerifiedUser {
            user_id: user_id.to_string(),
            email,
            display_name,
            avatar_url,
        })
    }
}

impl AuthVerifier for UpstreamIntrospectVerifier {
    fn verify_request<'a>(
        &'a self,
        _method: &'a str,
        _path: &'a str,
        headers: &'a HeaderMap,
        ticket: Option<&'a str>,
    ) -> BoxFuture<'a, Result<VerifiedUser, AuthError>> {
        let token = extract_bearer_or_ticket(headers, ticket);
        Box::pin(async move {
            let token = token.ok_or(AuthError::MissingCredentials)?;
            let token_hash: [u8; 32] = Sha256::digest(token.as_bytes()).into();

            if let Some(cached) = self.cache_get(&token_hash) {
                return Ok(cached);
            }

            let resp = self
                .client
                .get(&self.introspect_url)
                .bearer_auth(token.as_str())
                .send()
                .await
                .map_err(|_| {
                    AuthError::UpstreamUnavailable("Upstream auth request failed".to_string())
                })?;

            let status = resp.status();
            if status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN
            {
                return Err(AuthError::InvalidCredentials(
                    "Upstream rejected credentials".to_string(),
                ));
            }
            if !status.is_success() {
                return Err(AuthError::UpstreamUnavailable(
                    "Upstream auth returned error status".to_string(),
                ));
            }

            let body: Value = resp.json().await.map_err(|_| {
                AuthError::UpstreamUnavailable("Upstream auth returned invalid JSON".to_string())
            })?;
            let user = self.extract_user(&body)?;
            self.cache_insert(token_hash, user.clone());
            Ok(user)
        })
    }
}

pub struct StaticDevTokensVerifier {
    tokens: BTreeMap<[u8; 32], VerifiedUser>,
}

impl fmt::Debug for StaticDevTokensVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StaticDevTokensVerifier")
            .field("token_count", &self.tokens.len())
            .finish()
    }
}

impl StaticDevTokensVerifier {
    pub fn new(
        raw_tokens: BTreeMap<String, VerifiedUser>,
        allow_dev_tokens: bool,
    ) -> Result<Self, AuthError> {
        if !allow_dev_tokens {
            return Err(AuthError::Disabled(
                "Static dev tokens are disabled unless SYNC_ALLOW_DEV_TOKENS=1".to_string(),
            ));
        }
        let mut tokens = BTreeMap::new();
        for (raw, user) in raw_tokens {
            if raw.trim().is_empty() || user.user_id.trim().is_empty() {
                continue;
            }
            let digest: [u8; 32] = Sha256::digest(raw.as_bytes()).into();
            tokens.insert(digest, user);
        }
        Ok(Self { tokens })
    }
}

impl AuthVerifier for StaticDevTokensVerifier {
    fn verify_request<'a>(
        &'a self,
        _method: &'a str,
        _path: &'a str,
        headers: &'a HeaderMap,
        ticket: Option<&'a str>,
    ) -> BoxFuture<'a, Result<VerifiedUser, AuthError>> {
        let token = extract_bearer_or_ticket(headers, ticket);
        let result = match token {
            None => Err(AuthError::MissingCredentials),
            Some(token) => {
                let candidate: [u8; 32] = Sha256::digest(token.as_bytes()).into();
                let mut matched: Option<VerifiedUser> = None;
                for (expected_hash, user) in &self.tokens {
                    if bool::from(candidate.ct_eq(expected_hash)) {
                        matched = Some(user.clone());
                    }
                }
                matched.ok_or_else(|| {
                    AuthError::InvalidCredentials("Invalid bearer token".to_string())
                })
            }
        };
        Box::pin(async move { result })
    }
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, AuthError> {
    let Some(val) = headers.get(name) else {
        return Ok(None);
    };
    let s = val
        .to_str()
        .map_err(|_| AuthError::InvalidCredentials(format!("Header {name} must be valid ASCII")))?;
    Ok(Some(s.trim()))
}

fn reject_crlf(value: &str, name: &str) -> Result<(), AuthError> {
    if value.contains('\n') || value.contains('\r') {
        return Err(AuthError::InvalidCredentials(format!(
            "Header {name} contains invalid newline characters"
        )));
    }
    Ok(())
}

fn extract_bearer_or_ticket(headers: &HeaderMap, ticket: Option<&str>) -> Option<Zeroizing<String>> {
    if let Some(auth_val) = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
    {
        if let Some((scheme, token)) = auth_val.split_once(' ') {
            if scheme.eq_ignore_ascii_case("bearer") {
                let trimmed = token.trim();
                if !trimmed.is_empty() {
                    return Some(Zeroizing::new(trimmed.to_string()));
                }
            }
        }
    }
    ticket
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Zeroizing::new(s.to_string()))
}

fn first_non_empty_str(body: &Value, pointers: &[&str]) -> Option<String> {
    for ptr in pointers {
        if let Some(s) = body
            .pointer(ptr)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s.to_string());
        }
    }
    None
}
