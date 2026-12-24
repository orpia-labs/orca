use std::collections::BTreeMap;
use std::env;
use std::fmt;
use std::path::PathBuf;

use zeroize::Zeroizing;

use crate::auth::VerifiedUser;

pub const DEFAULT_BIND_ADDR: &str = "127.0.0.1:8787";
pub const DEFAULT_SQLITE_PATH: &str = "./data/orca-sync.db";
pub const DEFAULT_MEDIA_DIR: &str = "./data/media";
pub const DEFAULT_INTROSPECT_USER_ID_POINTER: &str = "/user/id";
pub const DEFAULT_MAX_CHANGELOG_ROWS: u64 = 10_000;
pub const DEFAULT_RATE_LIMIT_VAULT_PER_MIN: u32 = 20;
pub const DEFAULT_RATE_LIMIT_MEDIA_PER_MIN: u32 = 30;
pub const DEFAULT_RATE_LIMIT_GENERAL_PER_MIN: u32 = 120;

#[derive(Clone, PartialEq, Eq)]
pub enum AuthMode {
    GatewaySignedHeader {
        hmac_secret: Zeroizing<String>,
    },
    UpstreamIntrospect {
        introspect_url: String,
        user_id_pointer: String,
    },
    StaticDevTokens {
        tokens: BTreeMap<String, VerifiedUser>,
    },
}

impl fmt::Debug for AuthMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GatewaySignedHeader { .. } => f
                .debug_struct("GatewaySignedHeader")
                .field("hmac_secret", &"[REDACTED]")
                .finish(),
            Self::UpstreamIntrospect {
                introspect_url,
                user_id_pointer,
            } => f
                .debug_struct("UpstreamIntrospect")
                .field("introspect_url", introspect_url)
                .field("user_id_pointer", user_id_pointer)
                .finish(),
            Self::StaticDevTokens { tokens } => f
                .debug_struct("StaticDevTokens")
                .field("token_count", &tokens.len())
                .finish(),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ServerConfig {
    pub bind_addr: String,
    pub sqlite_path: PathBuf,
    pub media_dir: PathBuf,
    pub media_signing_secret: Zeroizing<String>,
    pub auth_mode: AuthMode,
    pub allow_dev_tokens: bool,
    pub max_changelog_rows: u64,
    pub rate_limit_vault_per_min: u32,
    pub rate_limit_media_per_min: u32,
    pub rate_limit_general_per_min: u32,
}

impl fmt::Debug for ServerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerConfig")
            .field("bind_addr", &self.bind_addr)
            .field("sqlite_path", &self.sqlite_path)
            .field("media_dir", &self.media_dir)
            .field("media_signing_secret", &"[REDACTED]")
            .field("auth_mode", &self.auth_mode)
            .field("allow_dev_tokens", &self.allow_dev_tokens)
            .field("max_changelog_rows", &self.max_changelog_rows)
            .field("rate_limit_vault_per_min", &self.rate_limit_vault_per_min)
            .field("rate_limit_media_per_min", &self.rate_limit_media_per_min)
            .field(
                "rate_limit_general_per_min",
                &self.rate_limit_general_per_min,
            )
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(String);

impl ConfigError {
    pub fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

impl ServerConfig {
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.bind_addr.trim().is_empty() {
            return Err(ConfigError::new("SYNC_BIND_ADDR must not be empty"));
        }
        if self.sqlite_path.as_os_str().is_empty() {
            return Err(ConfigError::new("SYNC_SQLITE_PATH must not be empty"));
        }
        if self.media_dir.as_os_str().is_empty() {
            return Err(ConfigError::new("SYNC_MEDIA_DIR must not be empty"));
        }
        if self.media_signing_secret.trim().is_empty() {
            return Err(ConfigError::new(
                "SYNC_MEDIA_SIGNING_SECRET must not be empty",
            ));
        }
        match &self.auth_mode {
            AuthMode::GatewaySignedHeader { hmac_secret } => {
                if hmac_secret.trim().is_empty() {
                    return Err(ConfigError::new(
                        "SYNC_GATEWAY_HMAC_SECRET must not be empty",
                    ));
                }
            }
            AuthMode::UpstreamIntrospect {
                introspect_url,
                user_id_pointer,
            } => {
                let url = introspect_url.trim();
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    return Err(ConfigError::new(
                        "SYNC_INTROSPECT_URL must start with http:// or https://",
                    ));
                }
                if !user_id_pointer.starts_with('/') {
                    return Err(ConfigError::new(
                        "SYNC_INTROSPECT_USER_ID_POINTER must be a JSON pointer starting with '/'",
                    ));
                }
            }
            AuthMode::StaticDevTokens { .. } => {
                if !self.allow_dev_tokens {
                    return Err(ConfigError::new(
                        "StaticDevTokens auth mode requires SYNC_ALLOW_DEV_TOKENS=1",
                    ));
                }
            }
        }
        if self.max_changelog_rows == 0 {
            return Err(ConfigError::new("SYNC_MAX_CHANGELOG_ROWS must be > 0"));
        }
        if self.rate_limit_vault_per_min == 0
            || self.rate_limit_media_per_min == 0
            || self.rate_limit_general_per_min == 0
        {
            return Err(ConfigError::new("Rate limit values must be > 0"));
        }
        Ok(())
    }

    pub fn from_env() -> Result<Self, ConfigError> {
        let bind_addr = env::var("SYNC_BIND_ADDR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_BIND_ADDR.to_string());
        let sqlite_path = env::var("SYNC_SQLITE_PATH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_SQLITE_PATH));
        let media_dir = env::var("SYNC_MEDIA_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_MEDIA_DIR));
        let media_signing_secret = Zeroizing::new(
            env::var("SYNC_MEDIA_SIGNING_SECRET")
                .map_err(|_| ConfigError::new("SYNC_MEDIA_SIGNING_SECRET is required"))?,
        );
        let allow_dev_tokens = env::var("SYNC_ALLOW_DEV_TOKENS")
            .ok()
            .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true"))
            .unwrap_or(false);

        let mode_raw = env::var("SYNC_AUTH_MODE")
            .map_err(|_| ConfigError::new("SYNC_AUTH_MODE is required"))?;
        let auth_mode = match mode_raw.trim().to_ascii_lowercase().as_str() {
            "gateway_signed_header" | "gateway_hmac" => {
                let hmac_secret = Zeroizing::new(
                    env::var("SYNC_GATEWAY_HMAC_SECRET")
                        .map_err(|_| ConfigError::new("SYNC_GATEWAY_HMAC_SECRET is required"))?,
                );
                AuthMode::GatewaySignedHeader { hmac_secret }
            }
            "upstream_introspect" => {
                let introspect_url = env::var("SYNC_INTROSPECT_URL")
                    .map_err(|_| ConfigError::new("SYNC_INTROSPECT_URL is required"))?;
                let user_id_pointer = env::var("SYNC_INTROSPECT_USER_ID_POINTER")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| DEFAULT_INTROSPECT_USER_ID_POINTER.to_string());
                AuthMode::UpstreamIntrospect {
                    introspect_url,
                    user_id_pointer,
                }
            }
            "static_dev_tokens" => {
                if !allow_dev_tokens {
                    return Err(ConfigError::new(
                        "StaticDevTokens auth mode requires SYNC_ALLOW_DEV_TOKENS=1",
                    ));
                }
                let raw = Zeroizing::new(env::var("SYNC_DEV_TOKENS_JSON").map_err(|_| {
                    ConfigError::new(
                        "SYNC_DEV_TOKENS_JSON is required for static_dev_tokens mode",
                    )
                })?);
                let tokens: BTreeMap<String, VerifiedUser> = serde_json::from_str(&raw)
                    .map_err(|_| ConfigError::new("SYNC_DEV_TOKENS_JSON must be valid JSON"))?;
                AuthMode::StaticDevTokens { tokens }
            }
            _ => {
                return Err(ConfigError::new(
                    "Unsupported SYNC_AUTH_MODE (expected gateway_signed_header, upstream_introspect, or static_dev_tokens)",
                ));
            }
        };

        let cfg = Self {
            bind_addr,
            sqlite_path,
            media_dir,
            media_signing_secret,
            auth_mode,
            allow_dev_tokens,
            max_changelog_rows: parse_env_u64(
                "SYNC_MAX_CHANGELOG_ROWS",
                DEFAULT_MAX_CHANGELOG_ROWS,
            )?,
            rate_limit_vault_per_min: parse_env_u32(
                "SYNC_RATE_LIMIT_VAULT_PER_MIN",
                DEFAULT_RATE_LIMIT_VAULT_PER_MIN,
            )?,
            rate_limit_media_per_min: parse_env_u32(
                "SYNC_RATE_LIMIT_MEDIA_PER_MIN",
                DEFAULT_RATE_LIMIT_MEDIA_PER_MIN,
            )?,
            rate_limit_general_per_min: parse_env_u32(
                "SYNC_RATE_LIMIT_GENERAL_PER_MIN",
                DEFAULT_RATE_LIMIT_GENERAL_PER_MIN,
            )?,
        };
        cfg.validate()?;
        Ok(cfg)
    }
}

fn parse_env_u64(key: &str, default: u64) -> Result<u64, ConfigError> {
    match env::var(key) {
        Ok(raw) if !raw.trim().is_empty() => raw
            .trim()
            .parse::<u64>()
            .map_err(|_| ConfigError::new(format!("{key} must be an unsigned integer"))),
        _ => Ok(default),
    }
}

fn parse_env_u32(key: &str, default: u32) -> Result<u32, ConfigError> {
    match env::var(key) {
        Ok(raw) if !raw.trim().is_empty() => raw
            .trim()
            .parse::<u32>()
            .map_err(|_| ConfigError::new(format!("{key} must be an unsigned integer"))),
        _ => Ok(default),
    }
}
