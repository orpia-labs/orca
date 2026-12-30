use chrono::Datelike;
use egui::{vec2, CornerRadius, Frame, Label, Margin, RichText};

use super::{
    panel::{card, empty_state, rows, split_layout, status_pill},
    EconDeskState,
};
use crate::theme::OrcaTheme;

pub fn render(ui: &mut egui::Ui, theme: &OrcaTheme, state: &mut EconDeskState) {
    split_layout(
        ui,
        920.0,
        0.60,
        320.0,
        900.0,
        12.0,
        state,
        |ui, state| {
            card(
                ui,
                theme,
                "Statistical Anomalies",
                Some("Robust Z-score · Statistical signals, not confirmed events"),
                |_| {},
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("Threshold")
                                .size(10.5)
                                .color(theme.muted()),
                        );
                        if ui
                            .add(
                                egui::Slider::new(&mut state.anomaly_threshold, 1.5..=5.0)
                                    .step_by(0.1),
                            )
                            .changed()
                        {
                            state.anomalies_dirty = true;
                            state.ensure_derived_fresh();
                        }
                    });

                    if state.observations.is_empty() {
                        empty_state(
                            ui,
                            theme,
                            "Waiting for indicator history",
                            "Load or sync World Bank observations on the Macro tab to screen for robust Z-score outliers.",
                            None,
                            false,
                        );
                        return;
                    }
                    if state.cached_anomalies.is_empty() {
                        empty_state(
                            ui,
                            theme,
                            "No anomalies above this threshold",
                            "Lower the Z-score threshold slider to inspect milder deviations in the current dataset.",
                            None,
                            false,
                        );
                        return;
                    }

                    rows(ui, "anomalies", &state.cached_anomalies, |ui, a| {
                        let sev_up = a.severity.as_str().to_ascii_uppercase();
                        let (s_fg, s_bg) = if sev_up.contains("HIGH") || sev_up.contains("CRIT") {
                            (theme.down(), theme.down_bg())
                        } else if sev_up.contains("MED") {
                            (theme.warn(), theme.warn_bg())
                        } else {
                            (theme.text_2(), theme.bar())
                        };
                        let box_w = ui.available_width().max(80.0);
                        let inner_w = (box_w - 20.0).max(60.0);
                        Frame::NONE
                            .fill(theme.bar_2())
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.set_width(inner_w);
                                ui.set_max_width(inner_w);
                                ui.spacing_mut().item_spacing.y = 3.0;
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(6.0, 3.0);
                                    status_pill(ui, a.severity.as_str(), s_fg, s_bg, false);
                                    ui.label(
                                        RichText::new(&a.country_iso3)
                                            .size(11.0)
                                            .strong()
                                            .color(theme.text()),
                                    );
                                    ui.label(
                                        RichText::new(&a.indicator_code)
                                            .size(10.0)
                                            .monospace()
                                            .color(theme.text_2()),
                                    );
                                    ui.label(
                                        RichText::new(a.observation_date.to_string())
                                            .size(9.5)
                                            .monospace()
                                            .color(theme.muted()),
                                    );
                                });
                                ui.add(
                                    Label::new(
                                        RichText::new(format!(
                                            "Value {:.2} · Base {:.2} · Z {:+.2} · n={}",
                                            a.current_value,
                                            a.baseline_value,
                                            a.deviation,
                                            a.sample_size
                                        ))
                                        .size(10.0)
                                        .monospace()
                                        .color(theme.muted()),
                                    )
                                    .wrap(),
                                );
                            });
                    });
                },
            );
        },
        |ui, state| {
            card(
                ui,
                theme,
                "Point-in-Time Explorer",
                Some("Historical vintage visibility"),
                |_| {},
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("As of year")
                                .size(10.5)
                                .color(theme.muted()),
                        );
                        if ui
                            .add(egui::Slider::new(
                                &mut state.time_machine_year,
                                1990..=chrono::Utc::now().year(),
                            ))
                            .changed()
                        {
                            state.anomalies_dirty = true;
                            state.ensure_derived_fresh();
                        }
                    });

                    let box_w = ui.available_width().max(80.0);
                    let inner_w = (box_w - 20.0).max(60.0);
                    Frame::NONE
                        .fill(theme.bar())
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(10, 9))
                        .show(ui, |ui| {
                            ui.set_width(inner_w);
                            ui.set_max_width(inner_w);
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.label(
                                RichText::new(format!(
                                    "Visible point-in-time records: {}",
                                    state.time_machine_count
                                ))
                                .size(13.0)
                                .strong()
                                .color(theme.text()),
                            );
                            ui.add(
                                Label::new(
                                    RichText::new(&state.time_machine_note)
                                        .size(10.0)
                                        .color(theme.muted()),
                                )
                                .wrap(),
                            );
                        });
                },
            );
        },
    );
}
