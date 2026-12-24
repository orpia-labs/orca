use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use orca_sync_protocol::dto::VaultEntry;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::auth::{read_keyring_secret, CREDENTIAL_SERVICE};

const ACCOUNT: &str = "ai-provider";
const VAULT_DEK_PREFIX: &str = "sync-vault-dek:";
const VAULT_ACTIVE_PREFIX: &str = "sync-vault-active:";
const MAX_KEYRING_UTF16_LEN: usize = 1200;
const MAX_ACCOUNT_SCOPE_LEN: usize = 128;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProviderCredentials {
    base_url: String,
    api_key: String,
}

fn validate_provider_url(raw_url: &str) -> Result<(), String> {
    let url = reqwest::Url::parse(raw_url).map_err(|_| "Invalid AI provider URL".to_string())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("Invalid AI provider URL".into());
    }
    Ok(())
}

fn validate(content: &str) -> Result<ProviderCredentials, String> {
    // Windows Credential Manager stores a bounded UTF-16 credential blob.
    if content.encode_utf16().count() > MAX_KEYRING_UTF16_LEN {
        return Err("AI provider credentials are too long for desktop storage".into());
    }
    let credentials: ProviderCredentials =
        serde_json::from_str(content).map_err(|_| "Invalid AI provider credentials".to_string())?;
    validate_provider_url(&credentials.base_url)?;
    Ok(credentials)
}

fn validate_account_scope(account_scope: &str) -> Result<&str, String> {
    if account_scope.is_empty()
        || account_scope.len() > MAX_ACCOUNT_SCOPE_LEN
        || account_scope.trim() != account_scope
        || account_scope.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("Invalid account scope".into());
    }
    Ok(account_scope)
}

fn vault_dek_account(account_scope: &str) -> Result<String, String> {
    let scope = validate_account_scope(account_scope)?;
    Ok(format!("{VAULT_DEK_PREFIX}{scope}"))
}

fn vault_active_account(account_scope: &str) -> Result<String, String> {
    let scope = validate_account_scope(account_scope)?;
    Ok(format!("{VAULT_ACTIVE_PREFIX}{scope}"))
}

fn encode_vault_dek(dek: &[u8; 32]) -> Zeroizing<String> {
    Zeroizing::new(URL_SAFE_NO_PAD.encode(dek))
}

fn decode_vault_dek(encoded: &str) -> Result<[u8; 32], String> {
    let decoded = Zeroizing::new(
        URL_SAFE_NO_PAD
            .decode(encoded.trim())
            .map_err(|_| "Invalid vault DEK encoding".to_string())?,
    );
    if decoded.len() != 32 {
        return Err("Invalid vault DEK length".into());
    }
    let mut dek = [0u8; 32];
    dek.copy_from_slice(&decoded);
    Ok(dek)
}

pub(crate) fn validate_vault_active_entry(entry_json: &str) -> Result<(), String> {
    if entry_json.encode_utf16().count() > MAX_KEYRING_UTF16_LEN {
        return Err("Vault entry is too long for desktop storage".into());
    }
    let entry: VaultEntry =
        serde_json::from_str(entry_json).map_err(|_| "Invalid vault active entry".to_string())?;
    validate_provider_url(&entry.base_url)?;
    if !matches!(
        entry.protocol.trim().to_ascii_lowercase().as_str(),
        "chat" | "responses"
    ) {
        return Err("Invalid AI provider protocol in vault entry".into());
    }
    Ok(())
}

fn delete_keyring_account(account: &str, err_msg: &str) -> Result<(), String> {
    let entry = keyring::Entry::new(CREDENTIAL_SERVICE, account)
        .map_err(|_| "Desktop credential storage is unavailable".to_string())?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err(err_msg.to_string()),
    }
}

/// Persists validated AI provider credentials in the OS keyring, separate from Google login.
pub fn save_ai_provider_credentials(content: String) -> Result<(), String> {
    let credentials = validate(&content)?;
    let entry = keyring::Entry::new(CREDENTIAL_SERVICE, ACCOUNT)
        .map_err(|_| "Desktop credential storage is unavailable".to_string())?;
    if credentials.api_key.is_empty() {
        return match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err("Could not clear AI provider credentials".into()),
        };
    }
    entry
        .set_password(&content)
        .map_err(|_| "Could not save AI provider credentials".to_string())
}

/// Loads AI provider credentials from the OS keyring, degrading to `Ok(None)` when unavailable.
pub fn load_ai_provider_credentials() -> Result<Option<String>, String> {
    let Some(content) = read_keyring_secret(CREDENTIAL_SERVICE, ACCOUNT)
        .map_err(|_| "Could not load AI provider credentials".to_string())?
    else {
        return Ok(None);
    };
    validate(&content)?;
    Ok(Some(content))
}

/// Persists an unwrapped 32-byte vault DEK in an isolated per-account OS keyring slot.
pub fn save_vault_dek(account_scope: &str, dek: &[u8; 32]) -> Result<(), String> {
    let account = vault_dek_account(account_scope)?;
    let encoded = encode_vault_dek(dek);
    let entry = keyring::Entry::new(CREDENTIAL_SERVICE, &account)
        .map_err(|_| "Desktop credential storage is unavailable".to_string())?;
    entry
        .set_password(&encoded)
        .map_err(|_| "Could not save vault DEK".to_string())
}

/// Loads an unwrapped 32-byte vault DEK for `account_scope`, degrading to `Ok(None)` when absent or unavailable.
pub fn load_vault_dek(account_scope: &str) -> Result<Option<[u8; 32]>, String> {
    let account = vault_dek_account(account_scope)?;
    let Some(encoded) = read_keyring_secret(CREDENTIAL_SERVICE, &account)
        .map_err(|_| "Could not load vault DEK".to_string())?
    else {
        return Ok(None);
    };
    let encoded = Zeroizing::new(encoded);
    decode_vault_dek(&encoded).map(Some)
}

/// Removes the cached vault DEK for `account_scope`, leaving local-only `ai-provider` untouched.
pub fn clear_vault_dek(account_scope: &str) -> Result<(), String> {
    let account = vault_dek_account(account_scope)?;
    delete_keyring_account(&account, "Could not clear vault DEK")
}

/// Persists the active decrypted `VaultEntry` JSON in an isolated per-account OS keyring slot.
pub fn save_vault_active_entry(account_scope: &str, entry_json: &str) -> Result<(), String> {
    let account = vault_active_account(account_scope)?;
    validate_vault_active_entry(entry_json)?;
    let entry = keyring::Entry::new(CREDENTIAL_SERVICE, &account)
        .map_err(|_| "Desktop credential storage is unavailable".to_string())?;
    entry
        .set_password(entry_json)
        .map_err(|_| "Could not save active vault entry".to_string())
}

/// Loads the active decrypted `VaultEntry` JSON for `account_scope`, degrading to `Ok(None)` when absent or unavailable.
pub fn load_vault_active_entry(account_scope: &str) -> Result<Option<String>, String> {
    let account = vault_active_account(account_scope)?;
    let Some(content) = read_keyring_secret(CREDENTIAL_SERVICE, &account)
        .map_err(|_| "Could not load active vault entry".to_string())?
    else {
        return Ok(None);
    };
    if let Err(err) = validate_vault_active_entry(&content) {
        drop(Zeroizing::new(content));
        return Err(err);
    }
    Ok(Some(content))
}

/// Removes the active decrypted vault entry for `account_scope`, leaving local-only `ai-provider` untouched.
pub fn clear_vault_active_entry(account_scope: &str) -> Result<(), String> {
    let account = vault_active_account(account_scope)?;
    delete_keyring_account(&account, "Could not clear active vault entry")
}

/// Clears both `sync-vault-dek:<account_scope>` and `sync-vault-active:<account_scope>`,
/// leaving the local-only `ai-provider` slot completely untouched.
pub fn clear_vault_session(account_scope: &str) -> Result<(), String> {
    let dek_res = clear_vault_dek(account_scope);
    let active_res = clear_vault_active_entry(account_scope);
    match (dek_res, active_res) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(e), Ok(())) | (Ok(()), Err(e)) => Err(e),
        (Err(e1), Err(e2)) => Err(format!("{e1}; {e2}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_credentials_without_echoing_secrets() {
        for base in ["https://example.com/v1", "http://192.0.2.10:20128/v1"] {
            let raw = serde_json::json!({"baseUrl": base, "apiKey": "test-secret"}).to_string();
            assert_eq!(validate(&raw).unwrap().base_url, base);
        }
        for base in [
            "file:///secret",
            "https://user:test-secret@example.com",
            "https://example.com?key=test-secret",
        ] {
            let raw = serde_json::json!({"baseUrl": base, "apiKey": "test-secret"}).to_string();
            let error = validate(&raw).err().unwrap();
            assert!(!error.contains("test-secret"));
        }
        assert!(validate("{}").is_err());
        assert!(validate(&"x".repeat(1201)).is_err());
    }

    #[test]
    fn load_ai_provider_credentials_degrades_gracefully_without_keyring() {
        let res = load_ai_provider_credentials();
        assert!(
            res.is_ok(),
            "unavailable keyring should degrade to Ok(None), got {res:?}"
        );
    }

    #[test]
    fn test_vault_keyring_slots_do_not_touch_local_ai_provider() {
        let dek_account = vault_dek_account("acct:aaa").expect("valid dek account");
        let active_account = vault_active_account("acct:aaa").expect("valid active account");
        assert_eq!(dek_account, "sync-vault-dek:acct:aaa");
        assert_eq!(active_account, "sync-vault-active:acct:aaa");
        assert_ne!(dek_account, ACCOUNT);
        assert_ne!(active_account, ACCOUNT);
        assert_ne!(dek_account, active_account);

        assert!(vault_dek_account("").is_err());
        assert!(vault_dek_account("   ").is_err());
        assert!(vault_active_account("acct\nnewline").is_err());
        assert!(vault_dek_account(&"a".repeat(129)).is_err());

        // DEK encoding uses base64url no-pad for exact 32 bytes and rejects wrong lengths.
        let dek = [0xA5u8; 32];
        let encoded = encode_vault_dek(&dek);
        assert_eq!(encoded.len(), 43);
        assert!(!encoded.contains('='));
        assert_eq!(decode_vault_dek(&encoded).expect("decode 32-byte dek"), dek);
        let short_err = decode_vault_dek("AAAA").err().unwrap();
        assert!(!short_err.contains("AAAA"));
        assert!(decode_vault_dek("not-valid-base64!!!").is_err());

        // Active VaultEntry validation respects URL hygiene, protocol allowlist, and 1200 UTF-16 limit.
        let valid_entry = serde_json::json!({
            "id": "entry-1",
            "label": "OpenAI",
            "baseUrl": "https://api.openai.com/v1",
            "apiKey": "sk-test-secret",
            "model": "gpt-4.1",
            "protocol": "responses",
            "updatedAtMs": 12345
        })
        .to_string();
        assert!(validate_vault_active_entry(&valid_entry).is_ok());

        let bad_url_entry = serde_json::json!({
            "id": "entry-1",
            "label": "Bad",
            "baseUrl": "https://user:sk-test-secret@example.com/v1",
            "apiKey": "sk-test-secret",
            "model": "gpt-4.1",
            "protocol": "chat",
            "updatedAtMs": 12345
        })
        .to_string();
        let bad_url_err = validate_vault_active_entry(&bad_url_entry).err().unwrap();
        assert!(!bad_url_err.contains("sk-test-secret"));

        let bad_proto_entry = serde_json::json!({
            "id": "entry-1",
            "label": "Bad",
            "baseUrl": "https://api.openai.com/v1",
            "apiKey": "sk-test-secret",
            "model": "gpt-4.1",
            "protocol": "grpc",
            "updatedAtMs": 12345
        })
        .to_string();
        assert!(validate_vault_active_entry(&bad_proto_entry).is_err());

        assert!(validate_vault_active_entry("{}").is_err());
        assert!(validate_vault_active_entry(&"x".repeat(1201)).is_err());

        // Invalid inputs fail before touching the OS keyring.
        assert!(save_vault_dek("", &dek).is_err());
        assert!(save_vault_active_entry("acct:aaa", "{}").is_err());

        // Non-existent slots degrade gracefully without mutating OS Credential Manager.
        let missing_scope = format!("acct:test-missing-{}", uuid::Uuid::new_v4());
        assert!(load_vault_dek(&missing_scope).is_ok());
        assert!(load_vault_active_entry(&missing_scope).is_ok());
        assert!(clear_vault_session(&missing_scope).is_ok());
    }
}
