pub mod anomalies_timemachine;
pub mod commodities;
pub mod contagion;
pub mod corporate_food;
mod feeds;
pub mod geospatial;
mod monitor;
mod panel;
pub mod series_chart;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{Datelike, NaiveDate};
use egui::{vec2, Align, Color32, CornerRadius, CursorIcon, Frame, Layout, Margin, RichText, Stroke};
use orca_core::econ::feeds::{Feed, RegionalLight};
use orca_core::econ::{EconFreshness, DEFAULT_ECON_DATASET_ID};
use orca_econ::analytics::{
    detect_anomalies, point_in_time_series, AnomalyConfig, DependencyEdge, ShockKind,
};
use orca_econ::models::{
    CommodityRecord, CorporateEntity, CorporateRelationship, EconomicAnomaly, EnergyRecord,
    FoodPriceRecord, IndicatorMeta, NightlightCell, Observation, ProviderStatusInfo,
};
#[cfg(test)]
use orca_econ::models::{DataQualityFlag, Frequency, SeasonalAdjustment, Unit};
use orca_econ::providers::world_bank_default_indicators;

use crate::theme::OrcaTheme;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SeriesTransform {
    #[default]
    Raw,
    YoYPct,
    Rebase100,
    Sma3,
    ZScore,
    LinearTrend,
}

impl SeriesTransform {
    pub const ALL: [Self; 6] = [
        Self::Raw,
        Self::YoYPct,
        Self::Rebase100,
        Self::Sma3,
        Self::ZScore,
        Self::LinearTrend,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Self::Raw => "Raw",
            Self::YoYPct => "YoY %",
            Self::Rebase100 => "Rebase 100",
            Self::Sma3 => "SMA(3)",
            Self::ZScore => "Z-Score",
            Self::LinearTrend => "Trend",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EconTab {
    #[default]
    Macro,
    Energy,
    Commodities,
    Analytics,
    Sources,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EconAnalyticsTab {
    #[default]
    Anomalies,
    Simulator,
    Regional,
    Corporate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EconDeskAction {
    LoadLocal {
        dataset_id: String,
        countries: Vec<String>,
        indicator: String,
    },
    SyncRemote {
        dataset_id: String,
        countries: Vec<String>,
        indicator: String,
        force_full: bool,
    },
    TogglePin {
        dataset_id: String,
        pinned: bool,
    },
    SetOffline(bool),
    RefreshFeeds,
}

#[derive(Debug)]
pub struct EconDeskState {
    pub active_tab: EconTab,
    pub analytics_tab: EconAnalyticsTab,
    pub indicator_query: String,
    pub food_query: String,
    pub corporate_query: String,
    monitor: monitor::Monitor,
    pub selected_dataset: String,
    pub selected_indicator: String,
    pub selected_countries: Vec<String>,
    pub transform: SeriesTransform,
    pub offline_mode: bool,
    pub pinned: bool,
    pub freshness: EconFreshness,
    pub status_note: String,
    pub backend_url: String,
    pub initialized: bool,

    // Immutable Arc snapshot pushed from background EconService (zero UI-thread I/O).
    pub observations: Arc<Vec<Observation>>,
    pub providers: Vec<ProviderStatusInfo>,
    pub energy: HashMap<Feed, Vec<EnergyRecord>>,
    pub regions: Vec<RegionalLight>,
    pub datasets: Vec<orca_econ::models::DatasetMetadata>,
    pub last_feed_refresh: Option<Instant>,
    pub preview: bool,
    pub mineral: String,
    feed_status: HashMap<Feed, feeds::Status>,
    pub minerals: Vec<CommodityRecord>,
    pub corporate_entities: Vec<CorporateEntity>,
    pub corporate_relationships: Vec<CorporateRelationship>,
    pub food_prices: Vec<FoodPriceRecord>,
    pub nightlights: Vec<NightlightCell>,

    // Cached derived analytics updated only when dirty (never recomputed unnecessarily on repaint).
    pub cached_anomalies: Vec<EconomicAnomaly>,
    pub anomaly_threshold: f64,
    pub anomalies_dirty: bool,
    pub time_machine_year: i32,
    pub time_machine_note: String,
    pub time_machine_count: usize,

    // Contagion simulator inputs & edges.
    pub shock_origin: String,
    pub shock_kind: ShockKind,
    pub shock_magnitude_pct: f64,
    pub shock_damping: f64,
    pub shock_hops: usize,
    pub contagion_edges: Vec<DependencyEdge>,

    // Geospatial viewport controls.
    pub geo_zoom: f32,
    pub geo_center_lat: f32,
    pub geo_center_lon: f32,
    pub geo_show_food: bool,
    pub geo_show_nightlights: bool,

    // Cached catalogs.
    pub indicators: Vec<IndicatorMeta>,
    pub hidden_countries: HashSet<String>,
}

impl Default for EconDeskState {
    fn default() -> Self {
        Self {
            active_tab: EconTab::default(),
            analytics_tab: EconAnalyticsTab::default(),
            indicator_query: String::new(),
            food_query: String::new(),
            corporate_query: String::new(),
            monitor: monitor::Monitor::default(),
            selected_dataset: DEFAULT_ECON_DATASET_ID.to_string(),
            selected_indicator: "NY.GDP.MKTP.CD".to_string(),
            selected_countries: vec!["USA".to_string(), "IDN".to_string(), "CHN".to_string()],
            transform: SeriesTransform::Raw,
            offline_mode: false,
            pinned: false,
            freshness: EconFreshness::Empty,
            status_note: "Loading cached macro data...".into(),
            backend_url: String::new(),
            initialized: false,
            observations: Arc::new(Vec::new()),
            providers: Vec::new(),
            energy: HashMap::new(),
            regions: Vec::new(),
            datasets: Vec::new(),
            last_feed_refresh: None,
            preview: false,
            mineral: String::new(),
            feed_status: HashMap::new(),
            minerals: Vec::new(),
            corporate_entities: Vec::new(),
            corporate_relationships: Vec::new(),
            food_prices: Vec::new(),
            nightlights: Vec::new(),
            cached_anomalies: Vec::new(),
            anomaly_threshold: 2.5,
            anomalies_dirty: true,
            time_machine_year: chrono::Utc::now().year(),
            time_machine_note: String::new(),
            time_machine_count: 0,
            shock_origin: "ENERGY_SUPPLY".to_string(),
            shock_kind: ShockKind::SupplyDisruption,
            shock_magnitude_pct: 15.0,
            shock_damping: 0.75,
            shock_hops: 3,
            contagion_edges: vec![
                DependencyEdge {
                    from: "ENERGY_SUPPLY".into(),
                    to: "TRANSPORT_COST".into(),
                    weight: 0.55,
                    channel: "Fuel pass-through".into(),
                    assumption: "Illustrative logistics sensitivity (user editable scenario)"
                        .into(),
                },
                DependencyEdge {
                    from: "TRANSPORT_COST".into(),
                    to: "FOOD_CPI".into(),
                    weight: 0.40,
                    channel: "Distribution cost".into(),
                    assumption: "Illustrative regional food pass-through".into(),
                },
                DependencyEdge {
                    from: "ENERGY_SUPPLY".into(),
                    to: "INDUSTRIAL_OUTPUT".into(),
                    weight: -0.35,
                    channel: "Input cost drag".into(),
                    assumption: "Illustrative negative margin effect".into(),
                },
                DependencyEdge {
                    from: "INDUSTRIAL_OUTPUT".into(),
                    to: "GDP_PROXY".into(),
                    weight: 0.45,
                    channel: "Value-added share".into(),
                    assumption: "Illustrative macro weight".into(),
                },
            ],
            geo_zoom: 2.0,
            geo_center_lat: 0.0,
            geo_center_lon: 20.0,
            geo_show_food: true,
            geo_show_nightlights: true,
            indicators: world_bank_default_indicators(),
            hidden_countries: HashSet::new(),
        }
    }
}

impl EconDeskState {
    pub fn apply_series_update(
        &mut self,
        observations: Arc<Vec<Observation>>,
        freshness: EconFreshness,
        note: String,
    ) {
        self.observations = observations;
        self.freshness = freshness;
        self.status_note = note;
        self.anomalies_dirty = true;
    }

    pub fn ensure_derived_fresh(&mut self) {
        if !self.anomalies_dirty {
            return;
        }
        let cfg = AnomalyConfig {
            robust_z_threshold: self.anomaly_threshold,
            ..Default::default()
        };
        self.cached_anomalies = detect_anomalies(&self.observations, &cfg);
        let as_of = NaiveDate::from_ymd_opt(self.time_machine_year, 12, 31)
            .unwrap_or_else(|| NaiveDate::from_ymd_opt(2025, 12, 31).unwrap());
        let tm = point_in_time_series(&self.observations, as_of);
        self.time_machine_count = tm.observations.len();
        self.time_machine_note = tm.note;
        self.anomalies_dirty = false;
    }

    /// Populates explicitly tagged `SIMULATED` demonstration series ONLY when running tests.
    #[cfg(test)]
    pub fn seed_test_observations(&mut self) {
        let mut obs = Vec::new();
        for country in ["USA", "IDN", "CHN"] {
            for yr in 2015..=2024 {
                let base = match country {
                    "USA" => 18_000.0,
                    "CHN" => 11_000.0,
                    _ => 900.0,
                };
                let val = if yr == 2024 && country == "IDN" {
                    Some(base * 2.8)
                } else {
                    Some(base * (1.0 + (yr - 2015) as f64 * 0.04))
                };
                obs.push(Observation {
                    obs_id: format!("{country}_{yr}"),
                    dataset_id: "wb_macro_core".into(),
                    country_iso3: country.into(),
                    region_code: None,
                    indicator_code: "NY.GDP.MKTP.CD".into(),
                    observation_date: NaiveDate::from_ymd_opt(yr, 12, 31).unwrap(),
                    publication_date: None,
                    revision_date: None,
                    value: val,
                    exact_value: None,
                    currency: Some("USD".into()),
                    unit: Unit::UsdBillions,
                    frequency: Frequency::Annual,
                    seasonal_adjustment: SeasonalAdjustment::NotAdjusted,
                    quality: DataQualityFlag::Simulated,
                    confidence_low: None,
                    confidence_high: None,
                    source_attribution: "Unit test fixture".into(),
                    dataset_version: 1,
                });
            }
        }
        self.observations = Arc::new(obs);
        self.anomalies_dirty = true;
    }
}

fn render_header_controls(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut EconDeskState,
    actions: &mut Vec<EconDeskAction>,
) {
    let off_label = if state.preview {
        "Preview"
    } else if state.offline_mode {
        "Offline"
    } else {
        "Online"
    };
    let (off_fg, off_bg) = if state.offline_mode || state.preview {
        (theme.warn(), theme.warn_bg())
    } else {
        (theme.up(), theme.up_bg())
    };
    if ui
        .add_enabled(
            !state.preview,
            egui::Button::new(RichText::new(off_label).size(10.5).strong().color(off_fg))
                .fill(off_bg)
                .stroke(Stroke::NONE)
                .corner_radius(CornerRadius::same(8))
                .min_size(vec2(0.0, 26.0)),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        state.offline_mode = !state.offline_mode;
        state.initialized = false;
        actions.push(EconDeskAction::SetOffline(state.offline_mode));
    }

    let pin_label = if state.pinned { "Pinned" } else { "Pin" };
    if panel::soft_pill_button(ui, theme, pin_label, state.pinned, None) {
        state.pinned = !state.pinned;
        actions.push(EconDeskAction::TogglePin {
            dataset_id: state.selected_dataset.clone(),
            pinned: state.pinned,
        });
    }

    let sync_enabled = !state.offline_mode
        && !state.preview
        && !state.feed_status.values().any(|s| s.pending);
    if ui
        .add_enabled(
            sync_enabled,
            egui::Button::new(
                RichText::new("Sync")
                    .size(11.0)
                    .strong()
                    .color(Color32::WHITE),
            )
            .fill(theme.brand_blue())
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(8))
            .min_size(vec2(0.0, 26.0)),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        state.schedule_feeds(actions);
        actions.push(EconDeskAction::SyncRemote {
            dataset_id: state.selected_dataset.clone(),
            countries: state.selected_countries.clone(),
            indicator: state.selected_indicator.clone(),
            force_full: false,
        });
    }
}

fn render_analytics_tab(ui: &mut egui::Ui, theme: &OrcaTheme, state: &mut EconDeskState) {
    let outer_w = ui.available_width().max(80.0);
    let frame_w = (outer_w - 2.0).max(80.0);
    let inner_w = (outer_w - 22.0).max(60.0);
    Frame::NONE
        .fill(theme.panel())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(10))
        .show(ui, |ui| {
            ui.set_width(frame_w);
            ui.set_max_width(frame_w);
            Frame::NONE
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                        for (tab, label) in [
                            (EconAnalyticsTab::Anomalies, "Anomalies & Vintage"),
                            (EconAnalyticsTab::Simulator, "Shock Simulator"),
                            (EconAnalyticsTab::Regional, "Regional Activity"),
                            (EconAnalyticsTab::Corporate, "Corporate Registry"),
                        ] {
                            if panel::pill_button(ui, theme, label, state.analytics_tab == tab) {
                                state.analytics_tab = tab;
                            }
                        }
                    });
                });
        });

    ui.add_space(10.0);
    match state.analytics_tab {
        EconAnalyticsTab::Anomalies => anomalies_timemachine::render(ui, theme, state),
        EconAnalyticsTab::Simulator => contagion::render(ui, theme, state),
        EconAnalyticsTab::Regional => geospatial::render(ui, theme, state),
        EconAnalyticsTab::Corporate => corporate_food::render_corporate(ui, theme, state),
    }
}

pub fn render_econ_intelligence_view(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut EconDeskState,
) -> Vec<EconDeskAction> {
    let mut actions = Vec::new();

    let now = Instant::now();
    if !state.initialized || state.feeds_due(now) {
        state.initialized = true;
        state.schedule_feeds(&mut actions);
        actions.push(EconDeskAction::LoadLocal {
            dataset_id: state.selected_dataset.clone(),
            countries: state.selected_countries.clone(),
            indicator: state.selected_indicator.clone(),
        });
    }
    if !state.offline_mode && !state.preview {
        ui.ctx().request_repaint_after(
            Duration::from_secs(900).saturating_sub(
                state
                    .last_feed_refresh
                    .map_or(Duration::ZERO, |t| t.elapsed()),
            ),
        );
    }
    state.ensure_derived_fresh();

    let header_outer_w = ui.available_width().max(80.0);
    let pad_x: i8 = if header_outer_w < 520.0 { 10 } else { 14 };
    let header_frame_w = (header_outer_w - 2.0).max(80.0);
    let header_inner_w = (header_outer_w - (pad_x as f32 * 2.0) - 2.0).max(60.0);

    let (badge, badge_col, badge_bg) = match &state.freshness {
        EconFreshness::Empty => ("Empty cache", theme.muted(), theme.bar()),
        EconFreshness::LocalCache { version, .. } => {
            let lbl = if *version == 0 {
                "Local cache"
            } else {
                "Cached"
            };
            (lbl, theme.text_2(), theme.bar())
        }
        EconFreshness::Syncing { .. } => ("Syncing...", theme.warn(), theme.warn_bg()),
        EconFreshness::Synced { delta_applied, .. } => {
            if *delta_applied {
                ("Delta synced", theme.up(), theme.up_bg())
            } else {
                ("Synced", theme.up(), theme.up_bg())
            }
        }
        EconFreshness::Offline { .. } => ("Offline fallback", theme.warn(), theme.warn_bg()),
    };

    // Sticky top header card + underline workspace tabs
    Frame::NONE
        .fill(theme.panel())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(10))
        .show(ui, |ui| {
            ui.set_width(header_frame_w);
            ui.set_max_width(header_frame_w);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

            let top_row = Frame::NONE
                .inner_margin(Margin::symmetric(pad_x, 9))
                .show(ui, |ui| {
                    ui.set_width(header_inner_w);
                    ui.set_max_width(header_inner_w);
                    if header_inner_w >= 620.0 {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.label(
                                RichText::new("Economic Monitor")
                                    .size(14.5)
                                    .strong()
                                    .color(theme.text()),
                            );
                            panel::status_pill(ui, badge, badge_col, badge_bg, true);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&state.status_note)
                                        .size(10.5)
                                        .color(theme.muted()),
                                )
                                .truncate(),
                            )
                            .on_hover_text(format!("{}\n{}", state.status_note, state.backend_url));

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                render_header_controls(ui, theme, state, &mut actions);
                            });
                        });
                    } else {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                                ui.label(
                                    RichText::new("Economic Monitor")
                                        .size(14.0)
                                        .strong()
                                        .color(theme.text()),
                                );
                                panel::status_pill(ui, badge, badge_col, badge_bg, true);
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                                render_header_controls(ui, theme, state, &mut actions);
                            });
                        });
                    }
                })
                .response
                .rect;

            ui.painter().line_segment(
                [top_row.left_bottom(), top_row.right_bottom()],
                Stroke::new(1.0, theme.line_2()),
            );

            Frame::NONE
                .inner_margin(Margin::symmetric(pad_x, 0))
                .show(ui, |ui| {
                    ui.set_width(header_inner_w);
                    ui.set_max_width(header_inner_w);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
                        for (tab, label) in [
                            (EconTab::Macro, "Macro"),
                            (EconTab::Energy, "Energy"),
                            (EconTab::Commodities, "Commodities"),
                            (EconTab::Analytics, "Analytics"),
                            (EconTab::Sources, "Sources"),
                        ] {
                            if panel::tab_button(ui, theme, label, state.active_tab == tab) {
                                state.active_tab = tab;
                            }
                        }
                    });
                });
        });

    ui.add_space(10.0);

    egui::ScrollArea::vertical()
        .id_salt("econ_dashboard")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 10.0);
            match state.active_tab {
                EconTab::Macro => series_chart::render(ui, theme, state, &mut actions),
                EconTab::Energy => monitor::render_energy_tab(ui, theme, state, &mut actions),
                EconTab::Commodities => commodities::render(ui, theme, state, &mut actions),
                EconTab::Analytics => render_analytics_tab(ui, theme, state),
                EconTab::Sources => series_chart::render_sources(ui, theme, state, &mut actions),
            }
        });

    actions
}
