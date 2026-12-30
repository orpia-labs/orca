use egui::{vec2, CornerRadius, Frame, Label, Margin, Rect, RichText, Sense};
use orca_econ::analytics::{ContagionSimulator, ShockKind, ShockScenario};

use super::{
    panel::{card, pill_button, split_layout, status_pill},
    EconDeskState,
};
use crate::theme::OrcaTheme;

pub fn render(ui: &mut egui::Ui, theme: &OrcaTheme, state: &mut EconDeskState) {
    split_layout(
        ui,
        920.0,
        0.38,
        280.0,
        420.0,
        12.0,
        state,
        |ui, state| {
            card(
                ui,
                theme,
                "Scenario Controls",
                Some("Illustrative shock propagation"),
                |_| {},
                |ui| {
                    ui.label(
                        RichText::new("Shock Type")
                            .size(10.5)
                            .strong()
                            .color(theme.text_2()),
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
                        for k in [
                            ShockKind::SupplyDisruption,
                            ShockKind::ProductionReduction,
                            ShockKind::CommodityPriceShock,
                            ShockKind::TradeRestriction,
                            ShockKind::RegionalDisruption,
                        ] {
                            if pill_button(ui, theme, k.label(), state.shock_kind == k) {
                                state.shock_kind = k;
                            }
                        }
                    });

                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Magnitude %")
                            .size(10.5)
                            .color(theme.muted()),
                    );
                    ui.add(egui::Slider::new(
                        &mut state.shock_magnitude_pct,
                        -50.0..=50.0,
                    ));

                    ui.label(RichText::new("Damping").size(10.5).color(theme.muted()));
                    ui.add(egui::Slider::new(&mut state.shock_damping, 0.1..=1.0));

                    ui.label(RichText::new("Max Hops").size(10.5).color(theme.muted()));
                    ui.add(egui::Slider::new(&mut state.shock_hops, 1..=6));

                    ui.add_space(2.0);
                    ui.small(format!("Origin node: {}", state.shock_origin));
                },
            );
        },
        |ui, state| {
            let sim = ContagionSimulator::new(state.contagion_edges.clone());
            let result = sim.simulate(&ShockScenario {
                origin: state.shock_origin.clone(),
                shock_kind: state.shock_kind,
                magnitude_pct: state.shock_magnitude_pct,
                damping: state.shock_damping,
                max_hops: state.shock_hops,
            });
            let max_abs = result
                .impacts
                .iter()
                .map(|i| i.impact_pct.abs())
                .fold(0.0_f64, f64::max)
                .max(1.0);

            card(
                ui,
                theme,
                "Simulated Transmission Cascade",
                Some("Illustrative scenario model, not live forecasts"),
                |_| {},
                |ui| {
                    for imp in &result.impacts {
                        let col = if imp.impact_pct >= 0.0 {
                            theme.up()
                        } else {
                            theme.down()
                        };
                        let bg = if imp.impact_pct >= 0.0 {
                            theme.up_bg()
                        } else {
                            theme.down_bg()
                        };
                        let outer_w = ui.available_width().max(80.0);
                        let inner_w = (outer_w - 20.0).max(60.0);
                        Frame::NONE
                            .fill(theme.bar_2())
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.set_width(inner_w);
                                ui.set_max_width(inner_w);
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(6.0, 3.0);
                                    status_pill(
                                        ui,
                                        &format!("H{}", imp.hop),
                                        theme.text_2(),
                                        theme.bar(),
                                        false,
                                    );
                                    ui.label(
                                        RichText::new(&imp.node)
                                            .monospace()
                                            .strong()
                                            .size(11.0)
                                            .color(theme.text()),
                                    );
                                    status_pill(
                                        ui,
                                        &format!("{:+.2}%", imp.impact_pct),
                                        col,
                                        bg,
                                        false,
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "band {:+.2}% .. {:+.2}%",
                                            imp.low_sensitivity_pct, imp.high_sensitivity_pct
                                        ))
                                        .monospace()
                                        .size(9.5)
                                        .color(theme.muted()),
                                    );
                                });
                                let frac = (imp.impact_pct.abs() / max_abs).clamp(0.04, 1.0) as f32;
                                let (bar_rect, _) =
                                    ui.allocate_exact_size(vec2(inner_w, 6.0), Sense::hover());
                                ui.painter()
                                    .rect_filled(bar_rect, CornerRadius::same(3), theme.bar());
                                let fill = Rect::from_min_size(
                                    bar_rect.min,
                                    vec2(bar_rect.width() * frac, bar_rect.height()),
                                );
                                ui.painter()
                                    .rect_filled(fill, CornerRadius::same(3), col);
                                ui.add(
                                    Label::new(
                                        RichText::new(&imp.channel)
                                            .size(9.5)
                                            .color(theme.muted()),
                                    )
                                    .wrap(),
                                );
                            });
                    }

                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Explicit Scenario Assumptions")
                            .size(10.5)
                            .strong()
                            .color(theme.text_2()),
                    );
                    for a in &result.assumptions {
                        ui.add(
                            Label::new(
                                RichText::new(format!("- {a}"))
                                    .size(9.5)
                                    .color(theme.muted()),
                            )
                            .wrap(),
                        );
                    }
                },
            );
        },
    );
}
