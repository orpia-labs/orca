use std::fmt;
use std::path::PathBuf;

use chrono::DateTime;
use egui::{
    vec2, Align, Align2, Area, Button, Color32, CornerRadius, Frame, Id, Layout, Margin, Order,
    RichText, Sense, Stroke, TextEdit,
};
use orca_core::{
    ai_agent::{
        provider_endpoint, remote_http_origin, AgentProtocol, AiAgentConfig, AI_PROVIDER_PRESETS,
    },
    alert_delivery::AlertDeliveryConfig,
    audio::SynthSound,
    discord_rpc::DiscordRpcStatus,
    news_reader::DetectedLocale,
    sync::{SyncConnectionState, SyncStatusSnapshot, VaultState},
    AuthProfile,
};
use orca_sync_protocol::{dto::VaultEntry, MIN_PASSPHRASE_CHARS};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::theme::{DarkSurface, OrcaTheme, ResolvedTheme, ThemePreference};
use crate::views::alpha::workspace::render_code_badge;

pub const AUDIO_CONFIG_KEY: &str = "orca_audio_config_v1";
pub const NEWS_LOCALE_KEY: &str = "orca_news_locale_v1";
pub const DISCORD_RPC_KEY: &str = "orca_discord_rpc_v1";
pub const AI_AGENT_CONFIG_KEY: &str = "orca_ai_agent_config_v1";

pub const SUPPORTED_NEWS_LANGUAGES: [(&str, &str); 10] = [
    ("auto", "Auto by IP"),
    ("en", "English (en)"),
    ("id", "Bahasa Indonesia (id)"),
    ("zh-CN", "中文 简体 (zh-CN)"),
    ("ja", "日本語 (ja)"),
    ("ko", "한국어 (ko)"),
    ("es", "Español (es)"),
    ("fr", "Français (fr)"),
    ("de", "Deutsch (de)"),
    ("ar", "العربية (ar)"),
];

pub fn news_language_label(code: &str) -> &'static str {
    let trimmed = code.trim();
    if trimmed.eq_ignore_ascii_case("zh") || trimmed.eq_ignore_ascii_case("zh-cn") {
        return "中文 简体 (zh-CN)";
    }
    if trimmed.eq_ignore_ascii_case("zh-tw") {
        return "中文 繁體 (zh-TW)";
    }
    SUPPORTED_NEWS_LANGUAGES
        .iter()
        .find_map(|(c, name)| c.eq_ignore_ascii_case(trimmed).then_some(*name))
        .unwrap_or("English (en)")
}

pub fn effective_news_target_lang(locale_pref: &str, detected: Option<&DetectedLocale>) -> String {
    let pref = locale_pref.trim();
    if !pref.is_empty() && !pref.eq_ignore_ascii_case("auto") {
        return pref.to_string();
    }
    detected
        .map(|l| l.language_code.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("en")
        .to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    pub enabled: bool,
    pub volume: f32,
    pub clicks: bool,
    pub ticks: bool,
    pub alerts: bool,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            volume: 0.45,
            clicks: true,
            ticks: false,
            alerts: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewsLocalePrefs {
    pub locale_pref: String,
    pub auto_translate: bool,
}

impl Default for NewsLocalePrefs {
    fn default() -> Self {
        Self {
            locale_pref: "auto".to_string(),
            auto_translate: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscordRpcPrefs {
    pub enabled: bool,
    pub hide_symbol: bool,
}

impl Default for DiscordRpcPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            hide_symbol: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpdaterStatus {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    ReadyToInstall,
    Error,
}

#[derive(Debug, Clone)]
pub struct UpdaterUiState {
    pub current_version: String,
    pub status: UpdaterStatus,
    pub available_version: Option<String>,
    pub release_notes: String,
    pub download_url: Option<String>,
    pub signature: Option<String>,
    pub pub_date: Option<String>,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub downloaded_path: Option<PathBuf>,
    pub error: Option<String>,
    pub dismissed: bool,
}

impl Default for UpdaterUiState {
    fn default() -> Self {
        Self {
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            status: UpdaterStatus::Idle,
            available_version: None,
            release_notes: String::new(),
            download_url: None,
            signature: None,
            pub_date: None,
            downloaded_bytes: 0,
            total_bytes: None,
            downloaded_path: None,
            error: None,
            dismissed: false,
        }
    }
}

pub fn format_download_progress(downloaded: u64, total: Option<u64>) -> (Option<f32>, String) {
    let down_mb = downloaded as f64 / (1024.0 * 1024.0);
    match total {
        Some(tot) if tot > 0 => {
            let frac = (downloaded as f64 / tot as f64).clamp(0.0, 1.0) as f32;
            let pct = (frac * 100.0).round() as u32;
            let tot_mb = tot as f64 / (1024.0 * 1024.0);
            let label = if downloaded >= tot {
                format!("Verifying signature… ({down_mb:.1} MB)")
            } else {
                format!("{pct}% ({down_mb:.1} / {tot_mb:.1} MB)")
            };
            (Some(frac), label)
        }
        _ => (None, format!("Downloading ({down_mb:.1} MB)…")),
    }
}

pub fn render_progress_bar(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    fraction: Option<f32>,
    label: &str,
) {
    let width = ui.available_width().max(120.0);
    let (track_rect, _) = ui.allocate_exact_size(vec2(width, 4.0), Sense::hover());
    ui.painter()
        .rect_filled(track_rect, CornerRadius::same(2), theme.line_2());
    if let Some(frac) = fraction {
        let fill_w = (track_rect.width() * frac.clamp(0.0, 1.0)).max(2.0);
        let fill_rect =
            egui::Rect::from_min_size(track_rect.min, vec2(fill_w, track_rect.height()));
        ui.painter()
            .rect_filled(fill_rect, CornerRadius::same(2), theme.accent());
    }
    ui.add_space(4.0);
    ui.label(
        RichText::new(label)
            .size(10.0)
            .monospace()
            .color(theme.text_2()),
    );
}

pub fn format_notes_preview(notes: &str, max_lines: usize) -> String {
    notes
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(max_lines.max(1))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VaultUnlockMode {
    #[default]
    Passphrase,
    RecoveryKey,
}

#[derive(Clone)]
pub struct SettingsViewState {
    pub ai_config: AiAgentConfig,
    pub ai_draft: AiAgentConfig,
    pub ai_dirty: bool,
    pub show_api_key: bool,
    pub show_custom_prompt: bool,
    pub ai_testing: bool,
    pub ai_status: Option<(String, bool)>,
    pub credential_error: Option<String>,
    pub audio: AudioConfig,
    pub news_locale: NewsLocalePrefs,
    pub detected_locale: Option<DetectedLocale>,
    pub detecting_ip: bool,
    pub discord_prefs: DiscordRpcPrefs,
    pub discord_status: Option<DiscordRpcStatus>,
    pub refreshing_discord: bool,
    pub alert_delivery: AlertDeliveryConfig,
    pub testing_alert_delivery: bool,
    pub alert_test_status: Option<(String, bool)>,
    pub updater: UpdaterUiState,
    pub sync_status: SyncStatusSnapshot,
    pub sync_base_url_draft: String,
    pub sync_base_url_dirty: bool,
    pub sync_base_url_error: Option<String>,
    pub vault_state: VaultState,
    pub vault_entries: Vec<VaultEntry>,
    pub vault_busy: bool,
    pub vault_status_msg: Option<(String, bool)>,
    pub vault_import_local_ai_key: bool,
    pub vault_setup_passphrase: String,
    pub vault_setup_confirm: String,
    pub vault_unlock_mode: VaultUnlockMode,
    pub vault_unlock_passphrase: String,
    pub vault_unlock_recovery_key: String,
    pub vault_show_secrets: bool,
    pub pending_recovery_key: Option<Zeroizing<String>>,
    pub recovery_key_saved_ack: bool,
    pub show_change_passphrase: bool,
    pub vault_change_current: String,
    pub vault_change_new: String,
    pub vault_change_confirm: String,
    pub vault_change_rotate_recovery: bool,
    pub reset_vault_confirm: bool,
    pub show_vault_entry_form: bool,
    pub vault_entry_label: String,
    pub vault_entry_base_url: String,
    pub vault_entry_model: String,
    pub vault_entry_protocol: AgentProtocol,
    pub vault_entry_api_key: String,
    pub vault_entry_set_active: bool,
}

impl fmt::Debug for SettingsViewState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SettingsViewState")
            .field("ai_dirty", &self.ai_dirty)
            .field("ai_testing", &self.ai_testing)
            .field("sync_status", &self.sync_status)
            .field("sync_base_url_draft", &self.sync_base_url_draft)
            .field("vault_state", &self.vault_state)
            .field("vault_entries_len", &self.vault_entries.len())
            .field("vault_busy", &self.vault_busy)
            .field("vault_import_local_ai_key", &self.vault_import_local_ai_key)
            .field("vault_unlock_mode", &self.vault_unlock_mode)
            .field(
                "has_pending_recovery_key",
                &self.pending_recovery_key.is_some(),
            )
            .field("recovery_key_saved_ack", &self.recovery_key_saved_ack)
            .field("vault_secrets", &"[REDACTED]")
            .finish()
    }
}

impl Drop for SettingsViewState {
    fn drop(&mut self) {
        self.clear_vault_passphrase_buffers();
        self.pending_recovery_key = None;
        self.ai_config.api_key.zeroize();
        self.ai_draft.api_key.zeroize();
    }
}

impl SettingsViewState {
    pub fn clear_vault_passphrase_buffers(&mut self) {
        self.vault_setup_passphrase.zeroize();
        self.vault_setup_confirm.zeroize();
        self.vault_unlock_passphrase.zeroize();
        self.vault_unlock_recovery_key.zeroize();
        self.vault_change_current.zeroize();
        self.vault_change_new.zeroize();
        self.vault_change_confirm.zeroize();
        self.vault_entry_api_key.zeroize();
    }

    pub fn clear_recovery_key(&mut self) {
        self.pending_recovery_key = None;
        self.recovery_key_saved_ack = false;
    }

    pub fn clear_vault_secrets_and_display(&mut self) {
        self.clear_vault_passphrase_buffers();
        self.clear_recovery_key();
        self.ai_config.api_key.zeroize();
        self.ai_draft.api_key.zeroize();
        self.ai_dirty = false;
        self.vault_entries.clear();
        self.vault_busy = false;
        self.vault_status_msg = None;
        self.vault_import_local_ai_key = false;
        self.vault_unlock_mode = VaultUnlockMode::Passphrase;
        self.vault_show_secrets = false;
        self.show_change_passphrase = false;
        self.vault_change_rotate_recovery = false;
        self.reset_vault_confirm = false;
        self.show_vault_entry_form = false;
        self.vault_entry_label.clear();
        self.vault_entry_base_url.clear();
        self.vault_entry_model.clear();
        self.vault_entry_protocol = AgentProtocol::Chat;
        self.vault_entry_set_active = true;
        self.vault_state = VaultState::NotInitialized;
        self.sync_status = SyncStatusSnapshot::default();
        self.sync_base_url_dirty = false;
        self.sync_base_url_error = None;
    }
}

impl Default for SettingsViewState {
    fn default() -> Self {
        let cfg = AiAgentConfig::default();
        Self {
            ai_draft: cfg.clone(),
            ai_config: cfg,
            ai_dirty: false,
            show_api_key: false,
            show_custom_prompt: false,
            ai_testing: false,
            ai_status: None,
            credential_error: None,
            audio: AudioConfig::default(),
            news_locale: NewsLocalePrefs::default(),
            detected_locale: None,
            detecting_ip: false,
            discord_prefs: DiscordRpcPrefs::default(),
            discord_status: None,
            refreshing_discord: false,
            alert_delivery: AlertDeliveryConfig::default(),
            testing_alert_delivery: false,
            alert_test_status: None,
            updater: UpdaterUiState::default(),
            sync_status: SyncStatusSnapshot::default(),
            sync_base_url_draft: String::new(),
            sync_base_url_dirty: false,
            sync_base_url_error: None,
            vault_state: VaultState::NotInitialized,
            vault_entries: Vec::new(),
            vault_busy: false,
            vault_status_msg: None,
            vault_import_local_ai_key: false,
            vault_setup_passphrase: String::new(),
            vault_setup_confirm: String::new(),
            vault_unlock_mode: VaultUnlockMode::Passphrase,
            vault_unlock_passphrase: String::new(),
            vault_unlock_recovery_key: String::new(),
            vault_show_secrets: false,
            pending_recovery_key: None,
            recovery_key_saved_ack: false,
            show_change_passphrase: false,
            vault_change_current: String::new(),
            vault_change_new: String::new(),
            vault_change_confirm: String::new(),
            vault_change_rotate_recovery: false,
            reset_vault_confirm: false,
            show_vault_entry_form: false,
            vault_entry_label: String::new(),
            vault_entry_base_url: String::new(),
            vault_entry_model: String::new(),
            vault_entry_protocol: AgentProtocol::Chat,
            vault_entry_api_key: String::new(),
            vault_entry_set_active: true,
        }
    }
}

pub struct SettingsTelemetry<'a> {
    pub active_symbol: &'a str,
    pub active_tf: &'a str,
    pub auth: Option<&'a AuthProfile>,
    pub auth_busy: bool,
    pub ws_connected: bool,
    pub tick_msg_count: u64,
    pub chart_type_label: &'a str,
    pub alpha_preset: bool,
    pub active_indicator_count: usize,
    pub active_drawing_count: usize,
}

#[derive(Clone, PartialEq)]
pub enum SettingsAction {
    SaveAiConfig(AiAgentConfig),
    TestAiConnection(AiAgentConfig),
    RetryKeyring,
    AudioChanged,
    TestAudio(SynthSound),
    SetTheme(ThemePreference),
    SetDarkSurface(DarkSurface),
    SetTimeframe(String),
    SetAlphaPreset(bool),
    RestoreAlphaPresets,
    ResetActiveIndicators,
    ResetActiveDrawings,
    OpenUniverse,
    SignIn,
    SignOut,
    DetectIpLocale,
    NewsLocaleChanged,
    DiscordPrefsChanged,
    RefreshDiscordRpc,
    AlertDeliveryChanged,
    TestAlertDelivery,
    CheckForUpdates,
    DownloadUpdate,
    OpenDownloadedInstaller,
    SyncNow,
    SaveSyncBaseUrl(String),
    SetupVault {
        passphrase: String,
        import_local_ai_key: bool,
    },
    ConfirmRecoveryKeySaved,
    UnlockVaultPassphrase(String),
    UnlockVaultRecoveryKey(String),
    ChangeVaultPassphrase {
        current: String,
        new_passphrase: String,
        rotate_recovery: bool,
    },
    LockVault,
    ResetRemoteVault,
    SaveVaultEntry {
        label: String,
        base_url: String,
        api_key: String,
        model: String,
        protocol: AgentProtocol,
        set_active: bool,
    },
}

impl fmt::Debug for SettingsAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SaveAiConfig(cfg) => f
                .debug_struct("SaveAiConfig")
                .field("base_url", &cfg.base_url)
                .field("model", &cfg.model)
                .field("protocol", &cfg.protocol)
                .field("temperature", &cfg.temperature)
                .field("api_key", &"[REDACTED]")
                .finish(),
            Self::TestAiConnection(cfg) => f
                .debug_struct("TestAiConnection")
                .field("base_url", &cfg.base_url)
                .field("model", &cfg.model)
                .field("protocol", &cfg.protocol)
                .field("api_key", &"[REDACTED]")
                .finish(),
            Self::SetupVault {
                import_local_ai_key,
                ..
            } => f
                .debug_struct("SetupVault")
                .field("passphrase", &"[REDACTED]")
                .field("import_local_ai_key", import_local_ai_key)
                .finish(),
            Self::UnlockVaultPassphrase(_) => f
                .debug_tuple("UnlockVaultPassphrase")
                .field(&"[REDACTED]")
                .finish(),
            Self::UnlockVaultRecoveryKey(_) => f
                .debug_tuple("UnlockVaultRecoveryKey")
                .field(&"[REDACTED]")
                .finish(),
            Self::ChangeVaultPassphrase {
                rotate_recovery, ..
            } => f
                .debug_struct("ChangeVaultPassphrase")
                .field("current", &"[REDACTED]")
                .field("new_passphrase", &"[REDACTED]")
                .field("rotate_recovery", rotate_recovery)
                .finish(),
            Self::SaveVaultEntry {
                label,
                base_url,
                model,
                protocol,
                set_active,
                ..
            } => f
                .debug_struct("SaveVaultEntry")
                .field("label", label)
                .field("base_url", base_url)
                .field("api_key", &"[REDACTED]")
                .field("model", model)
                .field("protocol", protocol)
                .field("set_active", set_active)
                .finish(),
            Self::RetryKeyring => f.write_str("RetryKeyring"),
            Self::AudioChanged => f.write_str("AudioChanged"),
            Self::TestAudio(s) => f.debug_tuple("TestAudio").field(s).finish(),
            Self::SetTheme(p) => f.debug_tuple("SetTheme").field(p).finish(),
            Self::SetDarkSurface(s) => f.debug_tuple("SetDarkSurface").field(s).finish(),
            Self::SetTimeframe(tf) => f.debug_tuple("SetTimeframe").field(tf).finish(),
            Self::SetAlphaPreset(b) => f.debug_tuple("SetAlphaPreset").field(b).finish(),
            Self::RestoreAlphaPresets => f.write_str("RestoreAlphaPresets"),
            Self::ResetActiveIndicators => f.write_str("ResetActiveIndicators"),
            Self::ResetActiveDrawings => f.write_str("ResetActiveDrawings"),
            Self::OpenUniverse => f.write_str("OpenUniverse"),
            Self::SignIn => f.write_str("SignIn"),
            Self::SignOut => f.write_str("SignOut"),
            Self::DetectIpLocale => f.write_str("DetectIpLocale"),
            Self::NewsLocaleChanged => f.write_str("NewsLocaleChanged"),
            Self::DiscordPrefsChanged => f.write_str("DiscordPrefsChanged"),
            Self::RefreshDiscordRpc => f.write_str("RefreshDiscordRpc"),
            Self::AlertDeliveryChanged => f.write_str("AlertDeliveryChanged"),
            Self::TestAlertDelivery => f.write_str("TestAlertDelivery"),
            Self::CheckForUpdates => f.write_str("CheckForUpdates"),
            Self::DownloadUpdate => f.write_str("DownloadUpdate"),
            Self::OpenDownloadedInstaller => f.write_str("OpenDownloadedInstaller"),
            Self::SyncNow => f.write_str("SyncNow"),
            Self::SaveSyncBaseUrl(u) => f.debug_tuple("SaveSyncBaseUrl").field(u).finish(),
            Self::ConfirmRecoveryKeySaved => f.write_str("ConfirmRecoveryKeySaved"),
            Self::LockVault => f.write_str("LockVault"),
            Self::ResetRemoteVault => f.write_str("ResetRemoteVault"),
        }
    }
}

fn header_tag(ui: &mut egui::Ui, label: &str, fg: Color32) {
    Frame::NONE
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::new(1.0, fg.gamma_multiply(0.55)))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.label(
                RichText::new(label)
                    .size(9.5)
                    .strong()
                    .monospace()
                    .color(fg),
            );
        });
}

fn panel_card(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    code: &str,
    title: &str,
    badge: Option<(&str, Color32)>,
    padded: bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    Frame::NONE
        .fill(theme.panel())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(2))
        .show(ui, |ui| {
            let w = ui.available_width().max(1.0);
            ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(w);
                ui.set_max_width(w);
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

                let hdr_h = 24.0;
                let (hdr_rect, _) = ui.allocate_exact_size(vec2(w, hdr_h), Sense::hover());
                ui.painter()
                    .rect_filled(hdr_rect, CornerRadius::ZERO, theme.bar_2());
                ui.painter().line_segment(
                    [hdr_rect.left_bottom(), hdr_rect.right_bottom()],
                    Stroke::new(1.0, theme.line()),
                );

                let mut hdr_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(("settings_hdr", code))
                        .max_rect(hdr_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                hdr_ui.set_clip_rect(hdr_rect.intersect(ui.clip_rect()));
                hdr_ui.spacing_mut().item_spacing.x = 8.0;
                render_code_badge(&mut hdr_ui, theme, code, hdr_h, theme.accent());
                hdr_ui.label(
                    RichText::new(title)
                        .size(10.5)
                        .strong()
                        .monospace()
                        .color(theme.text()),
                );
                if let Some((tag_txt, tag_fg)) = badge {
                    hdr_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(6.0);
                        header_tag(ui, tag_txt, tag_fg);
                    });
                }

                let margin = if padded {
                    Margin::same(12)
                } else {
                    Margin::ZERO
                };
                Frame::NONE.inner_margin(margin).show(ui, |ui| {
                    let body_w = ui.available_width().max(1.0);
                    ui.set_width(body_w);
                    ui.set_max_width(body_w);
                    ui.spacing_mut().item_spacing = if padded {
                        vec2(6.0, 6.0)
                    } else {
                        vec2(6.0, 0.0)
                    };
                    body(ui);
                });
            });
        });
}

fn row_divider(ui: &mut egui::Ui, theme: &OrcaTheme) {
    let (sep_rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width().max(1.0), 1.0), Sense::hover());
    ui.painter().rect_filled(sep_rect, 0.0, theme.line_2());
}

fn matrix_row(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    title: &str,
    subtitle: &str,
    is_last: bool,
    right: impl FnOnce(&mut egui::Ui),
) {
    Frame::NONE
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            let total_w = ui.available_width().max(160.0);
            ui.set_width(total_w);
            ui.set_max_width(total_w);
            let left_w = (total_w * 0.48).clamp(130.0, 265.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.allocate_ui_with_layout(vec2(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(left_w);
                    ui.set_max_width(left_w);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(RichText::new(title).size(11.5).strong().color(theme.text()));
                    if !subtitle.is_empty() {
                        ui.label(RichText::new(subtitle).size(10.0).color(theme.text_2()));
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    right(ui);
                });
            });
        });
    if !is_last {
        row_divider(ui, theme);
    }
}

fn kv_row(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    key: &str,
    is_last: bool,
    right: impl FnOnce(&mut egui::Ui),
) {
    Frame::NONE
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            let total_w = ui.available_width().max(120.0);
            ui.set_width(total_w);
            ui.set_max_width(total_w);
            ui.horizontal(|ui| {
                ui.label(RichText::new(key).size(11.0).color(theme.text_2()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    right(ui);
                });
            });
        });
    if !is_last {
        row_divider(ui, theme);
    }
}

fn kbtn<'a>(theme: &OrcaTheme, label: &'a str) -> Button<'a> {
    Button::new(
        RichText::new(label)
            .size(10.5)
            .monospace()
            .strong()
            .color(theme.text_2()),
    )
    .fill(theme.bar())
    .stroke(Stroke::new(1.0, theme.line()))
    .corner_radius(CornerRadius::same(2))
    .min_size(vec2(34.0, 21.0))
}

fn kbtn_primary<'a>(theme: &OrcaTheme, label: &'a str) -> Button<'a> {
    Button::new(
        RichText::new(label)
            .size(10.5)
            .monospace()
            .strong()
            .color(theme.on_accent()),
    )
    .fill(theme.accent())
    .stroke(Stroke::new(1.0, theme.accent()))
    .corner_radius(CornerRadius::same(2))
    .min_size(vec2(38.0, 21.0))
}

fn kbtn_toggle<'a>(theme: &OrcaTheme, label: &'a str, active: bool) -> Button<'a> {
    if active {
        Button::new(
            RichText::new(label)
                .size(10.5)
                .monospace()
                .strong()
                .color(theme.accent()),
        )
        .fill(theme.sel())
        .stroke(Stroke::new(1.0, theme.accent_dim()))
        .corner_radius(CornerRadius::same(2))
        .min_size(vec2(34.0, 21.0))
    } else {
        kbtn(theme, label)
    }
}

/// Renders a strictly left-to-right flush segmented button strip inside any container.
fn seg_group(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    labels: &[&str],
    active_idx: Option<usize>,
    enabled: bool,
) -> Option<usize> {
    let mut clicked = None;
    Frame::NONE
        .fill(theme.line())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin::same(0))
        .show(ui, |ui| {
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 1.0;
                for (idx, lbl) in labels.iter().enumerate() {
                    let is_active = active_idx == Some(idx);
                    let fg = if is_active {
                        theme.on_accent()
                    } else {
                        theme.text_2()
                    };
                    let bg = if is_active {
                        theme.accent()
                    } else {
                        theme.bar()
                    };
                    let btn = Button::new(
                        RichText::new(*lbl)
                            .size(10.0)
                            .monospace()
                            .strong()
                            .color(fg),
                    )
                    .fill(bg)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::ZERO)
                    .min_size(vec2(30.0, 20.0));
                    if ui.add_enabled(enabled, btn).clicked() {
                        clicked = Some(idx);
                    }
                }
            });
        });
    clicked
}

fn styled_input(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    enabled: bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    let stroke_col = if enabled {
        theme.line()
    } else {
        theme.line_2()
    };
    Frame::NONE
        .fill(theme.bg())
        .stroke(Stroke::new(1.0, stroke_col))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin::symmetric(7, 4))
        .show(ui, |ui| {
            let w = ui.available_width().max(1.0);
            ui.set_width(w);
            ui.set_max_width(w);
            body(ui);
        });
}

fn validate_ai_draft(draft: &AiAgentConfig) -> Result<AiAgentConfig, String> {
    provider_endpoint(
        &draft.base_url,
        draft.protocol,
        draft.insecure_http_origin.as_deref(),
    )?;
    if draft.model.trim().is_empty() {
        return Err("Model ID is required.".into());
    }
    Ok(AiAgentConfig {
        base_url: draft.base_url.trim().to_string(),
        model: draft.model.trim().to_string(),
        protocol: draft.protocol,
        temperature: draft.temperature.clamp(0.0, 1.5),
        insecure_http_origin: draft.insecure_http_origin.clone(),
        custom_system_prompt: draft.custom_system_prompt.trim().to_string(),
        api_key: draft.api_key.trim().to_string(),
    })
}

pub fn render_settings_view(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut SettingsViewState,
    telemetry: SettingsTelemetry<'_>,
) -> Vec<SettingsAction> {
    let mut actions = Vec::new();

    // Frameless .toolbar header strip matching legacy SettingsView.tsx
    let bar_h = 30.0;
    let bar_w = ui.available_width().max(1.0);
    let (bar_rect, _) = ui.allocate_exact_size(vec2(bar_w, bar_h), Sense::hover());
    ui.painter()
        .rect_filled(bar_rect, CornerRadius::ZERO, theme.bar());
    ui.painter().line_segment(
        [bar_rect.left_bottom(), bar_rect.right_bottom()],
        Stroke::new(1.0, theme.line()),
    );
    let mut bar_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("settings_top_toolbar")
            .max_rect(bar_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    bar_ui.set_clip_rect(bar_rect.intersect(ui.clip_rect()));
    bar_ui.spacing_mut().item_spacing.x = 8.0;
    bar_ui.add_space(6.0);
    render_code_badge(&mut bar_ui, theme, "SET", 22.0, theme.accent());
    bar_ui.label(
        RichText::new("TERMINAL CONFIGURATION & PREFERENCES")
            .size(11.5)
            .strong()
            .monospace()
            .color(theme.text()),
    );
    bar_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.add_space(10.0);
        ui.label(
            RichText::new("FUNCTION: SET <GO> · TABULAR MATRIX")
                .size(10.0)
                .monospace()
                .color(theme.muted()),
        );
    });

    egui::ScrollArea::vertical()
        .id_salt("settings_matrix_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::NONE
                .inner_margin(Margin::symmetric(6, 10))
                .show(ui, |ui| {
                    let avail_w = (ui.available_width() - 4.0).floor().max(280.0);
                    let max_w = avail_w.min(1200.0);
                    let side_pad = ((avail_w - max_w) * 0.5).floor().max(0.0);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if side_pad > 0.0 {
                            ui.add_space(side_pad);
                        }
                        ui.allocate_ui_with_layout(
                            vec2(max_w, 0.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width(max_w);
                                ui.set_max_width(max_w);
                                if max_w >= 880.0 {
                                    let gap = 10.0;
                                    let col_w = ((max_w - gap) * 0.5).floor();
                                    ui.horizontal_top(|ui| {
                                        ui.spacing_mut().item_spacing.x = gap;
                                        ui.allocate_ui_with_layout(
                                            vec2(col_w, 0.0),
                                            Layout::top_down(Align::Min),
                                            |ui| {
                                                ui.set_width(col_w);
                                                ui.set_max_width(col_w);
                                                ui.spacing_mut().item_spacing.y = 10.0;
                                                render_column_one(
                                                    ui,
                                                    theme,
                                                    state,
                                                    telemetry.active_tf,
                                                    telemetry.auth.is_some(),
                                                    &mut actions,
                                                );
                                            },
                                        );
                                        ui.allocate_ui_with_layout(
                                            vec2(col_w, 0.0),
                                            Layout::top_down(Align::Min),
                                            |ui| {
                                                ui.set_width(col_w);
                                                ui.set_max_width(col_w);
                                                ui.spacing_mut().item_spacing.y = 10.0;
                                                render_column_two(
                                                    ui,
                                                    theme,
                                                    state,
                                                    &telemetry,
                                                    &mut actions,
                                                );
                                            },
                                        );
                                    });
                                } else {
                                    ui.spacing_mut().item_spacing.y = 10.0;
                                    render_column_one(
                                        ui,
                                        theme,
                                        state,
                                        telemetry.active_tf,
                                        telemetry.auth.is_some(),
                                        &mut actions,
                                    );
                                    render_column_two(ui, theme, state, &telemetry, &mut actions);
                                }
                            },
                        );
                    });
                });
        });

    if let Some(modal_action) = render_recovery_key_modal(ui.ctx(), theme, state) {
        actions.push(modal_action);
    }

    actions
}

fn render_column_one(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut SettingsViewState,
    active_tf: &str,
    signed_in: bool,
    actions: &mut Vec<SettingsAction>,
) {
    // [AI] AI AGENT & PROVIDER
    let ai_badge = if !state.ai_config.api_key.trim().is_empty() {
        ("KEY READY", theme.up())
    } else if remote_http_origin(&state.ai_config.base_url).is_none()
        && state.ai_config.base_url.contains("localhost")
    {
        ("LOCALHOST", theme.accent())
    } else {
        ("NO KEY", theme.warn())
    };
    panel_card(
        ui,
        theme,
        "AI",
        "AI AGENT & PROVIDER",
        Some(ai_badge),
        true,
        |ui| {
            ui.label(
                RichText::new(
                    "Connect any tool-capable OpenAI-compatible provider for F2 technical chart analysis.",
                )
                .size(10.5)
                .color(theme.text_2()),
            );

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
                for (name, url, model) in AI_PROVIDER_PRESETS {
                    let selected = state.ai_draft.base_url.trim().eq_ignore_ascii_case(url);
                    if ui
                        .add_enabled(!state.ai_testing, kbtn_toggle(theme, name, selected))
                        .clicked()
                    {
                        state.ai_draft.base_url = url.to_string();
                        state.ai_draft.model = model.to_string();
                        state.ai_draft.api_key.clear();
                        state.ai_draft.protocol = AgentProtocol::Chat;
                        state.ai_draft.insecure_http_origin = None;
                        state.ai_dirty = true;
                        state.ai_status = None;
                    }
                }
            });

            ui.add_space(2.0);
            ui.label(
                RichText::new("API Base URL")
                    .size(10.5)
                    .strong()
                    .color(theme.text()),
            );
            styled_input(ui, theme, !state.ai_testing, |ui| {
                if ui
                    .add_enabled(
                        !state.ai_testing,
                        TextEdit::singleline(&mut state.ai_draft.base_url)
                            .frame(Frame::NONE)
                            .desired_width(f32::INFINITY)
                            .hint_text("https://api.openai.com/v1")
                            .font(egui::FontId::monospace(11.0)),
                    )
                    .changed()
                {
                    state.ai_draft.insecure_http_origin = None;
                    state.ai_dirty = true;
                    state.ai_status = None;
                }
            });

            if let Some(origin) = remote_http_origin(&state.ai_draft.base_url) {
                let mut allowed =
                    state.ai_draft.insecure_http_origin.as_deref() == Some(origin.as_str());
                ui.label(
                    RichText::new(
                        "Warning: plain HTTP transmits keys and prompts unencrypted. HTTPS is recommended.",
                    )
                    .size(10.0)
                    .color(theme.warn()),
                );
                if ui
                    .add_enabled(
                        !state.ai_testing,
                        egui::Checkbox::new(
                            &mut allowed,
                            format!("Allow unencrypted HTTP to {origin}"),
                        ),
                    )
                    .changed()
                {
                    state.ai_draft.insecure_http_origin = allowed.then_some(origin);
                    state.ai_dirty = true;
                    state.ai_status = None;
                }
            }

            ui.add_space(2.0);
            fn render_protocol_field(
                ui: &mut egui::Ui,
                theme: &OrcaTheme,
                state: &mut SettingsViewState,
            ) {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(
                    RichText::new("API Protocol")
                        .size(10.5)
                        .strong()
                        .color(theme.text()),
                );
                let proto_idx = Some(match state.ai_draft.protocol {
                    AgentProtocol::Chat => 0,
                    AgentProtocol::Responses => 1,
                });
                if let Some(picked) = seg_group(
                    ui,
                    theme,
                    &["CHAT COMPLETIONS", "RESPONSES API"],
                    proto_idx,
                    !state.ai_testing,
                ) {
                    state.ai_draft.protocol = if picked == 0 {
                        AgentProtocol::Chat
                    } else {
                        AgentProtocol::Responses
                    };
                    state.ai_dirty = true;
                    state.ai_status = None;
                }
            }

            fn render_model_field(
                ui: &mut egui::Ui,
                theme: &OrcaTheme,
                state: &mut SettingsViewState,
            ) {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(
                    RichText::new("Model ID")
                        .size(10.5)
                        .strong()
                        .color(theme.text()),
                );
                styled_input(ui, theme, !state.ai_testing, |ui| {
                    if ui
                        .add_enabled(
                            !state.ai_testing,
                            TextEdit::singleline(&mut state.ai_draft.model)
                                .frame(Frame::NONE)
                                .desired_width(f32::INFINITY)
                                .hint_text("gpt-4.1")
                                .font(egui::FontId::monospace(11.0)),
                        )
                        .changed()
                    {
                        state.ai_dirty = true;
                        state.ai_status = None;
                    }
                });
            }

            let row_w = ui.available_width().max(160.0);
            if row_w >= 380.0 {
                let gap = 8.0;
                let proto_w = (row_w * 0.54)
                    .max(232.0)
                    .min((row_w - gap - 120.0).max(160.0))
                    .floor();
                let model_w = (row_w - gap - proto_w).max(110.0).floor();
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.allocate_ui_with_layout(
                        vec2(proto_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(proto_w);
                            ui.set_max_width(proto_w);
                            render_protocol_field(ui, theme, state);
                        },
                    );
                    ui.allocate_ui_with_layout(
                        vec2(model_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(model_w);
                            ui.set_max_width(model_w);
                            render_model_field(ui, theme, state);
                        },
                    );
                });
            } else {
                render_protocol_field(ui, theme, state);
                render_model_field(ui, theme, state);
            }

            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("API Key")
                        .size(10.5)
                        .strong()
                        .color(theme.text()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let toggle_lbl = if state.show_api_key { "HIDE" } else { "SHOW" };
                    if ui
                        .add(kbtn_toggle(theme, toggle_lbl, state.show_api_key))
                        .clicked()
                    {
                        state.show_api_key = !state.show_api_key;
                    }
                });
            });
            styled_input(ui, theme, !state.ai_testing, |ui| {
                if ui
                    .add_enabled(
                        !state.ai_testing,
                        TextEdit::singleline(&mut state.ai_draft.api_key)
                            .frame(Frame::NONE)
                            .password(!state.show_api_key)
                            .desired_width(f32::INFINITY)
                            .hint_text("sk-...")
                            .font(egui::FontId::monospace(11.0)),
                    )
                    .changed()
                {
                    state.ai_dirty = true;
                    state.ai_status = None;
                }
            });
            ui.label(
                RichText::new(
                    "Stored in your OS Keyring. Leave blank for local providers (Ollama / LM Studio).",
                )
                .size(9.5)
                .color(theme.muted()),
            );

            // Collapsible Custom Desk Prompt so Column 1 stays balanced with Column 2
            let toggle_text = if state.show_custom_prompt {
                "▾ Advanced: Custom Desk Prompt Addendum"
            } else if !state.ai_draft.custom_system_prompt.trim().is_empty() {
                "▸ Advanced: Custom Desk Prompt Addendum (Configured)"
            } else {
                "▸ Advanced: Custom Desk Prompt Addendum (Optional)"
            };
            if ui
                .add(
                    Button::new(
                        RichText::new(toggle_text)
                            .size(10.0)
                            .monospace()
                            .color(theme.text_2()),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::NONE),
                )
                .clicked()
            {
                state.show_custom_prompt = !state.show_custom_prompt;
            }
            if state.show_custom_prompt {
                styled_input(ui, theme, !state.ai_testing, |ui| {
                    if ui
                        .add_enabled(
                            !state.ai_testing,
                            TextEdit::multiline(&mut state.ai_draft.custom_system_prompt)
                                .frame(Frame::NONE)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY)
                                .hint_text(
                                    "Optional custom desk rules appended to institutional chart prompt",
                                )
                                .font(egui::FontId::monospace(10.5)),
                        )
                        .changed()
                    {
                        state.ai_dirty = true;
                    }
                });
            }

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                if ui
                    .add_enabled(!state.ai_testing, kbtn_primary(theme, "SAVE & APPLY"))
                    .clicked()
                {
                    match validate_ai_draft(&state.ai_draft) {
                        Ok(valid) => {
                            state.ai_draft = valid.clone();
                            state.ai_dirty = false;
                            actions.push(SettingsAction::SaveAiConfig(valid));
                        }
                        Err(err) => state.ai_status = Some((err, true)),
                    }
                }
                let test_lbl = if state.ai_testing {
                    "TESTING…"
                } else {
                    "TEST CONNECTION & TOOLS"
                };
                if ui
                    .add_enabled(!state.ai_testing, kbtn(theme, test_lbl))
                    .clicked()
                {
                    match validate_ai_draft(&state.ai_draft) {
                        Ok(valid) => {
                            state.ai_testing = true;
                            state.ai_status = None;
                            actions.push(SettingsAction::TestAiConnection(valid));
                        }
                        Err(err) => state.ai_status = Some((err, true)),
                    }
                }
                if state.ai_dirty
                    && ui
                        .add_enabled(!state.ai_testing, kbtn(theme, "DISCARD EDITS"))
                        .clicked()
                {
                    state.ai_draft = state.ai_config.clone();
                    state.ai_dirty = false;
                    state.ai_status = None;
                }
            });

            if let Some((msg, is_err)) = &state.ai_status {
                ui.label(RichText::new(msg).size(10.0).monospace().color(if *is_err {
                    theme.down()
                } else {
                    theme.up()
                }));
            }
            if let Some(err) = &state.credential_error {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(err).size(10.0).color(theme.down()));
                    if ui
                        .add_enabled(!state.ai_testing, kbtn(theme, "RETRY KEYRING"))
                        .clicked()
                    {
                        actions.push(SettingsAction::RetryKeyring);
                    }
                });
            }
        },
    );

    // [01] AUDIO SYNTHESIZER & ACOUSTICS
    let audio_badge = if state.audio.enabled {
        ("ACTIVE", theme.accent())
    } else {
        ("MUTED", theme.muted())
    };
    panel_card(
        ui,
        theme,
        "01",
        "AUDIO SYNTHESIZER & ACOUSTICS",
        Some(audio_badge),
        false,
        |ui| {
            matrix_row(
                ui,
                theme,
                "Master Audio Output",
                "Global terminal acoustic synthesis state",
                false,
                |ui| {
                    let btn = if state.audio.enabled {
                        kbtn_primary(theme, "ENABLED")
                    } else {
                        kbtn(theme, "MUTED")
                    };
                    if ui.add(btn).clicked() {
                        state.audio.enabled = !state.audio.enabled;
                        actions.push(SettingsAction::AudioChanged);
                        if state.audio.enabled {
                            actions.push(SettingsAction::TestAudio(SynthSound::CommandClick));
                        }
                    }
                },
            );
            matrix_row(
                ui,
                theme,
                "Master Volume",
                "Acoustic signal gain amplifier",
                false,
                |ui| {
                    ui.label(
                        RichText::new(format!("{}%", (state.audio.volume * 100.0).round() as i32))
                            .size(10.5)
                            .monospace()
                            .color(theme.accent()),
                    );
                    ui.spacing_mut().slider_width = ui.spacing().slider_width.min(96.0);
                    if ui
                        .add_enabled(
                            state.audio.enabled,
                            egui::Slider::new(&mut state.audio.volume, 0.0..=1.0).show_value(false),
                        )
                        .changed()
                    {
                        actions.push(SettingsAction::AudioChanged);
                    }
                    if ui
                        .add_enabled(state.audio.enabled, kbtn(theme, "TEST"))
                        .on_hover_text("Play preview chime at current volume")
                        .clicked()
                    {
                        actions.push(SettingsAction::TestAudio(SynthSound::AlertChime));
                    }
                },
            );
            let toggles = [
                (
                    "Command Execution Clicks",
                    "Tactile acoustic confirmation on command submission",
                    &mut state.audio.clicks,
                    SynthSound::CommandClick,
                    false,
                ),
                (
                    "Realtime Price Tick Pulse",
                    "High-frequency telemetry pulse on incoming trades",
                    &mut state.audio.ticks,
                    SynthSound::TickUp,
                    false,
                ),
                (
                    "Execution & Market Alerts",
                    "Audio chime for order fills & extreme volatility",
                    &mut state.audio.alerts,
                    SynthSound::OrderFill,
                    true,
                ),
            ];
            for (title, sub, val_ptr, preview, is_last) in toggles {
                matrix_row(ui, theme, title, sub, is_last, |ui| {
                    let lbl = if *val_ptr { "ON" } else { "OFF" };
                    if ui
                        .add_enabled(state.audio.enabled, kbtn_toggle(theme, lbl, *val_ptr))
                        .clicked()
                    {
                        *val_ptr = !*val_ptr;
                        actions.push(SettingsAction::AudioChanged);
                        if *val_ptr {
                            actions.push(SettingsAction::TestAudio(preview));
                        }
                    }
                });
            }
        },
    );

    // [02] DISPLAY MATRIX & WORKSPACE
    let theme_tag = match theme.resolved() {
        ResolvedTheme::Light => ("LIGHT MODE", theme.accent()),
        ResolvedTheme::Dark => ("DARK MODE", theme.accent()),
    };
    panel_card(
        ui,
        theme,
        "02",
        "DISPLAY MATRIX & WORKSPACE",
        Some(theme_tag),
        false,
        |ui| {
            let sub_theme = match theme.preference() {
                ThemePreference::System => "Synchronized with OS system appearance",
                ThemePreference::Light => "Warm Alabaster Ivory · Burnished Copper",
                ThemePreference::Dark => "Obsidian Charcoal · Amber Matrix",
            };
            matrix_row(ui, theme, "Color Theme", sub_theme, false, |ui| {
                let prefs = [
                    ThemePreference::Dark,
                    ThemePreference::Light,
                    ThemePreference::System,
                ];
                let active_idx = prefs.iter().position(|p| *p == theme.preference());
                if let Some(idx) =
                    seg_group(ui, theme, &["DARK", "LIGHT", "SYSTEM"], active_idx, true)
                {
                    actions.push(SettingsAction::SetTheme(prefs[idx]));
                }
            });

            let is_light = theme.resolved() == ResolvedTheme::Light;
            matrix_row(
                ui,
                theme,
                "Dark Surface",
                if is_light {
                    "Switch to Dark Mode to select surface"
                } else {
                    "Pure black vs obsidian charcoal canvas"
                },
                false,
                |ui| {
                    let is_pb = theme.dark_surface() == DarkSurface::PitchBlack;
                    let lbl = if is_pb {
                        "PITCH BLACK (#000000)"
                    } else {
                        "OBSIDIAN (#0A0A0A)"
                    };
                    if ui
                        .add_enabled(!is_light, kbtn_toggle(theme, lbl, !is_light && is_pb))
                        .clicked()
                    {
                        let next = if is_pb {
                            DarkSurface::Obsidian
                        } else {
                            DarkSurface::PitchBlack
                        };
                        actions.push(SettingsAction::SetDarkSurface(next));
                    }
                },
            );

            matrix_row(
                ui,
                theme,
                "Default Timeframe",
                "Resolution for active & initial chart load",
                false,
                |ui| {
                    let tfs = ["1", "5", "15", "60", "240"];
                    let active_idx = tfs.iter().position(|tf| *tf == active_tf);
                    if let Some(idx) = seg_group(
                        ui,
                        theme,
                        &["1M", "5M", "15M", "1H", "4H"],
                        active_idx,
                        true,
                    ) {
                        actions.push(SettingsAction::SetTimeframe(tfs[idx].to_string()));
                    }
                },
            );

            matrix_row(
                ui,
                theme,
                "Universe Catalog",
                "Multi-asset instruments universe",
                true,
                |ui| {
                    if ui.add(kbtn(theme, "CONFIGURE UNIV ▾")).clicked() {
                        actions.push(SettingsAction::OpenUniverse);
                    }
                },
            );
        },
    );

    render_cloud_sync_and_vault_card(ui, theme, state, signed_in, actions);
}

fn format_last_synced(ts_ms: Option<i64>) -> String {
    match ts_ms.and_then(DateTime::from_timestamp_millis) {
        Some(dt) => dt.format("%Y-%m-%d %H:%M UTC").to_string(),
        None => "Never".to_string(),
    }
}

fn render_reset_vault_controls(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut SettingsViewState,
    actions: &mut Vec<SettingsAction>,
) {
    if !state.reset_vault_confirm {
        if ui
            .add_enabled(!state.vault_busy, kbtn(theme, "RESET VAULT"))
            .clicked()
        {
            state.reset_vault_confirm = true;
        }
        return;
    }

    Frame::NONE
        .fill(theme.crit_bg())
        .stroke(Stroke::new(1.0, theme.down()))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            let w = ui.available_width().max(1.0);
            ui.set_width(w);
            ui.set_max_width(w);
            ui.label(
                RichText::new(
                    "Deleting the remote vault permanently erases all synced API keys on the server. Local-only keys remain untouched.",
                )
                .size(10.0)
                .color(theme.down()),
            );
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                let confirm_btn = Button::new(
                    RichText::new("CONFIRM DELETE VAULT")
                        .size(10.0)
                        .monospace()
                        .strong()
                        .color(theme.on_accent()),
                )
                .fill(theme.down())
                .stroke(Stroke::new(1.0, theme.down()))
                .corner_radius(CornerRadius::same(2))
                .min_size(vec2(38.0, 21.0));
                if ui.add_enabled(!state.vault_busy, confirm_btn).clicked() {
                    state.reset_vault_confirm = false;
                    state.vault_busy = true;
                    state.vault_status_msg = None;
                    actions.push(SettingsAction::ResetRemoteVault);
                }
                if ui.add(kbtn(theme, "CANCEL")).clicked() {
                    state.reset_vault_confirm = false;
                }
            });
        });
}

fn render_cloud_sync_and_vault_card(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut SettingsViewState,
    signed_in: bool,
    actions: &mut Vec<SettingsAction>,
) {
    let sync_badge = if !signed_in {
        ("SIGNED OUT", theme.muted())
    } else {
        match state.sync_status.state {
            SyncConnectionState::Disabled => ("DISABLED", theme.muted()),
            SyncConnectionState::Idle => ("SYNCED", theme.up()),
            SyncConnectionState::Syncing => ("SYNCING…", theme.accent()),
            SyncConnectionState::Offline => ("OFFLINE", theme.warn()),
            SyncConnectionState::Error => ("ERROR", theme.down()),
        }
    };

    panel_card(
        ui,
        theme,
        "09",
        "CLOUD SYNC & E2EE VAULT",
        Some(sync_badge),
        true,
        |ui| {
            ui.label(
                RichText::new(
                    "Sync workspace preferences and AI threads across devices. API keys stay end-to-end encrypted.",
                )
                .size(10.0)
                .color(theme.text_2()),
            );

            if !signed_in {
                ui.label(
                    RichText::new("Sign in under Gateway & System Telemetry to enable cloud sync and the encrypted vault.")
                        .size(10.0)
                        .color(theme.muted()),
                );
                return;
            }

            let pending_str = state.sync_status.pending_outbox.to_string();
            let last_sync_str = format_last_synced(state.sync_status.last_synced_at_ms);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Pending Outbox")
                        .size(10.5)
                        .color(theme.text_2()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(pending_str)
                            .size(10.5)
                            .strong()
                            .monospace()
                            .color(if state.sync_status.pending_outbox > 0 {
                                theme.warn()
                            } else {
                                theme.text()
                            }),
                    );
                });
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Last Synced")
                        .size(10.5)
                        .color(theme.text_2()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(last_sync_str)
                            .size(10.5)
                            .monospace()
                            .color(theme.text()),
                    );
                });
            });
            if let Some(err) = &state.sync_status.last_error {
                ui.label(
                    RichText::new(err)
                        .size(10.0)
                        .monospace()
                        .color(theme.down()),
                );
            }

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                let sync_busy = state.sync_status.state == SyncConnectionState::Syncing;
                let sync_lbl = if sync_busy { "SYNCING…" } else { "SYNC NOW" };
                if ui
                    .add_enabled(!sync_busy, kbtn_primary(theme, sync_lbl))
                    .clicked()
                {
                    actions.push(SettingsAction::SyncNow);
                }
            });

            ui.label(
                RichText::new("Sync Server Base URL (Optional Override)")
                    .size(10.0)
                    .strong()
                    .color(theme.text()),
            );
            styled_input(ui, theme, true, |ui| {
                if ui
                    .add(
                        TextEdit::singleline(&mut state.sync_base_url_draft)
                            .frame(Frame::NONE)
                            .desired_width(f32::INFINITY)
                            .hint_text("https://api-engine.wign.dev")
                            .font(egui::FontId::monospace(10.5)),
                    )
                    .changed()
                {
                    state.sync_base_url_dirty = true;
                    state.sync_base_url_error = None;
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                if ui.add(kbtn(theme, "SAVE URL")).clicked() {
                    let trimmed = state.sync_base_url_draft.trim().to_string();
                    state.sync_base_url_error = None;
                    actions.push(SettingsAction::SaveSyncBaseUrl(trimmed));
                }
                if ui.add(kbtn(theme, "RESET URL")).clicked() {
                    state.sync_base_url_draft.clear();
                    state.sync_base_url_dirty = false;
                    state.sync_base_url_error = None;
                    actions.push(SettingsAction::SaveSyncBaseUrl(String::new()));
                }
            });
            if let Some(err) = &state.sync_base_url_error {
                ui.label(RichText::new(err).size(10.0).color(theme.down()));
            } else if state.sync_base_url_dirty {
                ui.label(
                    RichText::new("Unsaved URL edit — click SAVE URL to reconnect sync.")
                        .size(9.5)
                        .color(theme.muted()),
                );
            }

            ui.add_space(4.0);
            row_divider(ui, theme);
            ui.add_space(4.0);

            let (vault_tag, vault_col) = match &state.vault_state {
                VaultState::NotInitialized => ("NOT SET UP", theme.muted()),
                VaultState::Locked => ("LOCKED", theme.warn()),
                VaultState::Unlocked { .. } => ("UNLOCKED", theme.up()),
                VaultState::Error(_) => ("ERROR", theme.down()),
            };
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("E2EE API KEY VAULT")
                        .size(10.5)
                        .strong()
                        .monospace()
                        .color(theme.text()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    header_tag(ui, vault_tag, vault_col);
                    if !matches!(state.vault_state, VaultState::NotInitialized) {
                        let toggle_lbl = if state.vault_show_secrets {
                            "HIDE"
                        } else {
                            "SHOW"
                        };
                        if ui
                            .add(kbtn_toggle(theme, toggle_lbl, state.vault_show_secrets))
                            .clicked()
                        {
                            state.vault_show_secrets = !state.vault_show_secrets;
                        }
                    }
                });
            });

            if let Some((msg, is_err)) = &state.vault_status_msg {
                ui.label(RichText::new(msg).size(10.0).monospace().color(if *is_err {
                    theme.down()
                } else {
                    theme.up()
                }));
            }

            match state.vault_state.clone() {
                VaultState::NotInitialized => {
                    ui.label(
                        RichText::new(format!(
                            "Create a passphrase (min {MIN_PASSPHRASE_CHARS} chars) to encrypt synced AI keys."
                        ))
                        .size(10.0)
                        .color(theme.text_2()),
                    );
                    styled_input(ui, theme, !state.vault_busy, |ui| {
                        ui.add_enabled(
                            !state.vault_busy,
                            TextEdit::singleline(&mut state.vault_setup_passphrase)
                                .frame(Frame::NONE)
                                .password(!state.vault_show_secrets)
                                .desired_width(f32::INFINITY)
                                .hint_text("Vault passphrase")
                                .font(egui::FontId::monospace(10.5)),
                        );
                    });
                    styled_input(ui, theme, !state.vault_busy, |ui| {
                        ui.add_enabled(
                            !state.vault_busy,
                            TextEdit::singleline(&mut state.vault_setup_confirm)
                                .frame(Frame::NONE)
                                .password(!state.vault_show_secrets)
                                .desired_width(f32::INFINITY)
                                .hint_text("Confirm vault passphrase")
                                .font(egui::FontId::monospace(10.5)),
                        );
                    });
                    ui.add_enabled(
                        !state.vault_busy,
                        egui::Checkbox::new(
                            &mut state.vault_import_local_ai_key,
                            "Import current local AI key into encrypted vault",
                        ),
                    );
                    let lbl = if state.vault_busy {
                        "CREATING VAULT…"
                    } else {
                        "SETUP VAULT"
                    };
                    if ui
                        .add_enabled(!state.vault_busy, kbtn_primary(theme, lbl))
                        .clicked()
                    {
                        if state.vault_setup_passphrase.chars().count() < MIN_PASSPHRASE_CHARS {
                            state.vault_status_msg = Some((
                                format!(
                                    "Passphrase must be at least {MIN_PASSPHRASE_CHARS} characters."
                                ),
                                true,
                            ));
                        } else if state.vault_setup_passphrase != state.vault_setup_confirm {
                            state.vault_status_msg =
                                Some(("Passphrases do not match.".to_string(), true));
                        } else {
                            let passphrase = std::mem::take(&mut state.vault_setup_passphrase);
                            state.vault_setup_confirm.zeroize();
                            let import_local_ai_key = state.vault_import_local_ai_key;
                            state.vault_import_local_ai_key = false;
                            state.vault_busy = true;
                            state.vault_status_msg = None;
                            actions.push(SettingsAction::SetupVault {
                                passphrase,
                                import_local_ai_key,
                            });
                        }
                    }
                }
                VaultState::Locked => {
                    let mode_idx = Some(match state.vault_unlock_mode {
                        VaultUnlockMode::Passphrase => 0,
                        VaultUnlockMode::RecoveryKey => 1,
                    });
                    if let Some(picked) = seg_group(
                        ui,
                        theme,
                        &["PASSPHRASE", "RECOVERY KEY"],
                        mode_idx,
                        !state.vault_busy,
                    ) {
                        state.vault_unlock_mode = if picked == 0 {
                            VaultUnlockMode::Passphrase
                        } else {
                            VaultUnlockMode::RecoveryKey
                        };
                        state.vault_status_msg = None;
                    }

                    match state.vault_unlock_mode {
                        VaultUnlockMode::Passphrase => {
                            styled_input(ui, theme, !state.vault_busy, |ui| {
                                ui.add_enabled(
                                    !state.vault_busy,
                                    TextEdit::singleline(&mut state.vault_unlock_passphrase)
                                        .frame(Frame::NONE)
                                        .password(!state.vault_show_secrets)
                                        .desired_width(f32::INFINITY)
                                        .hint_text("Enter vault passphrase")
                                        .font(egui::FontId::monospace(10.5)),
                                );
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                                let lbl = if state.vault_busy {
                                    "UNLOCKING…"
                                } else {
                                    "UNLOCK VAULT"
                                };
                                if ui
                                    .add_enabled(!state.vault_busy, kbtn_primary(theme, lbl))
                                    .clicked()
                                {
                                    if state.vault_unlock_passphrase.is_empty() {
                                        state.vault_status_msg = Some((
                                            "Enter your vault passphrase.".to_string(),
                                            true,
                                        ));
                                    } else {
                                        let pass =
                                            std::mem::take(&mut state.vault_unlock_passphrase);
                                        state.vault_busy = true;
                                        state.vault_status_msg = None;
                                        actions.push(SettingsAction::UnlockVaultPassphrase(pass));
                                    }
                                }
                                render_reset_vault_controls(ui, theme, state, actions);
                            });
                        }
                        VaultUnlockMode::RecoveryKey => {
                            styled_input(ui, theme, !state.vault_busy, |ui| {
                                ui.add_enabled(
                                    !state.vault_busy,
                                    TextEdit::singleline(&mut state.vault_unlock_recovery_key)
                                        .frame(Frame::NONE)
                                        .password(!state.vault_show_secrets)
                                        .desired_width(f32::INFINITY)
                                        .hint_text("ORCA-XXXXX-XXXXX-XXXXX-XXXXX-XXXXX-XXXXX")
                                        .font(egui::FontId::monospace(10.5)),
                                );
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                                let lbl = if state.vault_busy {
                                    "UNLOCKING…"
                                } else {
                                    "UNLOCK WITH KEY"
                                };
                                if ui
                                    .add_enabled(!state.vault_busy, kbtn_primary(theme, lbl))
                                    .clicked()
                                {
                                    if state.vault_unlock_recovery_key.trim().is_empty() {
                                        state.vault_status_msg =
                                            Some(("Enter your recovery key.".to_string(), true));
                                    } else {
                                        let rk =
                                            std::mem::take(&mut state.vault_unlock_recovery_key);
                                        state.vault_busy = true;
                                        state.vault_status_msg = None;
                                        actions.push(SettingsAction::UnlockVaultRecoveryKey(rk));
                                    }
                                }
                                render_reset_vault_controls(ui, theme, state, actions);
                            });
                        }
                    }
                }
                VaultState::Unlocked {
                    version,
                    entry_count,
                } => {
                    ui.label(
                        RichText::new(format!(
                            "Unlocked · v{version} · {entry_count} entr{}",
                            if entry_count == 1 { "y" } else { "ies" }
                        ))
                        .size(10.0)
                        .monospace()
                        .color(theme.up()),
                    );

                    for entry in &state.vault_entries {
                        Frame::NONE
                            .fill(theme.bar_2())
                            .stroke(Stroke::new(1.0, theme.line_2()))
                            .corner_radius(CornerRadius::same(2))
                            .inner_margin(Margin::symmetric(8, 4))
                            .show(ui, |ui| {
                                let w = ui.available_width().max(1.0);
                                ui.set_width(w);
                                ui.set_max_width(w);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&entry.label)
                                            .size(10.5)
                                            .strong()
                                            .color(theme.text()),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(entry.protocol.to_ascii_uppercase())
                                                .size(9.5)
                                                .monospace()
                                                .color(theme.muted()),
                                        );
                                    });
                                });
                                ui.label(
                                    RichText::new(format!("{} · {}", entry.base_url, entry.model))
                                        .size(9.5)
                                        .monospace()
                                        .color(theme.text_2()),
                                );
                            });
                    }

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                        if ui
                            .add_enabled(!state.vault_busy, kbtn(theme, "LOCK VAULT"))
                            .clicked()
                        {
                            state.clear_vault_passphrase_buffers();
                            state.vault_busy = true;
                            state.vault_status_msg = None;
                            actions.push(SettingsAction::LockVault);
                        }
                        let entry_lbl = if state.show_vault_entry_form {
                            "HIDE ENTRY FORM"
                        } else {
                            "ADD VAULT ENTRY"
                        };
                        if ui
                            .add(kbtn_toggle(theme, entry_lbl, state.show_vault_entry_form))
                            .clicked()
                        {
                            state.show_vault_entry_form = !state.show_vault_entry_form;
                        }
                        let cp_lbl = if state.show_change_passphrase {
                            "HIDE PASSPHRASE"
                        } else {
                            "CHANGE PASSPHRASE"
                        };
                        if ui
                            .add(kbtn_toggle(theme, cp_lbl, state.show_change_passphrase))
                            .clicked()
                        {
                            state.show_change_passphrase = !state.show_change_passphrase;
                        }
                    });

                    if state.show_vault_entry_form {
                        styled_input(ui, theme, !state.vault_busy, |ui| {
                            ui.add_enabled(
                                !state.vault_busy,
                                TextEdit::singleline(&mut state.vault_entry_label)
                                    .frame(Frame::NONE)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("Label (e.g. OpenAI Prod)")
                                    .font(egui::FontId::monospace(10.5)),
                            );
                        });
                        styled_input(ui, theme, !state.vault_busy, |ui| {
                            ui.add_enabled(
                                !state.vault_busy,
                                TextEdit::singleline(&mut state.vault_entry_base_url)
                                    .frame(Frame::NONE)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("https://api.openai.com/v1")
                                    .font(egui::FontId::monospace(10.5)),
                            );
                        });
                        styled_input(ui, theme, !state.vault_busy, |ui| {
                            ui.add_enabled(
                                !state.vault_busy,
                                TextEdit::singleline(&mut state.vault_entry_model)
                                    .frame(Frame::NONE)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("Model ID (e.g. gpt-4.1)")
                                    .font(egui::FontId::monospace(10.5)),
                            );
                        });
                        let proto_idx = Some(match state.vault_entry_protocol {
                            AgentProtocol::Chat => 0,
                            AgentProtocol::Responses => 1,
                        });
                        if let Some(picked) = seg_group(
                            ui,
                            theme,
                            &["CHAT COMPLETIONS", "RESPONSES API"],
                            proto_idx,
                            !state.vault_busy,
                        ) {
                            state.vault_entry_protocol = if picked == 0 {
                                AgentProtocol::Chat
                            } else {
                                AgentProtocol::Responses
                            };
                        }
                        styled_input(ui, theme, !state.vault_busy, |ui| {
                            ui.add_enabled(
                                !state.vault_busy,
                                TextEdit::singleline(&mut state.vault_entry_api_key)
                                    .frame(Frame::NONE)
                                    .password(!state.vault_show_secrets)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("API Key (sk-...)")
                                    .font(egui::FontId::monospace(10.5)),
                            );
                        });
                        ui.add_enabled(
                            !state.vault_busy,
                            egui::Checkbox::new(
                                &mut state.vault_entry_set_active,
                                "Set as active provider",
                            ),
                        );
                        if ui
                            .add_enabled(!state.vault_busy, kbtn_primary(theme, "SAVE ENTRY"))
                            .clicked()
                        {
                            let label = state.vault_entry_label.trim().to_string();
                            let base_url = state.vault_entry_base_url.trim().to_string();
                            let model = state.vault_entry_model.trim().to_string();
                            let api_key = state.vault_entry_api_key.trim().to_string();
                            if label.is_empty() || base_url.is_empty() || api_key.is_empty() {
                                state.vault_status_msg = Some((
                                    "Label, Base URL, and API Key are required.".to_string(),
                                    true,
                                ));
                            } else {
                                state.vault_entry_api_key.zeroize();
                                state.vault_busy = true;
                                state.vault_status_msg = None;
                                state.show_vault_entry_form = false;
                                actions.push(SettingsAction::SaveVaultEntry {
                                    label,
                                    base_url,
                                    api_key,
                                    model,
                                    protocol: state.vault_entry_protocol,
                                    set_active: state.vault_entry_set_active,
                                });
                            }
                        }
                    }

                    if state.show_change_passphrase {
                        styled_input(ui, theme, !state.vault_busy, |ui| {
                            ui.add_enabled(
                                !state.vault_busy,
                                TextEdit::singleline(&mut state.vault_change_current)
                                    .frame(Frame::NONE)
                                    .password(!state.vault_show_secrets)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("Current passphrase or recovery key")
                                    .font(egui::FontId::monospace(10.5)),
                            );
                        });
                        styled_input(ui, theme, !state.vault_busy, |ui| {
                            ui.add_enabled(
                                !state.vault_busy,
                                TextEdit::singleline(&mut state.vault_change_new)
                                    .frame(Frame::NONE)
                                    .password(!state.vault_show_secrets)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("New passphrase")
                                    .font(egui::FontId::monospace(10.5)),
                            );
                        });
                        styled_input(ui, theme, !state.vault_busy, |ui| {
                            ui.add_enabled(
                                !state.vault_busy,
                                TextEdit::singleline(&mut state.vault_change_confirm)
                                    .frame(Frame::NONE)
                                    .password(!state.vault_show_secrets)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("Confirm new passphrase")
                                    .font(egui::FontId::monospace(10.5)),
                            );
                        });
                        ui.add_enabled(
                            !state.vault_busy,
                            egui::Checkbox::new(
                                &mut state.vault_change_rotate_recovery,
                                "Rotate recovery key (invalidates previous key)",
                            ),
                        );
                        if ui
                            .add_enabled(
                                !state.vault_busy,
                                kbtn_primary(theme, "UPDATE PASSPHRASE"),
                            )
                            .clicked()
                        {
                            if state.vault_change_current.is_empty() {
                                state.vault_status_msg = Some((
                                    "Enter current passphrase or recovery key.".to_string(),
                                    true,
                                ));
                            } else if state.vault_change_new.chars().count() < MIN_PASSPHRASE_CHARS
                            {
                                state.vault_status_msg = Some((
                                    format!(
                                        "New passphrase must be at least {MIN_PASSPHRASE_CHARS} characters."
                                    ),
                                    true,
                                ));
                            } else if state.vault_change_new != state.vault_change_confirm {
                                state.vault_status_msg =
                                    Some(("New passphrases do not match.".to_string(), true));
                            } else {
                                let current = std::mem::take(&mut state.vault_change_current);
                                let new_passphrase = std::mem::take(&mut state.vault_change_new);
                                state.vault_change_confirm.zeroize();
                                let rotate_recovery = state.vault_change_rotate_recovery;
                                state.vault_change_rotate_recovery = false;
                                state.show_change_passphrase = false;
                                state.vault_busy = true;
                                state.vault_status_msg = None;
                                actions.push(SettingsAction::ChangeVaultPassphrase {
                                    current,
                                    new_passphrase,
                                    rotate_recovery,
                                });
                            }
                        }
                    }

                    render_reset_vault_controls(ui, theme, state, actions);
                }
                VaultState::Error(err) => {
                    ui.label(
                        RichText::new(err)
                            .size(10.0)
                            .monospace()
                            .color(theme.down()),
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                        if ui
                            .add_enabled(!state.vault_busy, kbtn(theme, "LOCK VAULT"))
                            .clicked()
                        {
                            state.clear_vault_passphrase_buffers();
                            state.vault_busy = true;
                            actions.push(SettingsAction::LockVault);
                        }
                        render_reset_vault_controls(ui, theme, state, actions);
                    });
                }
            }
        },
    );
}

pub fn render_recovery_key_modal(
    ctx: &egui::Context,
    theme: &OrcaTheme,
    state: &mut SettingsViewState,
) -> Option<SettingsAction> {
    let key_text = state.pending_recovery_key.as_ref()?.as_str().to_string();
    let mut action = None;
    let viewport = ctx.viewport_rect();
    let card_w = 420.0_f32.min((viewport.width() - 32.0).max(280.0));

    // Backdrop blocks clicks underneath without allowing accidental dismissal.
    Area::new(Id::unique("orca_recovery_key_modal_backdrop"))
        .order(Order::Middle)
        .fixed_pos(viewport.min)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(viewport.size(), Sense::click());
            ui.painter()
                .rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(180));
        });

    Area::new(Id::unique("orca_recovery_key_modal_card"))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            Frame::NONE
                .fill(theme.panel())
                .stroke(Stroke::new(1.0, theme.warn()))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(20))
                .show(ui, |ui| {
                    let inner_w = (card_w - 40.0).max(220.0);
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 8.0;

                    ui.label(
                        RichText::new("SAVE YOUR RECOVERY KEY")
                            .size(13.0)
                            .strong()
                            .monospace()
                            .color(theme.warn()),
                    );
                    ui.label(
                        RichText::new(
                            "This one-time recovery key is shown only once. Store it safely offline before closing.",
                        )
                        .size(10.5)
                        .color(theme.text_2()),
                    );

                    Frame::NONE
                        .fill(theme.bg())
                        .stroke(Stroke::new(1.0, theme.line()))
                        .corner_radius(CornerRadius::same(3))
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            let w = ui.available_width().max(1.0);
                            ui.set_width(w);
                            ui.label(
                                RichText::new(&key_text)
                                    .size(11.5)
                                    .strong()
                                    .monospace()
                                    .color(theme.accent()),
                            );
                        });

                    ui.horizontal(|ui| {
                        if ui.add(kbtn(theme, "COPY KEY")).clicked() {
                            ctx.copy_text(key_text.clone());
                        }
                    });

                    ui.checkbox(
                        &mut state.recovery_key_saved_ack,
                        "I have saved my recovery key",
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                state.recovery_key_saved_ack,
                                kbtn_primary(theme, "DONE"),
                            )
                            .clicked()
                        {
                            action = Some(SettingsAction::ConfirmRecoveryKeySaved);
                        }
                    });
                });
        });

    action
}

fn render_column_two(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut SettingsViewState,
    t: &SettingsTelemetry<'_>,
    actions: &mut Vec<SettingsAction>,
) {
    // [03] CHART WORKSPACE & PERSISTENCE
    panel_card(
        ui,
        theme,
        "03",
        "CHART WORKSPACE & PERSISTENCE",
        Some((t.chart_type_label, theme.accent())),
        false,
        |ui| {
            matrix_row(
                ui,
                theme,
                "Active Primary Monitor",
                "Master synchronized instrument ticker",
                false,
                |ui| {
                    Frame::NONE
                        .fill(theme.code_bg())
                        .stroke(Stroke::new(1.0, theme.line()))
                        .corner_radius(CornerRadius::same(2))
                        .inner_margin(Margin::symmetric(8, 2))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(t.active_symbol)
                                    .size(10.5)
                                    .strong()
                                    .monospace()
                                    .color(theme.accent()),
                            );
                        });
                },
            );
            matrix_row(
                ui,
                theme,
                "Alpha Intraday Preset",
                "Default F2 BB + MA Ribbon + Volume Profile + RSI preset",
                false,
                |ui| {
                    if ui.add(kbtn(theme, "RESTORE")).clicked() {
                        actions.push(SettingsAction::RestoreAlphaPresets);
                    }
                    let lbl = if t.alpha_preset { "ENABLED" } else { "OFF" };
                    if ui.add(kbtn_toggle(theme, lbl, t.alpha_preset)).clicked() {
                        actions.push(SettingsAction::SetAlphaPreset(!t.alpha_preset));
                    }
                },
            );
            matrix_row(
                ui,
                theme,
                "Symbol Overlays (SQLite)",
                &format!(
                    "{} indicators · {} drawings persisted",
                    t.active_indicator_count, t.active_drawing_count
                ),
                true,
                |ui| {
                    if ui.add(kbtn(theme, "CLEAR DRAWINGS")).clicked() {
                        actions.push(SettingsAction::ResetActiveDrawings);
                    }
                    if ui.add(kbtn(theme, "CLEAR IND")).clicked() {
                        actions.push(SettingsAction::ResetActiveIndicators);
                    }
                },
            );
        },
    );

    // [04] GATEWAY & SYSTEM TELEMETRY (Single-line KV rows matching legacy SettingsView)
    let gw_badge = if t.ws_connected {
        ("ONLINE", theme.up())
    } else {
        ("OFFLINE", theme.down())
    };
    panel_card(
        ui,
        theme,
        "04",
        "GATEWAY & SYSTEM TELEMETRY",
        Some(gw_badge),
        false,
        |ui| {
            let ident = t
                .auth
                .and_then(|p| p.email.as_deref().or(p.name.as_deref()))
                .unwrap_or("NOT SIGNED IN");
            kv_row(ui, theme, "Trader Account", false, |ui| {
                if t.auth.is_some() {
                    if ui
                        .add_enabled(!t.auth_busy, kbtn(theme, "SIGN OUT"))
                        .clicked()
                    {
                        actions.push(SettingsAction::SignOut);
                    }
                } else if ui
                    .add_enabled(!t.auth_busy, kbtn_primary(theme, "SIGN IN"))
                    .clicked()
                {
                    actions.push(SettingsAction::SignIn);
                }
                ui.label(RichText::new(ident).size(10.5).strong().monospace().color(
                    if t.auth.is_some() {
                        theme.text()
                    } else {
                        theme.muted()
                    },
                ));
            });
            kv_row(ui, theme, "WebSocket Gateway", false, |ui| {
                let (lbl, col) = if t.ws_connected {
                    ("CONNECTED (TLS)", theme.up())
                } else {
                    ("DISCONNECTED", theme.down())
                };
                ui.label(
                    RichText::new(lbl)
                        .size(10.5)
                        .strong()
                        .monospace()
                        .color(col),
                );
            });
            kv_row(ui, theme, "Messages Ingested", false, |ui| {
                ui.label(
                    RichText::new(t.tick_msg_count.to_string())
                        .size(10.5)
                        .strong()
                        .monospace()
                        .color(theme.text()),
                );
            });
            kv_row(ui, theme, "Terminal Build Version", false, |ui| {
                ui.label(
                    RichText::new(format!(
                        "v{}-ENTERPRISE (Native Rust)",
                        env!("CARGO_PKG_VERSION")
                    ))
                    .size(10.5)
                    .strong()
                    .monospace()
                    .color(theme.text()),
                );
            });
            kv_row(ui, theme, "Primary Cluster Host", true, |ui| {
                ui.label(
                    RichText::new("api-engine.wign.dev")
                        .size(10.5)
                        .monospace()
                        .color(theme.accent()),
                );
            });
        },
    );

    // [05] NEWS READER & REGION LOCALIZATION
    let loc_label = state
        .detected_locale
        .as_ref()
        .map(|l| {
            format!(
                "{} · {}",
                l.country_code,
                l.language_code.to_ascii_uppercase()
            )
        })
        .unwrap_or_else(|| "IP AUTO".to_string());
    panel_card(
        ui,
        theme,
        "05",
        "NEWS READER & REGION LOCALIZATION",
        Some((&loc_label, theme.accent())),
        false,
        |ui| {
            let loc_desc = state
                .detected_locale
                .as_ref()
                .map(|l| format!("{} · {}", l.country_name, l.timezone))
                .unwrap_or_else(|| "Detect region via IP or manual preference".to_string());
            matrix_row(
                ui,
                theme,
                "Detected Region & IP Timezone",
                &loc_desc,
                false,
                |ui| {
                    let lbl = if state.detecting_ip {
                        "DETECTING…"
                    } else {
                        "DETECT IP"
                    };
                    if ui
                        .add_enabled(!state.detecting_ip, kbtn(theme, lbl))
                        .clicked()
                    {
                        state.detecting_ip = true;
                        actions.push(SettingsAction::DetectIpLocale);
                    }
                },
            );

            matrix_row(
                ui,
                theme,
                "Translation Target Language",
                "Target language when reading articles in Reader",
                false,
                |ui| {
                    let selected_lbl = if state.news_locale.locale_pref == "auto" {
                        "Auto by IP"
                    } else {
                        news_language_label(&state.news_locale.locale_pref)
                    };
                    egui::ComboBox::from_id_salt("settings_news_lang")
                        .selected_text(RichText::new(selected_lbl).size(10.5).monospace())
                        .width(175.0)
                        .show_ui(ui, |ui| {
                            for (code, name) in SUPPORTED_NEWS_LANGUAGES {
                                if ui
                                    .selectable_label(state.news_locale.locale_pref == code, name)
                                    .clicked()
                                {
                                    state.news_locale.locale_pref = code.to_string();
                                    actions.push(SettingsAction::NewsLocaleChanged);
                                }
                            }
                        });
                },
            );

            matrix_row(
                ui,
                theme,
                "Auto-Translate on Open",
                "Translate headlines & article body upon opening",
                true,
                |ui| {
                    let lbl = if state.news_locale.auto_translate {
                        "ON"
                    } else {
                        "OFF"
                    };
                    if ui
                        .add(kbtn_toggle(theme, lbl, state.news_locale.auto_translate))
                        .clicked()
                    {
                        state.news_locale.auto_translate = !state.news_locale.auto_translate;
                        actions.push(SettingsAction::NewsLocaleChanged);
                    }
                },
            );
        },
    );

    // [06] DISCORD RICH PRESENCE
    let rpc_badge = if !state.discord_prefs.enabled {
        ("OFF", theme.muted())
    } else if state.discord_status.as_ref().is_some_and(|s| s.connected) {
        ("CONNECTED", theme.up())
    } else {
        ("NOT DETECTED", theme.muted())
    };
    panel_card(
        ui,
        theme,
        "06",
        "DISCORD RICH PRESENCE",
        Some(rpc_badge),
        false,
        |ui| {
            matrix_row(
                ui,
                theme,
                "Enable Discord RPC",
                "Display ORCA workspace on your Discord profile",
                false,
                |ui| {
                    let lbl = if state.discord_prefs.enabled {
                        "ON"
                    } else {
                        "OFF"
                    };
                    if ui
                        .add(kbtn_toggle(theme, lbl, state.discord_prefs.enabled))
                        .clicked()
                    {
                        state.discord_prefs.enabled = !state.discord_prefs.enabled;
                        actions.push(SettingsAction::DiscordPrefsChanged);
                    }
                },
            );
            matrix_row(
                ui,
                theme,
                "Hide Active Symbol",
                "Show workspace status only without instrument ticker",
                false,
                |ui| {
                    let lbl = if state.discord_prefs.hide_symbol {
                        "ON"
                    } else {
                        "OFF"
                    };
                    if ui
                        .add_enabled(
                            state.discord_prefs.enabled,
                            kbtn_toggle(theme, lbl, state.discord_prefs.hide_symbol),
                        )
                        .clicked()
                    {
                        state.discord_prefs.hide_symbol = !state.discord_prefs.hide_symbol;
                        actions.push(SettingsAction::DiscordPrefsChanged);
                    }
                },
            );
            let preview = if !state.discord_prefs.enabled {
                "Off".to_string()
            } else if state.discord_prefs.hide_symbol {
                format!("ORCA Enterprise · {}", t.active_tf)
            } else {
                format!("{} ({}) · ORCA Enterprise", t.active_symbol, t.active_tf)
            };
            matrix_row(ui, theme, "Live Presence Preview", &preview, true, |ui| {
                let lbl = if state.refreshing_discord {
                    "CHECKING…"
                } else {
                    "REFRESH"
                };
                if ui
                    .add_enabled(!state.refreshing_discord, kbtn(theme, lbl))
                    .clicked()
                {
                    state.refreshing_discord = true;
                    actions.push(SettingsAction::RefreshDiscordRpc);
                }
            });
        },
    );

    // 07 APPLICATION UPDATES
    let upd_badge = match state.updater.status {
        UpdaterStatus::Idle => ("READY", theme.muted()),
        UpdaterStatus::Checking => ("CHECKING…", theme.accent()),
        UpdaterStatus::UpToDate => ("UP TO DATE", theme.up()),
        UpdaterStatus::Available => ("UPDATE AVAILABLE", theme.accent()),
        UpdaterStatus::Downloading => ("DOWNLOADING…", theme.accent()),
        UpdaterStatus::ReadyToInstall => ("VERIFIED READY", theme.up()),
        UpdaterStatus::Error => ("ERROR", theme.down()),
    };
    panel_card(
        ui,
        theme,
        "07",
        "APPLICATION UPDATES",
        Some(upd_badge),
        false,
        |ui| {
            let latest_desc = match (&state.updater.available_version, state.updater.status) {
                (Some(v), UpdaterStatus::Available) => {
                    format!("New signed native release v{v} available (Ed25519 + BLAKE2b-512)")
                }
                (Some(v), UpdaterStatus::ReadyToInstall) => {
                    format!("Verified installer v{v} staged locally")
                }
                (_, UpdaterStatus::UpToDate) => {
                    "Running latest native ORCA Enterprise build".to_string()
                }
                (_, UpdaterStatus::Error) => state
                    .updater
                    .error
                    .clone()
                    .unwrap_or_else(|| "Update check failed".to_string()),
                _ => format!("Installed native build v{}", state.updater.current_version),
            };
            matrix_row(
                ui,
                theme,
                &format!("Version v{}", state.updater.current_version),
                &latest_desc,
                state.updater.available_version.is_none(),
                |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let busy = matches!(
                            state.updater.status,
                            UpdaterStatus::Checking | UpdaterStatus::Downloading
                        );
                        if ui
                            .add_enabled(!busy, kbtn(theme, "CHECK NOW"))
                            .clicked()
                        {
                            actions.push(SettingsAction::CheckForUpdates);
                        }
                        if state.updater.status == UpdaterStatus::Available {
                            if ui
                                .add(kbtn_toggle(theme, "DOWNLOAD", true))
                                .clicked()
                            {
                                actions.push(SettingsAction::DownloadUpdate);
                            }
                        } else if state.updater.status == UpdaterStatus::ReadyToInstall
                            && state.updater.downloaded_path.is_some()
                        {
                            if ui
                                .add(kbtn_toggle(theme, "INSTALL & RESTART", true))
                                .on_hover_text(
                                    "Launch verified installer and close ORCA Enterprise automatically",
                                )
                                .clicked()
                            {
                                actions.push(SettingsAction::OpenDownloadedInstaller);
                            }
                        }
                    });
                },
            );
            if state.updater.status == UpdaterStatus::Downloading {
                let (frac, label) = format_download_progress(
                    state.updater.downloaded_bytes,
                    state.updater.total_bytes,
                );
                ui.add_space(6.0);
                render_progress_bar(ui, theme, frac, &label);
            }
            if !state.updater.release_notes.trim().is_empty()
                && matches!(
                    state.updater.status,
                    UpdaterStatus::Available
                        | UpdaterStatus::Downloading
                        | UpdaterStatus::ReadyToInstall
                )
            {
                let preview = format_notes_preview(&state.updater.release_notes, 3);
                ui.add_space(4.0);
                ui.label(
                    RichText::new(preview)
                        .size(10.0)
                        .monospace()
                        .color(theme.text_2()),
                );
            }
        },
    );

    // 08 ALERT DELIVERY & WEBHOOKS
    let ad_badge = if state.alert_delivery.has_remote_channels() {
        ("WEBHOOK READY", theme.up())
    } else if state.alert_delivery.desktop_toast || state.alert_delivery.audio_chime {
        ("LOCAL ON", theme.accent())
    } else {
        ("MUTED", theme.muted())
    };
    panel_card(
        ui,
        theme,
        "08",
        "ALERT DELIVERY & WEBHOOKS",
        Some(ad_badge),
        false,
        |ui| {
            matrix_row(
                ui,
                theme,
                "Desktop Toast Alerts",
                "Show native OS notification when a price alert fires",
                false,
                |ui| {
                    let lbl = if state.alert_delivery.desktop_toast {
                        "ON"
                    } else {
                        "OFF"
                    };
                    if ui
                        .add(kbtn_toggle(theme, lbl, state.alert_delivery.desktop_toast))
                        .clicked()
                    {
                        state.alert_delivery.desktop_toast = !state.alert_delivery.desktop_toast;
                        actions.push(SettingsAction::AlertDeliveryChanged);
                    }
                },
            );

            matrix_row(
                ui,
                theme,
                "Alert Sound Chime",
                "Play crisp two-tone chime on alert triggers",
                false,
                |ui| {
                    let lbl = if state.alert_delivery.audio_chime {
                        "ON"
                    } else {
                        "OFF"
                    };
                    if ui
                        .add(kbtn_toggle(theme, lbl, state.alert_delivery.audio_chime))
                        .clicked()
                    {
                        state.alert_delivery.audio_chime = !state.alert_delivery.audio_chime;
                        actions.push(SettingsAction::AlertDeliveryChanged);
                    }
                },
            );

            matrix_row(
                ui,
                theme,
                "Background Alert Watcher",
                "Keep active price alerts monitored across all workspace tabs",
                false,
                |ui| {
                    let lbl = if state.alert_delivery.background_keep_alive {
                        "ON"
                    } else {
                        "OFF"
                    };
                    if ui
                        .add(kbtn_toggle(
                            theme,
                            lbl,
                            state.alert_delivery.background_keep_alive,
                        ))
                        .clicked()
                    {
                        state.alert_delivery.background_keep_alive =
                            !state.alert_delivery.background_keep_alive;
                        actions.push(SettingsAction::AlertDeliveryChanged);
                    }
                },
            );

            matrix_row(
                ui,
                theme,
                "Discord Webhook URL",
                "Optional HTTPS webhook for alert embeds",
                false,
                |ui| {
                    let w = ui.available_width().clamp(90.0, 185.0);
                    if ui
                        .add(
                            TextEdit::singleline(&mut state.alert_delivery.discord_webhook_url)
                                .desired_width(w)
                                .hint_text("https://discord.com/api/webhooks/...")
                                .font(egui::FontId::monospace(10.0)),
                        )
                        .changed()
                    {
                        state.alert_test_status = None;
                        actions.push(SettingsAction::AlertDeliveryChanged);
                    }
                },
            );

            matrix_row(
                ui,
                theme,
                "Telegram Bot Token",
                "Format: <bot_id>:<secret>",
                false,
                |ui| {
                    let w = ui.available_width().clamp(90.0, 185.0);
                    if ui
                        .add(
                            TextEdit::singleline(&mut state.alert_delivery.telegram_bot_token)
                                .password(true)
                                .desired_width(w)
                                .hint_text("123456789:ABC...")
                                .font(egui::FontId::monospace(10.0)),
                        )
                        .changed()
                    {
                        state.alert_test_status = None;
                        actions.push(SettingsAction::AlertDeliveryChanged);
                    }
                },
            );

            matrix_row(
                ui,
                theme,
                "Telegram Chat ID",
                "Target user, group, or channel chat ID",
                false,
                |ui| {
                    let w = ui.available_width().clamp(90.0, 185.0);
                    if ui
                        .add(
                            TextEdit::singleline(&mut state.alert_delivery.telegram_chat_id)
                                .desired_width(w)
                                .hint_text("-100123456789")
                                .font(egui::FontId::monospace(10.0)),
                        )
                        .changed()
                    {
                        state.alert_test_status = None;
                        actions.push(SettingsAction::AlertDeliveryChanged);
                    }
                },
            );

            let test_subtitle = state
                .alert_test_status
                .as_ref()
                .map(|(msg, _)| msg.clone())
                .unwrap_or_else(|| {
                    "Send a test alert across enabled local and webhook channels".to_string()
                });
            matrix_row(
                ui,
                theme,
                "Channel Diagnostics",
                &test_subtitle,
                true,
                |ui| {
                    let lbl = if state.testing_alert_delivery {
                        "SENDING…"
                    } else {
                        "TEST ALERT"
                    };
                    if ui
                        .add_enabled(!state.testing_alert_delivery, kbtn(theme, lbl))
                        .clicked()
                    {
                        state.testing_alert_delivery = true;
                        state.alert_test_status = None;
                        actions.push(SettingsAction::TestAlertDelivery);
                    }
                },
            );
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Rect;

    fn push_shape_texts(shape: &egui::epaint::Shape, out: &mut Vec<(String, Rect)>) {
        match shape {
            egui::epaint::Shape::Vec(list) => {
                for child in list {
                    push_shape_texts(child, out);
                }
            }
            egui::epaint::Shape::Text(t) => {
                out.push((t.galley.text().to_string(), t.visual_bounding_rect()));
            }
            _ => {}
        }
    }

    fn collect_text_rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, Rect)> {
        let mut out = Vec::new();
        for clipped in shapes {
            push_shape_texts(&clipped.shape, &mut out);
        }
        out
    }

    fn find_text_rect(rects: &[(String, Rect)], needle: &str) -> Rect {
        rects
            .iter()
            .find_map(|(txt, r)| txt.contains(needle).then_some(*r))
            .unwrap_or_else(|| panic!("missing painted text containing {needle:?}"))
    }

    fn find_exact_text_rect(rects: &[(String, Rect)], exact: &str) -> Rect {
        rects
            .iter()
            .find_map(|(txt, r)| (txt.trim() == exact).then_some(*r))
            .unwrap_or_else(|| panic!("missing exact painted text {exact:?}"))
    }

    #[test]
    fn settings_view_layout_stacks_cards_and_columns_without_overflow() {
        let theme = OrcaTheme::default();
        let mut state = SettingsViewState::default();
        state.ai_config.api_key = "sk-test-key".to_string();
        state.ai_draft.base_url = "https://api.openai.com/v1".to_string();
        state.ai_draft.model = "gpt-4.1".to_string();
        state.ai_draft.api_key = "sk-test-key".to_string();

        for (vw, vh) in [
            (1440.0_f32, 900.0_f32),
            (1280.0_f32, 900.0_f32),
            (960.0_f32, 900.0_f32),
            (760.0_f32, 2000.0_f32),
        ] {
            let ctx = egui::Context::default();
            let mut inner_w_observed = 0.0_f32;
            let mut texts = Vec::new();
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(vw, vh),
                    )),
                    ..Default::default()
                };
                let full_output = ctx.run_ui(input, |ui| {
                    egui::CentralPanel::default()
                        .frame(Frame::NONE.inner_margin(Margin::symmetric(10, 6)))
                        .show(ui, |ui| {
                            let telemetry = SettingsTelemetry {
                                active_symbol: "BTCUSDT_PERP",
                                active_tf: "5",
                                auth: None,
                                auth_busy: false,
                                ws_connected: true,
                                tick_msg_count: 420,
                                chart_type_label: "CANDLES",
                                alpha_preset: true,
                                active_indicator_count: 3,
                                active_drawing_count: 2,
                            };
                            let _ = render_settings_view(ui, &theme, &mut state, telemetry);
                            inner_w_observed = ui.min_rect().width();
                        });
                });
                texts = collect_text_rects(&full_output.shapes);
                full_output.drop_without_applying_deltas();
            }

            let budget = vw - 20.0;
            assert!(
                inner_w_observed <= budget + 0.5,
                "settings horizontal overflow at vw={vw}: inner_w={inner_w_observed}, budget={budget}"
            );

            let ai_hdr = find_text_rect(&texts, "AI AGENT & PROVIDER");
            let desc = find_text_rect(&texts, "Connect any tool-capable");
            let openai = find_exact_text_rect(&texts, "OpenAI");
            let base_url = find_text_rect(&texts, "API Base URL");
            let audio_hdr = find_text_rect(&texts, "AUDIO SYNTHESIZER & ACOUSTICS");
            let chart_hdr = find_text_rect(&texts, "CHART WORKSPACE & PERSISTENCE");
            let updates_hdr = find_text_rect(&texts, "APPLICATION UPDATES");
            assert!(
                updates_hdr.min.y > chart_hdr.max.y,
                "updates card {updates_hdr:?} must sit in Column 2 below chart {chart_hdr:?} at vw={vw}"
            );

            assert!(
                desc.min.y > ai_hdr.max.y,
                "desc {desc:?} must sit below AI header {ai_hdr:?} at vw={vw}"
            );
            assert!(
                (desc.min.x - ai_hdr.min.x).abs() < 80.0,
                "desc {desc:?} must align near AI header {ai_hdr:?} at vw={vw}"
            );
            assert!(
                openai.height() < 24.0,
                "OpenAI preset button must stay single-line at vw={vw}: {openai:?}"
            );
            assert!(
                openai.min.y > desc.max.y,
                "OpenAI button {openai:?} must sit below desc {desc:?} at vw={vw}"
            );
            assert!(
                base_url.min.y > openai.max.y,
                "API Base URL {base_url:?} must sit below OpenAI {openai:?} at vw={vw}"
            );
            assert!(
                audio_hdr.min.y > base_url.max.y,
                "AUDIO card {audio_hdr:?} must sit below API Base URL {base_url:?} at vw={vw}"
            );
            assert!(
                (audio_hdr.min.x - ai_hdr.min.x).abs() < 12.0,
                "AUDIO card {audio_hdr:?} must align in Column 1 with AI header {ai_hdr:?} at vw={vw}"
            );

            if vw >= 960.0 {
                assert!(
                    chart_hdr.min.x > ai_hdr.min.x + 350.0,
                    "Column 2 CHART header {chart_hdr:?} must sit right of Column 1 AI header {ai_hdr:?} at vw={vw}"
                );
                assert!(
                    (chart_hdr.min.y - ai_hdr.min.y).abs() < 10.0,
                    "Column 2 CHART header {chart_hdr:?} must align at top with AI header {ai_hdr:?} at vw={vw}"
                );
                assert!(
                    chart_hdr.max.x <= vw,
                    "Column 2 CHART header {chart_hdr:?} overflows viewport vw={vw}"
                );
            } else {
                assert!(
                    chart_hdr.min.y > ai_hdr.max.y,
                    "narrow CHART header {chart_hdr:?} must stack below AI header {ai_hdr:?} at vw={vw}"
                );
                assert!(
                    (chart_hdr.min.x - ai_hdr.min.x).abs() < 12.0,
                    "narrow CHART header {chart_hdr:?} must align in single column with AI header {ai_hdr:?} at vw={vw}"
                );
            }
        }
    }

    #[test]
    fn settings_default_import_local_ai_key_is_unchecked_and_debug_redacts_secrets() {
        let state = SettingsViewState::default();
        assert!(!state.vault_import_local_ai_key);
        assert!(!state.recovery_key_saved_ack);

        let setup_dbg = format!(
            "{:?}",
            SettingsAction::SetupVault {
                passphrase: "super-secret-passphrase".to_string(),
                import_local_ai_key: false,
            }
        );
        assert!(!setup_dbg.contains("super-secret-passphrase"));
        assert!(setup_dbg.contains("REDACTED"));

        let unlock_dbg = format!(
            "{:?}",
            SettingsAction::UnlockVaultRecoveryKey("ORCA-SECRET-KEY".to_string())
        );
        assert!(!unlock_dbg.contains("ORCA-SECRET-KEY"));

        let entry_dbg = format!(
            "{:?}",
            SettingsAction::SaveVaultEntry {
                label: "OpenAI".to_string(),
                base_url: "https://api.openai.com/v1".to_string(),
                api_key: "sk-live-secret-123".to_string(),
                model: "gpt-4.1".to_string(),
                protocol: AgentProtocol::Chat,
                set_active: true,
            }
        );
        assert!(!entry_dbg.contains("sk-live-secret-123"));
        assert!(entry_dbg.contains("REDACTED"));
    }

    #[test]
    fn recovery_key_modal_gates_done_until_acknowledged() {
        let theme = OrcaTheme::default();
        let mut state = SettingsViewState::default();
        state.pending_recovery_key = Some(Zeroizing::new(
            "ORCA-12345-ABCDE-67890-FGHIJ-KLMNO-PQRST".to_string(),
        ));
        state.recovery_key_saved_ack = false;

        let ctx = egui::Context::default();
        let run_frame = |st: &mut SettingsViewState, events: Vec<egui::Event>| {
            let mut emitted = None;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| {
                emitted = render_recovery_key_modal(ui.ctx(), &theme, st);
            });
            let rects = collect_text_rects(&out.shapes);
            out.drop_without_applying_deltas();
            (emitted, rects)
        };

        // An Area's initial sizing pass does not paint its widgets.
        let (initial_action, _) = run_frame(&mut state, vec![]);
        assert!(initial_action.is_none());
        let click_done = |state: &mut SettingsViewState| {
            let (action, rects) = run_frame(state, vec![]);
            assert!(action.is_none());
            let pos = find_exact_text_rect(&rects, "DONE").center();
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let _ = run_frame(state, vec![egui::Event::PointerMoved(pos)]);
            let (pressed, _) = run_frame(state, vec![button(true)]);
            assert!(pressed.is_none());
            run_frame(state, vec![button(false)]).0
        };
        assert!(
            click_done(&mut state).is_none(),
            "DONE must remain disabled until recovery key checkbox is checked"
        );

        state.recovery_key_saved_ack = true;
        let emitted_enabled = click_done(&mut state);
        assert_eq!(
            emitted_enabled,
            Some(SettingsAction::ConfirmRecoveryKeySaved)
        );
    }
}
