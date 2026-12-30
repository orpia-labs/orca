mod history;
mod plot;

use egui::{vec2, Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use history::{Key, Series};

use super::panel::{card, empty_state, pill_button, rows, split_layout, status_pill, table_row};
use super::{EconDeskAction, EconDeskState, EnergyRecord, Feed};
use crate::theme::{OrcaTheme, ResolvedTheme};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum EnergyDetailMode {
    #[default]
    Chart,
    Table,
    RawLog,
}

#[derive(Debug, Default)]
pub(super) struct Monitor {
    series: Vec<Series>,
    selected: Option<Key>,
    mode: EnergyDetailMode,
    average: bool,
    chart: plot::LevelChart,
}

impl Monitor {
    pub(super) fn replace_energy(&mut self, feed: Feed, rows: &[EnergyRecord]) {
        self.series.retain(|s| s.key.feed != feed);
        self.series.extend(history::group(feed, rows));
        self.series.sort_by_key(|s| match s.key.feed {
            Feed::Inventory => 0,
            Feed::Production => 1,
            _ => 2,
        });
        if self
            .selected
            .as_ref()
            .is_some_and(|key| !self.series.iter().any(|s| &s.key == key))
        {
            self.selected = None;
        }
    }
}

fn amber(t: &OrcaTheme) -> Color32 {
    if t.resolved() == ResolvedTheme::Dark {
        Color32::from_rgb(0xe8, 0xa8, 0x38)
    } else {
        t.warn()
    }
}

fn mono(text: impl Into<String>, size: f32, ink: Color32) -> RichText {
    RichText::new(text).monospace().size(size).color(ink)
}

pub(super) fn render_energy_tab(
    ui: &mut Ui,
    t: &OrcaTheme,
    state: &mut EconDeskState,
    actions: &mut Vec<EconDeskAction>,
) {
    let online = !state.offline_mode && !state.preview;
    let inv_note = state.feed_note(Feed::Inventory);
    let prod_note = state.feed_note(Feed::Production);
    let price_note = state.feed_note(Feed::Prices);
    let selected_note = state
        .monitor
        .selected
        .as_ref()
        .and_then(|k| state.monitor.series.iter().find(|s| &s.key == k))
        .or_else(|| state.monitor.series.first())
        .map(|s| state.feed_note(s.key.feed))
        .unwrap_or_default();

    let mut ctx = (state, actions);
    split_layout(
        ui,
        920.0,
        0.34,
        280.0,
        360.0,
        12.0,
        &mut ctx,
        |ui, (state, actions)| {
            card(
                ui,
                t,
                "US Energy Series",
                Some("EIA Weekly & Periodic"),
                |_| {},
                |ui| {
                    if state.monitor.series.is_empty() {
                        let desc = if state.preview || state.offline_mode {
                            "No energy series found in offline cache."
                        } else {
                            "Energy series have not loaded yet. Sync while connected to fetch EIA data."
                        };
                        if empty_state(
                            ui,
                            t,
                            "No energy data available",
                            desc,
                            Some("Sync energy"),
                            online,
                        ) {
                            state.schedule_feeds(actions);
                        }
                        for (name, note) in [
                            ("Inventory", &inv_note),
                            ("Production", &prod_note),
                            ("Prices", &price_note),
                        ] {
                            ui.small(format!("{name}: {note}"));
                        }
                    } else {
                        let m = &mut state.monitor;
                        let selected = m.selected.as_ref().unwrap_or(&m.series[0].key).clone();
                        rows(ui, "energy_series", &m.series, |ui, s| {
                            if plot::watchlist_row(ui, t, s, selected == s.key) {
                                m.selected = Some(s.key.clone());
                            }
                        });

                        if let Some((a, b, total)) = history::composition(&m.series) {
                            let outer_w = ui.available_width().max(80.0);
                            let inner_w = (outer_w - 20.0).max(60.0);
                            ui.add_space(4.0);
                            Frame::NONE
                                .fill(t.bar_2())
                                .stroke(Stroke::new(1.0, t.line_2()))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_width(inner_w);
                                    ui.set_max_width(inner_w);
                                    ui.spacing_mut().item_spacing.y = 5.0;
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("US Crude Split")
                                                .size(11.0)
                                                .strong()
                                                .color(t.text()),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(mono(
                                                    format!("{total:.3} {}", a.key.unit),
                                                    10.0,
                                                    t.muted(),
                                                ));
                                            },
                                        );
                                    });
                                    let fraction = (a.latest().1 / total).clamp(0.0, 1.0) as f32;
                                    let (rect, _) = ui.allocate_exact_size(
                                        vec2(inner_w, 8.0),
                                        egui::Sense::hover(),
                                    );
                                    let split_x = rect.left() + rect.width() * fraction;
                                    let left_bar =
                                        egui::Rect::from_min_max(rect.min, egui::pos2(split_x, rect.bottom()));
                                    ui.painter().rect_filled(
                                        left_bar,
                                        CornerRadius::same(4),
                                        t.s1(),
                                    );
                                    let right_bar = egui::Rect::from_min_max(
                                        egui::pos2((split_x + 2.0).min(rect.right()), rect.top()),
                                        rect.max,
                                    );
                                    ui.painter().rect_filled(
                                        right_bar,
                                        CornerRadius::same(4),
                                        amber(t),
                                    );
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                                        for (s, name) in [(a, "Non-SPR"), (b, "SPR")] {
                                            let label = format!(
                                                "{name} {:.1}%",
                                                100.0 * s.latest().1 / total
                                            );
                                            if pill_button(ui, t, &label, selected == s.key) {
                                                m.selected = Some(s.key.clone());
                                            }
                                        }
                                    });
                                });
                        }
                    }
                },
            );
        },
        |ui, (state, _actions)| {
            let selected_idx = state
                .monitor
                .selected
                .as_ref()
                .and_then(|k| state.monitor.series.iter().position(|s| &s.key == k))
                .unwrap_or(0);
            let Some(s) = state.monitor.series.get(selected_idx) else {
                card(
                    ui,
                    t,
                    "Series Detail",
                    Some("Select an energy series to inspect"),
                    |_| {},
                    |ui| {
                        empty_state(
                            ui,
                            t,
                            "No series selected",
                            "Once EIA inventory, production, or price records load, detailed charts and raw observations appear here.",
                            None,
                            false,
                        );
                    },
                );
                return;
            };
            let title = s.name().to_owned();
            let (date, value) = s.latest();
            let subtitle = format!("{} · {} · {date}", s.key.id, s.key.region);
            let mode = &mut state.monitor.mode;
            let average = &mut state.monitor.average;
            let chart = &mut state.monitor.chart;
            let energy_raw = &state.energy;
            let raw_notes = [
                (Feed::Inventory, "Inventory", &inv_note),
                (Feed::Production, "Production", &prod_note),
                (Feed::Prices, "Prices", &price_note),
            ];

            let mut next_mode = *mode;
            let mut toggle_avg = false;
            let cur_mode = *mode;
            let cur_avg = *average;

            card(
                ui,
                t,
                &title,
                Some(&subtitle),
                |ui| {
                    if cur_mode == EnergyDetailMode::Chart && pill_button(ui, t, "Avg", cur_avg) {
                        toggle_avg = true;
                    }
                    if pill_button(ui, t, "Raw Log", cur_mode == EnergyDetailMode::RawLog) {
                        next_mode = EnergyDetailMode::RawLog;
                    }
                    if pill_button(ui, t, "Table", cur_mode == EnergyDetailMode::Table) {
                        next_mode = EnergyDetailMode::Table;
                    }
                    if pill_button(ui, t, "Chart", cur_mode == EnergyDetailMode::Chart) {
                        next_mode = EnergyDetailMode::Chart;
                    }
                },
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
                        ui.label(mono(format!("{value:.3}"), 24.0, t.text()).strong());
                        ui.label(mono(&s.key.unit, 11.5, t.muted()));
                        let last_i = s.points.len() - 1;
                        let (d_fg, d_bg) = match s.change(last_i) {
                            Some((v, _)) if v > 0.0 => (t.up(), t.up_bg()),
                            Some((v, _)) if v < 0.0 => (t.down(), t.down_bg()),
                            _ => (t.muted(), t.bar()),
                        };
                        status_pill(ui, &plot::delta(s, last_i), d_fg, d_bg, false);
                    });

                    ui.small(format!(
                        "{} observations · {} · {selected_note}",
                        s.points.len(),
                        if s.weekly {
                            "weekly"
                        } else {
                            s.key.frequency.as_str()
                        },
                    ));

                    plot::statistics(ui, t, s);

                    match *mode {
                        EnergyDetailMode::Chart => {
                            chart.show(ui, t, s, *average);
                        }
                        EnergyDetailMode::Table => {
                            plot::table(ui, t, s);
                        }
                        EnergyDetailMode::RawLog => {
                            let mut any = false;
                            for (feed, name, note) in raw_notes {
                                let Some(data) =
                                    energy_raw.get(&feed).filter(|v| !v.is_empty())
                                else {
                                    continue;
                                };
                                any = true;
                                ui.label(
                                    RichText::new(format!("{name} · {note}"))
                                        .size(10.5)
                                        .strong()
                                        .color(t.text_2()),
                                );
                                table_row(
                                    ui,
                                    t,
                                    [
                                        ("Date", 0.23),
                                        ("Series", 0.24),
                                        ("Region", 0.18),
                                        ("Value", 0.35),
                                    ],
                                    true,
                                    false,
                                );
                                let mut idx = 0usize;
                                rows(ui, name, data, |ui, r| {
                                    let val = r
                                        .value
                                        .filter(|v| v.is_finite())
                                        .map_or_else(
                                            || "N/A".into(),
                                            |v| format!("{v} {}", r.unit),
                                        );
                                    table_row(
                                        ui,
                                        t,
                                        [
                                            (&r.observation_date.to_string(), 0.23),
                                            (&r.series_id, 0.24),
                                            (&r.region, 0.18),
                                            (&val, 0.35),
                                        ],
                                        false,
                                        idx % 2 == 1,
                                    );
                                    idx += 1;
                                });
                            }
                            if !any {
                                ui.small("No raw EIA observations loaded.");
                            }
                        }
                    }

                    ui.small(&s.source);
                },
            );
            if toggle_avg {
                *average ^= true;
            }
            *mode = next_mode;
        },
    );
}
