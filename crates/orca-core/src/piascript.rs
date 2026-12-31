//! PiaScript, Pine Script v5/v6 subset, and sandboxed WASM plugin execution backed by PiaVM.

use std::path::Path;

pub use piavm_abi::{
    BarColor, ChartBox, ChartDrawing, ChartLabel, ChartLine, ChartPoint, ExtendMode, LabelSize,
    LabelStyle, LineStyle,
};
use piavm_abi::{BacktestConfig, Bar, Diagnostic, ExecutionLimits, ExecutionResult, SignalAction};
use piavm_plugin::{PluginLimits, WasmPluginRuntime};
use serde::{Deserialize, Serialize};

const MAX_WASM_BYTES: u64 = 16 * 1024 * 1024;
const DEFAULT_INITIAL_CAPITAL: f64 = 10_000.0;
const DEFAULT_COMMISSION_BPS: f64 = 10.0;

fn default_overlay() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PiaScriptLanguage {
    #[default]
    Auto,
    Pia,
    Pine,
    Wasm,
}

impl PiaScriptLanguage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Pia => "Pia",
            Self::Pine => "Pine",
            Self::Wasm => "WASM",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PiaCandle {
    pub timestamp: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PiaPlot {
    pub title: String,
    pub color: String,
    pub values: Vec<Option<f64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PiaHLine {
    pub title: String,
    pub value: f64,
    pub color: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PiaAlert {
    pub index: usize,
    pub timestamp: i64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PiaSignal {
    pub index: usize,
    pub timestamp: i64,
    pub action: String,
    pub price: f64,
    pub comment: Option<String>,
    #[serde(default)]
    pub stop_loss: Option<f64>,
    #[serde(default)]
    pub take_profit: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PiaTrade {
    pub entry_time: i64,
    pub exit_time: i64,
    pub action: String,
    pub entry_price: f64,
    pub exit_price: f64,
    pub pnl: f64,
    pub pnl_percent: f64,
    #[serde(default)]
    pub exit_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PiaBacktestSummary {
    pub initial_capital: f64,
    pub final_equity: f64,
    pub net_profit: f64,
    pub net_profit_percent: f64,
    pub total_trades: usize,
    pub win_trades: usize,
    pub loss_trades: usize,
    pub win_rate: f64,
    pub profit_factor: f64,
    pub max_drawdown: f64,
    pub max_drawdown_percent: f64,
    #[serde(default)]
    pub sharpe_ratio: f64,
    #[serde(default)]
    pub sortino_ratio: f64,
    #[serde(default)]
    pub expectancy: f64,
    #[serde(default)]
    pub avg_win: f64,
    #[serde(default)]
    pub avg_loss: f64,
    #[serde(default)]
    pub max_consecutive_wins: usize,
    #[serde(default)]
    pub max_consecutive_losses: usize,
    #[serde(default)]
    pub commission_paid: f64,
    pub trades: Vec<PiaTrade>,
    pub equity_curve: Vec<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PiaScriptResult {
    pub success: bool,
    pub error: Option<String>,
    pub plots: Vec<PiaPlot>,
    pub signals: Vec<PiaSignal>,
    pub backtest: Option<PiaBacktestSummary>,
    #[serde(default)]
    pub title: String,
    #[serde(default = "default_overlay")]
    pub overlay: bool,
    #[serde(default)]
    pub language: PiaScriptLanguage,
    #[serde(default)]
    pub hlines: Vec<PiaHLine>,
    #[serde(default)]
    pub lines: Vec<ChartLine>,
    #[serde(default)]
    pub boxes: Vec<ChartBox>,
    #[serde(default)]
    pub labels: Vec<ChartLabel>,
    #[serde(default)]
    pub drawings: Vec<ChartDrawing>,
    #[serde(default)]
    pub bar_colors: Vec<BarColor>,
    #[serde(default)]
    pub alerts: Vec<PiaAlert>,
    #[serde(default)]
    pub diagnostics: Vec<Diagnostic>,
    #[serde(default)]
    pub instructions: u64,
    #[serde(default)]
    pub compile_time_us: u64,
    #[serde(default)]
    pub exec_time_us: u64,
    #[serde(skip)]
    pub raw: Option<ExecutionResult>,
}

impl PiaScriptResult {
    fn failed(language: PiaScriptLanguage, diagnostics: Vec<Diagnostic>, compile_time_us: u64) -> Self {
        let error = if diagnostics.is_empty() {
            Some("Script execution failed".to_string())
        } else {
            Some(
                diagnostics
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        };
        let raw = ExecutionResult::failed(diagnostics.clone(), compile_time_us);
        Self {
            success: false,
            error,
            plots: Vec::new(),
            signals: Vec::new(),
            backtest: None,
            title: String::new(),
            overlay: true,
            language,
            hlines: Vec::new(),
            lines: Vec::new(),
            boxes: Vec::new(),
            labels: Vec::new(),
            drawings: Vec::new(),
            bar_colors: Vec::new(),
            alerts: Vec::new(),
            diagnostics,
            instructions: 0,
            compile_time_us,
            exec_time_us: 0,
            raw: Some(raw),
        }
    }

    fn from_execution(language: PiaScriptLanguage, exec: ExecutionResult, compile_time_us: u64) -> Self {
        let error = if exec.success {
            None
        } else if exec.diagnostics.is_empty() {
            Some("Script execution failed".to_string())
        } else {
            Some(
                exec.diagnostics
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        };

        let plots = exec
            .plots
            .iter()
            .map(|p| PiaPlot {
                title: p.title.clone(),
                color: p.color.clone(),
                values: p.values.clone(),
            })
            .collect();

        let hlines = exec
            .hlines
            .iter()
            .map(|h| PiaHLine {
                title: h.title.clone(),
                value: h.value,
                color: h.color.clone(),
            })
            .collect();

        let alerts = exec
            .alerts
            .iter()
            .map(|a| PiaAlert {
                index: a.index,
                timestamp: a.timestamp,
                message: a.message.clone(),
            })
            .collect();

        let signals = exec
            .signals
            .iter()
            .map(|s| PiaSignal {
                index: s.index,
                timestamp: s.timestamp,
                action: s.action.to_string(),
                price: s.price,
                comment: s.comment.clone(),
                stop_loss: s.stop_loss,
                take_profit: s.take_profit,
            })
            .collect();

        let backtest = exec.backtest.as_ref().map(|bt| PiaBacktestSummary {
            initial_capital: bt.initial_capital,
            final_equity: bt.final_equity,
            net_profit: bt.net_profit,
            net_profit_percent: bt.net_profit_percent,
            total_trades: bt.total_trades,
            win_trades: bt.win_trades,
            loss_trades: bt.loss_trades,
            win_rate: bt.win_rate,
            profit_factor: bt.profit_factor,
            max_drawdown: bt.max_drawdown,
            max_drawdown_percent: bt.max_drawdown_percent,
            sharpe_ratio: bt.sharpe_ratio,
            sortino_ratio: bt.sortino_ratio,
            expectancy: bt.expectancy,
            avg_win: bt.avg_win,
            avg_loss: bt.avg_loss,
            max_consecutive_wins: bt.max_consecutive_wins,
            max_consecutive_losses: bt.max_consecutive_losses,
            commission_paid: bt.commission_paid,
            trades: bt
                .trades
                .iter()
                .map(|t| PiaTrade {
                    entry_time: t.entry_time,
                    exit_time: t.exit_time,
                    action: match t.side {
                        SignalAction::Buy => "BUY".to_string(),
                        SignalAction::Sell => "SELL".to_string(),
                        other => other.to_string(),
                    },
                    entry_price: t.entry_price,
                    exit_price: t.exit_price,
                    pnl: t.pnl,
                    pnl_percent: t.pnl_percent,
                    exit_reason: t.exit_reason.clone(),
                })
                .collect(),
            equity_curve: bt.equity_curve.clone(),
        });

        let instructions = exec.metrics.total_instructions;
        let exec_time_us = exec.metrics.exec_time_us;
        let effective_compile_us = if compile_time_us > 0 {
            compile_time_us
        } else {
            exec.metrics.compile_time_us
        };

        Self {
            success: exec.success,
            error,
            plots,
            signals,
            backtest,
            title: exec.title.clone(),
            overlay: exec.overlay,
            language,
            hlines,
            lines: exec.lines.clone(),
            boxes: exec.boxes.clone(),
            labels: exec.labels.clone(),
            drawings: exec.drawings.clone(),
            bar_colors: exec.bar_colors.clone(),
            alerts,
            diagnostics: exec.diagnostics.clone(),
            instructions,
            compile_time_us: effective_compile_us,
            exec_time_us,
            raw: Some(exec),
        }
    }
}

/// Routes scripts containing Pine Script v5/v6 markers to `Pine`, otherwise `Pia`.
pub fn detect_script_language(script: &str) -> PiaScriptLanguage {
    const PINE_HEADER_MARKERS: &[&str] = &["//@version=", "indicator(", "strategy("];
    if PINE_HEADER_MARKERS.iter().any(|m| script.contains(m)) {
        return PiaScriptLanguage::Pine;
    }
    let has_pia_line = script.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with('#') || trimmed.starts_with("fn ")
    });
    if has_pia_line
        || script.contains("elif ")
        || script.contains("draw.")
        || script.contains("orca.")
    {
        return PiaScriptLanguage::Pia;
    }
    const PINE_MARKERS: &[&str] = &[
        "strategy.entry",
        "strategy.exit",
        "strategy.close",
        "input.int",
        "input.float",
        "input.bool",
        "input.string",
        "ta.macd",
        "ta.bb",
        "ta.rsi",
        "ta.ema",
        "ta.sma",
        "ta.atr",
        "ta.crossover",
        "ta.crossunder",
        "hline(",
    ];
    if PINE_MARKERS.iter().any(|marker| script.contains(marker)) {
        PiaScriptLanguage::Pine
    } else {
        PiaScriptLanguage::Pia
    }
}

fn to_piavm_bars(candles: &[PiaCandle]) -> Vec<Bar> {
    candles
        .iter()
        .map(|c| Bar {
            timestamp: c.timestamp,
            open: c.open,
            high: c.high,
            low: c.low,
            close: c.close,
            volume: c.volume.unwrap_or(0.0),
        })
        .collect()
}

fn backtest_config(initial_capital: Option<f64>) -> BacktestConfig {
    let cap = initial_capital
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(DEFAULT_INITIAL_CAPITAL);
    BacktestConfig {
        initial_capital: cap,
        commission_bps: DEFAULT_COMMISSION_BPS,
        slippage_bps: 0.0,
        allow_short: true,
        fill_on_next_open: false,
    }
}

pub struct PiaScriptEngine<'a> {
    candles: &'a [PiaCandle],
}

impl<'a> PiaScriptEngine<'a> {
    pub fn new(candles: &'a [PiaCandle]) -> Self {
        Self { candles }
    }

    pub fn execute(&mut self, script: &str, initial_capital: Option<f64>) -> PiaScriptResult {
        self.execute_with_language(script, PiaScriptLanguage::Auto, initial_capital)
    }

    pub fn execute_with_language(
        &mut self,
        script: &str,
        language: PiaScriptLanguage,
        initial_capital: Option<f64>,
    ) -> PiaScriptResult {
        let resolved = match language {
            PiaScriptLanguage::Auto => detect_script_language(script),
            other => other,
        };

        if resolved == PiaScriptLanguage::Wasm {
            return self.execute_wasm_file(Path::new(script.trim()), initial_capital);
        }

        if self.candles.is_empty() {
            return PiaScriptResult::failed(
                resolved,
                vec![Diagnostic::error(
                    "E2000",
                    "No candle data available to execute script",
                    None,
                )],
                0,
            );
        }

        let compile_start = std::time::Instant::now();
        let compiled = match resolved {
            PiaScriptLanguage::Pine => piavm_pine::compile(script),
            PiaScriptLanguage::Pia | PiaScriptLanguage::Auto => piavm_dsl::compile(script),
            PiaScriptLanguage::Wasm => unreachable!("handled above"),
        };
        let compile_time_us = compile_start.elapsed().as_micros() as u64;

        let program = match compiled {
            Ok(prog) => prog,
            Err(diags) => return PiaScriptResult::failed(resolved, diags, compile_time_us),
        };

        let bars = to_piavm_bars(self.candles);
        let exec = piavm_vm::run_bars(
            &program,
            &bars,
            &ExecutionLimits::default(),
            &backtest_config(initial_capital),
        );
        PiaScriptResult::from_execution(resolved, exec, compile_time_us)
    }

    pub fn execute_wasm_bytes(
        &mut self,
        wasm_bytes: &[u8],
        initial_capital: Option<f64>,
    ) -> PiaScriptResult {
        if self.candles.is_empty() {
            return PiaScriptResult::failed(
                PiaScriptLanguage::Wasm,
                vec![Diagnostic::error(
                    "E2000",
                    "No candle data available to execute script",
                    None,
                )],
                0,
            );
        }

        if wasm_bytes.len() as u64 > MAX_WASM_BYTES {
            return PiaScriptResult::failed(
                PiaScriptLanguage::Wasm,
                vec![Diagnostic::error(
                    "E5001",
                    format!(
                        "WASM plugin exceeds max allowed size ({} bytes)",
                        MAX_WASM_BYTES
                    ),
                    None,
                )],
                0,
            );
        }

        let runtime = match WasmPluginRuntime::new() {
            Ok(rt) => rt,
            Err(diag) => return PiaScriptResult::failed(PiaScriptLanguage::Wasm, vec![diag], 0),
        };
        let bars = to_piavm_bars(self.candles);
        let exec = runtime.run_bars(
            wasm_bytes,
            &bars,
            &PluginLimits::default(),
            &backtest_config(initial_capital),
        );
        PiaScriptResult::from_execution(PiaScriptLanguage::Wasm, exec, 0)
    }

    pub fn execute_wasm_file(
        &mut self,
        path: &Path,
        initial_capital: Option<f64>,
    ) -> PiaScriptResult {
        let meta = match std::fs::metadata(path) {
            Ok(m) => m,
            Err(err) => {
                return PiaScriptResult::failed(
                    PiaScriptLanguage::Wasm,
                    vec![Diagnostic::error(
                        "E5001",
                        format!("Failed to stat WASM plugin '{}': {err}", path.display()),
                        None,
                    )],
                    0,
                );
            }
        };
        if !meta.is_file() {
            return PiaScriptResult::failed(
                PiaScriptLanguage::Wasm,
                vec![Diagnostic::error(
                    "E5001",
                    format!("WASM plugin path '{}' is not a file", path.display()),
                    None,
                )],
                0,
            );
        }
        if meta.len() > MAX_WASM_BYTES {
            return PiaScriptResult::failed(
                PiaScriptLanguage::Wasm,
                vec![Diagnostic::error(
                    "E5001",
                    format!(
                        "WASM plugin '{}' ({} bytes) exceeds 16 MiB cap",
                        path.display(),
                        meta.len()
                    ),
                    None,
                )],
                0,
            );
        }
        match std::fs::read(path) {
            Ok(bytes) => self.execute_wasm_bytes(&bytes, initial_capital),
            Err(err) => PiaScriptResult::failed(
                PiaScriptLanguage::Wasm,
                vec![Diagnostic::error(
                    "E5001",
                    format!("Failed to read WASM plugin '{}': {err}", path.display()),
                    None,
                )],
                0,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_wave_candles() -> Vec<PiaCandle> {
        let prices = [
            100.0, 99.0, 98.0, 97.0, 99.0, 102.0, 106.0, 110.0, 108.0, 104.0, 100.0, 96.0, 95.0,
            98.0, 103.0, 109.0, 114.0, 118.0, 115.0, 110.0, 104.0, 99.0, 97.0, 101.0, 107.0, 113.0,
            119.0, 124.0, 118.0, 108.0, 98.0, 94.0,
        ];
        prices
            .iter()
            .enumerate()
            .map(|(i, &p)| PiaCandle {
                timestamp: 1_700_000_000_000 + (i as i64) * 60_000,
                open: p - 0.5,
                high: p + 1.5,
                low: p - 1.5,
                close: p,
                volume: Some(1000.0),
            })
            .collect()
    }

    #[test]
    fn test_piascript_ema_cross_strategy() {
        let mut candles = Vec::new();
        for i in 0..30 {
            let price = 100.0 + (i as f64 * 0.5).sin() * 10.0;
            candles.push(PiaCandle {
                timestamp: 1_700_000_000 + (i * 60),
                open: price,
                high: price + 1.0,
                low: price - 1.0,
                close: price,
                volume: Some(100.0),
            });
        }

        let script = r##"
            # Header comment
            fast = ema(close, 5) // inline comment
            slow = ema(close, 10)
            plot(fast, color="#00bcd4", title="Fast EMA")
            plot(slow, color="#ff9800", title="Slow EMA")

            if crossover(fast, slow):
                buy(1)

            if crossunder(fast, slow):
                close()
        "##;

        let mut engine = PiaScriptEngine::new(&candles);
        let res = engine.execute(script, Some(10_000.0));

        assert!(res.success, "Execution failed: {:?}", res.error);
        assert_eq!(res.plots.len(), 2, "Expected 2 plots");
        assert_eq!(res.plots[0].title, "Fast EMA");
        assert_eq!(res.plots[0].color, "#00bcd4");
        assert_eq!(res.plots[1].color, "#ff9800");
        assert!(res.backtest.is_some(), "Expected backtest result");

        let bt = res.backtest.unwrap();
        assert_eq!(bt.initial_capital, 10_000.0);
        assert!(!bt.equity_curve.is_empty());
    }

    #[test]
    fn test_piascript_expert_advisor_brackets() {
        let mut candles = Vec::new();
        for i in 0..40 {
            let price = if i < 20 {
                100.0 + i as f64
            } else {
                120.0 - (i - 20) as f64 * 2.0
            };
            candles.push(PiaCandle {
                timestamp: 1_700_000_000 + (i * 900),
                open: price,
                high: price + 1.5,
                low: price - 1.5,
                close: price,
                volume: Some(100.0),
            });
        }

        let script = r##"
            my_atr = atr(14)
            upper = bb_upper(close, 20, 2.0)
            macd_line = macd(close, 12, 26)

            plot(my_atr, color="#2962ff", title="ATR")
            plot(upper, color="#e91e63", title="BB Upper")

            // Enter long with fixed stop loss and take profit brackets
            if crossover(close, 105):
                buy(1, sl=102.0, tp=115.0)
        "##;

        let mut engine = PiaScriptEngine::new(&candles);
        let res = engine.execute(script, Some(10_000.0));

        assert!(res.success, "EA Execution failed: {:?}", res.error);
        assert_eq!(res.plots.len(), 2);
        assert!(res.backtest.is_some());

        let bt = res.backtest.unwrap();
        assert!(!bt.trades.is_empty(), "Expected EA trades generated");
        let has_bracket_exit = bt.trades.iter().any(|t| {
            t.exit_reason == Some("Take Profit Hit".to_string())
                || t.exit_reason == Some("Stop Loss Hit".to_string())
        });
        assert!(
            has_bracket_exit,
            "Expected trade to be closed via TP or SL bracket"
        );
    }

    #[test]
    fn test_piascript_advanced_multi_indicator_ea() {
        let mut candles = Vec::new();
        for i in 0..60 {
            let price = 100.0 + (i as f64 * 0.8).sin() * 15.0 + i as f64 * 0.5;
            candles.push(PiaCandle {
                timestamp: 1_700_000_000 + (i * 900),
                open: price - 0.5,
                high: price + 2.0,
                low: price - 2.0,
                close: price,
                volume: Some(150.0),
            });
        }

        let script = r##"
            # Volatility Breakout & Trend Confirmation EA
            atr_val = atr(14)
            upper_band = bb_upper(close, 20, 2.0)
            lower_band = bb_lower(close, 20, 2.0)
            trend_filter = ema(close, 10)
            macd_val = macd(close, 12, 26)
            macd_sig = macd_signal(close, 12, 26, 9)

            plot(upper_band, color="#e91e63", title="BB Upper")
            plot(lower_band, color="#00bcd4", title="BB Lower")
            plot(trend_filter, color="#ffeb3b", title="EMA Trend")

            # Dynamic Volatility Long Entry with 2x ATR Stop Loss & 3x ATR Take Profit
            if crossover(close, upper_band) and close > trend_filter:
                buy(1, sl=close - 2.0 * atr_val, tp=close + 3.0 * atr_val)

            # Dynamic Volatility Short Entry
            if crossunder(close, lower_band) and close < trend_filter:
                sell(1, sl=close + 2.0 * atr_val, tp=close - 3.0 * atr_val)

            # Signal exit when momentum reverses
            if crossunder(macd_val, macd_sig):
                close()
        "##;

        let mut engine = PiaScriptEngine::new(&candles);
        let res = engine.execute(script, Some(25_000.0));

        assert!(res.success, "Advanced EA failed: {:?}", res.error);
        assert_eq!(res.plots.len(), 3);
        assert!(res.backtest.is_some());
        let bt = res.backtest.unwrap();
        assert_eq!(bt.initial_capital, 25_000.0);
    }

    #[test]
    fn computes_institutional_backtest_metrics_and_commissions() {
        let candles = sample_wave_candles();
        let script = r#"
fast = ema(close, 3)
slow = ema(close, 6)
if crossover(fast, slow):
    buy(1)
if crossunder(fast, slow):
    close()
"#;
        let mut engine = PiaScriptEngine::new(&candles);
        let res = engine.execute(script, Some(10_000.0));
        assert!(res.success);
        let bt = res.backtest.expect("backtest summary present");
        assert!(bt.total_trades >= 2);
        assert!(bt.commission_paid > 0.0);
        assert!(bt.sharpe_ratio.is_finite());
        assert!(bt.sortino_ratio.is_finite());
        assert!(bt.expectancy.is_finite());
        assert!(bt.avg_win >= 0.0);
        assert!(bt.avg_loss >= 0.0);
        assert!(bt.max_consecutive_wins >= 1 || bt.max_consecutive_losses >= 1);
    }

    #[test]
    fn handles_zero_and_single_trade_without_nan_ratios() {
        let candles = sample_wave_candles();
        let mut engine = PiaScriptEngine::new(&candles);
        let empty_res = engine.execute("fast = ema(close, 5)\nplot(fast)", Some(10_000.0));
        let empty_bt = empty_res.backtest.unwrap();
        assert_eq!(empty_bt.total_trades, 0);
        assert_eq!(empty_bt.sharpe_ratio, 0.0);
        assert_eq!(empty_bt.sortino_ratio, 0.0);
        assert_eq!(empty_bt.expectancy, 0.0);
        assert_eq!(empty_bt.commission_paid, 0.0);

        let mut engine_one = PiaScriptEngine::new(&candles[0..8]);
        let one_res = engine_one.execute(
            "if close < 98.0:\n    buy(1)\nif close > 108.0:\n    close()",
            Some(10_000.0),
        );
        let one_bt = one_res.backtest.unwrap();
        assert_eq!(one_bt.total_trades, 1);
        assert_eq!(one_bt.sharpe_ratio, 0.0);
        assert_eq!(one_bt.sortino_ratio, 0.0);

        let mut engine_wins = PiaScriptEngine::new(&candles[0..28]);
        let win_res = engine_wins.execute(
            "if close <= 97.0:\n    buy(1)\nif close >= 110.0:\n    close()",
            Some(10_000.0),
        );
        let win_bt = win_res.backtest.unwrap();
        assert!(win_bt.total_trades >= 2);
        assert_eq!(win_bt.loss_trades, 0);
        assert_eq!(win_bt.sortino_ratio, 99.99);

        // Full 32-bar wave buys on the final bar (94.0 <= 97.0); PiaVM honestly closes it at EOD.
        let mut engine_eod = PiaScriptEngine::new(&candles);
        let eod_res = engine_eod.execute(
            "if close <= 97.0:\n    buy(1)\nif close >= 110.0:\n    close()",
            Some(10_000.0),
        );
        let eod_bt = eod_res.backtest.unwrap();
        assert_eq!(
            eod_bt.trades.last().and_then(|t| t.exit_reason.as_deref()),
            Some("End of Data")
        );
    }

    #[test]
    fn executes_pine_v5_rsi_strategy_with_subpane_and_hlines() {
        let candles = sample_wave_candles();
        let pine = r#"//@version=5
strategy("RSI Mean Reversion", overlay=false)
len = input.int(7, "RSI Length")
oversold = input.float(35.0, "Oversold")
overbought = input.float(65.0, "Overbought")
r = ta.rsi(close, len)
plot(r, title="RSI", color=color.blue)
hline(oversold, title="Oversold", color=color.green)
hline(overbought, title="Overbought", color=color.red)
if ta.crossover(r, oversold)
    strategy.entry("Long", strategy.long, qty=2)
if ta.crossunder(r, overbought)
    strategy.close("Long")
"#;
        let mut engine = PiaScriptEngine::new(&candles);
        let res = engine.execute(pine, Some(10_000.0));
        assert!(res.success, "Pine execution failed: {:?}", res.error);
        assert_eq!(res.language, PiaScriptLanguage::Pine);
        assert!(!res.overlay);
        assert_eq!(res.title, "RSI Mean Reversion");
        assert_eq!(res.plots.len(), 1);
        assert_eq!(res.hlines.len(), 2);
        assert!((res.hlines[0].value - 35.0).abs() < 1e-9);
        assert!((res.hlines[1].value - 65.0).abs() < 1e-9);
        assert!(res.instructions > 0);
    }

    #[test]
    fn rejects_lookahead_with_e1001_diagnostic() {
        let candles = sample_wave_candles();
        let mut engine = PiaScriptEngine::new(&candles);
        let res = engine.execute("plot(close[-1], title=\"Leak\")", Some(10_000.0));
        assert!(!res.success);
        assert!(
            res.diagnostics.iter().any(|d| d.code == "E1001"),
            "Expected E1001 diagnostic, got {:?}",
            res.diagnostics
        );
    }

    #[test]
    fn executes_wasm_guest_plugin_in_sandbox() {
        fn push_u32_leb(out: &mut Vec<u8>, mut val: usize) {
            loop {
                let mut byte = (val & 0x7f) as u8;
                val >>= 7;
                if val != 0 {
                    byte |= 0x80;
                }
                out.push(byte);
                if val == 0 {
                    break;
                }
            }
        }
        fn section(id: u8, payload: &[u8]) -> Vec<u8> {
            let mut s = Vec::with_capacity(payload.len() + 6);
            s.push(id);
            push_u32_leb(&mut s, payload.len());
            s.extend_from_slice(payload);
            s
        }
        fn vec_items(items: &[Vec<u8>]) -> Vec<u8> {
            let mut out = Vec::new();
            push_u32_leb(&mut out, items.len());
            for item in items {
                out.extend_from_slice(item);
            }
            out
        }
        fn wasm_str(s: &str) -> Vec<u8> {
            let mut out = Vec::new();
            push_u32_leb(&mut out, s.len());
            out.extend_from_slice(s.as_bytes());
            out
        }
        fn encode_func_type(params: &[u8], results: &[u8]) -> Vec<u8> {
            let mut t = vec![0x60];
            push_u32_leb(&mut t, params.len());
            t.extend_from_slice(params);
            push_u32_leb(&mut t, results.len());
            t.extend_from_slice(results);
            t
        }
        fn encode_import(module: &str, name: &str, type_idx: u8) -> Vec<u8> {
            let mut out = wasm_str(module);
            out.extend(wasm_str(name));
            out.push(0x00); // func import
            out.push(type_idx);
            out
        }
        fn encode_export(name: &str, kind: u8, idx: u8) -> Vec<u8> {
            let mut out = wasm_str(name);
            out.push(kind);
            out.push(idx);
            out
        }
        fn encode_body(code: &[u8]) -> Vec<u8> {
            let mut body = vec![0x00]; // 0 locals
            body.extend_from_slice(code);
            let mut out = Vec::new();
            push_u32_leb(&mut out, body.len());
            out.extend_from_slice(&body);
            out
        }

        // Types:
        // 0: (i32,i32,i32) -> ()        set_meta
        // 1: (i32,i32,i32,i32) -> i32   register_plot
        // 2: (i32) -> f64               bar_close
        // 3: (i32,f64) -> ()            emit_plot
        // 4: () -> i32                  piavm_abi_version / piavm_init
        // 5: (i32) -> i32               piavm_on_bar
        let type_sec = section(
            1,
            &vec_items(&[
                encode_func_type(&[0x7f, 0x7f, 0x7f], &[]),
                encode_func_type(&[0x7f, 0x7f, 0x7f, 0x7f], &[0x7f]),
                encode_func_type(&[0x7f], &[0x7c]),
                encode_func_type(&[0x7f, 0x7c], &[]),
                encode_func_type(&[], &[0x7f]),
                encode_func_type(&[0x7f], &[0x7f]),
            ]),
        );

        // Imports 0..3
        let import_sec = section(
            2,
            &vec_items(&[
                encode_import("piavm", "set_meta", 0),
                encode_import("piavm", "register_plot", 1),
                encode_import("piavm", "bar_close", 2),
                encode_import("piavm", "emit_plot", 3),
            ]),
        );

        // Functions 4: abi_version (t4), 5: init (t4), 6: on_bar (t5)
        let func_sec = section(3, &[3, 4, 4, 5]);
        // Memory: 1 page min
        let mem_sec = section(5, &[1, 0x00, 1]);
        // Global 0: mut i32 init 0 (plot id)
        let global_sec = section(6, &[1, 0x7f, 0x01, 0x41, 0x00, 0x0b]);
        // Exports
        let export_sec = section(
            7,
            &vec_items(&[
                encode_export("memory", 0x02, 0),
                encode_export("piavm_abi_version", 0x00, 4),
                encode_export("piavm_init", 0x00, 5),
                encode_export("piavm_on_bar", 0x00, 6),
            ]),
        );

        // Code bodies
        let abi_body = encode_body(&[0x41, 0x01, 0x0b]); // i32.const 1; end
        let init_body = encode_body(&[
            // set_meta(0, 9, 1) -> "Wasm Demo", overlay=true
            0x41, 0x00, 0x41, 0x09, 0x41, 0x01, 0x10, 0x00,
            // global[0] = register_plot(16, 5, 32, 7) -> "Close", "#38bdf8"
            0x41, 0x10, 0x41, 0x05, 0x41, 0x20, 0x41, 0x07, 0x10, 0x01, 0x24, 0x00,
            // return 0
            0x41, 0x00, 0x0b,
        ]);
        let on_bar_body = encode_body(&[
            // emit_plot(global[0], bar_close(0))
            0x23, 0x00, 0x41, 0x00, 0x10, 0x02, 0x10, 0x03,
            // return 0
            0x41, 0x00, 0x0b,
        ]);
        let code_sec = section(10, &vec_items(&[abi_body, init_body, on_bar_body]));

        // Data segments at offsets 0, 16, 32
        let data_seg = |offset: u8, bytes: &[u8]| -> Vec<u8> {
            let mut seg = vec![0x00, 0x41, offset, 0x0b];
            push_u32_leb(&mut seg, bytes.len());
            seg.extend_from_slice(bytes);
            seg
        };
        let data_sec = section(
            11,
            &vec_items(&[
                data_seg(0, b"Wasm Demo"),
                data_seg(16, b"Close"),
                data_seg(32, b"#38bdf8"),
            ]),
        );

        let mut wasm = b"\0asm\x01\x00\x00\x00".to_vec();
        wasm.extend(type_sec);
        wasm.extend(import_sec);
        wasm.extend(func_sec);
        wasm.extend(mem_sec);
        wasm.extend(global_sec);
        wasm.extend(export_sec);
        wasm.extend(code_sec);
        wasm.extend(data_sec);

        let candles = sample_wave_candles();
        let mut engine = PiaScriptEngine::new(&candles);
        let res = engine.execute_wasm_bytes(&wasm, Some(10_000.0));
        assert!(res.success, "WASM execution failed: {:?}", res.error);
        assert_eq!(res.language, PiaScriptLanguage::Wasm);
        assert_eq!(res.title, "Wasm Demo");
        assert!(res.overlay);
        assert_eq!(res.plots.len(), 1);
        assert_eq!(res.plots[0].title, "Close");
        assert_eq!(res.plots[0].color, "#38bdf8");
        assert_eq!(res.plots[0].values[0], Some(candles[0].close));
        assert!(res.instructions > 0);
    }

    #[test]
    fn executes_pine_v5_smc_udt_arrays_and_drawings() {
        let candles = sample_wave_candles();
        let pine = r##"//@version=5
indicator("SMC Test", overlay=true)
type pivot
    float price
    int ts
var pivot p = pivot.new(na, time)
var array<box> obs = array.new<box>()
if bar_index == 5
    p.price := high
    p.ts := time
    line.new(chart.point.new(time[3], na, high[3]), chart.point.new(time, na, high), xloc=xloc.bar_time, color=color.green, style=line.style_dashed)
    obs.push(box.new(chart.point.new(time[3], na, high), chart.point.new(time, na, low), xloc=xloc.bar_time, bgcolor=color.new(#089981, 80), border_color=color(na)))
    label.new(chart.point.new(time, na, high), 'BOS', xloc=xloc.bar_time, color=color(na), textcolor=color.green, style=label.style_label_down, size=size.small)
plot(p.price, title="Pivot", color=color.blue)
"##;
        let mut engine = PiaScriptEngine::new(&candles);
        let res = engine.execute(pine, Some(10_000.0));
        assert!(res.success, "SMC pine failed: {:?}", res.error);
        assert_eq!(res.lines.len(), 1);
        assert_eq!(res.boxes.len(), 1);
        assert_eq!(res.labels.len(), 1);
        assert_eq!(res.labels[0].text, "BOS");
    }

    #[test]
    fn executes_orca_native_draw_tools_in_piascript() {
        let candles = sample_wave_candles();
        let script = r##"
# Native ORCA drawing test
if barstate.islast:
    draw.zone(pt(time[8], high[2]), pt(time, low[2]), fill=color.new("#3179f5", 76), extend=extend.right, text="OB")
    draw.fib(pt(time[10], low[4]), pt(time, high[1]), color=color.blue)
    draw.avwap(pt(time[8], close[8]), color=color.orange)
    draw.table(pt(time, high), "Key\tVal\nBias\tBull", text_color=color.white)
    orca.draw("parallel_channel", [pt(time[10], low[4]), pt(time[4], high[2]), pt(time[7], high[1])], color=color.green)
"##;
        assert_eq!(detect_script_language(script), PiaScriptLanguage::Pia);
        let mut engine = PiaScriptEngine::new(&candles);
        let res = engine.execute(script, Some(10_000.0));
        assert!(res.success, "native draw failed: {:?}", res.error);
        assert_eq!(res.drawings.len(), 5);
        assert_eq!(res.drawings[0].tool, "rect");
        assert_eq!(res.drawings[1].tool, "fibonacci_retracement");
        assert_eq!(res.drawings[2].tool, "anchored_vwap");
        assert_eq!(res.drawings[3].tool, "table");
        assert_eq!(res.drawings[4].tool, "parallel_channel");
    }
}
