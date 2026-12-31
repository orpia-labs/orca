//! `egui-charts` wrapper widget and PIA data adapter for ORCA Enterprise.

mod alpha;
mod candles;
pub mod datafeed;
#[allow(dead_code)] // Wired into AlphaWorkspaceState in Step 6.
pub mod footprint;
mod indicators;
pub mod orderflow;
#[allow(dead_code)] // Wired into AlphaWorkspaceState in Step 6.
pub mod replay;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(test)]
pub(crate) use self::candles::json_value_timestamp;
pub(crate) use self::candles::{
    parse_candle_row, sample_bars_for_symbol, THREE_MIN_SECS, TWO_HOUR_SECS,
};
pub use self::candles::{parse_timeframe, to_egui_charts_theme};
pub use self::indicators::apply_stored_indicators_to_chart;
#[cfg(test)]
pub use self::indicators::extract_stored_indicators;
#[cfg(test)]
use self::indicators::{build_ema_indicator, has_ema_period};
use self::indicators::{is_ema_period, stored_indicators};
use chrono::{DateTime, TimeDelta, Utc};

use egui_charts::{
    config::{ChartConfig, CrosshairMode, CrosshairStyle, DrawingToolType, NavigationButtons},
    data::Datafeed,
    drawings::Drawing,
    model::{Bar, BarClock, ChartType, LineStyle, Marker, PriceLine},
    scales::PriceScaleMode,
    studies::{CustomIndicator, Indicator, IndicatorFactory},
    ui::drawing_toolbar::{
        categories::cursors::CursorType, DrawingToolbarDomainState, MagnetType,
    },
    widget::{ChartEvent, ImageExportOptions, SeriesId, StudyEventKind},
    Chart, ChartBuilder,
};
#[cfg(test)]
use egui_charts::{model::Timeframe, studies::Volume};
use orca_core::{db::StoredIndicator, market_ipc::MarketTick};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use self::datafeed::OrcaDatafeed;
use crate::theme::OrcaTheme;

/// Group identifier assigned to overlays plotted by the ORCA Alpha AI technical agent.
pub const AI_DRAWING_GROUP: &str = "orca_ai";

/// Group identifier assigned to drawing primitives emitted by PiaVM scripts.
pub const PIAVM_DRAWING_GROUP: &str = "orca_piavm";

/// Summary of mutations observed while rendering the interactive chart for a single frame.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ChartMutationFlags {
    pub studies_changed: bool,
    pub drawings_changed: bool,
}

/// Serializable visual and study layout snapshot for a single Alpha chart pane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChartViewLayout {
    pub chart_type: String,
    pub alpha_preset: bool,
    pub dismissed_preset_studies: Vec<String>,
    pub studies: Vec<StoredIndicator>,
    pub pane_stretches: Vec<f32>,
    pub bar_spacing: Option<f32>,
    pub right_offset: Option<f32>,
    pub show_volume: Option<bool>,
    pub volume_height_fraction: Option<f32>,
    pub price_scale_mode: Option<String>,
}

impl Default for ChartViewLayout {
    fn default() -> Self {
        Self {
            chart_type: "Candles".to_string(),
            alpha_preset: true,
            dismissed_preset_studies: Vec::new(),
            studies: Vec::new(),
            pane_stretches: Vec::new(),
            bar_spacing: None,
            right_offset: None,
            show_volume: None,
            volume_height_fraction: None,
            price_scale_mode: None,
        }
    }
}

/// Resolves a canonical or aliased drawing tool name onto `egui_charts::config::DrawingToolType`.
pub fn resolve_drawing_tool(raw: &str) -> Option<DrawingToolType> {
    let key = raw.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    let tool = match key.as_str() {
        "horizontal_line" | "horizontalline" | "hline" => DrawingToolType::HorizontalLine,
        "horizontal_ray" | "horizontalray" | "hray" => DrawingToolType::HorizontalRay,
        "vertical_line" | "verticalline" | "vline" => DrawingToolType::VerticalLine,
        "cross_line" | "crossline" => DrawingToolType::CrossLine,
        "trend_line" | "trendline" | "trend" => DrawingToolType::TrendLine,
        "ray" => DrawingToolType::Ray,
        "info_line" | "infoline" | "info" => DrawingToolType::InfoLine,
        "extended_line" | "extendedline" | "extended" => DrawingToolType::ExtendedLine,
        "trend_angle" | "trendangle" | "angle" => DrawingToolType::TrendAngle,
        "parallel_channel" | "parallelchannel" | "channel" => DrawingToolType::ParallelChannel,
        "regression_trend" | "regressiontrend" | "regression" | "linear_regression" => {
            DrawingToolType::RegressionTrend
        }
        "flat_top_bottom" | "flattopbottom" | "flat_channel" => DrawingToolType::FlatTopBottom,
        "disjoint_channel" | "disjointchannel" => DrawingToolType::DisjointChannel,
        "pitchfork" | "andrews_pitchfork" | "andrews" => DrawingToolType::Pitchfork,
        "schiff_pitchfork" | "schiffpitchfork" | "schiff" => DrawingToolType::SchiffPitchfork,
        "modified_schiff_pitchfork" | "modifiedschiffpitchfork" | "modified_schiff" => {
            DrawingToolType::ModifiedSchiffPitchfork
        }
        "inside_pitchfork" | "insidepitchfork" => DrawingToolType::InsidePitchfork,
        "fibonacci_retracement" | "fibonacciretracement" | "fib_retracement" | "fib" => {
            DrawingToolType::FibonacciRetracement
        }
        "fibonacci_extension" | "fibonacciextension" | "fib_extension" | "fib_ext" => {
            DrawingToolType::FibonacciExtension
        }
        "fibonacci_channel" | "fibonaccichannel" | "fib_channel" => {
            DrawingToolType::FibonacciChannel
        }
        "fibonacci_time_zones" | "fibonaccitimezones" | "fib_time_zones" => {
            DrawingToolType::FibonacciTimeZones
        }
        "fibonacci_speed_fan" | "fibonaccispeedfan" | "fib_speed_fan" | "speed_fan" => {
            DrawingToolType::FibonacciSpeedFan
        }
        "trend_based_fib_time" | "trendbasedfibtime" | "fib_trend_time" => {
            DrawingToolType::TrendBasedFibTime
        }
        "fibonacci_circles" | "fibonaccicircles" | "fib_circles" => {
            DrawingToolType::FibonacciCircles
        }
        "fibonacci_spiral" | "fibonaccispiral" | "fib_spiral" | "spiral" => {
            DrawingToolType::FibonacciSpiral
        }
        "fibonacci_speed_resistance_arcs"
        | "fibonaccispeedresistancearcs"
        | "fib_arcs"
        | "arcs" => DrawingToolType::FibonacciSpeedResistanceArcs,
        "fibonacci_wedge" | "fibonacciwedge" | "fib_wedge" => DrawingToolType::FibonacciWedge,
        "pitchfan" | "pitch_fan" => DrawingToolType::Pitchfan,
        "gann_box" | "gannbox" => DrawingToolType::GannBox,
        "gann_square" | "gannsquare" => DrawingToolType::GannSquare,
        "gann_fixed" | "gannfixed" => DrawingToolType::GannFixed,
        "gann_fan" | "gannfan" | "gann" => DrawingToolType::GannFan,
        "xabcd_pattern" | "xabcdpattern" | "xabcd" => DrawingToolType::XABCDPattern,
        "cypher_pattern" | "cypherpattern" | "cypher" => DrawingToolType::CypherPattern,
        "head_and_shoulders" | "headandshoulders" | "h&s" => DrawingToolType::HeadAndShoulders,
        "abcd_pattern" | "abcdpattern" | "abcd" => DrawingToolType::ABCDPattern,
        "triangle_pattern" | "trianglepattern" => DrawingToolType::TrianglePattern,
        "three_drives_pattern" | "threedrivespattern" | "three_drives" => {
            DrawingToolType::ThreeDrivesPattern
        }
        "elliott_impulse" | "elliottimpulse" | "impulse_wave" => DrawingToolType::ElliottImpulse,
        "elliott_correction" | "elliottcorrection" | "abc" => DrawingToolType::ElliottCorrection,
        "elliott_triangle" | "elliotttriangle" => DrawingToolType::ElliottTriangle,
        "elliott_double_combo" | "elliottdoublecombo" | "wxy" => {
            DrawingToolType::ElliottDoubleCombo
        }
        "elliott_triple_combo" | "elliotttriplecombo" | "wxyxz" => {
            DrawingToolType::ElliottTripleCombo
        }
        "cyclic_lines" | "cycliclines" | "cyclic" => DrawingToolType::CyclicLines,
        "time_cycles" | "timecycles" => DrawingToolType::TimeCycles,
        "sine_line" | "sineline" | "sine" => DrawingToolType::SineLine,
        "long_pos" | "longpos" | "long_position" | "longposition" | "long" => {
            DrawingToolType::LongPos
        }
        "short_pos" | "shortpos" | "short_position" | "shortposition" | "short" => {
            DrawingToolType::ShortPos
        }
        "forecast" | "prediction" => DrawingToolType::Forecast,
        "bars_pattern" | "barspattern" => DrawingToolType::BarsPattern,
        "ghost_feed" | "ghostfeed" => DrawingToolType::GhostFeed,
        "projection_tool" | "projectiontool" | "projection" => DrawingToolType::ProjectionTool,
        "anchored_vwap" | "anchoredvwap" | "avwap" => DrawingToolType::AnchoredVWAP,
        "fixed_range_volume_profile" | "fixedrangevolumeprofile" | "fixed_range_vp" => {
            DrawingToolType::FixedRangeVolumeProfile
        }
        "anchored_volume_profile" | "anchoredvolumeprofile" | "anchored_vp" => {
            DrawingToolType::AnchoredVolumeProfile
        }
        "measure" | "ruler" => DrawingToolType::Measure,
        "price_range" | "pricerange" => DrawingToolType::PriceRange,
        "date_range" | "daterange" | "time_range" => DrawingToolType::DateRange,
        "date_and_price_range" | "dateandpricerange" => DrawingToolType::DateAndPriceRange,
        "brush" | "freehand" | "paintbrush" => DrawingToolType::Brush,
        "highlighter" | "highlight" => DrawingToolType::Highlighter,
        "arrow_marker" | "arrowmarker" => DrawingToolType::ArrowMarker,
        "arrow" => DrawingToolType::Arrow,
        "arrow_mark_up" | "arrowmarkup" | "arrow_up" => DrawingToolType::ArrowMarkUp,
        "arrow_mark_down" | "arrowmarkdown" | "arrow_down" => DrawingToolType::ArrowMarkDown,
        "arrow_mark_left" | "arrowmarkleft" | "arrow_left" => DrawingToolType::ArrowMarkLeft,
        "arrow_mark_right" | "arrowmarkright" | "arrow_right" => DrawingToolType::ArrowMarkRight,
        "rect" | "rectangle" | "zone" => DrawingToolType::Rect,
        "rotated_rect" | "rotatedrect" => DrawingToolType::RotatedRect,
        "path" | "multipath" => DrawingToolType::Path,
        "circle" => DrawingToolType::Circle,
        "ellipse" | "oval" => DrawingToolType::Ellipse,
        "polyline" | "poly_line" | "multiline" => DrawingToolType::Polyline,
        "triangle" => DrawingToolType::Triangle,
        "arc" => DrawingToolType::Arc,
        "sector" => DrawingToolType::Sector,
        "curve" | "bezier_quadro" => DrawingToolType::Curve,
        "double_curve" | "doublecurve" | "bezier_cubic" => DrawingToolType::DoubleCurve,
        "text_label" | "textlabel" | "text" | "label" => DrawingToolType::TextLabel,
        "anchored_text" | "anchoredtext" => DrawingToolType::AnchoredText,
        "note" | "text_note" | "textnote" => DrawingToolType::Note,
        "price_note" | "pricenote" => DrawingToolType::PriceNote,
        "anchored_note" | "anchorednote" | "pin" => DrawingToolType::AnchoredNote,
        "table" => DrawingToolType::Table,
        "callout" => DrawingToolType::Callout,
        "comment" => DrawingToolType::Comment,
        "price_label" | "pricelabel" => DrawingToolType::PriceLabel,
        "signpost" => DrawingToolType::Signpost,
        "flag_note" | "flagnote" | "flag" | "flagmark" => DrawingToolType::FlagNote,
        "font_icon" | "fonticon" | "icon" | "emoji" => DrawingToolType::FontIcon,
        "sticker" => DrawingToolType::Sticker,
        _ => return None,
    };
    Some(tool)
}

#[derive(Debug, Default, Clone)]
pub struct DrawingStyleSpec {
    pub color: Option<[u8; 4]>,
    pub fill_color: Option<[u8; 4]>,
    pub text_color: Option<[u8; 4]>,
    pub line_style: Option<LineStyle>,
    pub stroke_width: Option<f32>,
    pub font_size: Option<f32>,
    pub extend_left: Option<bool>,
    pub extend_right: Option<bool>,
    pub background: Option<bool>,
    pub border: Option<bool>,
    pub closed: Option<bool>,
    pub label: Option<String>,
    pub text: Option<String>,
    pub group: Option<String>,
}

/// Interactive candlestick chart widget wrapping [`egui_charts::Chart`] with
/// Bloomberg Black-Glass theme synchronization, PIA JSON candle ingestion, and
/// live [`MarketTick`] coalescing onto the forming bar.
pub struct OrcaChartPanel {
    chart: Chart,
    symbol: String,
    timeframe: String,
    theme: OrcaTheme,
    using_sample_data: bool,
    feed_paused: bool,
    loading_history: bool,
    monitor_readonly: bool,
    alpha_drawings_locked: bool,
    alpha_workspace: bool,
    alpha_preset: bool,
    alpha_studies: Vec<(SeriesId, String)>,
    dismissed_alpha_preset_studies: HashSet<String>,
    replay_restore_state: Option<(bool, bool)>,
    pending_time_scale: Option<(f32, f32)>,
    saved_alpha_pane_stretches: Option<Vec<f32>>,
    saved_alpha_time_scale: Option<(f32, f32)>,
    saved_alpha_show_volume: Option<bool>,
    saved_alpha_volume_height: Option<f32>,
}

impl OrcaChartPanel {
    fn build_chart(
        symbol: &str,
        timeframe: &str,
        theme: &OrcaTheme,
        feed: Option<Arc<dyn Datafeed>>,
    ) -> Chart {
        let chart_theme = to_egui_charts_theme(theme);
        let parsed_tf = parse_timeframe(timeframe);
        let mut config = ChartConfig::default();
        config.show_volume = true;
        config.show_ohlc_info = false;
        config.show_grid = true;
        config.show_right_axis = true;
        config.show_time_labels = true;
        config.show_watermark = false;
        config.show_countdown = true;
        let config = config.with_theme(&chart_theme);

        let mut builder = ChartBuilder::new()
            .with_symbol(symbol)
            .with_timeframe(parsed_tf)
            .with_theme(chart_theme)
            .with_chart_type(ChartType::Candles)
            .with_visible_candles(100)
            .with_config(config);

        if let Some(datafeed) = feed {
            builder = builder.with_feed(datafeed).with_initial_bars(300);
        }

        let mut chart = builder.build();
        chart.set_watermark(None);
        chart
    }

    fn apply_view_mode(&mut self, readonly: bool) {
        let cfg = self.chart.config_mut();
        cfg.show_watermark = false;
        cfg.show_quote_boxes = false;
        cfg.show_plus_button = false;
        if readonly {
            cfg.show_ohlc_info = false;
            cfg.show_scale_mode_buttons = false;
            cfg.navigation_buttons = NavigationButtons::Never;
            cfg.pane_buttons = NavigationButtons::Never;
            cfg.show_realtime_btn = false;
            cfg.show_symbol_labels = false;
            cfg.show_indicator_labels = false;
            cfg.show_indicator_last_val = false;
            cfg.show_symbol_last_val = true;
            cfg.show_countdown = true;
        } else {
            cfg.show_ohlc_info = true;
            cfg.show_scale_mode_buttons = true;
            cfg.navigation_buttons = NavigationButtons::OnHover;
            cfg.pane_buttons = NavigationButtons::OnHover;
            cfg.show_realtime_btn = true;
            cfg.show_indicator_labels = true;
            cfg.show_indicator_last_val = true;
        }
        self.chart.set_watermark(None);
        self.chart.set_settings_buttons_visible(!readonly);
    }

    /// Creates a new [`OrcaChartPanel`] styled to `theme` for `symbol` and `timeframe`.
    pub fn new(symbol: &str, timeframe: &str, theme: &OrcaTheme) -> Self {
        let chart = Self::build_chart(symbol, timeframe, theme, None);
        let mut panel = Self {
            chart,
            symbol: symbol.to_string(),
            timeframe: timeframe.to_string(),
            theme: theme.clone(),
            using_sample_data: false,
            feed_paused: false,
            loading_history: false,
            monitor_readonly: true,
            alpha_drawings_locked: false,
            alpha_workspace: false,
            alpha_preset: true,
            alpha_studies: Vec::new(),
            dismissed_alpha_preset_studies: HashSet::new(),
            replay_restore_state: None,
            pending_time_scale: None,
            saved_alpha_pane_stretches: None,
            saved_alpha_time_scale: None,
            saved_alpha_show_volume: None,
            saved_alpha_volume_height: None,
        };
        panel.apply_view_mode(true);
        panel
    }

    /// Creates a new [`OrcaChartPanel`] connected to an async [`OrcaDatafeed`].
    #[cfg_attr(not(test), allow(dead_code))] // Reserved for M2 Alpha/Detached chart workspaces; tested in unit suite.
    pub fn new_with_feed(
        symbol: &str,
        timeframe: &str,
        theme: &OrcaTheme,
        feed: Arc<OrcaDatafeed>,
    ) -> Self {
        let chart = Self::build_chart(symbol, timeframe, theme, Some(feed));
        let mut panel = Self {
            chart,
            symbol: symbol.to_string(),
            timeframe: timeframe.to_string(),
            theme: theme.clone(),
            using_sample_data: false,
            feed_paused: false,
            loading_history: false,
            monitor_readonly: true,
            alpha_drawings_locked: false,
            alpha_workspace: false,
            alpha_preset: true,
            alpha_studies: Vec::new(),
            dismissed_alpha_preset_studies: HashSet::new(),
            replay_restore_state: None,
            pending_time_scale: None,
            saved_alpha_pane_stretches: None,
            saved_alpha_time_scale: None,
            saved_alpha_show_volume: None,
            saved_alpha_volume_height: None,
        };
        panel.apply_view_mode(true);
        panel
    }

    /// Switches between read-only F1 Monitor view (clean plot, pan/zoom/crosshair only, locked drawings)
    /// and interactive F2 Alpha view.
    pub fn set_monitor_readonly(&mut self, readonly: bool) {
        let prev = self.monitor_readonly;
        self.monitor_readonly = readonly;
        self.apply_view_mode(readonly);
        if prev != readonly {
            if readonly {
                self.alpha_drawings_locked = self.chart.drawings().is_locked();
                let dm = self.chart.drawings_mut();
                dm.set_locked(true);
                dm.set_active_tool(None);
                dm.set_eraser_mode(false);
                dm.deselect();
            } else {
                let dm = self.chart.drawings_mut();
                dm.set_locked(self.alpha_drawings_locked);
            }
        } else if readonly {
            let dm = self.chart.drawings_mut();
            dm.set_locked(true);
            dm.set_active_tool(None);
            dm.set_eraser_mode(false);
            dm.deselect();
        }
    }

    pub fn set_alpha_workspace(&mut self, enabled: bool) {
        if self.alpha_workspace == enabled {
            return;
        }
        if !enabled {
            let stretches = self.pane_stretches();
            if !stretches.is_empty() {
                self.saved_alpha_pane_stretches = Some(stretches);
            }
            let (bs, ro) = self.chart.get_time_scale_state();
            if bs.is_finite() && bs > 0.0 && ro.is_finite() {
                self.saved_alpha_time_scale = Some((bs, ro));
            }
            self.saved_alpha_show_volume = Some(self.chart.config().show_volume);
            self.saved_alpha_volume_height = Some(self.chart.config().volume_height_fraction);
        }
        self.alpha_workspace = enabled;
        self.set_monitor_readonly(!enabled);
        self.apply_workspace_style();
        self.refresh_alpha_studies();
        if enabled {
            if let Some(stretches) = self.saved_alpha_pane_stretches.clone() {
                self.apply_pane_stretches(&stretches);
            }
            if let Some(sv) = self.saved_alpha_show_volume {
                self.chart.config_mut().show_volume = sv;
            }
            if let Some(vh) = self.saved_alpha_volume_height {
                self.chart.config_mut().volume_height_fraction = vh;
            }
            if let Some((bs, ro)) = self.saved_alpha_time_scale {
                if bs.is_finite() && bs > 0.0 && ro.is_finite() {
                    self.chart.apply_synced_time_scale(bs, ro);
                }
            } else if self.using_sample_data && self.pending_time_scale.is_none() {
                self.fit_sample_view();
            }
        }
    }

    fn apply_workspace_style(&mut self) {
        let mut theme = to_egui_charts_theme(&self.theme);
        if self.alpha_workspace {
            theme.chart.bg = self.theme.canvas();
            theme.chart.bg_axis = self.theme.canvas();
            theme.chart.grid_line = self.theme.line_2().gamma_multiply(0.65);
            theme.chart.grid_line_major = theme.chart.grid_line;
        }
        self.chart.set_theme_override(Some(theme));
        let mut options = self.chart.chart_options().clone();
        options.tooltip.on_long_press = self.alpha_workspace;
        options.time_scale.lock_visible_time_range_on_resize = self.alpha_workspace;
        self.chart.set_chart_options(options);
        let cfg = self.chart.config_mut();
        if self.alpha_workspace {
            cfg.background_color = self.theme.canvas();
            cfg.grid_color = self.theme.line_2().gamma_multiply(0.65);
            cfg.right_axis_width = 60.0;
            cfg.volume_height_fraction = self.saved_alpha_volume_height.unwrap_or(0.24);
            if let Some(sv) = self.saved_alpha_show_volume {
                cfg.show_volume = sv;
            }
            cfg.show_indicator_backdrop = false;
            cfg.show_symbol_labels = true;
            cfg.show_legend_volume = true;
            cfg.title_as_description = false;
            cfg.show_market_status = false;
            cfg.show_prev_close_line = false;
            cfg.show_symbol_prev_close = false;
            cfg.show_high_low = false;
            cfg.show_bid_ask = false;
            cfg.show_extended_session_price = false;
            cfg.show_currency = true;
            cfg.show_countdown = !self.using_sample_data;
        } else {
            cfg.background_color = self.theme.canvas();
            cfg.grid_color = self.theme.line_2();
            let defaults = ChartConfig::default();
            cfg.right_axis_width = defaults.right_axis_width;
            cfg.volume_height_fraction = defaults.volume_height_fraction;
            cfg.show_indicator_backdrop = defaults.show_indicator_backdrop;
            cfg.show_legend_volume = defaults.show_legend_volume;
            cfg.title_as_description = defaults.title_as_description;
            cfg.show_market_status = defaults.show_market_status;
            cfg.show_prev_close_line = defaults.show_prev_close_line;
            cfg.show_symbol_prev_close = defaults.show_symbol_prev_close;
            cfg.show_high_low = defaults.show_high_low;
            cfg.show_bid_ask = defaults.show_bid_ask;
            cfg.show_extended_session_price = defaults.show_extended_session_price;
            cfg.show_currency = defaults.show_currency;
        }
    }

    pub fn alpha_preset(&self) -> bool {
        self.alpha_preset
    }

    pub fn set_alpha_preset(&mut self, enabled: bool) {
        if enabled {
            self.dismissed_alpha_preset_studies.clear();
        }
        if self.alpha_preset != enabled {
            self.alpha_preset = enabled;
            self.refresh_alpha_studies();
        } else if enabled {
            self.refresh_alpha_studies();
        }
    }

    pub fn dismissed_alpha_preset_studies(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .dismissed_alpha_preset_studies
            .iter()
            .cloned()
            .collect();
        names.sort();
        names
    }

    pub fn set_dismissed_alpha_preset_studies(&mut self, names: impl IntoIterator<Item = String>) {
        self.dismissed_alpha_preset_studies = names.into_iter().collect();
        if self.alpha_workspace {
            self.refresh_alpha_studies();
        }
    }

    pub fn restore_alpha_preset_studies(&mut self) {
        self.dismissed_alpha_preset_studies.clear();
        self.alpha_preset = true;
        self.refresh_alpha_studies();
    }

    fn refresh_alpha_studies(&mut self) {
        for (id, _) in self.alpha_studies.drain(..) {
            self.chart.set_indicator_user_edit_enabled(id, true);
            self.chart.remove_series(id);
        }
        if !self.alpha_workspace || !self.alpha_preset {
            let _ = self.chart.drain_events();
            return;
        }
        for (study, caption) in alpha::studies(&self.theme).into_iter().zip([
            "20 Simple 2",
            "5–60 EMA",
            "24 70 Up / down",
            "14 SMA 14",
        ]) {
            let name = study.name().to_owned();
            if self.dismissed_alpha_preset_studies.contains(&name) {
                continue;
            }
            if self
                .chart
                .indicators()
                .any(|(_, current)| current.name() == name)
            {
                continue;
            }
            let is_overlay = study.is_overlay();
            let id = self.chart.add_indicator(study);
            self.chart.set_indicator_inputs(id, caption);
            self.chart.set_indicator_user_edit_enabled(id, true);
            self.alpha_studies.push((id, name));
            if !is_overlay {
                if let Some(pane) = self.chart.series_pane(id) {
                    self.chart.set_pane_height(pane, 138.0);
                }
            }
        }
        let _ = self.chart.drain_events();
    }

    fn is_user_study(&self, id: SeriesId, study: &dyn Indicator, exclude: &[SeriesId]) -> bool {
        !study.is_volume()
            && !self.alpha_studies.iter().any(|(sid, _)| *sid == id)
            && !exclude.contains(&id)
    }

    #[cfg(test)]
    pub fn user_studies(&self, exclude: &[SeriesId]) -> Vec<(SeriesId, String)> {
        self.chart
            .indicators()
            .filter(|(id, study)| self.is_user_study(*id, *study, exclude))
            .map(|(id, study)| (id, study.name().to_owned()))
            .collect()
    }

    /// Returns all non-volume, non-script studies currently attached to the chart as
    /// `(id, display_name, is_alpha_preset)` for display and direct removal in F2 UI.
    pub fn removable_studies(&self, exclude: &[SeriesId]) -> Vec<(SeriesId, String, bool)> {
        self.chart
            .indicators()
            .filter(|(id, study)| !study.is_volume() && !exclude.contains(id))
            .map(|(id, study)| {
                let is_preset = self.alpha_studies.iter().any(|(sid, _)| *sid == id);
                (id, study.name().to_owned(), is_preset)
            })
            .collect()
    }

    pub fn remove_all_studies(&mut self, exclude: &[SeriesId]) -> usize {
        let ids: Vec<SeriesId> = self
            .removable_studies(exclude)
            .into_iter()
            .map(|(id, _, _)| id)
            .collect();
        let mut count = 0;
        for id in ids {
            if self.remove_study(id) {
                count += 1;
            }
        }
        count
    }

    pub fn stored_user_indicators(&self, exclude: &[SeriesId]) -> Vec<StoredIndicator> {
        let studies = self
            .chart
            .indicators()
            .filter(|(id, study)| self.is_user_study(*id, *study, exclude));
        stored_indicators(studies, &self.symbol)
    }

    pub fn indicators_fingerprint(&self, exclude: &[SeriesId]) -> String {
        serde_json::to_string(&self.stored_user_indicators(exclude)).unwrap_or_default()
    }

    pub fn set_visible_time_range(&mut self, from: DateTime<Utc>, to: DateTime<Utc>) -> bool {
        self.pending_time_scale = None;
        self.saved_alpha_time_scale = None;
        self.chart
            .set_visible_time_range(egui_charts::widget::VisibleTimeRange::new(from, to))
    }

    pub fn reset_time_scale(&mut self) {
        self.pending_time_scale = None;
        self.saved_alpha_time_scale = None;
        self.chart.reset_chart_view();
        self.chart.enable_tracking_mode();
    }

    /// Sets a real pair/instrument badge texture in the chart legend (replacing the default initial disc).
    pub fn set_legend_logo(&mut self, texture: Option<&egui::TextureHandle>) {
        let badge = texture.map(|tex| {
            egui::ImageSource::Texture(egui::load::SizedTexture::new(tex.id(), tex.size_vec2()))
        });
        self.chart.set_legend_badge(badge);
    }

    pub fn price_scale_mode_name(mode: PriceScaleMode) -> &'static str {
        match mode {
            PriceScaleMode::Logarithmic => "Logarithmic",
            PriceScaleMode::Percentage => "Percentage",
            PriceScaleMode::IndexedTo100 => "IndexedTo100",
            PriceScaleMode::Normal => "Normal",
        }
    }

    pub fn parse_price_scale_mode(raw: &str) -> PriceScaleMode {
        match raw.trim().to_ascii_lowercase().as_str() {
            "logarithmic" | "log" => PriceScaleMode::Logarithmic,
            "percentage" | "percent" | "%" => PriceScaleMode::Percentage,
            "indexedto100" | "indexed_to_100" | "100" => PriceScaleMode::IndexedTo100,
            _ => PriceScaleMode::Normal,
        }
    }

    pub fn price_scale_mode(&self) -> PriceScaleMode {
        self.chart.series_settings().price_scale_mode
    }

    pub fn set_price_scale_mode(&mut self, mode: PriceScaleMode) {
        self.chart.config_mut().right_axis_scale_mode = mode;
        let mut settings = self.chart.series_settings();
        if settings.price_scale_mode != mode {
            settings.price_scale_mode = mode;
            self.chart.apply_series_settings(&settings);
        }
    }

    pub fn pane_stretches(&self) -> Vec<f32> {
        self.chart
            .panes()
            .into_iter()
            .filter_map(|pane| self.chart.pane_stretch_factor(pane))
            .filter(|v| v.is_finite() && *v > 0.0)
            .collect()
    }

    pub fn apply_pane_stretches(&mut self, stretches: &[f32]) {
        let panes = self.chart.panes();
        for (pane, stretch) in panes.into_iter().zip(stretches.iter().copied()) {
            if stretch.is_finite() && stretch > 0.05 {
                let _ = self.chart.set_pane_stretch_factor(pane, stretch);
            }
        }
    }

    pub fn capture_view_layout(&self, exclude: &[SeriesId]) -> ChartViewLayout {
        let (pane_stretches, time_scale, show_volume, volume_height_fraction) =
            if self.alpha_workspace {
                let (bs, ro) = self.chart.get_time_scale_state();
                let ts = (bs.is_finite() && bs > 0.0 && ro.is_finite()).then_some((bs, ro));
                (
                    self.pane_stretches(),
                    ts,
                    Some(self.chart.config().show_volume),
                    Some(self.chart.config().volume_height_fraction),
                )
            } else {
                (
                    self.saved_alpha_pane_stretches.clone().unwrap_or_default(),
                    self.saved_alpha_time_scale,
                    self.saved_alpha_show_volume,
                    self.saved_alpha_volume_height,
                )
            };
        let (bar_spacing, right_offset) = match time_scale {
            Some((bs, ro)) => (Some(bs), Some(ro)),
            None => (None, None),
        };
        ChartViewLayout {
            chart_type: Self::chart_type_name(self.chart_type()).to_string(),
            alpha_preset: self.alpha_preset,
            dismissed_preset_studies: self.dismissed_alpha_preset_studies(),
            studies: self.stored_user_indicators(exclude),
            pane_stretches,
            bar_spacing,
            right_offset,
            show_volume,
            volume_height_fraction,
            price_scale_mode: Some(
                Self::price_scale_mode_name(self.price_scale_mode()).to_string(),
            ),
        }
    }

    pub fn apply_view_layout(&mut self, layout: &ChartViewLayout, apply_studies: bool) {
        self.set_chart_type(Self::parse_chart_type(&layout.chart_type));
        self.alpha_preset = layout.alpha_preset;
        self.dismissed_alpha_preset_studies =
            layout.dismissed_preset_studies.iter().cloned().collect();
        if apply_studies {
            apply_stored_indicators_to_chart(
                &mut self.chart,
                &layout.studies,
                &self.theme,
                self.alpha_workspace,
            );
        }
        self.refresh_alpha_studies();
        self.saved_alpha_show_volume = layout.show_volume;
        self.saved_alpha_volume_height = layout
            .volume_height_fraction
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.05, 0.5));
        if self.alpha_workspace {
            if let Some(sv) = self.saved_alpha_show_volume {
                self.chart.config_mut().show_volume = sv;
            }
            if let Some(vh) = self.saved_alpha_volume_height {
                self.chart.config_mut().volume_height_fraction = vh;
            }
        }
        if let Some(mode_raw) = layout.price_scale_mode.as_deref() {
            self.set_price_scale_mode(Self::parse_price_scale_mode(mode_raw));
        }
        if !layout.pane_stretches.is_empty() {
            self.saved_alpha_pane_stretches = Some(layout.pane_stretches.clone());
            if self.alpha_workspace {
                self.apply_pane_stretches(&layout.pane_stretches);
            }
        }
        if let (Some(bs), Some(ro)) = (layout.bar_spacing, layout.right_offset) {
            if bs.is_finite() && bs > 0.0 && ro.is_finite() {
                self.pending_time_scale = Some((bs, ro));
                self.saved_alpha_time_scale = Some((bs, ro));
                self.chart.apply_synced_time_scale(bs, ro);
            }
        }
        let _ = self.chart.drain_events();
    }

    pub fn view_layout_fingerprint(&self, exclude: &[SeriesId]) -> String {
        let ind = self.indicators_fingerprint(exclude);
        let stretches: Vec<i64> = self
            .pane_stretches()
            .into_iter()
            .map(|v| (v * 100.0).round() as i64)
            .collect();
        let (bs, ro) = self.chart.get_time_scale_state();
        let bs_i = if bs.is_finite() {
            (bs * 100.0).round() as i64
        } else {
            0
        };
        let ro_i = if ro.is_finite() {
            (ro * 100.0).round() as i64
        } else {
            0
        };
        let vh_i = (self.chart.config().volume_height_fraction * 1000.0).round() as i64;
        format!(
            "{}|{}|{}|{:?}|{:?}|{}|{}|{}|{}|{}",
            ind,
            Self::chart_type_name(self.chart_type()),
            self.alpha_preset,
            self.dismissed_alpha_preset_studies(),
            stretches,
            bs_i,
            ro_i,
            self.chart.config().show_volume,
            vh_i,
            Self::price_scale_mode_name(self.price_scale_mode()),
        )
    }

    pub fn drawing_toolbar_domain_state(&self) -> DrawingToolbarDomainState {
        let dm = self.chart.drawings();
        let options = self.chart.chart_options();
        let magnet_type = if dm.options.strong_magnet {
            MagnetType::Strong
        } else {
            MagnetType::Weak
        };
        let current_cursor_type = match options.crosshair.style {
            CrosshairStyle::Full => CursorType::Cross,
            CrosshairStyle::Dot => CursorType::Dot,
            CrosshairStyle::Arrow | CrosshairStyle::Hidden => CursorType::Arrow,
            CrosshairStyle::Demonstration => CursorType::Demonstration,
            CrosshairStyle::Magic => CursorType::Magic,
            _ => CursorType::Cross,
        };
        DrawingToolbarDomainState {
            sel_tool: dm.active_tool(),
            sel_custom_tool: dm.active_custom_tool().map(str::to_owned),
            magnet_mode: dm.options.magnet_mode,
            magnet_type,
            snap_to_indicators: dm.options.snap_to_indicators,
            current_cursor_type,
            eraser_mode_enabled: dm.is_eraser_mode(),
            stay_in_drawing_mode: dm.stay_in_drawing_mode,
            drawing_color: dm
                .new_drawing(0, dm.active_tool().unwrap_or(DrawingToolType::TrendLine))
                .color,
        }
    }

    pub fn is_zoom_mode_active(&self) -> bool {
        self.chart.is_zoom_mode_active()
    }

    pub fn has_zoom_history(&self) -> bool {
        self.chart.state().has_zoom_history()
    }

    pub fn set_zoom_mode(&mut self, active: bool) {
        self.chart.set_zoom_mode(active);
    }

    pub fn zoom_back(&mut self) -> bool {
        self.chart.zoom_back()
    }

    pub fn drawing_magnet(&self) -> bool {
        self.chart.drawings().options.magnet_mode
    }

    pub fn set_magnet_options(&mut self, enabled: bool, strong: bool) {
        let close_only = self.crosshair_close_snap();
        let dm = self.chart.drawings_mut();
        dm.options.magnet_mode = enabled;
        dm.options.strong_magnet = strong;
        dm.update_snap_options();
        self.set_crosshair_snapping(close_only);
    }

    pub fn set_snap_to_indicators(&mut self, enabled: bool) {
        self.chart.drawings_mut().options.snap_to_indicators = enabled;
    }

    pub fn is_drawings_locked(&self) -> bool {
        self.chart.drawings().is_locked()
    }

    pub fn set_drawings_locked(&mut self, locked: bool) {
        self.chart.drawings_mut().set_locked(locked);
        if !self.monitor_readonly {
            self.alpha_drawings_locked = locked;
        }
    }

    pub fn is_drawings_hidden(&self) -> bool {
        self.chart.drawings().is_hidden()
    }

    pub fn set_drawings_hidden(&mut self, hidden: bool) {
        self.chart.drawings_mut().set_hidden(hidden);
    }

    pub fn is_indicators_hidden(&self) -> bool {
        self.chart.indicators_hidden() || self.chart.editable_indicators_hidden()
    }

    pub fn set_toolbar_indicators_hidden(&mut self, hidden: bool) {
        self.chart.set_editable_indicators_hidden(hidden);
        if !hidden {
            self.chart.set_indicators_hidden(false);
        }
    }

    pub fn values_tooltip_enabled(&self) -> bool {
        self.chart.chart_options().tooltip.enabled
    }

    pub fn set_tooltip_enabled(&mut self, enabled: bool) {
        self.chart.set_tooltip_enabled(enabled);
    }

    pub fn crosshair_close_snap(&self) -> bool {
        self.chart.chart_options().crosshair.mode == CrosshairMode::MagnetClose
    }

    pub fn set_crosshair_snapping(&mut self, close_only: bool) {
        self.chart.set_crosshair_mode(if close_only {
            CrosshairMode::MagnetClose
        } else if self.chart.drawings().options.magnet_mode {
            CrosshairMode::Magnet
        } else {
            CrosshairMode::Normal
        });
    }

    pub fn set_cursor_type(&mut self, cursor: CursorType) {
        self.chart.set_crosshair_style(match cursor {
            CursorType::Cross => CrosshairStyle::Full,
            CursorType::Dot => CrosshairStyle::Dot,
            CursorType::Arrow | CursorType::Eraser => CrosshairStyle::Arrow,
            CursorType::Demonstration => CrosshairStyle::Demonstration,
            CursorType::Magic => CrosshairStyle::Magic,
        });
        let dm = self.chart.drawings_mut();
        dm.set_active_tool(None);
        dm.set_eraser_mode(cursor == CursorType::Eraser);
        self.chart.set_zoom_mode(false);
    }

    pub fn set_eraser_mode(&mut self, enabled: bool) {
        self.chart.drawings_mut().set_eraser_mode(enabled);
    }

    pub fn set_stay_in_drawing_mode(&mut self, enabled: bool) {
        self.chart.drawings_mut().stay_in_drawing_mode = enabled;
    }

    pub fn set_default_drawing_color(&mut self, rgba: [u8; 4]) {
        self.chart.drawings_mut().options.default_color = Some(rgba);
    }

    pub fn has_locked_user_drawings(&self) -> bool {
        let dm = self.chart.drawings();
        dm.drawings
            .iter()
            .any(|d| d.user_edit_enabled && (d.locked || dm.is_locked()))
    }

    pub fn clear_all_drawings_with_locked(&mut self, include_locked: bool) {
        self.chart
            .drawings_mut()
            .clear_all_with_locked(include_locked);
    }

    pub fn delete_selected_drawings(&mut self) {
        self.chart.delete_selected_drawings();
    }

    pub fn undo(&mut self) -> bool {
        self.chart.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.chart.redo()
    }

    /// Attaches an async [`OrcaDatafeed`] to this chart panel for live/paginated history.
    pub fn attach_feed(&mut self, feed: Arc<OrcaDatafeed>) {
        self.chart.set_feed(feed);
        self.chart.set_feed_paused(false);
        self.feed_paused = false;
        self.using_sample_data = false;
    }

    /// Resumes an attached [`OrcaDatafeed`] after offline sample preview and clears sample mode.
    pub fn resume_feed(&mut self) {
        if self.has_feed() {
            self.chart.set_feed_paused(false);
            self.feed_paused = false;
            self.using_sample_data = false;
        }
    }

    /// Returns `true` when this chart panel is backed by a [`Datafeed`].
    pub fn has_feed(&self) -> bool {
        self.chart.feed().is_some()
    }

    /// Sets an explicit host-managed history loading state for overlay rendering.
    pub fn set_loading(&mut self, loading: bool) {
        self.loading_history = loading;
    }

    /// Returns `true` while history is actively loading from the host or attached feed.
    pub fn is_loading(&self) -> bool {
        self.loading_history
            || self
                .chart
                .feed_state(SeriesId::MAIN)
                .is_some_and(|state| state.loading_history)
    }

    /// Returns `true` when an attached feed is paused (for example during offline sample preview).
    #[cfg_attr(not(test), allow(dead_code))] // Inspected by unit tests and M2 feed status overlays.
    pub fn is_feed_paused(&self) -> bool {
        self.feed_paused
    }

    /// Attaches the default F1 Monitor studies: Volume histogram, EMA(20) amber, and EMA(50) cyan.
    #[cfg(test)]
    pub fn enable_default_monitor_studies(&mut self) {
        self.chart.config_mut().show_volume = true;
        let factory = IndicatorFactory::new();

        if !self.chart.indicators().any(|(_, s)| s.is_volume()) {
            let chart_theme = to_egui_charts_theme(&self.theme);
            let mut volume = factory
                .create("Volume")
                .unwrap_or_else(|| Box::new(Volume::default()));
            volume.set_colors(vec![
                chart_theme.chart.volume_up(),
                chart_theme.chart.volume_down(),
            ]);
            self.chart.add_indicator(volume);
        }

        if !has_ema_period(&self.chart, 20) {
            let ema20 = build_ema_indicator(&factory, 20, self.theme.accent());
            self.chart.add_indicator(ema20);
        }

        if !has_ema_period(&self.chart, 50) {
            let ema50 = build_ema_indicator(&factory, 50, self.theme.s1());
            self.chart.add_indicator(ema50);
        }
    }

    /// Synchronizes non-volume studies from F2's persisted `indicators` rows for the active symbol.
    pub fn sync_indicators_from_stored(&mut self, stored: &[StoredIndicator]) {
        apply_stored_indicators_to_chart(
            &mut self.chart,
            stored,
            &self.theme,
            self.alpha_workspace,
        );
        self.refresh_alpha_studies();
    }

    /// Returns active non-volume studies as `(label, color)` badges for the panel header.
    pub fn non_volume_study_badges(&self) -> Vec<(String, egui::Color32)> {
        self.chart
            .indicators()
            .filter(|(_, s)| !s.is_volume())
            .map(|(_, s)| {
                let lbl = s
                    .line_names()
                    .first()
                    .cloned()
                    .unwrap_or_else(|| s.name().to_string());
                let col = s
                    .colors()
                    .first()
                    .copied()
                    .unwrap_or_else(|| self.theme.accent());
                (lbl, col)
            })
            .collect()
    }

    /// Updates the displayed symbol and timeframe metadata.
    pub fn set_symbol_and_timeframe(&mut self, symbol: &str, timeframe: &str) {
        let changed = !self.symbol.eq_ignore_ascii_case(symbol) || self.timeframe != timeframe;
        if self.symbol != symbol {
            self.symbol = symbol.to_string();
            self.chart.set_symbol(symbol);
        }
        if self.timeframe != timeframe {
            self.timeframe = timeframe.to_string();
            self.chart.set_timeframe(parse_timeframe(timeframe));
        }
        if self.has_feed() && !self.feed_paused {
            self.using_sample_data = false;
        }
        if changed && !self.using_sample_data && !self.feed_paused {
            self.loading_history = true;
        }
    }

    /// Replaces the chart's bars from pre-parsed [`Bar`] rows (used when cloning active bars
    /// into a freshly detached chart window).
    pub fn set_bars_direct(&mut self, bars: &[Bar], is_sample: bool) {
        self.using_sample_data = is_sample;
        self.loading_history = false;
        self.chart.set_data(SeriesId::MAIN, bars.to_vec());
        self.chart.enable_tracking_mode();
    }

    /// Converts PIA / TradingView candle JSON rows to sorted [`Bar`]s, ignoring non-finite
    /// or incomplete rows, and replaces the chart's main series.
    pub fn set_bars(&mut self, bars: &[Value]) {
        let mut parsed: Vec<Bar> = bars.iter().filter_map(parse_candle_row).collect();
        parsed.sort_by_key(|bar| bar.time);
        self.using_sample_data = false;
        self.loading_history = false;
        if self.has_feed() {
            self.chart.set_feed_paused(false);
            self.feed_paused = false;
        }
        self.chart.set_data(SeriesId::MAIN, parsed);
        self.chart.enable_tracking_mode();
        if let Some((bs, ro)) = self.pending_time_scale.take() {
            if bs.is_finite() && bs > 0.0 && ro.is_finite() {
                self.chart.apply_synced_time_scale(bs, ro);
            }
        }
    }

    /// Loads deterministic offline sample bars for quick smoke rendering when signed out or offline.
    pub fn load_sample_bars(&mut self) {
        if self.has_feed() {
            self.chart.set_feed_paused(true);
            self.feed_paused = true;
        }
        let parsed = sample_bars_for_symbol(&self.symbol, &self.timeframe, 120);
        self.using_sample_data = true;
        self.loading_history = false;
        self.chart.set_data(SeriesId::MAIN, parsed);
        self.chart.enable_tracking_mode();
        if self.alpha_workspace
            && self.pending_time_scale.is_none()
            && self.saved_alpha_time_scale.is_none()
        {
            self.fit_sample_view();
        }
    }

    fn fit_sample_view(&mut self) {
        let bars = self.bars();
        if let (Some(first), Some(last)) = (bars.get(bars.len().saturating_sub(78)), bars.last()) {
            self.chart
                .set_visible_time_range(egui_charts::widget::VisibleTimeRange::new(
                    first.time, last.time,
                ));
        }
    }

    /// Merges a live [`MarketTick`] into the latest forming bar if it falls in the active
    /// bucket, or opens a new candle bucket when time advances past the active bar.
    pub fn apply_tick(&mut self, tick: &MarketTick) {
        let tick_sym = tick.s.trim();
        if tick_sym.is_empty() || !tick_sym.eq_ignore_ascii_case(&self.symbol) {
            return;
        }
        if !tick.p.is_finite() || tick.p <= 0.0 || tick.t <= 0 {
            return;
        }
        let tick_ms = if tick.t < 100_000_000_000 {
            tick.t.saturating_mul(1000)
        } else {
            tick.t
        };
        let Some(tick_time) = DateTime::from_timestamp_millis(tick_ms) else {
            return;
        };
        let tick_vol = if tick.v.is_finite() && tick.v > 0.0 {
            tick.v
        } else {
            0.0
        };

        let tf = parse_timeframe(&self.timeframe);
        let clock = BarClock::new(tf);
        let tick_bucket = clock.bar_open(tick_time);

        let updated = match self.chart.bars(SeriesId::MAIN).last() {
            Some(last) => {
                let last_bucket = clock.bar_open(last.time);
                let tf_dur = tf.duration();
                let in_last_bucket = if last_bucket == last.time {
                    tick_bucket == last_bucket
                } else if tf_dur > TimeDelta::zero() {
                    tick_time >= last.time && tick_time < last.time + tf_dur
                } else {
                    tick_bucket == last_bucket
                };

                if in_last_bucket {
                    Bar::new(
                        last.time,
                        last.open,
                        last.high.max(tick.p),
                        last.low.min(tick.p),
                        tick.p,
                        last.volume + tick_vol,
                    )
                } else if tick_time > last.time && tick_bucket > last_bucket {
                    Bar::new(tick_bucket, tick.p, tick.p, tick.p, tick.p, tick_vol)
                } else {
                    // Ignore delayed ticks predating the current tail bar so history stays intact.
                    return;
                }
            }
            None => Bar::new(tick_bucket, tick.p, tick.p, tick.p, tick.p, tick_vol),
        };

        self.chart.update(SeriesId::MAIN, updated);
    }

    /// Applies ORCA's Bloomberg Black-Glass palette onto this chart instance without mutating
    /// global `egui` context styles or fonts.
    pub fn set_theme(&mut self, theme: &OrcaTheme) {
        self.theme = theme.clone();
        let chart_theme = to_egui_charts_theme(theme);
        let volume_colors = [
            chart_theme.chart.volume_up(),
            chart_theme.chart.volume_down(),
        ];
        let prev_stretches = self.pane_stretches();
        if self.alpha_workspace {
            self.saved_alpha_show_volume = Some(self.chart.config().show_volume);
            self.saved_alpha_volume_height = Some(self.chart.config().volume_height_fraction);
        }
        self.apply_workspace_style();
        self.refresh_alpha_studies();
        self.apply_pane_stretches(&prev_stretches);

        let ema20_id = self
            .chart
            .indicators()
            .find(|(_, s)| is_ema_period(*s, 20))
            .map(|(id, _)| id);
        if let Some(id) = ema20_id {
            if let Some(ema20) = self.chart.indicator_mut(id) {
                if ema20.colors().first() != Some(&theme.accent()) {
                    ema20.set_colors(vec![theme.accent()]);
                }
            }
        }

        let ema50_id = self
            .chart
            .indicators()
            .find(|(_, s)| is_ema_period(*s, 50))
            .map(|(id, _)| id);
        if let Some(id) = ema50_id {
            if let Some(ema50) = self.chart.indicator_mut(id) {
                if ema50.colors().first() != Some(&theme.s1()) {
                    ema50.set_colors(vec![theme.s1()]);
                }
            }
        }

        let vol_id = self
            .chart
            .indicators()
            .find(|(_, s)| s.is_volume())
            .map(|(id, _)| id);
        if let Some(id) = vol_id {
            if let Some(vol) = self.chart.indicator_mut(id) {
                let mut updated = vol.colors();
                if updated.len() >= 2
                    && (updated[0] != volume_colors[0] || updated[1] != volume_colors[1])
                {
                    updated[0] = volume_colors[0];
                    updated[1] = volume_colors[1];
                    vol.set_colors(updated);
                }
            }
        }
    }

    /// Renders the interactive `egui-charts` widget in `ui` and drains pending chart events.
    pub fn show(&mut self, ui: &mut egui::Ui) -> ChartMutationFlags {
        let mut flags = ChartMutationFlags::default();
        if self.monitor_readonly {
            let dm = self.chart.drawings_mut();
            dm.set_locked(true);
            dm.set_active_tool(None);
            dm.set_eraser_mode(false);
            dm.deselect();
        }
        let size = egui::vec2(
            ui.available_width().max(1.0),
            ui.available_height().max(1.0),
        );
        let chart_resp = ui.allocate_ui(size, |ui| {
            self.chart.show(ui);
        });
        if !self.bars().is_empty() {
            self.loading_history = false;
        } else if !self.using_sample_data && !self.feed_paused && self.is_loading() {
            let rect = chart_resp.response.rect;
            let veil_w = (rect.width() - 24.0).clamp(180.0, 420.0);
            let veil_h = 84.0_f32.min((rect.height() - 16.0).max(40.0));
            let veil_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(veil_w, veil_h));
            ui.painter()
                .rect_filled(veil_rect, egui::CornerRadius::same(6), self.theme.canvas());
            let mut overlay = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("orca_chart_loading", &self.symbol, &self.timeframe))
                    .max_rect(veil_rect)
                    .layout(egui::Layout::centered_and_justified(
                        egui::Direction::TopDown,
                    )),
            );
            overlay.vertical_centered(|ui| {
                ui.add_space(14.0);
                ui.add(egui::Spinner::new().size(18.0).color(self.theme.accent()));
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(format!("Loading {} ({})…", self.symbol, self.timeframe))
                        .size(11.5)
                        .monospace()
                        .color(self.theme.text()),
                );
            });
            ui.ctx().request_repaint();
        }
        crate::shell::consume_scroll_if_hovered(ui, chart_resp.response.rect);
        let events: Vec<_> = self.chart.drain_events().collect();
        for event in events {
            match event {
                ChartEvent::Study { id, kind } => {
                    let is_volume_auto_add = kind == StudyEventKind::Added
                        && self
                            .chart
                            .indicators()
                            .any(|(sid, study)| sid == id && study.is_volume());
                    if !is_volume_auto_add {
                        flags.studies_changed = true;
                    }
                    if let Some(pos) = self.alpha_studies.iter().position(|(sid, _)| *sid == id) {
                        match kind {
                            StudyEventKind::Removed => {
                                let (_, name) = self.alpha_studies.remove(pos);
                                self.dismissed_alpha_preset_studies.insert(name);
                            }
                            StudyEventKind::Hidden
                            | StudyEventKind::Shown
                            | StudyEventKind::InputsChanged => {
                                let (_, name) = self.alpha_studies.remove(pos);
                                self.dismissed_alpha_preset_studies.insert(name);
                            }
                            _ => {}
                        }
                    }
                }
                ChartEvent::Drawing { .. } => {
                    flags.drawings_changed = true;
                }
                _ => {}
            }
        }
        if self.monitor_readonly {
            let _ = self.chart.take_right_click();
        }
        flags
    }

    /// Clears all loaded bars without populating offline sample sine waves.
    pub fn clear_bars(&mut self) {
        self.using_sample_data = false;
        self.chart.set_data(SeriesId::MAIN, Vec::new());
    }

    /// Exports up to the latest 300 bars as JSON rows suitable for SQLite caching.
    pub fn bars_as_json(&self) -> Vec<Value> {
        let bars = self.bars();
        let start = bars.len().saturating_sub(300);
        bars[start..]
            .iter()
            .map(|b| {
                json!({
                    "time": b.time.timestamp(),
                    "open": b.open,
                    "high": b.high,
                    "low": b.low,
                    "close": b.close,
                    "volume": b.volume,
                })
            })
            .collect()
    }

    /// Returns the currently loaded main-series bars (oldest first).
    pub fn bars(&self) -> &[Bar] {
        self.chart.bars(SeriesId::MAIN)
    }

    /// Returns the chart's symbol string.
    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// Returns the chart's timeframe string.
    pub fn timeframe(&self) -> &str {
        &self.timeframe
    }

    /// Returns the currently hovered bar/whitespace UTC time on this chart.
    pub fn hover_time(&self) -> Option<DateTime<Utc>> {
        self.chart.hover_time()
    }

    /// Displays or clears a synchronized crosshair time from another chart pane.
    pub fn set_synced_crosshair_time(&mut self, time: Option<DateTime<Utc>>) {
        self.chart.set_synced_crosshair_time(time);
    }

    /// Returns the current visible `[from, to]` UTC time range of this chart.
    pub fn visible_time_range(&self) -> Option<egui_charts::widget::VisibleTimeRange> {
        self.chart.visible_time_range()
    }

    /// Applies a synchronized visible UTC time range to this chart.
    pub fn set_synced_visible_time_range(&mut self, range: egui_charts::widget::VisibleTimeRange) {
        let _ = self.chart.set_visible_time_range(range);
    }

    /// Returns `true` when the chart is currently displaying deterministic offline sample bars.
    pub fn is_sample_data(&self) -> bool {
        self.using_sample_data
    }

    /// Returns read access to the underlying [`egui_charts::Chart`] (used in unit tests).
    #[cfg(test)]
    pub(crate) fn chart(&self) -> &Chart {
        &self.chart
    }
}

#[allow(dead_code)] // Wired in Alpha Steps 3-6.
impl OrcaChartPanel {
    pub fn chart_type(&self) -> ChartType {
        self.chart.chart_type()
    }

    pub fn set_chart_type(&mut self, chart_type: ChartType) {
        self.chart.set_chart_type(chart_type);
    }

    pub fn chart_type_name(kind: ChartType) -> &'static str {
        match kind {
            ChartType::Bars => "Bars",
            ChartType::Candles => "Candles",
            ChartType::HollowCandles => "HollowCandles",
            ChartType::Line => "Line",
            ChartType::Area => "Area",
            ChartType::Heikin => "Heikin",
            _ => "Candles",
        }
    }

    pub fn parse_chart_type(raw: &str) -> ChartType {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bars" => ChartType::Bars,
            "hollowcandles" | "hollow_candles" => ChartType::HollowCandles,
            "line" => ChartType::Line,
            "area" => ChartType::Area,
            "heikin" | "heikin_ashi" => ChartType::Heikin,
            _ => ChartType::Candles,
        }
    }

    pub fn available_studies() -> Vec<String> {
        let mut names = IndicatorFactory::new().list();
        names.retain(|name| name != "Volume");
        names.sort();
        names
    }

    pub fn active_studies(&self) -> Vec<(SeriesId, String)> {
        self.chart
            .indicators()
            .map(|(id, study)| (id, study.name().to_string()))
            .collect()
    }

    pub fn add_study_by_name(&mut self, name: &str) -> Option<SeriesId> {
        let factory = IndicatorFactory::new();
        let mut study = factory.create(name)?;
        if study.is_volume() {
            let chart_theme = to_egui_charts_theme(&self.theme);
            study.set_colors(vec![
                chart_theme.chart.volume_up(),
                chart_theme.chart.volume_down(),
            ]);
        }
        Some(self.chart.add_indicator(study))
    }

    pub fn add_custom_indicator(&mut self, indicator: CustomIndicator) -> SeriesId {
        self.chart.add_indicator(Box::new(indicator))
    }

    pub fn add_study(&mut self, indicator: Box<dyn Indicator>) -> SeriesId {
        self.chart.add_indicator(indicator)
    }

    pub fn remove_study(&mut self, id: SeriesId) -> bool {
        if let Some(pos) = self.alpha_studies.iter().position(|(sid, _)| *sid == id) {
            let (_, name) = self.alpha_studies.remove(pos);
            self.dismissed_alpha_preset_studies.insert(name);
            self.chart.set_indicator_user_edit_enabled(id, true);
        }
        self.chart.remove_series(id)
    }

    pub fn active_drawing_tool(&self) -> Option<DrawingToolType> {
        let drawings = self.chart.drawings();
        if drawings.is_eraser_mode() {
            Some(DrawingToolType::Eraser)
        } else {
            drawings.active_tool()
        }
    }

    pub fn set_drawing_tool(&mut self, tool: Option<DrawingToolType>) {
        let drawings = self.chart.drawings_mut();
        match tool {
            Some(DrawingToolType::Eraser) => drawings.set_eraser_mode(true),
            Some(DrawingToolType::FontIcon) => {
                drawings.set_eraser_mode(false);
                drawings.start_icon_insertion("icon:solid-star".to_owned());
            }
            other => {
                drawings.set_eraser_mode(false);
                drawings.set_active_tool(other);
            }
        }
    }

    pub fn start_glyph_insertion(&mut self, icon_name: &str, size: Option<f32>) {
        let dm = self.chart.drawings_mut();
        dm.set_eraser_mode(false);
        dm.start_icon_insertion(icon_name.to_owned());
        if let Some(px) = size {
            if let Some(drawing) = dm.curr_drawing_mut() {
                drawing.font_size = px;
            }
        }
    }

    pub fn create_drawing(
        &mut self,
        tool: DrawingToolType,
        points: &[(DateTime<Utc>, f64)],
    ) -> Result<usize, String> {
        let drawing = Drawing::new(0, tool);
        self.chart
            .create_drawing(drawing, points)
            .map_err(|e| format!("{e:?}"))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_styled_drawing(
        &mut self,
        tool: DrawingToolType,
        points: &[(DateTime<Utc>, f64)],
        color: Option<[u8; 4]>,
        fill_color: Option<[u8; 4]>,
        line_style: Option<LineStyle>,
        stroke_width: Option<f32>,
        label: Option<String>,
        text: Option<String>,
        group: Option<String>,
    ) -> Result<usize, String> {
        self.create_drawing_with_style(
            tool,
            points,
            DrawingStyleSpec {
                color,
                fill_color,
                line_style,
                stroke_width,
                font_size: None,
                closed: None,
                label,
                text,
                group,
                ..Default::default()
            },
        )
    }

    pub fn create_drawing_with_style(
        &mut self,
        tool: DrawingToolType,
        points: &[(DateTime<Utc>, f64)],
        style: DrawingStyleSpec,
    ) -> Result<usize, String> {
        let mut drawing = Drawing::new(0, tool);
        if let Some(c) = style.color {
            drawing.color = c;
        }
        if let Some(fc) = style.fill_color {
            drawing.fill_color = Some(fc);
        }
        if let Some(tc) = style.text_color {
            drawing.text_color = Some(tc);
        }
        if let Some(ls) = style.line_style {
            drawing.line_style = ls;
        }
        if let Some(sw) = style.stroke_width {
            drawing.stroke_width = sw.clamp(0.5, 100.0);
        }
        if let Some(fs) = style.font_size {
            drawing.font_size = fs.clamp(8.0, 128.0);
        }
        if let Some(el) = style.extend_left {
            drawing.extend_left = el;
        }
        if let Some(er) = style.extend_right {
            drawing.extend_right = er;
        }
        if let Some(bg) = style.background {
            drawing.background = bg;
        }
        if let Some(bd) = style.border {
            drawing.border = bd;
        }
        if let Some(closed) = style.closed {
            drawing.closed = closed;
        }
        if let Some(lbl) = style.label {
            drawing.label = Some(lbl);
        }
        if let Some(txt) = style.text {
            drawing.text = Some(txt);
        }
        if let Some(grp) = style.group {
            drawing.group = Some(grp);
        }
        self.chart
            .create_drawing(drawing, points)
            .map_err(|e| format!("{e:?}"))
    }

    pub fn clear_ai_drawings(&mut self) -> usize {
        let mut ids = Vec::new();
        for d in &mut self.chart.drawings_mut().drawings {
            if d.group.as_deref() == Some(AI_DRAWING_GROUP) {
                d.locked = false;
                ids.push(d.id);
            }
        }
        let count = ids.len();
        if !ids.is_empty() {
            self.chart.drawings_mut().delete_drawings(&ids);
        }
        count
    }

    pub fn clear_piavm_drawings(&mut self) -> usize {
        let mut ids = Vec::new();
        for d in &mut self.chart.drawings_mut().drawings {
            if d.group.as_deref() == Some(PIAVM_DRAWING_GROUP) {
                d.locked = false;
                ids.push(d.id);
            }
        }
        let count = ids.len();
        if !ids.is_empty() {
            self.chart.drawings_mut().delete_drawings(&ids);
        }
        count
    }

    pub fn apply_piavm_drawings(
        &mut self,
        lines: &[orca_core::piascript::ChartLine],
        boxes: &[orca_core::piascript::ChartBox],
        labels: &[orca_core::piascript::ChartLabel],
        drawings: &[orca_core::piascript::ChartDrawing],
    ) -> usize {
        use orca_core::piascript::{
            ExtendMode as PiaExtend, LabelSize as PiaLabelSize, LineStyle as PiaLineStyle,
        };
        let to_rgba = |raw: &str| -> [u8; 4] { piavm_egui_charts::parse_rgba_unmultiplied(raw) };
        let to_line_style = |style: PiaLineStyle| match style {
            PiaLineStyle::Solid => LineStyle::Solid,
            PiaLineStyle::Dashed => LineStyle::Dashed,
            PiaLineStyle::Dotted => LineStyle::Dotted,
        };
        let to_font_size = |size: PiaLabelSize| match size {
            PiaLabelSize::Tiny => 9.5,
            PiaLabelSize::Small => 11.0,
            PiaLabelSize::Normal => 12.5,
            PiaLabelSize::Large => 14.0,
            PiaLabelSize::Huge => 16.0,
        };

        let mut created = 0usize;
        for line in lines {
            if !line.y1.is_finite()
                || !line.y2.is_finite()
                || line.x1_time <= 0
                || line.x2_time <= 0
            {
                continue;
            }
            let tool = match line.extend {
                PiaExtend::Both => DrawingToolType::ExtendedLine,
                PiaExtend::Right => DrawingToolType::Ray,
                PiaExtend::Left | PiaExtend::None => DrawingToolType::TrendLine,
            };
            let pts = [
                (piavm_egui_charts::timestamp_to_utc(line.x1_time), line.y1),
                (piavm_egui_charts::timestamp_to_utc(line.x2_time), line.y2),
            ];
            let style = DrawingStyleSpec {
                color: Some(to_rgba(&line.color)),
                line_style: Some(to_line_style(line.style)),
                stroke_width: Some(line.width.clamp(0.5, 100.0)),
                extend_left: Some(matches!(line.extend, PiaExtend::Left | PiaExtend::Both)),
                extend_right: Some(matches!(line.extend, PiaExtend::Right | PiaExtend::Both)),
                group: Some(PIAVM_DRAWING_GROUP.to_string()),
                ..Default::default()
            };
            if self.create_drawing_with_style(tool, &pts, style).is_ok() {
                created += 1;
            }
        }

        for bx in boxes {
            if !bx.top.is_finite()
                || !bx.bottom.is_finite()
                || bx.left_time <= 0
                || bx.right_time <= 0
            {
                continue;
            }
            let has_border = bx.border_color.is_some() && bx.border_width > 0.0;
            let pts = [
                (piavm_egui_charts::timestamp_to_utc(bx.left_time), bx.top),
                (piavm_egui_charts::timestamp_to_utc(bx.right_time), bx.bottom),
            ];
            let style = DrawingStyleSpec {
                color: Some(if has_border {
                    bx.border_color.as_deref().map_or([0, 0, 0, 0], to_rgba)
                } else {
                    [0, 0, 0, 0]
                }),
                fill_color: bx.bg_color.as_deref().map(to_rgba),
                text_color: bx.text_color.as_deref().map(to_rgba),
                line_style: Some(to_line_style(bx.border_style)),
                // egui-charts validation rejects stroke_width <= 0 even on transparent borders.
                stroke_width: Some(if has_border {
                    bx.border_width.clamp(0.5, 100.0)
                } else {
                    1.0
                }),
                extend_left: Some(matches!(bx.extend, PiaExtend::Left | PiaExtend::Both)),
                extend_right: Some(matches!(bx.extend, PiaExtend::Right | PiaExtend::Both)),
                text: bx.text.clone().filter(|t| !t.trim().is_empty()),
                group: Some(PIAVM_DRAWING_GROUP.to_string()),
                ..Default::default()
            };
            if self
                .create_drawing_with_style(DrawingToolType::Rect, &pts, style)
                .is_ok()
            {
                created += 1;
            }
        }

        for lbl in labels {
            if !lbl.price.is_finite() || lbl.time <= 0 || lbl.text.trim().is_empty() {
                continue;
            }
            let tc = to_rgba(&lbl.text_color);
            let pts = [(piavm_egui_charts::timestamp_to_utc(lbl.time), lbl.price)];
            let style = DrawingStyleSpec {
                color: Some(tc),
                text_color: Some(tc),
                fill_color: lbl.color.as_deref().map(to_rgba),
                background: Some(lbl.color.is_some()),
                border: Some(false),
                font_size: Some(to_font_size(lbl.size)),
                label: Some(lbl.text.clone()),
                text: Some(lbl.text.clone()),
                group: Some(PIAVM_DRAWING_GROUP.to_string()),
                ..Default::default()
            };
            if self
                .create_drawing_with_style(DrawingToolType::TextLabel, &pts, style)
                .is_ok()
            {
                created += 1;
            }
        }

        for dr in drawings {
            let Some(tool) = resolve_drawing_tool(&dr.tool) else {
                continue;
            };
            let pts: Vec<_> = dr
                .points
                .iter()
                .filter(|p| p.time > 0 && p.price.is_finite())
                .map(|p| (piavm_egui_charts::timestamp_to_utc(p.time), p.price))
                .collect();
            if pts.is_empty() {
                continue;
            }
            let borderless = dr.stroke_width == Some(0.0);
            let color = if borderless {
                Some([0, 0, 0, 0])
            } else {
                dr.color.as_deref().map(to_rgba)
            };
            let stroke_width = if borderless {
                Some(1.0)
            } else {
                dr.stroke_width.map(|w| w.clamp(0.5, 100.0))
            };
            let style = DrawingStyleSpec {
                color,
                fill_color: dr.fill_color.as_deref().map(to_rgba),
                text_color: dr.text_color.as_deref().map(to_rgba),
                line_style: Some(to_line_style(dr.line_style)),
                stroke_width,
                font_size: dr.font_size.map(|fs| fs.clamp(8.0, 128.0)),
                extend_left: (dr.extend != PiaExtend::None)
                    .then_some(matches!(dr.extend, PiaExtend::Left | PiaExtend::Both)),
                extend_right: (dr.extend != PiaExtend::None)
                    .then_some(matches!(dr.extend, PiaExtend::Right | PiaExtend::Both)),
                background: dr.background,
                border: dr.border,
                closed: dr.closed,
                label: dr.label.clone().filter(|s| !s.trim().is_empty()),
                text: dr.text.clone().filter(|s| !s.trim().is_empty()),
                group: Some(PIAVM_DRAWING_GROUP.to_string()),
            };
            if self.create_drawing_with_style(tool, &pts, style).is_ok() {
                created += 1;
            }
        }

        created
    }

    pub fn list_drawings_summary(&self) -> Vec<Value> {
        self.chart
            .drawings()
            .drawings
            .iter()
            .map(|d| {
                let points = self.chart.drawing_points(d.id).unwrap_or_default();
                json!({
                    "id": d.id,
                    "tool": format!("{:?}", d.tool_type),
                    "label": d.label,
                    "text": d.text,
                    "group": d.group,
                    "locked": d.locked,
                    "points": points.into_iter().map(|(t, p)| json!({
                        "timestamp": t.timestamp(),
                        "price": p
                    })).collect::<Vec<_>>(),
                })
            })
            .collect()
    }

    pub fn drawing_count(&self) -> usize {
        self.chart.drawings().drawings.len()
    }

    pub fn clear_chart_drawings(&mut self) -> usize {
        let ids: Vec<usize> = self
            .chart
            .drawings()
            .drawings
            .iter()
            .filter(|d| !d.locked)
            .map(|d| d.id)
            .collect();
        let count = ids.len();
        if !ids.is_empty() {
            self.chart.drawings_mut().delete_drawings(&ids);
        }
        count
    }

    pub fn export_drawings_json(&self) -> Result<String, String> {
        let storage = self.chart.save_drawings().map_err(|e| format!("{e:?}"))?;
        storage.to_json().map_err(|e| format!("{e:?}"))
    }

    pub fn unlock_legacy_corrupted_drawings(&mut self) -> usize {
        let dm = self.chart.drawings_mut();
        let all_locked = !dm.drawings.is_empty() && dm.drawings.iter().all(|d| d.locked);
        let mut healed = 0usize;
        for d in &mut dm.drawings {
            let is_ai = d.group.as_deref() == Some(AI_DRAWING_GROUP);
            if is_ai {
                let changed = d.locked || !d.user_edit_enabled || !d.selectable;
                d.locked = false;
                d.user_edit_enabled = true;
                d.selectable = true;
                if changed {
                    healed += 1;
                }
            } else if all_locked && d.locked {
                d.locked = false;
                healed += 1;
            }
        }
        healed
    }

    pub fn import_drawings_json_and_heal(&mut self, json: &str) -> Result<(usize, usize), String> {
        let skipped = self
            .chart
            .load_drawings(json)
            .map_err(|e| format!("{e:?}"))?;
        let healed = self.unlock_legacy_corrupted_drawings();
        Ok((skipped.len(), healed))
    }

    pub fn import_drawings_json(&mut self, json: &str) -> Result<usize, String> {
        let (skipped, _) = self.import_drawings_json_and_heal(json)?;
        Ok(skipped)
    }

    pub fn set_markers(&mut self, markers: Vec<Marker>) {
        self.chart.set_markers(SeriesId::MAIN, markers);
    }

    pub fn set_price_lines(&mut self, lines: Vec<PriceLine>) {
        self.chart.set_price_lines(SeriesId::MAIN, lines);
    }

    pub fn set_replay_slice(&mut self, bars: &[Bar]) {
        self.replay_restore_state
            .get_or_insert((self.using_sample_data, self.feed_paused));
        if self.has_feed() {
            self.chart.set_feed_paused(true);
            self.feed_paused = true;
        }
        self.using_sample_data = false;
        self.chart.set_data(SeriesId::MAIN, bars.to_vec());
        self.chart.enable_tracking_mode();
    }

    pub fn restore_after_replay(&mut self, bars: Vec<Bar>) {
        self.chart.set_data(SeriesId::MAIN, bars);
        if let Some((sample, paused)) = self.replay_restore_state.take() {
            self.using_sample_data = sample;
            if self.has_feed() {
                self.chart.set_feed_paused(paused);
                self.feed_paused = paused;
            }
        }
        self.chart.enable_tracking_mode();
    }

    pub(crate) fn snapshot_png_bytes(&self, ctx: &egui::Context) -> Result<Vec<u8>, String> {
        self.chart
            .export_png(ctx, &ImageExportOptions::default())
            .map_err(|e| format!("chart PNG export failed: {e:?}"))
    }

    pub fn export_snapshot_png(
        &self,
        ctx: &egui::Context,
        save_dir: &Path,
    ) -> Result<PathBuf, String> {
        std::fs::create_dir_all(save_dir)
            .map_err(|e| format!("failed to create snapshot directory: {e}"))?;
        let png_bytes = self.snapshot_png_bytes(ctx)?;
        let clean_sym: String = self
            .symbol
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let clean_tf: String = self
            .timeframe
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let ts = Utc::now().format("%Y%m%d-%H%M%S");
        let path = save_dir.join(format!("{clean_sym}_{clean_tf}_{ts}.png"));
        std::fs::write(&path, &png_bytes)
            .map_err(|e| format!("failed to write PNG snapshot {}: {e}", path.display()))?;
        Ok(path)
    }
}
