use std::collections::HashMap;

use chrono::{DateTime, Utc};
use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Stroke, TextEdit};
use egui_charts::{
    model::{Bar, Marker, MarkerPos, MarkerShape, PriceLine},
    studies::{CustomIndicator, Indicator, IndicatorValue, IndicatorValues, StudyPane},
};
use orca_core::piascript::{PiaCandle, PiaHLine, PiaPlot, PiaScriptLanguage, PiaScriptResult, PiaSignal};

use crate::theme::OrcaTheme;

pub const PRESET_EMA_PIA: &str = "# Native PiaScript EMA Crossover Strategy\nfast = ema(close, 5)\nslow = ema(close, 12)\nvolatility = atr(14)\n\nplot(fast, title=\"Fast EMA (5)\", color=\"#08a88a\")\nplot(slow, title=\"Slow EMA (12)\", color=\"#f5b749\")\n\nif crossover(fast, slow):\n    buy(2, sl=close - 2.0 * volatility, tp=close + 3.0 * volatility)\n    alert(\"Bullish EMA crossover\")\n\nif crossunder(fast, slow):\n    close(comment=\"EMA reverse exit\")\n";

pub const PRESET_RSI_PINE: &str = "//@version=5\nstrategy(\"RSI Mean Reversion\", overlay=false)\n\nlen = input.int(7, \"RSI Length\")\noversold = input.float(35.0, \"Oversold\")\noverbought = input.float(65.0, \"Overbought\")\n\nr = ta.rsi(close, len)\nplot(r, title=\"RSI\", color=color.blue)\nhline(oversold, title=\"Oversold\", color=color.green)\nhline(overbought, title=\"Overbought\", color=color.red)\n\nif ta.crossover(r, oversold)\n    strategy.entry(\"Long\", strategy.long, qty=2)\n    strategy.exit(\"Bracket\", \"Long\", stop=close - 5.0, limit=close + 10.0)\n\nif ta.crossunder(r, overbought)\n    strategy.close(\"Long\")\n";

#[derive(Debug, Clone, PartialEq)]
pub enum PiaScriptPanelAction {
    Run {
        script: String,
        language: PiaScriptLanguage,
        initial_capital: f64,
    },
    RunWasmFile {
        path: String,
        initial_capital: f64,
    },
    ClearOverlays,
}

#[derive(Debug, Clone)]
pub struct PiaScriptPanelState {
    pub script: String,
    pub language: PiaScriptLanguage,
    pub wasm_path: String,
    pub initial_capital_input: String,
    pub running: bool,
    pub last_result: Option<PiaScriptResult>,
    pub overlay_error: Option<String>,
}

impl Default for PiaScriptPanelState {
    fn default() -> Self {
        Self {
            script: PRESET_EMA_PIA.to_string(),
            language: PiaScriptLanguage::Auto,
            wasm_path: String::new(),
            initial_capital_input: "10000".to_string(),
            running: false,
            last_result: None,
            overlay_error: None,
        }
    }
}

pub fn bars_to_pia_candles(bars: &[Bar]) -> Vec<PiaCandle> {
    bars.iter()
        .filter(|b| {
            b.open.is_finite()
                && b.high.is_finite()
                && b.low.is_finite()
                && b.close.is_finite()
                && b.close > 0.0
        })
        .map(|b| PiaCandle {
            timestamp: b.time.timestamp(),
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: (b.volume.is_finite() && b.volume >= 0.0).then_some(b.volume),
        })
        .collect()
}

pub fn parse_hex_color(raw: &str, fallback: Color32) -> Color32 {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return fallback;
    }
    let hex_part = trimmed.trim_start_matches('#');
    if !hex_part.is_ascii() {
        return fallback;
    }
    if matches!(hex_part.len(), 3 | 6 | 8) && hex_part.bytes().all(|b| b.is_ascii_hexdigit()) {
        return piavm_egui_charts::parse_color(&format!("#{hex_part}"));
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "green" | "red" | "blue" | "orange" | "purple" | "teal" | "yellow" | "white" | "black"
        | "gray" | "grey" | "aqua" | "lime" => piavm_egui_charts::parse_color(trimmed),
        _ => fallback,
    }
}

fn timestamp_to_utc(raw: i64) -> Option<DateTime<Utc>> {
    if raw <= 0 {
        return None;
    }
    Some(piavm_egui_charts::timestamp_to_utc(raw))
}

fn static_level_caption(title: &str) -> &'static str {
    match title.trim().to_ascii_lowercase().as_str() {
        "overbought" => "Overbought",
        "oversold" => "Oversold",
        "midline" => "Midline",
        "zero" => "Zero",
        "upper" => "Upper",
        "lower" => "Lower",
        "neutral" => "Neutral",
        _ => "",
    }
}

pub fn pia_signals_to_markers(signals: &[PiaSignal], theme: &OrcaTheme) -> Vec<Marker> {
    signals
        .iter()
        .filter_map(|sig| {
            let time = timestamp_to_utc(sig.timestamp)?;
            let action = sig.action.trim().to_ascii_uppercase();
            let is_buy = matches!(action.as_str(), "BUY" | "LONG" | "ENTRY_LONG");
            let mut marker = Marker::new(time);
            marker.shape = if is_buy {
                MarkerShape::ArrowUp
            } else {
                MarkerShape::ArrowDown
            };
            marker.position = if is_buy {
                MarkerPos::BelowBar
            } else {
                MarkerPos::AboveBar
            };
            marker.color = if is_buy { theme.up() } else { theme.down() };
            marker.text = Some(sig.comment.clone().unwrap_or_else(|| action.clone()));
            marker.tooltip = Some(format!("{action} @ {:.2}", sig.price));
            marker.id = Some(format!("pia-sig-{}-{}", sig.index, sig.timestamp));
            if sig.price.is_finite() && sig.price > 0.0 {
                marker.price = Some(sig.price);
            }
            Some(marker)
        })
        .collect()
}

pub fn pia_hlines_to_price_lines(result: &PiaScriptResult) -> Vec<PriceLine> {
    if let Some(raw) = &result.raw {
        return piavm_egui_charts::to_egui_price_lines(raw);
    }
    result
        .hlines
        .iter()
        .filter(|h| h.value.is_finite())
        .map(|h| {
            PriceLine::new(h.value, piavm_egui_charts::parse_color(&h.color))
                .with_title(h.title.clone())
        })
        .collect()
}

pub fn pia_plot_to_indicator(
    plot: &PiaPlot,
    bar_times: &[DateTime<Utc>],
    fallback: Color32,
) -> CustomIndicator {
    let mut series_map: HashMap<i64, f64> = HashMap::with_capacity(plot.values.len());
    for (time, maybe_val) in bar_times.iter().zip(plot.values.iter()) {
        if let Some(val) = maybe_val.filter(|v| v.is_finite()) {
            series_map.insert(time.timestamp_millis(), val);
        }
    }
    let title = if plot.title.trim().is_empty() {
        "PiaScript".to_string()
    } else {
        plot.title.trim().to_string()
    };
    let color = parse_hex_color(&plot.color, fallback);

    CustomIndicator::new(title, move |bars| {
        bars.iter()
            .map(|bar| match series_map.get(&bar.time.timestamp_millis()) {
                Some(&v) if v.is_finite() => IndicatorValue::Single(v),
                _ => IndicatorValue::None,
            })
            .collect()
    })
    .with_color(color)
    .with_overlay(true)
}

#[derive(Clone)]
pub struct PiaResultStudy {
    name: String,
    overlay: bool,
    visible: bool,
    line_names: Vec<String>,
    colors: Vec<Color32>,
    series_by_time: Vec<HashMap<i64, f64>>,
    hlines: Vec<PiaHLine>,
    alerts_by_time: HashMap<i64, String>,
    alerts_by_bar: Vec<Option<String>>,
    values: IndicatorValues,
}

impl Indicator for PiaResultStudy {
    fn name(&self) -> &str {
        &self.name
    }

    fn calculate(&mut self, data: &[Bar]) {
        self.values = IndicatorValues::new();
        self.alerts_by_bar = vec![None; data.len()];
        let line_count = self.series_by_time.len();
        if line_count == 0 || data.is_empty() {
            return;
        }
        let mut row = vec![f64::NAN; line_count];
        for (bar_idx, bar) in data.iter().enumerate() {
            let ts = bar.time.timestamp_millis();
            for (line_idx, map) in self.series_by_time.iter().enumerate() {
                row[line_idx] = map
                    .get(&ts)
                    .copied()
                    .filter(|v| v.is_finite())
                    .unwrap_or(f64::NAN);
            }
            self.values.push_lines(&row);
            if let Some(msg) = self.alerts_by_time.get(&ts) {
                self.alerts_by_bar[bar_idx] = Some(msg.clone());
            }
        }
    }

    fn values(&self) -> &IndicatorValues {
        &self.values
    }

    fn colors(&self) -> Vec<Color32> {
        self.colors.clone()
    }

    fn set_colors(&mut self, colors: Vec<Color32>) {
        self.colors = colors;
    }

    fn is_overlay(&self) -> bool {
        self.overlay
    }

    fn set_overlay(&mut self, overlay: bool) -> bool {
        self.overlay = overlay;
        true
    }

    fn pane(&self) -> StudyPane {
        let mut pane = StudyPane::default();
        if !self.overlay {
            pane.levels = self
                .hlines
                .iter()
                .filter(|h| h.value.is_finite())
                .map(|h| {
                    (
                        h.value,
                        piavm_egui_charts::parse_color(&h.color),
                        static_level_caption(&h.title),
                    )
                })
                .collect();
        }
        pane
    }

    fn line_names(&self) -> Vec<String> {
        self.line_names.clone()
    }

    fn line_count(&self) -> usize {
        self.line_names.len()
    }

    fn is_visible(&self) -> bool {
        self.visible
    }

    fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    fn alert_conditions(&self) -> Vec<String> {
        vec!["PiaVM alert".to_string()]
    }

    fn alert_condition(&self, condition: usize, bar: usize) -> Option<bool> {
        if condition != 0 || bar >= self.alerts_by_bar.len() {
            return None;
        }
        Some(self.alerts_by_bar[bar].is_some())
    }

    fn alert_message(&self, condition: usize, bar: usize) -> Option<&str> {
        if condition != 0 {
            return None;
        }
        self.alerts_by_bar.get(bar).and_then(Option::as_deref)
    }

    fn clone_box(&self) -> Box<dyn Indicator> {
        Box::new(self.clone())
    }
}

pub fn pia_result_to_study(
    result: &PiaScriptResult,
    bar_times: &[DateTime<Utc>],
    fallback: Color32,
) -> PiaResultStudy {
    let mut line_names = Vec::with_capacity(result.plots.len());
    let mut colors = Vec::with_capacity(result.plots.len());
    let mut series_by_time = Vec::with_capacity(result.plots.len());

    for (idx, plot) in result.plots.iter().enumerate() {
        let title = if plot.title.trim().is_empty() {
            format!("Plot {}", idx + 1)
        } else {
            plot.title.trim().to_string()
        };
        line_names.push(title);
        colors.push(parse_hex_color(&plot.color, fallback));
        let mut map = HashMap::with_capacity(plot.values.len());
        for (time, val) in bar_times.iter().zip(plot.values.iter()) {
            if let Some(v) = val.filter(|v| v.is_finite()) {
                map.insert(time.timestamp_millis(), v);
            }
        }
        series_by_time.push(map);
    }

    let mut alerts_by_time = HashMap::with_capacity(result.alerts.len());
    for alert in &result.alerts {
        if let Some(ts) = timestamp_to_utc(alert.timestamp) {
            alerts_by_time.insert(ts.timestamp_millis(), alert.message.clone());
        }
    }

    let name = if result.title.trim().is_empty() {
        "PiaVM Script".to_string()
    } else {
        result.title.trim().to_string()
    };

    PiaResultStudy {
        name,
        overlay: result.overlay,
        visible: true,
        line_names,
        colors,
        series_by_time,
        hlines: result.hlines.clone(),
        alerts_by_time,
        alerts_by_bar: Vec::new(),
        values: IndicatorValues::new(),
    }
}

pub fn render_piascript_panel(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut PiaScriptPanelState,
) -> Option<PiaScriptPanelAction> {
    let mut action = None;

    ui.columns(2, |cols| {
        // Left: Editor + Language Selector + Controls
        cols[0].vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("PIAVM STUDIO")
                        .size(11.0)
                        .strong()
                        .monospace()
                        .color(theme.accent()),
                );
                ui.label(
                    RichText::new("CAP:")
                        .size(10.0)
                        .monospace()
                        .color(theme.muted()),
                );
                ui.add_sized(
                    [72.0, 20.0],
                    TextEdit::singleline(&mut state.initial_capital_input)
                        .font(egui::TextStyle::Monospace),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("CLEAR")
                                    .size(10.0)
                                    .monospace()
                                    .color(theme.text_2()),
                            )
                            .fill(theme.bar())
                            .corner_radius(CornerRadius::same(6)),
                        )
                        .clicked()
                    {
                        action = Some(PiaScriptPanelAction::ClearOverlays);
                    }
                    let run_btn = egui::Button::new(
                        RichText::new(if state.running { "RUNNING…" } else { "RUN & PLOT" })
                            .size(10.0)
                            .strong()
                            .monospace()
                            .color(theme.on_accent()),
                    )
                    .fill(theme.accent())
                    .corner_radius(CornerRadius::same(6));
                    if ui.add_enabled(!state.running, run_btn).clicked() {
                        let cap = state
                            .initial_capital_input
                            .trim()
                            .parse::<f64>()
                            .ok()
                            .filter(|v| v.is_finite() && *v > 0.0)
                            .unwrap_or(10_000.0);
                        action = if state.language == PiaScriptLanguage::Wasm {
                            Some(PiaScriptPanelAction::RunWasmFile {
                                path: state.wasm_path.trim().to_string(),
                                initial_capital: cap,
                            })
                        } else {
                            Some(PiaScriptPanelAction::Run {
                                script: state.script.clone(),
                                language: state.language,
                                initial_capital: cap,
                            })
                        };
                    }
                });
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for lang in [
                    PiaScriptLanguage::Auto,
                    PiaScriptLanguage::Pia,
                    PiaScriptLanguage::Pine,
                    PiaScriptLanguage::Wasm,
                ] {
                    let selected = state.language == lang;
                    let btn = egui::Button::new(
                        RichText::new(lang.label())
                            .size(9.5)
                            .strong()
                            .monospace()
                            .color(if selected {
                                theme.on_accent()
                            } else {
                                theme.text_2()
                            }),
                    )
                    .fill(if selected { theme.accent() } else { theme.bar() })
                    .corner_radius(CornerRadius::same(4));
                    if ui.add(btn).clicked() {
                        state.language = lang;
                    }
                }
                ui.add_space(6.0);
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("EMA .pia")
                                .size(9.5)
                                .monospace()
                                .color(theme.text_2()),
                        )
                        .fill(theme.bar_2())
                        .corner_radius(CornerRadius::same(4)),
                    )
                    .clicked()
                {
                    state.language = PiaScriptLanguage::Pia;
                    state.script = PRESET_EMA_PIA.to_string();
                }
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("RSI .pine")
                                .size(9.5)
                                .monospace()
                                .color(theme.text_2()),
                        )
                        .fill(theme.bar_2())
                        .corner_radius(CornerRadius::same(4)),
                    )
                    .clicked()
                {
                    state.language = PiaScriptLanguage::Pine;
                    state.script = PRESET_RSI_PINE.to_string();
                }
            });

            ui.add_space(4.0);
            if state.language == PiaScriptLanguage::Wasm {
                ui.label(
                    RichText::new("Sandboxed ABI v1 guest plugin (.wasm, max 16 MiB)")
                        .size(10.0)
                        .monospace()
                        .color(theme.muted()),
                );
                ui.add_space(3.0);
                ui.add_sized(
                    [ui.available_width().max(220.0), 26.0],
                    TextEdit::singleline(&mut state.wasm_path)
                        .hint_text("C:\\path\\to\\guest_plugin.wasm")
                        .font(egui::TextStyle::Monospace),
                );
            } else {
                egui::ScrollArea::vertical()
                    .id_salt("alpha_piascript_editor_scroll")
                    .max_height(132.0)
                    .show(ui, |ui| {
                        ui.add_sized(
                            [ui.available_width().max(220.0), 126.0],
                            TextEdit::multiline(&mut state.script)
                                .font(egui::TextStyle::Monospace)
                                .desired_rows(6),
                        );
                    });
            }
        });

        // Right: Telemetry, Diagnostics, Backtest, Alerts & Trades
        cols[1].vertical(|ui| {
            ui.label(
                RichText::new("BACKTEST & SIGNALS")
                    .size(11.0)
                    .strong()
                    .monospace()
                    .color(theme.accent()),
            );
            ui.add_space(4.0);

            if let Some(res) = &state.last_result {
                if !res.success {
                    if !res.diagnostics.is_empty() {
                        for diag in &res.diagnostics {
                            let loc = diag
                                .span
                                .map(|s| format!(" @ {s}"))
                                .unwrap_or_default();
                            ui.label(
                                RichText::new(format!("[{}]{loc} {}", diag.code, diag.message))
                                    .size(10.0)
                                    .monospace()
                                    .color(theme.down()),
                            );
                            if let Some(hint) = &diag.hint {
                                ui.label(
                                    RichText::new(format!("  hint: {hint}"))
                                        .size(9.5)
                                        .monospace()
                                        .color(theme.muted()),
                                );
                            }
                        }
                    } else if let Some(err) = &res.error {
                        ui.label(
                            RichText::new(format!("Script error: {err}"))
                                .size(10.5)
                                .monospace()
                                .color(theme.down()),
                        );
                    }
                    return;
                }

                ui.label(
                    RichText::new(format!(
                        "{}  |  {}  |  {} instr  |  {}us  |  Plots: {}  Lines: {}  Boxes: {}  Labels: {}  Signals: {}  Alerts: {}",
                        res.language.label(),
                        if res.overlay { "overlay" } else { "pane" },
                        res.instructions,
                        res.compile_time_us.saturating_add(res.exec_time_us),
                        res.plots.len(),
                        res.lines.len(),
                        res.boxes.len(),
                        res.labels.len(),
                        res.signals.len(),
                        res.alerts.len()
                    ))
                    .size(9.5)
                    .monospace()
                    .color(theme.text_2()),
                );

                if let Some(bt) = &res.backtest {
                    ui.add_space(4.0);
                    Frame::NONE
                        .fill(theme.bar_2())
                        .stroke(Stroke::new(1.0, theme.line_2()))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(6))
                        .show(ui, |ui| {
                            let pnl_color = if bt.net_profit >= 0.0 {
                                theme.up()
                            } else {
                                theme.down()
                            };
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                ui.label(
                                    RichText::new(format!(
                                        "NET {:+.2} ({:+.2}%)",
                                        bt.net_profit, bt.net_profit_percent
                                    ))
                                    .size(10.5)
                                    .strong()
                                    .monospace()
                                    .color(pnl_color),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "WIN {:.1}% ({}W/{}L)",
                                        bt.win_rate, bt.win_trades, bt.loss_trades
                                    ))
                                    .size(10.0)
                                    .monospace()
                                    .color(theme.text()),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "DD -{:.2}%  PF {:.2}  SHARPE {:.2}",
                                        bt.max_drawdown_percent, bt.profit_factor, bt.sharpe_ratio
                                    ))
                                    .size(10.0)
                                    .monospace()
                                    .color(theme.muted()),
                                );
                            });
                        });

                    if !res.alerts.is_empty() {
                        ui.add_space(3.0);
                        ui.label(
                            RichText::new(
                                res.alerts
                                    .iter()
                                    .rev()
                                    .take(2)
                                    .map(|a| format!("ALERT: {}", a.message))
                                    .collect::<Vec<_>>()
                                    .join("  |  "),
                            )
                            .size(9.5)
                            .monospace()
                            .color(theme.accent()),
                        );
                    }

                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .id_salt("alpha_piascript_trades_scroll")
                        .max_height(82.0)
                        .show(ui, |ui| {
                            for tr in bt.trades.iter().rev().take(12) {
                                let color = if tr.pnl >= 0.0 {
                                    theme.up()
                                } else {
                                    theme.down()
                                };
                                ui.label(
                                    RichText::new(format!(
                                        "{} {:.2} -> {:.2}   {:+.2} ({:+.2}%)",
                                        tr.action,
                                        tr.entry_price,
                                        tr.exit_price,
                                        tr.pnl,
                                        tr.pnl_percent
                                    ))
                                    .size(10.0)
                                    .monospace()
                                    .color(color),
                                );
                            }
                        });
                }
            } else if let Some(err) = &state.overlay_error {
                ui.label(
                    RichText::new(err)
                        .size(10.5)
                        .monospace()
                        .color(theme.down()),
                );
            } else {
                ui.label(
                    RichText::new(
                        "Click RUN & PLOT to run PiaScript, Pine v5/v6, or a .wasm guest plugin on active chart bars.",
                    )
                    .size(10.5)
                    .monospace()
                    .color(theme.muted()),
                );
            }
        });
    });

    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use orca_core::piascript::PiaScriptEngine;

    #[test]
    fn bars_to_pia_candles_and_signal_markers_map_buy_and_sell_accurately() {
        let t0 = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let t1 = Utc.timestamp_opt(1_700_000_300, 0).unwrap();
        let bars = vec![
            Bar::new(t0, 100.0, 105.0, 99.0, 104.0, 25.0),
            Bar::new(t1, 104.0, 106.0, 101.0, 102.0, 15.0),
        ];
        let candles = bars_to_pia_candles(&bars);
        assert_eq!(candles.len(), 2);
        assert_eq!(candles[0].timestamp, 1_700_000_000);
        assert_eq!(candles[0].close, 104.0);
        assert_eq!(candles[0].volume, Some(25.0));

        let signals = vec![
            PiaSignal {
                index: 0,
                timestamp: 1_700_000_000,
                action: "BUY".to_string(),
                price: 104.0,
                comment: Some("Golden cross".to_string()),
                stop_loss: None,
                take_profit: None,
            },
            PiaSignal {
                index: 1,
                timestamp: 1_700_000_300,
                action: "SELL".to_string(),
                price: 102.0,
                comment: None,
                stop_loss: None,
                take_profit: None,
            },
        ];
        let theme = OrcaTheme::default();
        let markers = pia_signals_to_markers(&signals, &theme);
        assert_eq!(markers.len(), 2);
        assert_eq!(markers[0].shape, MarkerShape::ArrowUp);
        assert_eq!(markers[0].position, MarkerPos::BelowBar);
        assert_eq!(markers[0].color, theme.up());
        assert_eq!(markers[1].shape, MarkerShape::ArrowDown);
        assert_eq!(markers[1].position, MarkerPos::AboveBar);
        assert_eq!(markers[1].color, theme.down());
    }

    #[test]
    fn pia_plot_to_indicator_evaluates_aligned_values_and_handles_missing_timestamps() {
        let t0 = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let t1 = Utc.timestamp_opt(1_700_000_300, 0).unwrap();
        let t2 = Utc.timestamp_opt(1_700_000_600, 0).unwrap();
        let plot = PiaPlot {
            title: "EMA9".to_string(),
            color: "#ff9e32".to_string(),
            values: vec![None, Some(102.5)],
        };
        let mut ind = pia_plot_to_indicator(&plot, &[t0, t1], Color32::WHITE);
        assert_eq!(ind.name(), "EMA9");
        assert!(ind.is_overlay());
        assert_eq!(ind.colors()[0], Color32::from_rgb(0xff, 0x9e, 0x32));

        let bars = vec![
            Bar::new(t0, 100.0, 101.0, 99.0, 100.5, 1.0),
            Bar::new(t1, 100.5, 103.0, 100.0, 102.5, 1.0),
            Bar::new(t2, 102.5, 104.0, 102.0, 103.5, 1.0),
        ];
        ind.calculate(&bars);
        let values = ind.values();
        assert_eq!(values.value(0, 0), None);
        assert_eq!(values.value(0, 1), Some(102.5));
        assert_eq!(values.value(0, 2), None);
    }

    #[test]
    fn pia_result_to_study_supports_subpane_levels_and_multi_plots() {
        let prices = [
            100.0, 99.0, 98.0, 97.0, 99.0, 102.0, 106.0, 110.0, 108.0, 104.0, 100.0, 96.0, 95.0,
            98.0, 103.0, 109.0, 114.0, 118.0, 115.0, 110.0,
        ];
        let bars: Vec<Bar> = prices
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                let ts = Utc.timestamp_opt(1_700_000_000 + (i as i64) * 300, 0).unwrap();
                Bar::new(ts, p - 0.5, p + 1.5, p - 1.5, p, 100.0)
            })
            .collect();
        let times: Vec<DateTime<Utc>> = bars.iter().map(|b| b.time).collect();
        let candles = bars_to_pia_candles(&bars);
        let res = PiaScriptEngine::new(&candles).execute(PRESET_RSI_PINE, Some(10_000.0));
        assert!(res.success, "RSI Pine preset failed: {:?}", res.error);

        let mut study = pia_result_to_study(&res, &times, Color32::WHITE);
        study.calculate(&bars);
        assert!(!study.is_overlay());
        assert_eq!(study.line_count(), 1);
        let pane = study.pane();
        assert_eq!(pane.levels.len(), 2);
        assert!((pane.levels[0].0 - 35.0).abs() < 1e-9);
        assert_eq!(pane.levels[0].2, "Oversold");
        assert!((pane.levels[1].0 - 65.0).abs() < 1e-9);
        assert_eq!(pane.levels[1].2, "Overbought");
    }
}
