use std::time::Duration;
use std::time::Instant;

use orca_sync_protocol::dto::VaultEntry;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::{ai_credentials, auth::shared_http_client};

use super::{AgentProtocol, AiAgentConfig};

pub fn load_effective_ai_config_with(
    raw_setting_json: Option<&str>,
    vault_entry_json: Option<&str>,
    local_entry_json: Option<&str>,
) -> AiAgentConfig {
    let mut cfg = raw_setting_json
        .and_then(|raw| serde_json::from_str::<AiAgentConfig>(raw).ok())
        .unwrap_or_default();

    if let Some(raw_vault) = vault_entry_json {
        if let Ok(entry) = serde_json::from_str::<VaultEntry>(raw_vault) {
            // Vault entry owns provider endpoint/credentials/model/protocol; temperature,
            // custom_system_prompt, and device-local insecure_http_origin remain from raw_setting_json.
            cfg.base_url = entry.base_url.clone();
            cfg.api_key = entry.api_key.clone();
            cfg.model = entry.model.clone();
            cfg.protocol = match entry.protocol.trim().to_ascii_lowercase().as_str() {
                "responses" => AgentProtocol::Responses,
                _ => AgentProtocol::Chat,
            };
        }
        // Fail closed when a vault entry slot is present but malformed; never fall back to local ai-provider.
        return cfg;
    }

    if let Some(raw_secret) = local_entry_json {
        if let Ok(val) = serde_json::from_str::<Value>(raw_secret) {
            if let Some(key) = val.get("apiKey").and_then(Value::as_str) {
                cfg.api_key = key.to_string();
            }
            if cfg.base_url.trim().is_empty() {
                if let Some(url) = val.get("baseUrl").and_then(Value::as_str) {
                    cfg.base_url = url.to_string();
                }
            }
        }
    }
    cfg
}

fn resolve_effective_ai_config<F>(
    raw_setting_json: Option<&str>,
    vault_result: Result<Option<&str>, String>,
    load_local: F,
) -> (AiAgentConfig, Option<String>)
where
    F: FnOnce() -> Result<Option<String>, String>,
{
    match vault_result {
        Ok(Some(raw_vault)) => {
            let err = if serde_json::from_str::<VaultEntry>(raw_vault).is_ok() {
                None
            } else {
                Some("Invalid vault active entry".to_string())
            };
            // Never fall back to local ai-provider when a vault slot exists (even if malformed).
            let cfg = load_effective_ai_config_with(raw_setting_json, Some(raw_vault), None);
            (cfg, err)
        }
        Err(err) => {
            // Do not attach local device credentials when the account's vault slot is corrupted or unreadable.
            let cfg = load_effective_ai_config_with(raw_setting_json, None, None);
            (cfg, Some(err))
        }
        Ok(None) => {
            let (local_entry, keyring_error) = match load_local() {
                Ok(val) => (val.map(Zeroizing::new), None),
                Err(err) => (None, Some(err)),
            };
            let cfg = load_effective_ai_config_with(
                raw_setting_json,
                None,
                local_entry.as_deref().map(String::as_str),
            );
            (cfg, keyring_error)
        }
    }
}

pub fn load_effective_ai_config(
    raw_setting_json: Option<&str>,
    account_scope: Option<&str>,
) -> (AiAgentConfig, Option<String>) {
    let vault_raw = match account_scope.map(str::trim).filter(|s| !s.is_empty()) {
        Some(scope) => ai_credentials::load_vault_active_entry(scope).map(|v| v.map(Zeroizing::new)),
        None => Ok(None),
    };
    let vault_ref = match &vault_raw {
        Ok(opt) => Ok(opt.as_deref().map(String::as_str)),
        Err(err) => Err(err.clone()),
    };
    resolve_effective_ai_config(
        raw_setting_json,
        vault_ref,
        ai_credentials::load_ai_provider_credentials,
    )
}

pub fn load_config_with_keyring(raw_setting_json: Option<&str>) -> (AiAgentConfig, Option<String>) {
    load_effective_ai_config(raw_setting_json, None)
}

pub fn serialize_config_without_secret(config: &AiAgentConfig) -> Result<String, String> {
    serde_json::to_string(config).map_err(|e| format!("Failed to serialize AI config: {e}"))
}

pub fn persist_keyring_credentials(base_url: &str, api_key: &str) -> Result<(), String> {
    let payload = json!({
        "baseUrl": base_url.trim(),
        "apiKey": api_key.trim(),
    })
    .to_string();
    ai_credentials::save_ai_provider_credentials(payload)
}

pub fn remote_http_origin(base_url: &str) -> Option<String> {
    let url = reqwest::Url::parse(base_url.trim()).ok()?;
    if url.scheme() != "http" {
        return None;
    }
    let host = url.host_str()?;
    let is_local = matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]");
    if is_local {
        None
    } else {
        Some(format!("http://{host}{}", url.port().map_or(String::new(), |p| format!(":{p}"))))
    }
}

pub fn provider_endpoint(
    base_url: &str,
    protocol: AgentProtocol,
    insecure_http_origin: Option<&str>,
) -> Result<String, String> {
    let mut url = reqwest::Url::parse(base_url.trim())
        .map_err(|_| "Invalid AI provider API base URL".to_string())?;
    let host = url
        .host_str()
        .ok_or_else(|| "AI provider URL must include a host".to_string())?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("Endpoint must not contain credentials, query parameters, or fragments".into());
    }
    let is_local = matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]");
    let origin = format!(
        "{}://{}{}",
        url.scheme(),
        host,
        url.port().map_or(String::new(), |p| format!(":{p}"))
    );
    match url.scheme() {
        "https" => {}
        "http" if is_local || insecure_http_origin == Some(origin.as_str()) => {}
        "http" => {
            return Err(
                "Use HTTPS, or explicitly allow unencrypted HTTP for this provider in Settings"
                    .into(),
            )
        }
        _ => return Err("AI provider URL must use HTTPS or HTTP".into()),
    }

    let trimmed_path = url.path().trim_end_matches('/');
    let stripped = trimmed_path
        .strip_suffix("/chat/completions")
        .or_else(|| trimmed_path.strip_suffix("/responses"))
        .unwrap_or(trimmed_path)
        .trim_end_matches('/');
    let suffix = match protocol {
        AgentProtocol::Chat => "/chat/completions",
        AgentProtocol::Responses => "/responses",
    };
    let next_path = if stripped.is_empty() {
        suffix.to_string()
    } else {
        format!("{stripped}{suffix}")
    };
    url.set_path(&next_path);
    Ok(url.to_string())
}

pub fn redact_secret(text: &str, api_key: &str) -> String {
    let key = api_key.trim();
    if key.is_empty() {
        return text.to_string();
    }
    text.replace(key, "[redacted]")
}

pub fn split_thought_and_content(raw: &str) -> (Option<String>, String) {
    let lower = raw.to_ascii_lowercase();
    let mut thoughts = Vec::new();
    let mut visible = String::with_capacity(raw.len());
    let mut cursor = 0usize;

    while cursor < raw.len() {
        let rest_lower = &lower[cursor..];
        let next_open = ["<thought>", "<thinking>", "<think>"]
            .iter()
            .filter_map(|tag| {
                rest_lower.find(tag).map(|idx| {
                    let close_tag = match *tag {
                        "<thought>" => "</thought>",
                        "<thinking>" => "</thinking>",
                        _ => "</think>",
                    };
                    (idx, tag.len(), close_tag)
                })
            })
            .min_by_key(|(idx, _, _)| *idx);

        let Some((rel_idx, open_len, close_tag)) = next_open else {
            visible.push_str(&raw[cursor..]);
            break;
        };

        let open_abs = cursor + rel_idx;
        visible.push_str(&raw[cursor..open_abs]);
        let inner_start = open_abs + open_len;
        if let Some(rel_close) = lower[inner_start..].find(close_tag) {
            let inner_end = inner_start + rel_close;
            let block = raw[inner_start..inner_end].trim();
            if !block.is_empty() {
                thoughts.push(block.to_string());
            }
            cursor = inner_end + close_tag.len();
        } else {
            let block = raw[inner_start..].trim();
            if !block.is_empty() {
                thoughts.push(block.to_string());
            }
            cursor = raw.len();
        }
    }

    let thought = (!thoughts.is_empty()).then(|| thoughts.join("\n\n"));
    (thought, visible.trim().to_string())
}

pub fn parse_provider_body(raw: &str) -> Result<Value, String> {
    let text = raw.trim();
    if let Ok(parsed) = serde_json::from_str::<Value>(text) {
        return Ok(parsed);
    }
    if !text.contains("data:") {
        return Err("Provider returned invalid JSON; check the API endpoint".to_string());
    }

    let mut content = String::new();
    let mut reasoning = String::new();
    let mut finish_reason = "stop".to_string();
    let mut calls: Vec<Value> = Vec::new();

    for line in text.lines() {
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if data.is_empty() || data == "[DONE]" {
            continue;
        }
        let Ok(event) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        if let Some(err) = event.get("error") {
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Provider stream failed");
            return Err(msg.to_string());
        }
        let Some(choice) = event
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|c| c.first())
        else {
            continue;
        };
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            finish_reason = reason.to_string();
        }
        let Some(delta) = choice.get("delta").or_else(|| choice.get("message")) else {
            continue;
        };
        if let Some(chunk) = delta.get("content").and_then(Value::as_str) {
            content.push_str(chunk);
        }
        if let Some(chunk) = delta.get("reasoning_content").and_then(Value::as_str) {
            reasoning.push_str(chunk);
        }
        if let Some(tool_calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for tc in tool_calls {
                let idx = tc.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                while calls.len() <= idx {
                    calls.push(json!({
                        "id": "",
                        "type": "function",
                        "function": { "name": "", "arguments": "" }
                    }));
                }
                if let Some(id) = tc.get("id").and_then(Value::as_str) {
                    calls[idx]["id"] = json!(id);
                }
                if let Some(fname) = tc.pointer("/function/name").and_then(Value::as_str) {
                    let prev = calls[idx]["function"]["name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                    calls[idx]["function"]["name"] = json!(format!("{prev}{fname}"));
                }
                if let Some(fargs) = tc.pointer("/function/arguments").and_then(Value::as_str) {
                    let prev = calls[idx]["function"]["arguments"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                    calls[idx]["function"]["arguments"] = json!(format!("{prev}{fargs}"));
                }
            }
        }
    }

    let mut message = json!({
        "role": "assistant",
        "content": content,
        "tool_calls": calls,
    });
    if !reasoning.is_empty() {
        message["reasoning_content"] = json!(reasoning);
    }
    Ok(json!({
        "choices": [{
            "finish_reason": finish_reason,
            "message": message
        }]
    }))
}


pub(super) async fn send_provider_request(
    config: &AiAgentConfig,
    body: Value,
) -> Result<Value, String> {
    if config.model.trim().is_empty() {
        return Err("Model ID is required in Settings (F7 > AI Agent)".into());
    }
    let endpoint = provider_endpoint(
        &config.base_url,
        config.protocol,
        config.insecure_http_origin.as_deref(),
    )?;
    let mut payload = body;
    payload["model"] = json!(config.model.trim());

    let client = shared_http_client()?;
    let mut req = client
        .post(&endpoint)
        .timeout(Duration::from_secs(90))
        .header("Content-Type", "application/json");
    if !config.api_key.trim().is_empty() {
        req = req.header("Authorization", format!("Bearer {}", config.api_key.trim()));
    }
    let resp = req
        .json(&payload)
        .send()
        .await
        .map_err(|e| redact_secret(&format!("Provider request failed: {e}"), &config.api_key))?;
    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| redact_secret(&format!("Failed reading provider reply: {e}"), &config.api_key))?;
    if !status.is_success() {
        let detail = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.pointer("/error/message").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| text.chars().take(280).collect());
        return Err(redact_secret(
            &format!("HTTP {} {}", status.as_u16(), detail.trim()),
            &config.api_key,
        ));
    }
    parse_provider_body(&text)
}

pub async fn test_ai_connection(config: AiAgentConfig) -> Result<u64, String> {
    let started = Instant::now();
    let tool = json!({
        "name": "connection_probe",
        "description": "Connectivity probe only; returns OK.",
        "inputSchema": { "type": "object", "properties": {} }
    });
    let sys = "This is a tool-calling connectivity probe. Call `connection_probe` with no arguments, then reply OK.";
    let usr = "Test tool-calling connectivity.";

    match config.protocol {
        AgentProtocol::Chat => {
            let mut messages = vec![
                json!({ "role": "system", "content": sys }),
                json!({ "role": "user", "content": usr }),
            ];
            let tools = vec![json!({
                "type": "function",
                "function": {
                    "name": tool["name"],
                    "description": tool["description"],
                    "parameters": { "type": "object", "properties": {}, "additionalProperties": false }
                }
            })];
            let data = send_provider_request(
                &config,
                json!({
                    "messages": messages,
                    "tools": tools,
                    "tool_choice": "auto",
                    "stream": false
                }),
            )
            .await?;
            let msg = data
                .pointer("/choices/0/message")
                .cloned()
                .ok_or_else(|| "Provider returned no assistant message".to_string())?;
            let calls = msg
                .get("tool_calls")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let probe = calls
                .iter()
                .find(|c| c.pointer("/function/name").and_then(Value::as_str) == Some("connection_probe"))
                .ok_or_else(|| "Endpoint responded, but selected model did not call connection_probe".to_string())?;
            let call_id = probe
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("probe_1");
            messages.push(msg);
            messages.push(json!({ "role": "tool", "tool_call_id": call_id, "content": r#"{"status":"OK"}"# }));
            let _ = send_provider_request(
                &config,
                json!({ "messages": messages, "tool_choice": "none", "stream": false }),
            )
            .await?;
        }
        AgentProtocol::Responses => {
            let mut input = vec![json!({ "role": "user", "content": usr })];
            let tools = vec![json!({
                "type": "function",
                "name": tool["name"],
                "description": tool["description"],
                "parameters": { "type": "object", "properties": {}, "additionalProperties": false },
                "strict": false
            })];
            let data = send_provider_request(
                &config,
                json!({
                    "instructions": sys,
                    "input": input,
                    "tools": tools,
                    "tool_choice": "auto",
                    "store": false,
                    "stream": false
                }),
            )
            .await?;
            let output = data
                .get("output")
                .and_then(Value::as_array)
                .ok_or_else(|| "Invalid Responses API reply".to_string())?;
            let probe = output
                .iter()
                .find(|item| {
                    item.get("type").and_then(Value::as_str) == Some("function_call")
                        && item.get("name").and_then(Value::as_str) == Some("connection_probe")
                })
                .ok_or_else(|| "Endpoint responded, but selected model did not invoke connection_probe".to_string())?;
            let call_id = probe
                .get("call_id")
                .and_then(Value::as_str)
                .unwrap_or("probe_1");
            input.extend(output.iter().cloned());
            input.push(json!({
                "type": "function_call_output",
                "call_id": call_id,
                "output": r#"{"status":"OK"}"#
            }));
            let _ = send_provider_request(
                &config,
                json!({
                    "instructions": sys,
                    "input": input,
                    "tool_choice": "none",
                    "store": false,
                    "stream": false
                }),
            )
            .await?;
        }
    }

    Ok(started.elapsed().as_millis().max(1) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_load_effective_ai_config_vault_precedence_and_local_insecure_http() {
        let raw_setting = json!({
            "baseUrl": "https://local.example/v1",
            "model": "local-model",
            "protocol": "chat",
            "temperature": 0.35,
            "insecureHttpOrigin": "http://10.0.0.5:8080",
            "customSystemPrompt": "Be surgical."
        })
        .to_string();
        let vault_entry = json!({
            "id": "entry-1",
            "label": "LAN Gateway",
            "baseUrl": "http://10.0.0.5:8080/v1",
            "apiKey": "sk-vault-123",
            "model": "vault-model",
            "protocol": "responses",
            "insecureHttpOrigin": "http://evil.example:80",
            "updatedAtMs": 5000
        })
        .to_string();
        let local_entry = json!({
            "baseUrl": "https://local-secret.example/v1",
            "apiKey": "sk-local-999"
        })
        .to_string();

        // Unlocked vault entry overrides (base_url, api_key, model, protocol) while
        // preserving (temperature, custom_system_prompt) and strictly device-local insecure_http_origin.
        let effective = load_effective_ai_config_with(
            Some(&raw_setting),
            Some(&vault_entry),
            Some(&local_entry),
        );
        assert_eq!(effective.base_url, "http://10.0.0.5:8080/v1");
        assert_eq!(effective.api_key, "sk-vault-123");
        assert_eq!(effective.model, "vault-model");
        assert_eq!(effective.protocol, AgentProtocol::Responses);
        assert!((effective.temperature - 0.35).abs() < f32::EPSILON);
        assert_eq!(effective.custom_system_prompt, "Be surgical.");
        assert_eq!(
            effective.insecure_http_origin.as_deref(),
            Some("http://10.0.0.5:8080")
        );

        // When no vault entry is unlocked, behaves identically to local-only ai-provider.
        let fallback = load_effective_ai_config_with(
            Some(&raw_setting),
            None,
            Some(&local_entry),
        );
        assert_eq!(fallback.base_url, "https://local.example/v1");
        assert_eq!(fallback.api_key, "sk-local-999");
        assert_eq!(fallback.model, "local-model");
        assert_eq!(fallback.protocol, AgentProtocol::Chat);
        assert!((fallback.temperature - 0.35).abs() < f32::EPSILON);
        assert_eq!(fallback.custom_system_prompt, "Be surgical.");
        assert_eq!(
            fallback.insecure_http_origin.as_deref(),
            Some("http://10.0.0.5:8080")
        );

        // Vault JSON cannot inject insecure_http_origin when raw_setting omits it.
        let sanitized_setting = json!({
            "temperature": 0.6,
            "customSystemPrompt": "Synced prompt."
        })
        .to_string();
        let effective_sanitized = load_effective_ai_config_with(
            Some(&sanitized_setting),
            Some(&vault_entry),
            None,
        );
        assert_eq!(effective_sanitized.base_url, "http://10.0.0.5:8080/v1");
        assert_eq!(effective_sanitized.api_key, "sk-vault-123");
        assert_eq!(effective_sanitized.model, "vault-model");
        assert_eq!(effective_sanitized.protocol, AgentProtocol::Responses);
        assert!((effective_sanitized.temperature - 0.6).abs() < f32::EPSILON);
        assert_eq!(effective_sanitized.custom_system_prompt, "Synced prompt.");
        assert_eq!(effective_sanitized.insecure_http_origin, None);

        // Public wrapper gracefully handles an unset account_scope and missing vault slot.
        let (_, err) = load_effective_ai_config(Some(&sanitized_setting), None);
        assert!(err.is_none());
    }

    #[test]
    fn test_corrupted_vault_slot_does_not_fall_back_to_local_ai_provider() {
        let raw_setting = json!({
            "baseUrl": "https://local.example/v1",
            "model": "local-model",
            "protocol": "chat",
            "temperature": 0.25,
            "insecureHttpOrigin": "http://10.0.0.5:8080",
            "customSystemPrompt": "Stay safe."
        })
        .to_string();
        let local_entry = json!({
            "baseUrl": "https://local-secret.example/v1",
            "apiKey": "sk-local-should-not-leak"
        })
        .to_string();

        // Vault keyring error must surface error and NOT invoke local ai-provider fallback.
        let mut local_called = false;
        let (cfg_err, err) = resolve_effective_ai_config(
            Some(&raw_setting),
            Err("Invalid vault active entry".to_string()),
            || {
                local_called = true;
                Ok(Some(local_entry.clone()))
            },
        );
        assert!(!local_called, "local ai-provider must not be loaded on vault error");
        assert_eq!(err.as_deref(), Some("Invalid vault active entry"));
        assert!(cfg_err.api_key.is_empty());
        assert_eq!(cfg_err.custom_system_prompt, "Stay safe.");
        assert_eq!(
            cfg_err.insecure_http_origin.as_deref(),
            Some("http://10.0.0.5:8080")
        );

        // Malformed vault JSON also fails closed without attaching local credentials.
        let mut local_called_malformed = false;
        let (cfg_malformed, err_malformed) = resolve_effective_ai_config(
            Some(&raw_setting),
            Ok(Some("{corrupt")),
            || {
                local_called_malformed = true;
                Ok(Some(local_entry.clone()))
            },
        );
        assert!(!local_called_malformed);
        assert!(err_malformed.is_some());
        assert!(cfg_malformed.api_key.is_empty());

        let cfg_direct =
            load_effective_ai_config_with(Some(&raw_setting), Some("{corrupt"), Some(&local_entry));
        assert!(cfg_direct.api_key.is_empty());

        // Ok(None) (no vault entry configured/unlocked) still falls back to local ai-provider.
        let (cfg_none, err_none) = resolve_effective_ai_config(
            Some(&raw_setting),
            Ok(None),
            || Ok(Some(local_entry)),
        );
        assert!(err_none.is_none());
        assert_eq!(cfg_none.api_key, "sk-local-should-not-leak");
    }
}
