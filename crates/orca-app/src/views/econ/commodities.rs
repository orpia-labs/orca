use egui::{vec2, CornerRadius, CursorIcon, Frame, Margin, Rect, RichText, Sense, Stroke};
use orca_econ::analytics::hhi_concentration;

use super::{
    panel::{card, empty_state, rows, split_layout, status_pill, table_row},
    EconDeskAction, EconDeskState, Feed,
};
use crate::theme::OrcaTheme;

pub fn render(
    ui: &mut egui::Ui,
    t: &OrcaTheme,
    state: &mut EconDeskState,
    actions: &mut Vec<EconDeskAction>,
) {
    let online = !state.offline_mode && !state.preview;
    let usgs_note = state.provider_note("usgs_minerals");
    let minerals_feed_note = state.feed_note(Feed::Minerals);
    let food_provider_note = state.provider_note("indonesia_food_prices");
    let food_feed_note = state.feed_note(Feed::Food);

    let mut ctx = (state, actions);
    split_layout(
        ui,
        1020.0,
        0.50,
        320.0,
        680.0,
        12.0,
        &mut ctx,
        |ui, (state, actions)| {
            card(
                ui,
                t,
                "Strategic Minerals",
                Some("USGS Mineral Commodity Summaries"),
                |ui| {
                    status_pill(ui, "USGS", t.text_2(), t.bar(), false);
                },
                |ui| {
                    ui.small(format!("{usgs_note} · {minerals_feed_note}"));
                    if state.minerals.is_empty() {
                        if empty_state(
                            ui,
                            t,
                            "No mineral records available",
                            "Sync while connected to load USGS production, reserves, and supply concentration data.",
                            Some("Sync commodities"),
                            online,
                        ) {
                            state.schedule_feeds(actions);
                        }
                        return;
                    }

                    let names: std::collections::BTreeSet<_> = state
                        .minerals
                        .iter()
                        .map(|m| m.commodity.as_str())
                        .collect();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Mineral").size(10.5).color(t.muted()));
                        egui::ComboBox::from_id_salt("econ_mineral")
                            .selected_text(&state.mineral)
                            .show_ui(ui, |ui| {
                                for name in names {
                                    ui.selectable_value(&mut state.mineral, name.to_owned(), name);
                                }
                            });
                    });

                    let records: Vec<_> = state
                        .minerals
                        .iter()
                        .filter(|m| m.commodity == state.mineral)
                        .collect();
                    let Some(first) = records.first() else {
                        return;
                    };
                    let vols: Vec<_> = records
                        .iter()
                        .filter(|m| {
                            m.year == first.year
                                && m.unit == first.unit
                                && m.country_iso3 != "WLD"
                        })
                        .filter_map(|m| m.production)
                        .collect();
                    if let Some(hhi) = hhi_concentration(&vols).filter(|_| vols.len() > 1) {
                        let (risk, fg, bg) = if hhi >= 2500.0 {
                            ("Highly concentrated", t.down(), t.down_bg())
                        } else if hhi >= 1500.0 {
                            ("Moderately concentrated", t.warn(), t.warn_bg())
                        } else {
                            ("Unconcentrated", t.up(), t.up_bg())
                        };
                        let box_w = ui.available_width().max(80.0);
                        let inner_w = (box_w - 20.0).max(60.0);
                        Frame::NONE
                            .fill(t.bar())
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(inner_w);
                                ui.set_max_width(inner_w);
                                ui.spacing_mut().item_spacing.y = 5.0;
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                                    ui.label(
                                        RichText::new(format!(
                                            "{} · {} · HHI {hhi:.0} / 10,000",
                                            first.year, first.unit
                                        ))
                                        .size(10.5)
                                        .monospace()
                                        .color(t.text()),
                                    );
                                    status_pill(ui, risk, fg, bg, false);
                                });
                                let (bar_rect, _) =
                                    ui.allocate_exact_size(vec2(inner_w, 8.0), Sense::hover());
                                let p = ui.painter();
                                p.rect_filled(bar_rect, CornerRadius::same(4), t.bar_2());
                                let frac = (hhi / 10_000.0).clamp(0.0, 1.0) as f32;
                                let fill_rect = Rect::from_min_size(
                                    bar_rect.min,
                                    vec2(bar_rect.width() * frac, bar_rect.height()),
                                );
                                p.rect_filled(fill_rect, CornerRadius::same(4), fg);
                                ui.small("Reporting countries only");
                            });
                    }

                    table_row(
                        ui,
                        t,
                        [
                            ("Year / ISO", 0.22),
                            ("Output", 0.22),
                            ("Reserves", 0.22),
                            ("Unit", 0.17),
                            ("Share", 0.17),
                        ],
                        true,
                        false,
                    );
                    let mut idx = 0usize;
                    rows(ui, &state.mineral, &records, |ui, m| {
                        let amount =
                            |v: Option<f64>| v.map_or_else(|| "N/A".into(), |x| x.to_string());
                        let share = m
                            .world_share_pct
                            .map_or_else(|| "N/A".into(), |v| format!("{v:.1}%"));
                        table_row(
                            ui,
                            t,
                            [
                                (&format!("{} {}", m.year, m.country_iso3), 0.22),
                                (&amount(m.production), 0.22),
                                (&amount(m.reserves), 0.22),
                                (&m.unit, 0.17),
                                (&share, 0.17),
                            ],
                            false,
                            idx % 2 == 1,
                        );
                        idx += 1;
                    });
                },
            );
        },
        |ui, (state, actions)| {
            card(
                ui,
                t,
                "Indonesia Market Prices",
                Some("World Bank 0065637"),
                |ui| {
                    status_pill(ui, "Food", t.text_2(), t.bar(), false);
                },
                |ui| {
                    ui.small(format!("{food_provider_note} · {food_feed_note}"));

                    let search_w = ui.available_width().max(80.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let has_q = !state.food_query.is_empty();
                        let edit_w = (search_w - if has_q { 28.0 } else { 0.0 }).max(60.0);
                        ui.add_sized(
                            vec2(edit_w, 26.0),
                            egui::TextEdit::singleline(&mut state.food_query)
                                .hint_text("Filter commodity or market..."),
                        );
                        if has_q
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("x").size(10.5).color(t.muted()),
                                    )
                                    .fill(t.bar())
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(vec2(24.0, 26.0)),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                        {
                            state.food_query.clear();
                        }
                    });

                    if state.food_prices.is_empty() {
                        if empty_state(
                            ui,
                            t,
                            "No market price estimates available",
                            "Sync while connected to load regional Indonesia commodity and food market prices.",
                            Some("Sync prices"),
                            online,
                        ) {
                            state.schedule_feeds(actions);
                        }
                        return;
                    }

                    let q = state.food_query.trim().to_ascii_lowercase();
                    let filtered: Vec<_> = state
                        .food_prices
                        .iter()
                        .filter(|r| {
                            q.is_empty()
                                || r.commodity.to_ascii_lowercase().contains(&q)
                                || r.market_name.to_ascii_lowercase().contains(&q)
                                || r.admin1.to_ascii_lowercase().contains(&q)
                        })
                        .collect();

                    if filtered.is_empty() {
                        empty_state(
                            ui,
                            t,
                            "No matching records",
                            "Clear or broaden the commodity/market filter to view available price records.",
                            None,
                            false,
                        );
                        return;
                    }

                    table_row(
                        ui,
                        t,
                        [
                            ("Date", 0.21),
                            ("Market", 0.29),
                            ("Commodity", 0.23),
                            ("Price", 0.27),
                        ],
                        true,
                        false,
                    );
                    let mut idx = 0usize;
                    rows(ui, "food", &filtered, |ui, r| {
                        let price = r.price.map_or_else(
                            || "N/A".into(),
                            |v| format!("{v} {}/{}", r.currency, r.unit),
                        );
                        table_row(
                            ui,
                            t,
                            [
                                (&r.observation_date.to_string(), 0.21),
                                (&format!("{}, {}", r.market_name, r.admin1), 0.29),
                                (&r.commodity, 0.23),
                                (&price, 0.27),
                            ],
                            false,
                            idx % 2 == 1,
                        );
                        idx += 1;
                    });
                },
            );
        },
    );
}
