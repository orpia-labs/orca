use egui::{Align, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke};

use super::analytics::MarketSessionsSnapshot;
use crate::theme::OrcaTheme;
use crate::views::monitor::models::{
    format_liquidity_usd, FearGreedView, UsLiquidityView, WatchlistRow,
};

fn render_fixed_card(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    card_w: f32,
    card_h: f32,
    add_contents: impl FnOnce(&mut egui::Ui, f32),
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(card_w, card_h), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(10), theme.panel());
    p.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, theme.line()),
        egui::StrokeKind::Inside,
    );
    let inner_rect = rect.shrink2(egui::vec2(12.0, 10.0));
    let inner_w = inner_rect.width().max(40.0);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(inner_rect.intersect(ui.clip_rect()));
    add_contents(&mut child, inner_w);
}

fn status_pill(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) {
    Frame::NONE
        .fill(bg)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(9.5).strong().color(fg));
        });
}

fn card_header(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    title: &str,
    badge: Option<(&str, Color32, Color32)>,
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(title)
                .size(11.5)
                .strong()
                .color(theme.text_2()),
        );
        if let Some((text, fg, bg)) = badge {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                status_pill(ui, text, fg, bg);
            });
        }
    });
    ui.add_space(6.0);
}

fn render_liquidity_card(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    us_liquidity: Option<&UsLiquidityView>,
    error: Option<&str>,
    card_w: f32,
    card_h: f32,
) {
    render_fixed_card(ui, theme, card_w, card_h, |ui, _inner_w| {
        let badge = us_liquidity.and_then(|v| {
            v.label.as_deref().map(|lbl| match v.score.unwrap_or(50) {
                65..=100 => (lbl, theme.up(), theme.up_bg()),
                0..=39 => (lbl, theme.down(), theme.down_bg()),
                _ => (lbl, theme.warn(), theme.warn_bg()),
            })
        });
        card_header(ui, theme, "US Net Liquidity", badge);

        if let Some(liq) = us_liquidity {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(
                    RichText::new(format_liquidity_usd(liq.net))
                        .size(22.0)
                        .strong()
                        .monospace()
                        .color(theme.text()),
                );
                if let Some(trend) = liq.trend.filter(|v| v.is_finite()) {
                    let sign = if trend >= 0.0 { "+" } else { "" };
                    let (fg, bg) = if trend >= 0.0 {
                        (theme.up(), theme.up_bg())
                    } else {
                        (theme.down(), theme.down_bg())
                    };
                    status_pill(
                        ui,
                        &format!("{sign}{}", format_liquidity_usd(Some(trend))),
                        fg,
                        bg,
                    );
                }
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "Fed {}  ·  TGA {}  ·  RRP {}",
                    format_liquidity_usd(liq.fed),
                    format_liquidity_usd(liq.tga),
                    format_liquidity_usd(liq.rrp),
                ))
                .size(10.5)
                .monospace()
                .color(theme.text_2()),
            );
            let score_txt = liq
                .score
                .map(|s| format!("Score {s}/100"))
                .unwrap_or_else(|| "Score —".to_string());
            ui.label(
                RichText::new(format!("{score_txt} · As of {}", liq.as_of))
                    .size(10.0)
                    .color(theme.muted()),
            );
        } else if let Some(err) = error {
            ui.label(
                RichText::new("Feed unavailable")
                    .size(13.0)
                    .strong()
                    .color(theme.down()),
            );
            ui.label(RichText::new(err).size(10.0).color(theme.muted()));
        } else {
            ui.label(
                RichText::new("Awaiting data")
                    .size(14.0)
                    .strong()
                    .color(theme.muted()),
            );
            ui.label(
                RichText::new("Fed balance sheet minus TGA and RRP")
                    .size(10.0)
                    .color(theme.muted()),
            );
        }
    });
}

fn render_treasury_card(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    treasury: Option<&WatchlistRow>,
    card_w: f32,
    card_h: f32,
) {
    render_fixed_card(ui, theme, card_w, card_h, |ui, _inner_w| {
        let status = treasury.map(|row| {
            if row.stale {
                ("Stale", theme.warn(), theme.warn_bg())
            } else {
                ("Live", theme.up(), theme.up_bg())
            }
        });
        card_header(ui, theme, "US 10Y Treasury", status);

        if let Some(row) = treasury {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(
                    RichText::new(format!("{:.3}%", row.last))
                        .size(22.0)
                        .strong()
                        .monospace()
                        .color(theme.text()),
                );
                if let Some(pct) = row.pct_24h.filter(|v| v.is_finite()) {
                    let sign = if pct >= 0.0 { "+" } else { "" };
                    let (fg, bg) = if pct >= 0.0 {
                        (theme.up(), theme.up_bg())
                    } else {
                        (theme.down(), theme.down_bg())
                    };
                    status_pill(ui, &format!("{sign}{pct:.2}%"), fg, bg);
                }
            });
            ui.add_space(6.0);
            let src = row.source.as_deref().unwrap_or("Market Data");
            ui.label(
                RichText::new(format!("US10Y · {src}"))
                    .size(10.5)
                    .color(theme.text_2()),
            );
            let posture = if row.last >= 4.5 {
                "Restrictive rate pressure"
            } else if row.last <= 3.75 {
                "Accommodative yield zone"
            } else {
                "Neutral benchmark regime"
            };
            ui.label(RichText::new(posture).size(10.0).color(theme.muted()));
        } else {
            ui.label(
                RichText::new("Awaiting data")
                    .size(14.0)
                    .strong()
                    .color(theme.muted()),
            );
            ui.label(
                RichText::new("US10Y benchmark yield feed")
                    .size(10.0)
                    .color(theme.muted()),
            );
        }
    });
}

fn render_fear_greed_card(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    fg: Option<&FearGreedView>,
    error: Option<&str>,
    card_w: f32,
    card_h: f32,
) {
    render_fixed_card(ui, theme, card_w, card_h, |ui, inner_w| {
        let badge = fg.map(|v| {
            let (col, bg) = if v.score >= 60.0 {
                (theme.up(), theme.up_bg())
            } else if v.score <= 40.0 {
                (theme.down(), theme.down_bg())
            } else {
                (theme.warn(), theme.warn_bg())
            };
            (v.label.as_str(), col, bg)
        });
        card_header(ui, theme, "Fear & Greed", badge);

        if let Some(view) = fg {
            let score = view.score.clamp(0.0, 100.0);
            let fill_col = if score >= 60.0 {
                theme.up()
            } else if score <= 40.0 {
                theme.down()
            } else {
                theme.warn()
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(
                    RichText::new(format!("{score:.0}"))
                        .size(22.0)
                        .strong()
                        .monospace()
                        .color(fill_col),
                );
                ui.label(
                    RichText::new("/ 100")
                        .size(11.5)
                        .monospace()
                        .color(theme.muted()),
                );
            });
            ui.add_space(4.0);

            let bar_w = (inner_w - 2.0).max(60.0);
            let (bar_rect, _) = ui.allocate_exact_size(egui::vec2(bar_w, 8.0), Sense::hover());
            let p = ui.painter();
            p.rect_filled(bar_rect, CornerRadius::same(4), theme.bar());
            let fill_rect = Rect::from_min_size(
                bar_rect.min,
                egui::vec2(bar_rect.width() * (score as f32 / 100.0), bar_rect.height()),
            );
            p.rect_filled(fill_rect, CornerRadius::same(4), fill_col);

            ui.add_space(6.0);
            if !view.components.is_empty() {
                let summary: String = view
                    .components
                    .iter()
                    .take(2)
                    .map(|c| format!("{} {:.0}", c.name, c.val))
                    .collect::<Vec<_>>()
                    .join("  ·  ");
                ui.label(
                    RichText::new(summary)
                        .size(10.0)
                        .color(theme.text_2()),
                );
            } else {
                ui.label(
                    RichText::new("Composite risk sentiment gauge")
                        .size(10.0)
                        .color(theme.muted()),
                );
            }
        } else if let Some(err) = error {
            ui.label(
                RichText::new("Feed unavailable")
                    .size(13.0)
                    .strong()
                    .color(theme.down()),
            );
            ui.label(RichText::new(err).size(10.0).color(theme.muted()));
        } else {
            ui.label(
                RichText::new("Awaiting data")
                    .size(14.0)
                    .strong()
                    .color(theme.muted()),
            );
            ui.label(
                RichText::new("Multi-factor market sentiment index")
                    .size(10.0)
                    .color(theme.muted()),
            );
        }
    });
}

fn draw_session_band(
    painter: &egui::Painter,
    row_rect: Rect,
    open_hour: u32,
    close_hour: u32,
    color: Color32,
) {
    let to_x = |h: f32| row_rect.left() + (h / 24.0) * row_rect.width();
    if open_hour < close_hour {
        let seg = Rect::from_min_max(
            Pos2::new(to_x(open_hour as f32), row_rect.top()),
            Pos2::new(to_x(close_hour as f32), row_rect.bottom()),
        );
        painter.rect_filled(seg, CornerRadius::same(3), color);
    } else {
        let seg_a = Rect::from_min_max(
            Pos2::new(to_x(open_hour as f32), row_rect.top()),
            Pos2::new(to_x(24.0), row_rect.bottom()),
        );
        let seg_b = Rect::from_min_max(
            Pos2::new(to_x(0.0), row_rect.top()),
            Pos2::new(to_x(close_hour as f32), row_rect.bottom()),
        );
        painter.rect_filled(seg_a, CornerRadius::same(3), color);
        painter.rect_filled(seg_b, CornerRadius::same(3), color);
    }
}

fn render_sessions_card(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    sessions: &MarketSessionsSnapshot,
    card_w: f32,
    card_h: f32,
) {
    render_fixed_card(ui, theme, card_w, card_h, |ui, inner_w| {
        card_header(
            ui,
            theme,
            "Market Sessions",
            Some((
                sessions.utc_clock.as_str(),
                theme.s1(),
                theme.brand_blue_tint(),
            )),
        );

        let headline_col = if sessions.is_weekend {
            theme.warn()
        } else if sessions.overlap_active {
            theme.up()
        } else {
            theme.text()
        };
        ui.label(
            RichText::new(&sessions.headline)
                .size(11.0)
                .strong()
                .color(headline_col),
        );
        ui.add_space(5.0);

        let tl_w = (inner_w - 2.0).max(80.0);
        let label_w = 34.0_f32;
        let row_h = 6.0_f32;
        let row_gap = 3.0_f32;
        let bar_total_h = row_h * 4.0 + row_gap * 3.0 + 2.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(tl_w, bar_total_h), Sense::hover());
        let p = ui.painter();
        let track_left = rect.left() + label_w;
        let track_w = (rect.width() - label_w).max(40.0);

        let overlap_rect = Rect::from_min_max(
            Pos2::new(track_left + (12.0 / 24.0) * track_w, rect.top()),
            Pos2::new(
                track_left + (16.0 / 24.0) * track_w,
                rect.top() + row_h * 4.0 + row_gap * 3.0,
            ),
        );
        p.rect_filled(
            overlap_rect,
            CornerRadius::same(2),
            theme.up().gamma_multiply(0.14),
        );

        for (idx, band) in sessions.bands.iter().enumerate() {
            let y = rect.top() + idx as f32 * (row_h + row_gap);
            p.text(
                Pos2::new(rect.left(), y + row_h * 0.5),
                egui::Align2::LEFT_CENTER,
                band.short,
                egui::FontId::proportional(9.5),
                if band.active {
                    theme.text()
                } else {
                    theme.muted()
                },
            );
            let row_rect = Rect::from_min_size(Pos2::new(track_left, y), egui::vec2(track_w, row_h));
            p.rect_filled(row_rect, CornerRadius::same(3), theme.bar());
            let band_col = if band.active {
                if band.short == "LON" || band.short == "NY" {
                    theme.up()
                } else {
                    theme.s1()
                }
            } else {
                theme.line()
            };
            draw_session_band(p, row_rect, band.open_hour_utc, band.close_hour_utc, band_col);
        }

        let now_x = track_left + (sessions.utc_hour_fraction / 24.0) * track_w;
        p.line_segment(
            [
                Pos2::new(now_x, rect.top() - 1.0),
                Pos2::new(now_x, rect.top() + row_h * 4.0 + row_gap * 3.0 + 1.0),
            ],
            Stroke::new(1.5, theme.text()),
        );

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(
                RichText::new(&sessions.next_transition_label)
                    .size(10.0)
                    .monospace()
                    .color(theme.text_2()),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new("00  06  12  18  24")
                        .size(9.5)
                        .monospace()
                        .color(theme.muted()),
                );
            });
        });
    });
}

#[allow(clippy::too_many_arguments)]
pub fn render_regime_strip(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    avail_w: f32,
    card_h: f32,
    us_liquidity: Option<&UsLiquidityView>,
    us_liquidity_error: Option<&str>,
    treasury: Option<&WatchlistRow>,
    fear_greed: Option<&FearGreedView>,
    fear_greed_error: Option<&str>,
    sessions: &MarketSessionsSnapshot,
) {
    let gap = 10.0_f32;
    if avail_w >= 1000.0 {
        let card_w = ((avail_w - gap * 3.0) / 4.0).floor().max(180.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            render_liquidity_card(ui, theme, us_liquidity, us_liquidity_error, card_w, card_h);
            render_treasury_card(ui, theme, treasury, card_w, card_h);
            render_fear_greed_card(ui, theme, fear_greed, fear_greed_error, card_w, card_h);
            render_sessions_card(ui, theme, sessions, card_w, card_h);
        });
    } else {
        let card_w = ((avail_w - gap) / 2.0).floor().max(140.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            render_liquidity_card(ui, theme, us_liquidity, us_liquidity_error, card_w, card_h);
            render_treasury_card(ui, theme, treasury, card_w, card_h);
        });
        ui.add_space(gap);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            render_fear_greed_card(ui, theme, fear_greed, fear_greed_error, card_w, card_h);
            render_sessions_card(ui, theme, sessions, card_w, card_h);
        });
    }
}
