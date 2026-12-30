use super::*;

pub(super) fn decode_community_image(bytes: &[u8]) -> Result<egui::ColorImage, String> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| "Unknown chart image format.".to_string())?;
    let mut reader = reader;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(orca_sync_protocol::MAX_MEDIA_DIMENSION);
    limits.max_image_height = Some(orca_sync_protocol::MAX_MEDIA_DIMENSION);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let rgba = reader
        .decode()
        .map_err(|_| "Could not decode chart snapshot image.".to_string())?
        .to_rgba8();
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    ))
}

impl OrcaApp {
    pub(super) fn render_monitor_view(&mut self, ui: &mut egui::Ui) {
        self.chart_panel.set_monitor_readonly(true);
        let actions = self.monitor.show(
            ui,
            &self.theme,
            &mut self.chart_panel,
            &self.ticks,
            &self.symbols,
            &self.active_symbol,
            &self.active_tf,
            self.ws_connected,
            self.auth.is_some(),
            self.tick_msg_count,
            self.last_candles_summary.as_deref(),
        );
        for action in actions {
            match action {
                MonitorAction::SelectSymbol(sym) => self.select_symbol(sym),
                MonitorAction::SelectTimeframe(tf) => self.select_timeframe(tf),
                MonitorAction::RefreshNews => {
                    self.monitor.news_syncing = true;
                    self.monitor.news_thumbs.clear_failed();
                    self.monitor
                        .poll_timers
                        .mark_news_dispatched(Instant::now());
                    self.spawn_news_fetch();
                }
                MonitorAction::RefreshCalendar => {
                    self.monitor
                        .poll_timers
                        .mark_calendar_dispatched(Instant::now());
                    self.spawn_calendar_fetch();
                }
                MonitorAction::OpenArticle(item) => {
                    self.open_news_reader(item);
                }
                MonitorAction::DetachChart { symbol, timeframe } => {
                    self.open_detached_chart(symbol, timeframe);
                }
                MonitorAction::OpenUniverse => {
                    self.open_symbol_search();
                }
                MonitorAction::OpenHeatmap => {
                    self.set_active_view(ViewId::Heatmap);
                }
                MonitorAction::WatchlistGroupsChanged => {
                    self.persist_watchlist_groups();
                }
                MonitorAction::FetchNewsThumbnails(urls) => {
                    self.spawn_news_thumbnail_fetches(urls);
                }
                MonitorAction::FetchSymbolLogos(symbols) => {
                    self.spawn_symbol_logo_fetches(symbols);
                }
            }
        }
    }

    pub(super) fn render_log_view(&mut self, ui: &mut egui::Ui) {
        Frame::NONE
            .fill(self.theme.panel())
            .stroke(Stroke::new(1.0, self.theme.line()))
            .corner_radius(CornerRadius::same(3))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("SYSTEM LOG")
                            .size(13.0)
                            .strong()
                            .color(self.theme.accent()),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("CLEAR").clicked() {
                            self.log_lines.clear();
                        }
                        if ui.button("COPY ALL").clicked() {
                            let all = self
                                .log_lines
                                .iter()
                                .cloned()
                                .collect::<Vec<_>>()
                                .join("\n");
                            ui.ctx().copy_text(all);
                        }
                    });
                });
                ui.separator();
                Frame::NONE
                    .fill(self.theme.log_bg())
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("orca_system_log_scroll")
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                for line in &self.log_lines {
                                    let color = if line.contains("[ERROR]") {
                                        self.theme.down()
                                    } else if line.contains("[WARN]") {
                                        self.theme.warn()
                                    } else {
                                        self.theme.text_2()
                                    };
                                    ui.label(
                                        RichText::new(line).size(11.0).monospace().color(color),
                                    );
                                }
                            });
                    });
            });
    }

    pub(super) fn render_settings_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let chart_type_label = OrcaChartPanel::chart_type_name(self.chart_panel.chart_type());
        let excluded = self.excluded_alpha_series();
        let ind_count = self.chart_panel.removable_studies(&excluded).len();
        let draw_count = self.chart_panel.drawing_count();
        let telemetry = SettingsTelemetry {
            active_symbol: &self.active_symbol,
            active_tf: &self.active_tf,
            auth: self.auth.as_ref(),
            auth_busy: self.auth_busy,
            ws_connected: self.ws_connected,
            tick_msg_count: self.tick_msg_count,
            chart_type_label,
            alpha_preset: self.chart_panel.alpha_preset(),
            active_indicator_count: ind_count,
            active_drawing_count: draw_count,
        };
        let actions =
            render_legacy_settings_matrix(ui, &self.theme, &mut self.settings_state, telemetry);
        for action in actions {
            self.handle_settings_action(ctx, action);
        }
    }

    pub(super) fn handle_settings_action(&mut self, ctx: &egui::Context, action: SettingsAction) {
        match action {
            SettingsAction::SaveAiConfig(cfg) => {
                let scope = self.current_account_scope();
                let serialized = match serialize_config_without_secret(&cfg) {
                    Ok(json) => json,
                    Err(err) => {
                        self.settings_state.ai_status = Some((err, true));
                        return;
                    }
                };
                self.persist_synced_settings([(AI_AGENT_CONFIG_KEY, serialized)]);

                let vault_unlocked = scope != "local"
                    && matches!(
                        self.settings_state.vault_state,
                        orca_core::sync::VaultState::Unlocked { .. }
                    );
                if vault_unlocked {
                    let (id, label) = self
                        .core
                        .sync()
                        .active_vault_entry_identity(&scope)
                        .unwrap_or_else(|| {
                            let fallback_label = if cfg.model.trim().is_empty() {
                                "Active Provider".to_string()
                            } else {
                                cfg.model.trim().to_string()
                            };
                            (uuid::Uuid::new_v4().to_string(), fallback_label)
                        });
                    let entry = orca_sync_protocol::dto::VaultEntry {
                        id,
                        label,
                        base_url: cfg.base_url.trim().to_string(),
                        api_key: cfg.api_key.clone(),
                        model: cfg.model.trim().to_string(),
                        protocol: cfg.protocol.as_str().to_string(),
                        updated_at_ms: Utc::now().timestamp_millis(),
                    };
                    self.settings_state.ai_config = cfg.clone();
                    self.settings_state.credential_error = None;
                    self.settings_state.ai_status = Some((
                        "Settings saved; syncing provider credentials to encrypted vault…"
                            .to_string(),
                        false,
                    ));
                    let sync = Arc::clone(self.core.sync());
                    let session_epoch = sync.vault_session_epoch(&scope);
                    let tx = self.vault_ui_tx.clone();
                    let repaint = Arc::clone(&self.repaint);
                    self.core.spawn(async move {
                        let res = sync
                            .upsert_vault_entry_for_session(&scope, session_epoch, entry, true)
                            .await;
                        let status = match res {
                            Ok(()) => (
                                "Configuration applied & saved to encrypted vault.".to_string(),
                                false,
                            ),
                            Err(err) => (format!("Vault save failed: {err}"), true),
                        };
                        let _ = tx.send((
                            scope,
                            VaultUiMessage::SaveAiVaultFinished {
                                config: cfg,
                                status,
                            },
                        ));
                        repaint();
                    });
                } else {
                    self.settings_state.ai_config = cfg.clone();
                    self.settings_state.credential_error = None;
                    #[cfg(not(test))]
                    {
                        let tx = self.vault_ui_tx.clone();
                        let repaint = Arc::clone(&self.repaint);
                        self.queue_sync_settings_work(move || {
                            let result = orca_core::ai_agent::persist_keyring_credentials(
                                &cfg.base_url,
                                &cfg.api_key,
                            );
                            let _ = tx.send((scope, VaultUiMessage::LocalCredentialsSaved(result)));
                            repaint();
                        });
                    }
                }
            }
            SettingsAction::TestAiConnection(cfg) => {
                let events = self.core.event_sink();
                self.core.spawn(async move {
                    match test_ai_connection(cfg).await {
                        Ok(ms) => events.emit(CoreEvent::AiConnectionTested {
                            ok: true,
                            latency_ms: ms,
                            message: format!("Connection & tool calling verified ({ms} ms)."),
                        }),
                        Err(err) => events.emit(CoreEvent::AiConnectionTested {
                            ok: false,
                            latency_ms: 0,
                            message: err,
                        }),
                    }
                });
            }
            SettingsAction::RetryKeyring => {
                self.reload_allowlisted_settings_from_db(&[AI_AGENT_CONFIG_KEY.to_owned()]);
            }
            SettingsAction::AudioChanged => {
                if let Ok(json) = serde_json::to_string(&self.settings_state.audio) {
                    self.persist_synced_settings([(AUDIO_CONFIG_KEY, json)]);
                }
            }
            SettingsAction::TestAudio(sound) => {
                if self.settings_state.audio.enabled {
                    orca_core::audio::play_sound(sound, self.settings_state.audio.volume);
                }
            }
            SettingsAction::SetTheme(pref) => {
                self.theme.set_preference(pref);
                self.apply_theme_and_persist(ctx, crate::theme::THEME_STORAGE_KEY);
            }
            SettingsAction::SetDarkSurface(surface) => {
                self.theme.set_dark_surface(surface);
                self.apply_theme_and_persist(ctx, crate::theme::DARK_SURFACE_STORAGE_KEY);
            }
            SettingsAction::SetTimeframe(tf) => {
                self.select_timeframe(tf);
            }
            SettingsAction::SetAlphaPreset(enabled) => {
                self.chart_panel.set_alpha_preset(enabled);
                self.persist_alpha_chart_prefs();
            }
            SettingsAction::RestoreAlphaPresets => {
                self.chart_panel.restore_alpha_preset_studies();
                self.persist_alpha_chart_prefs();
                let _ = self.persist_alpha_indicators();
            }
            SettingsAction::ResetActiveIndicators => {
                let excluded = self.excluded_alpha_series();
                self.chart_panel.remove_all_studies(&excluded);
                self.persist_alpha_chart_prefs();
                let _ = self.persist_alpha_indicators();
            }
            SettingsAction::ResetActiveDrawings => {
                self.chart_panel.clear_chart_drawings();
                let _ = self.persist_alpha_drawings();
            }
            SettingsAction::OpenUniverse => self.open_symbol_search(),
            SettingsAction::SignIn => self.trigger_google_login(),
            SettingsAction::SignOut => self.trigger_sign_out(),
            SettingsAction::DetectIpLocale => {
                self.spawn_detect_ip_locale(true);
            }
            SettingsAction::NewsLocaleChanged => {
                self.persist_news_locale();
            }
            SettingsAction::DiscordPrefsChanged => {
                if let Ok(json) = serde_json::to_string(&self.settings_state.discord_prefs) {
                    self.persist_synced_settings([(DISCORD_RPC_KEY, json)]);
                }
                self.dispatch_discord_rpc_update();
            }
            SettingsAction::RefreshDiscordRpc => {
                self.dispatch_discord_rpc_update();
            }
            SettingsAction::AlertDeliveryChanged => {
                if let Err(err) = self
                    .settings_state
                    .alert_delivery
                    .save_to_db(self.core.db())
                {
                    self.push_log("WARN", err);
                }
            }
            SettingsAction::TestAlertDelivery => {
                let cfg = self.settings_state.alert_delivery.clone();
                let volume =
                    if self.settings_state.audio.enabled && self.settings_state.audio.alerts {
                        self.settings_state.audio.volume
                    } else {
                        0.0
                    };
                let sym = self.active_symbol.clone();
                let price = self.ticks.get(&sym).map(|t| t.p).unwrap_or(0.0);
                let title = format!("ORCA Test Alert · {sym}");
                let detail = format!("Test delivery @ {}", crate::shell::format_price(price));
                self.push_alert_toast(&sym, title.clone(), detail);

                if cfg!(test) {
                    self.settings_state.testing_alert_delivery = false;
                    self.settings_state.alert_test_status =
                        Some(("Test alert simulated cleanly.".to_string(), true));
                } else {
                    let payload = AlertNotificationPayload {
                        title,
                        symbol: sym,
                        direction_label: "TEST".to_string(),
                        target_desc: "Channel verification".to_string(),
                        triggered_price: price,
                        note: Some("Sent from F9 Settings Diagnostics".to_string()),
                        timestamp_iso: Utc::now().to_rfc3339(),
                    };
                    let events = self.core.event_sink();
                    self.core.spawn(async move {
                        let report = deliver_alert(&cfg, volume, &payload).await;
                        let (summary, ok) = report.summary();
                        events.emit(CoreEvent::AlertDeliveryFinished { summary, ok });
                    });
                }
            }
            SettingsAction::CheckForUpdates => self.spawn_update_check(false),
            SettingsAction::DownloadUpdate => self.spawn_update_download(),
            SettingsAction::OpenDownloadedInstaller => {
                self.launch_verified_installer(ctx);
            }
            SettingsAction::SyncNow => {
                self.core.sync().sync_now();
            }
            SettingsAction::SaveSyncBaseUrl(raw_url) => {
                let trimmed = raw_url.trim();
                let next_url = if trimmed.is_empty() {
                    None
                } else {
                    match orca_core::sync::client::validate_sync_base_url(trimmed) {
                        Ok(valid) => Some(valid),
                        Err(err) => {
                            self.settings_state.sync_base_url_error = Some(err);
                            return;
                        }
                    }
                };
                self.settings_state.sync_base_url_dirty = false;
                self.settings_state.sync_base_url_error = None;
                let scope = self.current_account_scope();
                let sync = Arc::clone(self.core.sync());
                self.queue_sync_settings_work(move || {
                    sync.set_sync_base_url(&scope, next_url);
                });
            }
            SettingsAction::SetupVault {
                passphrase,
                import_local_ai_key,
            } => {
                let passphrase = zeroize::Zeroizing::new(passphrase);
                let scope = self.current_account_scope();
                let sync = Arc::clone(self.core.sync());
                let session_epoch = sync.vault_session_epoch(&scope);
                let tx = self.vault_ui_tx.clone();
                let repaint = Arc::clone(&self.repaint);
                self.core.spawn(async move {
                    let res = sync
                        .setup_vault_for_session(
                            &scope,
                            session_epoch,
                            passphrase.as_str().to_owned(),
                            import_local_ai_key,
                        )
                        .await;
                    let msg = VaultUiMessage::SetupFinished(res.map(zeroize::Zeroizing::new));
                    let _ = tx.send((scope, msg));
                    repaint();
                });
            }
            SettingsAction::ConfirmRecoveryKeySaved => {
                self.settings_state.clear_recovery_key();
            }
            SettingsAction::UnlockVaultPassphrase(passphrase) => {
                let passphrase = zeroize::Zeroizing::new(passphrase);
                let scope = self.current_account_scope();
                let sync = Arc::clone(self.core.sync());
                let session_epoch = sync.vault_session_epoch(&scope);
                let db = Arc::clone(self.core.db());
                let tx = self.vault_ui_tx.clone();
                let repaint = Arc::clone(&self.repaint);
                self.core.spawn(async move {
                    let res = sync
                        .unlock_vault_with_passphrase_for_session(
                            &scope,
                            session_epoch,
                            passphrase.as_str().to_owned(),
                        )
                        .await;
                    let (message, is_error, reloaded_ai) = match res {
                        Ok(()) => {
                            let scope_bg = scope.clone();
                            let reloaded = tokio::task::spawn_blocking(move || {
                                let raw = db.get_setting(AI_AGENT_CONFIG_KEY).ok().flatten();
                                orca_core::ai_agent::load_effective_ai_config(
                                    raw.as_deref(),
                                    Some(&scope_bg),
                                )
                            })
                            .await
                            .ok();
                            ("Vault unlocked.".to_string(), false, reloaded)
                        }
                        Err(err) => (err, true, None),
                    };
                    let _ = tx.send((
                        scope,
                        VaultUiMessage::OpFinished {
                            message,
                            is_error,
                            new_recovery_key: None,
                            reloaded_ai,
                        },
                    ));
                    repaint();
                });
            }
            SettingsAction::UnlockVaultRecoveryKey(recovery_key) => {
                let recovery_key = zeroize::Zeroizing::new(recovery_key);
                let scope = self.current_account_scope();
                let sync = Arc::clone(self.core.sync());
                let session_epoch = sync.vault_session_epoch(&scope);
                let db = Arc::clone(self.core.db());
                let tx = self.vault_ui_tx.clone();
                let repaint = Arc::clone(&self.repaint);
                self.core.spawn(async move {
                    let res = sync
                        .unlock_vault_with_recovery_key_for_session(
                            &scope,
                            session_epoch,
                            recovery_key.as_str().to_owned(),
                        )
                        .await;
                    let (message, is_error, reloaded_ai) = match res {
                        Ok(()) => {
                            let scope_bg = scope.clone();
                            let reloaded = tokio::task::spawn_blocking(move || {
                                let raw = db.get_setting(AI_AGENT_CONFIG_KEY).ok().flatten();
                                orca_core::ai_agent::load_effective_ai_config(
                                    raw.as_deref(),
                                    Some(&scope_bg),
                                )
                            })
                            .await
                            .ok();
                            (
                                "Vault unlocked with recovery key.".to_string(),
                                false,
                                reloaded,
                            )
                        }
                        Err(err) => (err, true, None),
                    };
                    let _ = tx.send((
                        scope,
                        VaultUiMessage::OpFinished {
                            message,
                            is_error,
                            new_recovery_key: None,
                            reloaded_ai,
                        },
                    ));
                    repaint();
                });
            }
            SettingsAction::ChangeVaultPassphrase {
                current,
                new_passphrase,
                rotate_recovery,
            } => {
                let current = zeroize::Zeroizing::new(current);
                let new_passphrase = zeroize::Zeroizing::new(new_passphrase);
                let scope = self.current_account_scope();
                let sync = Arc::clone(self.core.sync());
                let session_epoch = sync.vault_session_epoch(&scope);
                let tx = self.vault_ui_tx.clone();
                let repaint = Arc::clone(&self.repaint);
                self.core.spawn(async move {
                    let res = sync
                        .change_vault_passphrase_for_session(
                            &scope,
                            session_epoch,
                            current.as_str().to_string(),
                            new_passphrase.as_str().to_string(),
                            rotate_recovery,
                        )
                        .await;
                    let (message, is_error, new_recovery_key) = match res {
                        Ok(Some(rk)) => (
                            "Passphrase updated. Save your new recovery key.".to_string(),
                            false,
                            Some(zeroize::Zeroizing::new(rk)),
                        ),
                        Ok(None) => ("Passphrase updated.".to_string(), false, None),
                        Err(err) => (err, true, None),
                    };
                    let _ = tx.send((
                        scope,
                        VaultUiMessage::OpFinished {
                            message,
                            is_error,
                            new_recovery_key,
                            reloaded_ai: None,
                        },
                    ));
                    repaint();
                });
            }
            SettingsAction::LockVault => {
                let scope = self.current_account_scope();
                let sync = Arc::clone(self.core.sync());
                let db = Arc::clone(self.core.db());
                let tx = self.vault_ui_tx.clone();
                let repaint = Arc::clone(&self.repaint);
                let session_epoch = sync.vault_session_epoch(&scope);
                self.queue_sync_settings_work(move || {
                    let (message, is_error, reloaded_ai) =
                        match sync.lock_vault_for_session(&scope, session_epoch) {
                            Ok(()) => {
                                let raw = db.get_setting(AI_AGENT_CONFIG_KEY).ok().flatten();
                                let reloaded =
                                    orca_core::ai_agent::load_config_with_keyring(raw.as_deref());
                                ("Vault locked.".to_owned(), false, Some(reloaded))
                            }
                            Err(err) => (err, true, None),
                        };
                    let _ = tx.send((
                        scope,
                        VaultUiMessage::OpFinished {
                            message,
                            is_error,
                            new_recovery_key: None,
                            reloaded_ai,
                        },
                    ));
                    repaint();
                });
            }
            SettingsAction::ResetRemoteVault => {
                let scope = self.current_account_scope();
                let sync = Arc::clone(self.core.sync());
                let session_epoch = sync.vault_session_epoch(&scope);
                let db = Arc::clone(self.core.db());
                let tx = self.vault_ui_tx.clone();
                let repaint = Arc::clone(&self.repaint);
                self.core.spawn(async move {
                    let res = sync
                        .reset_remote_vault_for_session(&scope, session_epoch)
                        .await;
                    let (message, is_error, reloaded_ai) = match res {
                        Ok(()) => {
                            let scope_bg = scope.clone();
                            let reloaded = tokio::task::spawn_blocking(move || {
                                let raw = db.get_setting(AI_AGENT_CONFIG_KEY).ok().flatten();
                                let scope_opt = (scope_bg != "local").then_some(scope_bg.as_str());
                                orca_core::ai_agent::load_effective_ai_config(
                                    raw.as_deref(),
                                    scope_opt,
                                )
                            })
                            .await
                            .ok();
                            ("Remote vault deleted.".to_string(), false, reloaded)
                        }
                        Err(err) => (err, true, None),
                    };
                    let _ = tx.send((
                        scope,
                        VaultUiMessage::OpFinished {
                            message,
                            is_error,
                            new_recovery_key: None,
                            reloaded_ai,
                        },
                    ));
                    repaint();
                });
            }
            SettingsAction::SaveVaultEntry {
                label,
                base_url,
                api_key,
                model,
                protocol,
                set_active,
            } => {
                let scope = self.current_account_scope();
                let entry = orca_sync_protocol::dto::VaultEntry {
                    id: uuid::Uuid::new_v4().to_string(),
                    label,
                    base_url,
                    api_key,
                    model,
                    protocol: protocol.as_str().to_string(),
                    updated_at_ms: Utc::now().timestamp_millis(),
                };
                let sync = Arc::clone(self.core.sync());
                let db = Arc::clone(self.core.db());
                let tx = self.vault_ui_tx.clone();
                let repaint = Arc::clone(&self.repaint);
                let session_epoch = sync.vault_session_epoch(&scope);
                self.core.spawn(async move {
                    let res = sync
                        .upsert_vault_entry_for_session(&scope, session_epoch, entry, set_active)
                        .await;
                    let (message, is_error, reloaded_ai) = match res {
                        Ok(()) => {
                            let reloaded = if set_active {
                                let scope_bg = scope.clone();
                                tokio::task::spawn_blocking(move || {
                                    let raw = db.get_setting(AI_AGENT_CONFIG_KEY).ok().flatten();
                                    orca_core::ai_agent::load_effective_ai_config(
                                        raw.as_deref(),
                                        Some(&scope_bg),
                                    )
                                })
                                .await
                                .ok()
                            } else {
                                None
                            };
                            ("Vault entry saved.".to_string(), false, reloaded)
                        }
                        Err(err) => (err, true, None),
                    };
                    let _ = tx.send((
                        scope,
                        VaultUiMessage::OpFinished {
                            message,
                            is_error,
                            new_recovery_key: None,
                            reloaded_ai,
                        },
                    ));
                    repaint();
                });
            }
        }
    }

    fn dispatch_discord_rpc_update(&self) {
        let discord = Arc::clone(self.core.discord());
        let events = self.core.event_sink();
        let prefs = self.settings_state.discord_prefs.clone();
        let tick = self.ticks.get(&self.active_symbol);
        let details = if !prefs.enabled {
            None
        } else if prefs.hide_symbol {
            Some(format!("ORCA Enterprise · {}", self.active_view.title()))
        } else if let Some(t) = tick {
            Some(format!(
                "{} ({}) · {}",
                self.active_symbol,
                self.active_tf,
                crate::shell::format_price(t.p)
            ))
        } else {
            Some(format!("{} ({})", self.active_symbol, self.active_tf))
        };
        let state = prefs.enabled.then(|| {
            if self.ws_connected {
                "LIVE STREAM".to_string()
            } else {
                "WORKSPACE READY".to_string()
            }
        });
        let update = DiscordPresenceUpdate {
            enabled: prefs.enabled,
            details,
            state,
            small_image: None,
            small_text: None,
            force: true,
        };
        self.core.spawn_blocking(move || {
            let status = discord.update(update);
            events.emit(CoreEvent::DiscordStatusUpdated(status));
        });
    }

    pub(super) fn persist_synced_settings<const N: usize>(
        &mut self,
        values: [(&'static str, String); N],
    ) {
        for (key, _) in &values {
            let revision = self.sync_setting_revisions.entry(*key).or_default();
            *revision = revision.wrapping_add(1);
        }
        let scope = self.current_account_scope();
        let db = Arc::clone(self.core.db());
        let sync = Arc::clone(self.core.sync());
        let tx = self.vault_ui_tx.clone();
        let repaint = Arc::clone(&self.repaint);
        self.queue_sync_settings_work(move || {
            for (key, json) in values {
                if db.set_setting(key, &json).is_err()
                    || sync
                        .record_local_setting_change(&scope, key, &json)
                        .is_err()
                {
                    let _ = tx.send((scope.clone(), VaultUiMessage::SettingSaveFailed(key)));
                    repaint();
                }
            }
        });
    }

    pub(super) fn persist_watchlist_groups(&mut self) {
        match serde_json::to_string(&self.monitor.watchlist_groups) {
            Ok(json) => self.persist_synced_settings([(
                crate::views::watchlist_groups::WATCHLIST_GROUPS_KEY,
                json,
            )]),
            Err(err) => self.push_log(
                "WARN",
                format!("Failed to serialize watchlist groups: {err}"),
            ),
        }
    }

    pub(super) fn render_active_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        match self.active_view {
            ViewId::Monitor => self.render_monitor_view(ui),
            ViewId::Alpha => self.render_alpha_view(ui, ctx),
            ViewId::Heatmap => self.render_heatmap_view(ui, ctx),
            ViewId::GlobalMap => self.render_global_map_view(ui, ctx),
            ViewId::News => self.render_news_view(ui, ctx),
            ViewId::SystemLog => self.render_log_view(ui),
            ViewId::Settings => self.render_settings_view(ui, ctx),
            ViewId::Macro => self.render_macro_desk_view(ui),
            ViewId::Econ => self.render_econ_view(ui),
            ViewId::Research => self.render_research_view(ui),
            ViewId::Community => self.render_community_view(ui, ctx),
        }
    }

    pub(super) fn community_session(&self) -> Option<(String, String)> {
        let (token, base_url, _) = core_auth::resolve_credentials();
        let token = token.trim().to_string();
        if token.is_empty() {
            return None;
        }
        let scope = self.current_account_scope();
        let resolved_base = orca_core::sync::resolve_sync_base_url(self.core.db(), &scope, &base_url);
        Some((resolved_base, token))
    }

    pub(super) fn refresh_community_ideas(&mut self, symbol: Option<String>, bookmarks_only: bool) {
        let Some((base_url, token)) = self.community_session() else {
            self.community_view.last_error = Some("Sign in required for Community.".to_string());
            return;
        };
        self.community_view.loading = true;
        self.community_view.last_error = None;
        self.core
            .fetch_community_ideas(base_url, token, symbol, bookmarks_only);
    }

    pub(super) fn start_community_room(&mut self, room: String) {
        let Some((base_url, token)) = self.community_session() else {
            self.community_view.last_error = Some("Sign in required for Community.".to_string());
            return;
        };
        self.community_view.active_room = room.clone();
        self.community_view.loading = true;
        let after = self.community_view.latest_room_seq(&room);
        self.core
            .fetch_community_room_messages(base_url.clone(), token.clone(), room.clone(), None);
        self.core
            .connect_community_room_stream(base_url, token, room, after);
    }

    pub(super) fn capture_chart_snapshot_for_community(&mut self, ctx: &egui::Context) {
        let slot = self.alpha_split.effective_active_slot();
        let (chart, symbol, timeframe) = if slot == 0 {
            (&self.chart_panel, self.active_symbol.clone(), self.active_tf.clone())
        } else if let Some(sec) = self.alpha_split.secondary_slots.get(slot - 1) {
            (&sec.chart, sec.symbol.clone(), sec.timeframe.clone())
        } else {
            (&self.chart_panel, self.active_symbol.clone(), self.active_tf.clone())
        };
        let chart_tf = crate::views::community::alpha_tf_to_community_tf(&timeframe).to_string();
        let chart_meta = orca_sync_protocol::dto::ChartSnapshotMeta {
            symbol: Some(symbol.clone()),
            timeframe: Some(chart_tf.clone()),
            chart_type: Some(OrcaChartPanel::chart_type_name(chart.chart_type()).into()),
            indicators: chart
                .removable_studies(&[])
                .into_iter()
                .map(|(_, name, _)| name)
                .collect(),
            captured_at_ms: chrono::Utc::now().timestamp_millis(),
        };
        let raw_png = match chart.snapshot_png_bytes(ctx) {
            Ok(bytes) => bytes,
            Err(err) => {
                self.community_view.last_error = Some(format!(
                    "Could not capture chart snapshot. Open ORCA Alpha first ({err})."
                ));
                return;
            }
        };
        self.apply_community_draft_image_bytes(
            ctx,
            &raw_png,
            format!("{symbol} ({chart_tf})"),
            Some(chart_meta),
        );
    }

    pub(super) fn open_community_with_chart_snapshot(&mut self, ctx: &egui::Context) {
        let slot = self.alpha_split.effective_active_slot();
        let (symbol, timeframe) = if slot == 0 {
            (self.active_symbol.clone(), self.active_tf.clone())
        } else if let Some(sec) = self.alpha_split.secondary_slots.get(slot - 1) {
            (sec.symbol.clone(), sec.timeframe.clone())
        } else {
            (self.active_symbol.clone(), self.active_tf.clone())
        };
        self.community_view.draft_symbol = symbol.to_ascii_uppercase();
        self.community_view.draft_timeframe =
            crate::views::community::alpha_tf_to_community_tf(&timeframe).to_string();
        self.community_view.active_tab = crate::views::community::CommunityTab::Ideas;
        self.community_view.composer_open = true;
        self.community_view.scroll_to_top_requested = true;
        self.capture_chart_snapshot_for_community(ctx);
        self.set_active_view(ViewId::Community);
        if self.auth.is_some() {
            self.refresh_community_ideas(None, false);
        }
    }

    pub(super) fn attach_community_image_path(&mut self, ctx: &egui::Context, path: std::path::PathBuf) {
        use std::io::Read;
        if !path.is_file() {
            self.community_view.last_error = Some("Choose a PNG, JPEG, or WebP chart image.".to_string());
            return;
        }
        let file = match std::fs::File::open(&path) {
            Ok(f) => f,
            Err(_) => {
                self.community_view.last_error = Some("Could not open the selected image file.".to_string());
                return;
            }
        };
        let cap = 32 * 1024 * 1024_u64;
        let mut bytes = Vec::new();
        if file.take(cap + 1).read_to_end(&mut bytes).is_err() || bytes.len() as u64 > cap {
            self.community_view.last_error = Some("Image file exceeds the 32 MiB limit.".to_string());
            return;
        }
        let label = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Chart screenshot")
            .to_string();
        self.apply_community_draft_image_bytes(ctx, &bytes, label, None);
    }

    fn apply_community_draft_image_bytes(
        &mut self,
        ctx: &egui::Context,
        raw_bytes: &[u8],
        label: String,
        chart_meta: Option<orca_sync_protocol::dto::ChartSnapshotMeta>,
    ) {
        let norm = match orca_core::sync::media::normalize_image_bytes(raw_bytes) {
            Ok(n) => n,
            Err(err) => {
                self.community_view.last_error = Some(err);
                return;
            }
        };
        let color_image = match decode_community_image(&norm.bytes) {
            Ok(img) => img,
            Err(err) => {
                self.community_view.last_error = Some(err);
                return;
            }
        };
        let tex = ctx.load_texture(
            "community-draft-snapshot",
            color_image,
            egui::TextureOptions::LINEAR,
        );
        self.community_view.last_error = None;
        self.community_view.draft_snapshot = Some(crate::views::community::DraftChartSnapshot {
            bytes: norm.bytes,
            width: norm.width,
            height: norm.height,
            label,
            chart_meta,
            preview: Some(tex),
        });
    }

    pub(super) fn request_missing_community_media(&mut self) {
        let Some((base_url, token)) = self.community_session() else {
            return;
        };
        let missing: Vec<String> = self
            .community_view
            .ideas
            .iter()
            .chain(self.community_view.bookmarks.iter())
            .filter_map(|idea| idea.chart_media_id.clone())
            .filter(|id| {
                !self.community_view.media_textures.contains_key(id)
                    && !self.community_view.pending_media_images.contains_key(id)
                    && !self.community_view.media_loading.contains(id)
                    && !self.community_view.media_errors.contains_key(id)
            })
            .collect();
        for media_id in missing {
            self.community_view.media_loading.insert(media_id.clone());
            self.core
                .fetch_community_media(base_url.clone(), token.clone(), media_id);
        }
    }

    pub(super) fn poll_community_avatars(&mut self, ctx: &egui::Context) {
        const MAX_COMMUNITY_AVATARS: usize = 128;
        while let Ok((url, outcome)) = self.community_avatar_rx.try_recv() {
            if let Ok(img) = outcome {
                if self.community_view.author_avatars.len() >= MAX_COMMUNITY_AVATARS {
                    if let Some(evict_key) = self.community_view.author_avatars.keys().next().cloned() {
                        self.community_view.author_avatars.remove(&evict_key);
                    }
                }
                let tex = ctx.load_texture(
                    format!("orca_community_avatar_{url}"),
                    img,
                    egui::TextureOptions::LINEAR,
                );
                self.community_view.author_avatars.insert(url, tex);
            }
        }
    }

    pub(super) fn request_missing_community_avatars(&mut self) {
        let mut urls = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let candidates = self
            .community_view
            .ideas
            .iter()
            .chain(self.community_view.bookmarks.iter())
            .filter_map(|i| i.author_avatar_url.as_deref())
            .chain(
                self.community_view
                    .comments_by_idea
                    .values()
                    .flat_map(|list| list.iter().filter_map(|c| c.author_avatar_url.as_deref())),
            )
            .chain(
                self.community_view
                    .room_messages
                    .values()
                    .flat_map(|list| list.iter().filter_map(|m| m.author_avatar_url.as_deref())),
            );
        for raw in candidates {
            let trimmed = raw.trim();
            if !trimmed.starts_with("https://")
                || self.community_view.author_avatars.contains_key(trimmed)
                || self.community_view.author_avatars_requested.contains(trimmed)
                || !seen.insert(trimmed.to_string())
            {
                continue;
            }
            self.community_view
                .author_avatars_requested
                .insert(trimmed.to_string());
            urls.push(trimmed.to_string());
        }
        if !urls.is_empty() {
            let tx = self.community_avatar_tx.clone();
            self.spawn_image_fetches(urls, tx, |bytes| decode_circular_avatar(bytes, 64));
        }
    }

    pub(super) fn render_community_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.poll_community_avatars(ctx);
        let signed_in = self.auth.is_some();
        let actions = crate::views::community::render_community_view(
            ui,
            &self.theme,
            &mut self.community_view,
            signed_in,
            &self.active_symbol,
        );
        for action in actions {
            use crate::views::community::CommunityAction;
            match action {
                CommunityAction::RequestSignIn => self.show_auth_modal = true,
                CommunityAction::OpenSymbolOnChart(sym) => {
                    self.select_symbol(sym);
                    self.set_active_view(ViewId::Alpha);
                }
                CommunityAction::CaptureActiveChart => self.capture_chart_snapshot_for_community(ctx),
                CommunityAction::AttachImagePath(path) => self.attach_community_image_path(ctx, path),
                CommunityAction::RetryMedia(media_id) => {
                    self.community_view.media_errors.remove(&media_id);
                    self.community_view.media_loading.remove(&media_id);
                    if let Some((base_url, token)) = self.community_session() {
                        self.community_view.media_loading.insert(media_id.clone());
                        self.core.fetch_community_media(base_url, token, media_id);
                    }
                }
                CommunityAction::RefreshIdeas {
                    symbol,
                    bookmarks_only,
                } => {
                    self.core.stop_community_room_stream();
                    self.refresh_community_ideas(symbol, bookmarks_only);
                }
                CommunityAction::PublishIdea {
                    symbol,
                    timeframe,
                    bias,
                    title,
                    body,
                    news_id,
                } => {
                    if let Some((base_url, token)) = self.community_session() {
                        self.community_view.loading = true;
                        let chart_snapshot = self
                            .community_view
                            .draft_snapshot
                            .as_ref()
                            .map(|snap| (snap.bytes.clone(), snap.chart_meta.clone()));
                        let req = orca_core::community::CreateIdeaRequest {
                            id: uuid::Uuid::new_v4().to_string(),
                            symbol,
                            timeframe,
                            bias,
                            title,
                            body,
                            news_id,
                            chart_media_id: None,
                        };
                        self.core
                            .publish_community_idea(base_url, token, req, chart_snapshot);
                    }
                }
                CommunityAction::UpdateIdea {
                    idea_id,
                    symbol,
                    timeframe,
                    bias,
                    title,
                    body,
                    clear_chart_media,
                } => {
                    if let Some((base_url, token)) = self.community_session() {
                        self.community_view.loading = true;
                        let chart_snapshot = self
                            .community_view
                            .draft_snapshot
                            .as_ref()
                            .map(|snap| (snap.bytes.clone(), snap.chart_meta.clone()));
                        let req = orca_core::community::UpdateIdeaRequest {
                            symbol,
                            timeframe,
                            bias,
                            title,
                            body,
                            chart_media_id: None,
                            clear_chart_media: if chart_snapshot.is_some() {
                                false
                            } else {
                                clear_chart_media
                            },
                        };
                        self.core.update_community_idea(
                            base_url,
                            token,
                            idea_id,
                            req,
                            chart_snapshot,
                        );
                    }
                }
                CommunityAction::DeleteIdea(idea_id) => {
                    if let Some((base_url, token)) = self.community_session() {
                        self.community_view.loading = true;
                        self.core.delete_community_idea(base_url, token, idea_id);
                    }
                }
                CommunityAction::SelectIdea(idea_id) => {
                    if let Some((base_url, token)) = self.community_session() {
                        self.core
                            .fetch_community_idea_detail(base_url, token, idea_id);
                    }
                }
                CommunityAction::PostComment {
                    idea_id,
                    reply_to,
                    body,
                } => {
                    if let Some((base_url, token)) = self.community_session() {
                        let req = orca_core::community::CreateCommentRequest {
                            id: uuid::Uuid::new_v4().to_string(),
                            reply_to,
                            body,
                        };
                        self.core
                            .post_community_comment(base_url, token, idea_id, req);
                    }
                }
                CommunityAction::ToggleReaction { idea_id, enable } => {
                    if let Some((base_url, token)) = self.community_session() {
                        self.core
                            .toggle_community_reaction(base_url, token, idea_id, enable);
                    }
                }
                CommunityAction::ToggleBookmark { idea_id, enable } => {
                    if let Some((base_url, token)) = self.community_session() {
                        self.core
                            .toggle_community_bookmark(base_url, token, idea_id, enable);
                    }
                }
                CommunityAction::SelectRoom(room) => self.start_community_room(room),
                CommunityAction::RefreshRoom(room) => {
                    if let Some((base_url, token)) = self.community_session() {
                        self.community_view.loading = true;
                        self.core
                            .fetch_community_room_messages(base_url, token, room, None);
                    }
                }
                CommunityAction::PostRoomMessage {
                    room,
                    reply_to,
                    body,
                    news_id,
                } => {
                    if let Some((base_url, token)) = self.community_session() {
                        let req = orca_core::community::PostRoomMessageRequest {
                            id: uuid::Uuid::new_v4().to_string(),
                            body,
                            reply_to,
                            news_id,
                        };
                        self.core
                            .post_community_room_message(base_url, token, room, req);
                    }
                }
                CommunityAction::SubmitReport {
                    kind,
                    target_id,
                    room,
                    reason,
                } => {
                    if let Some((base_url, token)) = self.community_session() {
                        let req = orca_core::community::ReportRequest {
                            kind,
                            target_id,
                            room,
                            reason,
                        };
                        self.core.report_community_content(base_url, token, req);
                    }
                }
                CommunityAction::SetRelationship {
                    target_user_id,
                    action,
                    enable,
                } => {
                    if let Some((base_url, token)) = self.community_session() {
                        self.core.set_community_relationship(
                            base_url,
                            token,
                            target_user_id,
                            action,
                            enable,
                        );
                    }
                }
            }
        }
    }

    pub(super) fn render_macro_desk_view(&mut self, ui: &mut egui::Ui) {
        let offline_preview = self.auth.is_none() || self.offline_preview;
        let actions = render_macro_desk_view(
            ui,
            &mut self.macro_desk,
            MacroDeskInputs {
                theme: &self.theme,
                catalog: &self.symbols,
                ticks: &self.ticks,
                calendar: &self.monitor.calendar,
                us_liquidity: self.monitor.us_liquidity.as_ref(),
                us_liquidity_error: self.monitor.us_liquidity_error.as_deref(),
                treasury_row: self.monitor.treasury_row.as_ref(),
                fear_greed: self.monitor.fear_greed.as_ref(),
                fear_greed_error: self.monitor.fear_greed_error.as_deref(),
                offline_preview,
            },
        );

        for action in actions {
            match action {
                MacroDeskAction::OpenSymbolInAlpha(sym) => {
                    self.select_symbol(sym);
                    self.set_active_view(ViewId::Alpha);
                }
                MacroDeskAction::LoadBasketIntoAlphaQuad(syms) => {
                    if syms.is_empty() {
                        continue;
                    }
                    let tf = self.macro_desk.horizon.timeframe().to_string();
                    self.alpha_split.sync.sync_symbol = false;
                    self.select_symbol(syms[0].clone());
                    self.select_timeframe(tf.clone());
                    self.set_alpha_split_mode(SplitGridMode::Grid2x2);
                    let online_loading = self.auth.is_some() && !self.offline_preview;
                    let mut fetches = Vec::new();
                    for (slot, sym) in syms.iter().enumerate().skip(1).take(3) {
                        if let Some(req) = self.alpha_split.set_slot_symbol_and_tf(
                            slot,
                            Some(sym.clone()),
                            Some(tf.clone()),
                        ) {
                            self.alpha_split.hydrate_slot_from_cache(
                                slot,
                                self.core.db(),
                                online_loading,
                            );
                            fetches.push(req);
                        }
                    }
                    self.persist_alpha_split_prefs();
                    self.alpha_last_layout_fingerprint = self.current_alpha_layout_fingerprint();
                    self.spawn_split_fetches(fetches);
                    self.set_active_view(ViewId::Alpha);
                    self.set_cmd_hint(format!(
                        "Loaded {} basket into Alpha 2x2 ({})",
                        self.macro_desk.preset.label(),
                        self.macro_desk.horizon.label()
                    ));
                }
                MacroDeskAction::FetchSeries(reqs) => {
                    self.macro_desk
                        .hydrate_from_db(self.core.db(), &self.symbols);
                    if self.auth.is_some() && !self.offline_preview && !cfg!(test) {
                        for (sym, tf) in reqs {
                            self.spawn_candles_fetch_for(sym, tf);
                        }
                    }
                }
                MacroDeskAction::RefreshAll => {
                    self.monitor.poll_timers.mark_macro_stale();
                    self.spawn_macro_desk_fetches(true);
                    if self.auth.is_some() && !self.offline_preview && !cfg!(test) {
                        self.poll_f1_feeds();
                    }
                }
                MacroDeskAction::RefreshCalendar => {
                    self.monitor
                        .poll_timers
                        .mark_calendar_dispatched(Instant::now());
                    if self.auth.is_some() && !self.offline_preview && !cfg!(test) {
                        self.spawn_calendar_fetch();
                    }
                }
            }
        }
    }

    fn render_econ_view(&mut self, ui: &mut egui::Ui) {
        use crate::views::econ::{render_econ_intelligence_view, EconDeskAction};
        let offline_preview = self.auth.is_none() || self.offline_preview;
        if self.econ_desk.preview != offline_preview {
            self.econ_desk.preview = offline_preview;
            self.econ_desk.initialized = false;
        }
        for econ_act in render_econ_intelligence_view(ui, &self.theme, &mut self.econ_desk) {
            let econ = Arc::clone(self.core.econ());
            let scope = orca_core::econ_store::account_scope_for_email(
                self.auth.as_ref().and_then(|p| p.email.as_deref()),
            );
            let online = !offline_preview && !cfg!(test) && !self.econ_desk.offline_mode;
            let base = econ.base_url();
            self.econ_desk.backend_url = base.clone();
            match econ_act {
                EconDeskAction::RefreshFeeds => {
                    let request = econ.begin_feed_refresh();
                    let sink = self.core.event_sink();
                    self.core.spawn(async move {
                        econ.refresh_feeds(request, base, scope, online, sink).await;
                    });
                }
                EconDeskAction::LoadLocal {
                    dataset_id,
                    countries,
                    indicator,
                } => {
                    let request = econ.begin_series_request();
                    let sink = self.core.event_sink();
                    self.core.spawn(async move {
                        if let Ok(event) = econ.read_local_series(
                            &scope,
                            &dataset_id,
                            &countries,
                            (!indicator.is_empty()).then_some(indicator.as_str()),
                        ) {
                            sink.emit(CoreEvent::EconSeriesUpdated { request, event });
                        }
                        if online && econ.current_series_request(request) {
                            let event = econ
                                .sync_series(
                                    base, scope, dataset_id, countries, indicator, false, request,
                                )
                                .await;
                            sink.emit(CoreEvent::EconSeriesUpdated { request, event });
                        }
                    });
                }
                EconDeskAction::SyncRemote {
                    dataset_id,
                    countries,
                    indicator,
                    force_full,
                } => {
                    if online {
                        let sink = self.core.event_sink();
                        let request = econ.begin_series_request();
                        self.core.spawn(async move {
                            let event = econ
                                .sync_series(
                                    base, scope, dataset_id, countries, indicator, force_full,
                                    request,
                                )
                                .await;
                            sink.emit(CoreEvent::EconSeriesUpdated { request, event });
                        });
                    }
                }
                EconDeskAction::TogglePin { dataset_id, pinned } => {
                    let _ = econ.toggle_pin(&dataset_id, pinned);
                }
                EconDeskAction::SetOffline(off) => {
                    econ.set_offline(off);
                }
            }
        }
    }

    pub(super) fn render_research_view(&mut self, ui: &mut egui::Ui) {
        let actions = render_research_view(
            ui,
            &self.theme,
            &mut self.research_view,
            &self.symbols,
            self.research_enabled,
        );
        for action in actions {
            match action {
                ResearchAction::RunResearch { benchmark, symbols } => {
                    self.research_view.benchmark = benchmark;
                    self.spawn_research_run(symbols);
                }
                ResearchAction::OpenSymbol(sym) => {
                    self.select_symbol(sym);
                    self.set_active_view(ViewId::Alpha);
                }
            }
        }
    }

    pub(super) fn render_global_map_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        while let Ok((key, decoded)) = self.map_tile_rx.try_recv() {
            if let Some(img) = decoded {
                self.global_map.tile_cache.insert_decoded(ctx, key, img);
            } else {
                self.global_map.tile_cache.mark_failed(key);
            }
        }
        if let Some(action) = render_global_map_view(ui, &self.theme, &mut self.global_map) {
            match action {
                GlobalMapAction::RefreshAll => {
                    self.spawn_flights_fetch();
                    if self.auth.is_some() {
                        self.spawn_maritime_fetch();
                    } else {
                        self.global_map.ais_status = AisFeedStatus::Disabled;
                    }
                }
            }
        }
        if !cfg!(test) && !self.offline_preview {
            self.spawn_map_tile_fetches();
        }
    }

    pub(super) fn persist_news_locale(&mut self) {
        if let Ok(json) = serde_json::to_string(&self.settings_state.news_locale) {
            self.persist_synced_settings([(NEWS_LOCALE_KEY, json)]);
        }
    }

    pub(super) fn open_news_reader(&mut self, item: NewsWireItem) {
        if self.settings_state.detected_locale.is_none() && !self.settings_state.detecting_ip {
            self.spawn_detect_ip_locale(false);
        }
        let mut reader = NewsReaderState::new(item.clone());
        let needs_fetch = item.content.trim().chars().count() < 260
            && (item.url.trim().starts_with("https://") || item.url.trim().starts_with("http://"));
        if needs_fetch {
            reader.resolving = true;
            let article_id = item.id.clone();
            let url = item.url.trim().to_string();
            let events = self.core.event_sink();
            let cancel = self.core.cancel_flag();
            self.news_reader = Some(reader);
            self.core.spawn(async move {
                if cancel.load(Ordering::SeqCst) {
                    return;
                }
                let result = orca_core::news_reader::news_fetch_article(url).await;
                if !cancel.load(Ordering::SeqCst) {
                    events.emit(CoreEvent::NewsArticleFetched { article_id, result });
                }
            });
        } else {
            self.news_reader = Some(reader);
            if self.settings_state.news_locale.auto_translate {
                self.trigger_news_reader_translate(None);
            }
        }
    }

    pub(super) fn trigger_news_reader_translate(&mut self, target_lang_override: Option<String>) {
        let Some(reader) = self.news_reader.as_mut() else {
            return;
        };
        let target_lang = target_lang_override.unwrap_or_else(|| {
            effective_news_target_lang(
                &self.settings_state.news_locale.locale_pref,
                self.settings_state.detected_locale.as_ref(),
            )
        });
        if reader.translations.contains_key(&target_lang) {
            reader.active_target_lang = Some(target_lang);
            reader.show_translated = true;
            reader.translation_error = None;
            return;
        }
        reader.translating = true;
        reader.translation_error = None;
        let article_id = reader.article.id.clone();
        let title = reader.article.title.clone();
        let body = reader.paragraphs().join("\n\n");
        let events = self.core.event_sink();
        let cancel = self.core.cancel_flag();
        self.core.spawn(async move {
            if cancel.load(Ordering::SeqCst) {
                return;
            }
            let lang_for_title = target_lang.clone();
            let lang_for_body = target_lang.clone();
            let (title_res, body_res) = tokio::join!(
                orca_core::news_reader::news_translate_text(title, lang_for_title, None),
                orca_core::news_reader::news_translate_text(body, lang_for_body, None),
            );
            if !cancel.load(Ordering::SeqCst) {
                events.emit(CoreEvent::NewsArticleTranslated {
                    article_id,
                    target_lang,
                    title: title_res,
                    body: body_res,
                });
            }
        });
    }

    pub(super) fn render_heatmap_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.monitor.symbol_logos.poll_uploads(ctx);
        let actions = render_heatmap_view(
            ui,
            &self.theme,
            &mut self.heatmap_view,
            &self.monitor.watchlist_rows,
            &self.monitor.daily_cache,
            &self.ticks,
            &self.symbols,
            &self.active_symbol,
            &mut self.monitor.symbol_logos,
        );
        for action in actions {
            match action {
                HeatmapViewAction::SelectSymbol(sym) => {
                    let resolved = self.resolve_catalog_symbol(&sym);
                    self.select_symbol(resolved);
                    self.set_active_view(ViewId::Alpha);
                }
                HeatmapViewAction::OpenScreener => {
                    self.alpha_bottom_panel = Some(BottomTab::Screener);
                    self.set_active_view(ViewId::Alpha);
                }
                HeatmapViewAction::FetchSymbolLogos(syms) => {
                    self.spawn_symbol_logo_fetches(syms);
                }
                HeatmapViewAction::EnqueueDailyChanges(syms) => {
                    self.enqueue_daily_change_symbols(syms);
                }
            }
        }
    }

    pub(super) fn render_news_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.monitor.news_thumbs.poll_uploads(ctx);
        self.monitor.social_media.poll_uploads(ctx);
        let actions = render_news_view(
            ui,
            &self.theme,
            &mut self.news_view,
            &self.settings_state,
            &self.monitor.news,
            &self.monitor.social_posts,
            &mut self.monitor.news_thumbs,
            &mut self.monitor.social_media,
            &self.active_symbol,
            self.monitor.news_syncing,
            self.monitor.social_syncing,
            self.monitor.social_error.as_deref(),
        );
        for action in actions {
            match action {
                NewsViewAction::Sync => {
                    let now = Instant::now();
                    self.monitor.news_syncing = true;
                    self.monitor.news_thumbs.clear_failed();
                    self.monitor.poll_timers.mark_news_dispatched(now);
                    self.spawn_news_fetch();

                    self.monitor.social_syncing = true;
                    self.monitor.social_media.clear_failed();
                    self.monitor.poll_timers.mark_social_dispatched(now);
                    self.spawn_social_posts_fetch();
                }
                NewsViewAction::SyncSocial => {
                    self.monitor.social_syncing = true;
                    self.monitor.social_media.clear_failed();
                    self.monitor
                        .poll_timers
                        .mark_social_dispatched(Instant::now());
                    self.spawn_social_posts_fetch();
                }
                NewsViewAction::OpenArticle(item) => self.open_news_reader(item),
                NewsViewAction::OpenExternalUrl(url) => self.open_external_url(&url),
                NewsViewAction::OpenMediaLightbox {
                    urls,
                    index,
                    author,
                    caption,
                    post_url,
                } => {
                    self.social_lightbox = Some(SocialLightboxState {
                        urls,
                        index,
                        author,
                        caption,
                        post_url,
                    });
                }
                NewsViewAction::FetchThumbnails(urls) => self.spawn_news_thumbnail_fetches(urls),
                NewsViewAction::FetchSocialMedia(urls) => self.spawn_social_media_fetches(urls),
                NewsViewAction::SelectSymbol(sym) => {
                    let resolved = self.resolve_catalog_symbol(&sym);
                    self.select_symbol(resolved);
                }
                NewsViewAction::ChangeLocalePref(code) => {
                    self.settings_state.news_locale.locale_pref = code;
                    self.persist_news_locale();
                }
                NewsViewAction::ToggleAutoTranslate(enabled) => {
                    self.settings_state.news_locale.auto_translate = enabled;
                    self.persist_news_locale();
                }
            }
        }
    }

    pub(super) fn render_news_reader_modal(&mut self, ctx: &egui::Context) {
        let actions = {
            let Some(reader) = self.news_reader.as_mut() else {
                return;
            };
            render_news_reader_modal(
                ctx,
                &self.theme,
                reader,
                &self.settings_state,
                &mut self.monitor.news_thumbs,
                Instant::now(),
            )
        };
        for action in actions {
            match action {
                NewsReaderAction::Close => {
                    self.news_reader = None;
                }
                NewsReaderAction::RequestTranslate { target_lang, .. } => {
                    self.trigger_news_reader_translate(Some(target_lang));
                }
                NewsReaderAction::ChangeLocalePref(code) => {
                    self.settings_state.news_locale.locale_pref = code;
                    self.persist_news_locale();
                    let keep_translated =
                        self.news_reader.as_ref().is_some_and(|r| r.show_translated);
                    if keep_translated {
                        self.trigger_news_reader_translate(None);
                    }
                }
                NewsReaderAction::ToggleAutoTranslate(enabled) => {
                    self.settings_state.news_locale.auto_translate = enabled;
                    self.persist_news_locale();
                    if enabled {
                        let should_tr = self
                            .news_reader
                            .as_ref()
                            .is_some_and(|r| !r.show_translated && !r.translating && !r.resolving);
                        if should_tr {
                            self.trigger_news_reader_translate(None);
                        }
                    }
                }
                NewsReaderAction::DetectIpLocale => {
                    self.spawn_detect_ip_locale(true);
                }
                NewsReaderAction::OpenExternalUrl(url) => self.open_external_url(&url),
                NewsReaderAction::SelectSymbol(sym) => {
                    self.news_reader = None;
                    if let CommandAction::SelectSymbol(resolved) =
                        parse_command_with_symbols(&sym, &self.symbols)
                    {
                        self.select_symbol(resolved);
                    } else {
                        self.select_symbol(sym);
                    }
                }
            }
        }
    }

    pub(super) fn play_click_sound(&self) {
        if self.settings_state.audio.enabled && self.settings_state.audio.clicks {
            orca_core::audio::play_sound(
                orca_core::audio::SynthSound::CommandClick,
                self.settings_state.audio.volume,
            );
        }
    }

    pub(super) fn play_tick_sound(&self, dir: i8) {
        if self.settings_state.audio.enabled && self.settings_state.audio.ticks && dir != 0 {
            let sound = if dir > 0 {
                orca_core::audio::SynthSound::TickUp
            } else {
                orca_core::audio::SynthSound::TickDown
            };
            orca_core::audio::play_sound(sound, self.settings_state.audio.volume);
        }
    }

    pub(super) fn play_order_fill_sound(&self) {
        if self.settings_state.audio.enabled && self.settings_state.audio.alerts {
            orca_core::audio::play_sound(
                orca_core::audio::SynthSound::OrderFill,
                self.settings_state.audio.volume,
            );
        }
    }

    pub(super) fn play_alert_sound(&self) {
        if self.settings_state.audio.enabled && self.settings_state.audio.alerts {
            orca_core::audio::play_sound(
                orca_core::audio::SynthSound::AlertChime,
                self.settings_state.audio.volume,
            );
        }
    }
}
