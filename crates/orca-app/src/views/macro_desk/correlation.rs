use std::collections::HashSet;

use chrono::DateTime;
use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Layout, Margin, Pos2, Rect,
    RichText, Sense, Shape, Stroke,
};

use super::analytics::{describe_correlation, CorrelationMatrix, NormalizedSeries};
use super::MacroDeskAction;
use crate::theme::{OrcaTheme, ResolvedTheme};

const MATRIX_COL_HDR_H: f32 = 24.0;
const MATRIX_CELL_H: f32 = 34.0;
const MATRIX_GAP: f32 = 3.0;

pub fn correlation_matrix_card_height(row_count: usize, has_selected_pair: bool) -> f32 {
    if row_count == 0 {
        return 80.0;
    }
    let grid_h =
        MATRIX_COL_HDR_H + row_count as f32 * MATRIX_CELL_H + (row_count - 1) as f32 * MATRIX_GAP;
    let legend_h = 22.0;
    let footer_h = if has_selected_pair { 40.0 } else { 0.0 };
    20.0 + 28.0 + grid_h + legend_h + footer_h + 6.0
}

fn render_fixed_panel(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    width: f32,
    height: f32,
    add_contents: impl FnOnce(&mut egui::Ui, f32),
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(10), theme.panel());
    p.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, theme.line()),
        egui::StrokeKind::Inside,
    );
    let inner_rect = rect.shrink2(egui::vec2(12.0, 10.0));
    let inner_w = inner_rect.width().max(120.0);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(inner_rect.intersect(ui.clip_rect()));
    add_contents(&mut child, inner_w);
}

fn series_color(theme: &OrcaTheme, idx: usize) -> Color32 {
    if theme.resolved() == ResolvedTheme::Dark {
        const DARK_PALETTE: [Color32; 6] = [
            Color32::from_rgb(0x5b, 0x9c, 0xf6),
            Color32::from_rgb(0xf4, 0xc1, 0x6b),
            Color32::from_rgb(0x08, 0xa8, 0x8a),
            Color32::from_rgb(0xc6, 0x8b, 0xff),
            Color32::from_rgb(0xf7, 0x52, 0x5f),
            Color32::from_rgb(0x9a, 0xd8, 0x5c),
        ];
        DARK_PALETTE[idx % DARK_PALETTE.len()]
    } else {
        const LIGHT_PALETTE: [Color32; 6] = [
            Color32::from_rgb(0x1e, 0x53, 0xe5),
            Color32::from_rgb(0x9f, 0x5e, 0x00),
            Color32::from_rgb(0x06, 0x76, 0x63),
            Color32::from_rgb(0x6e, 0x36, 0xb5),
            Color32::from_rgb(0xc4, 0x23, 0x33),
            Color32::from_rgb(0x3a, 0x72, 0x16),
        ];
        LIGHT_PALETTE[idx % LIGHT_PALETTE.len()]
    }
}

fn blend_color(base: Color32, target: Color32, t: f32) -> Color32 {
    let f = t.clamp(0.0, 1.0);
    let lerp = |a: u8, b: u8| -> u8 {
        (a as f32 + (b as f32 - a as f32) * f)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(
        lerp(base.r(), target.r()),
        lerp(base.g(), target.g()),
        lerp(base.b(), target.b()),
    )
}

fn cell_fill_and_fg(theme: &OrcaTheme, is_diag: bool, value: Option<f64>) -> (Color32, Color32) {
    if is_diag {
        return (theme.bar(), theme.muted());
    }
    let Some(r) = value else {
        return (theme.bar(), theme.muted());
    };
    let intensity = r.abs() as f32;
    let is_dark = theme.resolved() == ResolvedTheme::Dark;
    let target = if r >= 0.0 {
        if is_dark {
            Color32::from_rgb(0x08, 0x7a, 0x53)
        } else {
            Color32::from_rgb(0x06, 0x76, 0x63)
        }
    } else if is_dark {
        Color32::from_rgb(0x99, 0x1f, 0x29)
    } else {
        Color32::from_rgb(0xc4, 0x23, 0x33)
    };
    let bg = blend_color(theme.panel(), target, 0.14 + intensity * 0.72);
    let fg = if intensity >= 0.58 {
        Color32::WHITE
    } else {
        theme.text()
    };
    (bg, fg)
}

#[allow(clippy::too_many_arguments)]
pub fn render_correlation_matrix_card(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    matrix: &CorrelationMatrix,
    selected_pair: &mut Option<(String, String)>,
    horizon_label: &str,
    loaded_count: usize,
    total_count: usize,
    offline_preview: bool,
    width: f32,
    height: f32,
    actions: &mut Vec<MacroDeskAction>,
) {
    render_fixed_panel(ui, theme, width, height, |ui, inner_w| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(
                RichText::new("Cross-Asset Correlation")
                    .size(13.0)
                    .strong()
                    .color(theme.text()),
            );
            Frame::NONE
                .fill(theme.bar())
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(7, 2))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("{horizon_label} log returns"))
                            .size(10.0)
                            .color(theme.muted()),
                    );
                });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (badge_txt, badge_fg, badge_bg) = if offline_preview {
                    ("Preview".to_string(), theme.warn(), theme.warn_bg())
                } else if loaded_count == total_count && total_count > 0 {
                    (
                        format!("{loaded_count}/{total_count} Live"),
                        theme.up(),
                        theme.up_bg(),
                    )
                } else {
                    (
                        format!("Syncing {loaded_count}/{total_count}"),
                        theme.warn(),
                        theme.warn_bg(),
                    )
                };
                Frame::NONE
                    .fill(badge_bg)
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(7, 2))
                    .show(ui, |ui| {
                        ui.label(RichText::new(badge_txt).size(9.5).strong().color(badge_fg));
                    });
            });
        });
        ui.add_space(6.0);

        let n = matrix.labels.len();
        if n == 0 {
            ui.label(
                RichText::new("No basket instruments configured.")
                    .size(11.5)
                    .color(theme.muted()),
            );
            return;
        }

        let row_lbl_w = 52.0_f32;
        let grid_w = (inner_w - row_lbl_w).max(120.0);
        let cell_w = ((grid_w - MATRIX_GAP * (n as f32 - 1.0)) / n as f32)
            .floor()
            .max(28.0);
        let total_h =
            MATRIX_COL_HDR_H + n as f32 * MATRIX_CELL_H + (n.saturating_sub(1)) as f32 * MATRIX_GAP;

        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(inner_w, total_h), Sense::click_and_drag());
        let p = ui.painter();
        let pointer_pos = resp.hover_pos();
        let clicked = resp.clicked();
        let mut tooltip_text: Option<String> = None;
        let mut pointer_interactive = false;

        for (col, label) in matrix.labels.iter().enumerate() {
            let x = rect.left() + row_lbl_w + col as f32 * (cell_w + MATRIX_GAP);
            let hdr_rect = Rect::from_min_size(
                Pos2::new(x, rect.top()),
                egui::vec2(cell_w, MATRIX_COL_HDR_H),
            );
            let hovered = pointer_pos.is_some_and(|pos| hdr_rect.contains(pos));
            if hovered {
                pointer_interactive = true;
                p.rect_filled(hdr_rect, CornerRadius::same(6), theme.bar());
                tooltip_text = Some(format!("Open {} in Alpha (F2)", matrix.symbols[col]));
                if clicked {
                    actions.push(MacroDeskAction::OpenSymbolInAlpha(
                        matrix.symbols[col].clone(),
                    ));
                }
            }
            p.text(
                hdr_rect.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(10.5),
                if hovered {
                    theme.s1()
                } else {
                    theme.text_2()
                },
            );
        }

        for row in 0..n {
            let y = rect.top() + MATRIX_COL_HDR_H + row as f32 * (MATRIX_CELL_H + MATRIX_GAP);
            let lbl_rect = Rect::from_min_size(
                Pos2::new(rect.left(), y),
                egui::vec2(row_lbl_w - 6.0, MATRIX_CELL_H),
            );
            let lbl_hover = pointer_pos.is_some_and(|pos| lbl_rect.contains(pos));
            if lbl_hover {
                pointer_interactive = true;
                p.rect_filled(lbl_rect, CornerRadius::same(6), theme.bar());
                tooltip_text = Some(format!("Open {} in Alpha (F2)", matrix.symbols[row]));
                if clicked {
                    actions.push(MacroDeskAction::OpenSymbolInAlpha(
                        matrix.symbols[row].clone(),
                    ));
                }
            }
            p.text(
                Pos2::new(lbl_rect.right() - 4.0, lbl_rect.center().y),
                Align2::RIGHT_CENTER,
                &matrix.labels[row],
                FontId::proportional(10.5),
                if lbl_hover {
                    theme.s1()
                } else {
                    theme.text_2()
                },
            );

            for col in 0..n {
                let x = rect.left() + row_lbl_w + col as f32 * (cell_w + MATRIX_GAP);
                let cell_rect =
                    Rect::from_min_size(Pos2::new(x, y), egui::vec2(cell_w, MATRIX_CELL_H));
                let is_diag = row == col;
                let entry = matrix.cells[row][col];
                let val = entry.map(|(r, _)| r);
                let (fill, fg) = cell_fill_and_fg(theme, is_diag, val);
                let sym_a = &matrix.symbols[row];
                let sym_b = &matrix.symbols[col];
                let is_selected = selected_pair.as_ref().is_some_and(|(a, b)| {
                    (a == sym_a && b == sym_b) || (a == sym_b && b == sym_a)
                });

                p.rect_filled(cell_rect, CornerRadius::same(6), fill);
                let hovered = pointer_pos.is_some_and(|pos| cell_rect.contains(pos));
                if is_selected {
                    p.rect_stroke(
                        cell_rect,
                        CornerRadius::same(6),
                        Stroke::new(1.8, theme.s1()),
                        egui::StrokeKind::Inside,
                    );
                } else if hovered {
                    p.rect_stroke(
                        cell_rect,
                        CornerRadius::same(6),
                        Stroke::new(1.2, theme.text()),
                        egui::StrokeKind::Inside,
                    );
                }

                let txt = match (is_diag, entry) {
                    (true, _) => "1.00".to_string(),
                    (false, Some((r, _))) => format!("{r:+.2}"),
                    (false, None) if loaded_count < total_count && !offline_preview => {
                        "…".to_string()
                    }
                    (false, None) => "—".to_string(),
                };
                p.text(
                    cell_rect.center(),
                    Align2::CENTER_CENTER,
                    txt,
                    FontId::monospace(11.0),
                    fg,
                );

                if hovered {
                    if !is_diag {
                        pointer_interactive = true;
                    }
                    tooltip_text = Some(match entry {
                        Some((r, samples)) => format!(
                            "{sym_a} vs {sym_b}\nr = {r:+.3} ({samples} returns)\n{}",
                            describe_correlation(r)
                        ),
                        None => format!("{sym_a} vs {sym_b}\nInsufficient overlapping bars"),
                    });
                    if clicked && !is_diag {
                        *selected_pair = Some((sym_a.clone(), sym_b.clone()));
                    }
                }
            }
        }

        if pointer_interactive {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if let Some(tip) = tooltip_text {
            resp.on_hover_text(tip);
        }

        // Compact diverging scale legend
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new("-1.0 Inverse").size(9.5).color(theme.muted()));
            let stops = [-1.0_f64, -0.5, 0.0, 0.5, 1.0];
            for s in stops {
                let (swatch, _) = cell_fill_and_fg(theme, s == 0.0, Some(s));
                let (sr, _) = ui.allocate_exact_size(egui::vec2(16.0, 6.0), Sense::hover());
                ui.painter().rect_filled(sr, CornerRadius::same(2), swatch);
            }
            ui.label(
                RichText::new("+1.0 Correlated")
                    .size(9.5)
                    .color(theme.muted()),
            );
        });

        if let Some((sym_a, sym_b)) = selected_pair.clone() {
            ui.add_space(6.0);
            let pair_info = matrix
                .symbols
                .iter()
                .position(|s| s == &sym_a)
                .zip(matrix.symbols.iter().position(|s| s == &sym_b))
                .and_then(|(i, j)| matrix.cells[i][j]);
            Frame::NONE
                .fill(theme.bar_2())
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let summary = match pair_info {
                            Some((r, n)) => format!(
                                "{sym_a} / {sym_b} · r={r:+.2} ({n} bars, {})",
                                describe_correlation(r)
                            ),
                            None => format!("{sym_a} / {sym_b} · waiting for overlap"),
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(summary)
                                    .size(10.0)
                                    .strong()
                                    .color(theme.text_2()),
                            )
                            .truncate(),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let clear_btn = egui::Button::new(
                                RichText::new("×").size(11.5).color(theme.muted()),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(6));
                            if ui
                                .add(clear_btn)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text("Clear selection")
                                .clicked()
                            {
                                *selected_pair = None;
                            }
                            let short_b: String = sym_b.chars().take(6).collect();
                            let open_b = egui::Button::new(
                                RichText::new(format!("Open {short_b}"))
                                    .size(10.0)
                                    .strong()
                                    .color(theme.s1()),
                            )
                            .fill(theme.brand_blue_tint())
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(6));
                            if ui
                                .add(open_b)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                actions.push(MacroDeskAction::OpenSymbolInAlpha(sym_b));
                            }
                            let short_a: String = sym_a.chars().take(6).collect();
                            let open_a = egui::Button::new(
                                RichText::new(format!("Open {short_a}"))
                                    .size(10.0)
                                    .strong()
                                    .color(theme.s1()),
                            )
                            .fill(theme.brand_blue_tint())
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(6));
                            if ui
                                .add(open_a)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                actions.push(MacroDeskAction::OpenSymbolInAlpha(sym_a));
                            }
                        });
                    });
                });
        }
    });
}

#[allow(clippy::too_many_arguments)]
pub fn render_relative_performance_card(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    normalized: &[NormalizedSeries],
    hidden_symbols: &mut HashSet<String>,
    horizon_label: &str,
    offline_preview: bool,
    width: f32,
    height: f32,
) {
    render_fixed_panel(ui, theme, width, height, |ui, inner_w| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Relative Performance (%)")
                    .size(13.0)
                    .strong()
                    .color(theme.text()),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let tag = if offline_preview {
                    format!("Preview · {horizon_label}")
                } else {
                    format!("Shared window · {horizon_label}")
                };
                Frame::NONE
                    .fill(theme.bar())
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(7, 2))
                    .show(ui, |ui| {
                        ui.label(RichText::new(tag).size(9.5).color(theme.muted()));
                    });
            });
        });
        ui.add_space(6.0);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
            for (idx, s) in normalized.iter().enumerate() {
                let hidden = hidden_symbols.contains(&s.symbol);
                let col = if s.stale {
                    theme.muted()
                } else {
                    series_color(theme, idx)
                };
                let label = if s.stale {
                    format!("{} Stale", s.short_label)
                } else {
                    let sign = if s.latest_pct >= 0.0 { "+" } else { "" };
                    format!("{} {sign}{:.2}%", s.short_label, s.latest_pct)
                };
                let font = FontId::monospace(10.0);
                let fg = if hidden || s.stale {
                    theme.muted()
                } else {
                    theme.text()
                };
                let galley = ui
                    .painter()
                    .layout_no_wrap(label.clone(), font.clone(), fg);
                let chip_w = 22.0 + galley.size().x + 8.0;
                let (chip_rect, chip_resp) =
                    ui.allocate_exact_size(egui::vec2(chip_w, 22.0), Sense::click());
                let bg = if hidden || s.stale {
                    Color32::TRANSPARENT
                } else if chip_resp.hovered() {
                    theme.sel()
                } else {
                    theme.bar()
                };
                let cp = ui.painter();
                cp.rect_filled(chip_rect, CornerRadius::same(11), bg);
                cp.rect_stroke(
                    chip_rect,
                    CornerRadius::same(11),
                    Stroke::new(
                        1.0,
                        if hidden || s.stale {
                            theme.line()
                        } else {
                            Color32::TRANSPARENT
                        },
                    ),
                    egui::StrokeKind::Inside,
                );
                cp.circle_filled(
                    Pos2::new(chip_rect.left() + 10.0, chip_rect.center().y),
                    3.2,
                    col,
                );
                cp.text(
                    Pos2::new(chip_rect.left() + 18.0, chip_rect.center().y),
                    Align2::LEFT_CENTER,
                    label,
                    font,
                    fg,
                );

                let hover = if s.stale {
                    "Outside active correlation window (excluded from plot)"
                } else {
                    "Toggle series visibility"
                };
                if chip_resp
                    .on_hover_cursor(if s.stale {
                        CursorIcon::Default
                    } else {
                        CursorIcon::PointingHand
                    })
                    .on_hover_text(hover)
                    .clicked()
                    && !s.stale
                {
                    if hidden {
                        hidden_symbols.remove(&s.symbol);
                    } else {
                        hidden_symbols.insert(s.symbol.clone());
                    }
                }
            }
        });
        ui.add_space(6.0);

        let chart_h = ui.available_height().max(120.0);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(inner_w, chart_h), Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(8), theme.canvas());
        p.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0, theme.line_2()),
            egui::StrokeKind::Inside,
        );

        let visible: Vec<(usize, &NormalizedSeries)> = normalized
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.stale && !hidden_symbols.contains(&s.symbol) && s.points.len() >= 2)
            .collect();

        if visible.is_empty() {
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                if normalized.is_empty() {
                    "Waiting for basket candle data..."
                } else {
                    "No active in-window series visible. Click a legend chip above."
                },
                FontId::proportional(11.5),
                theme.muted(),
            );
            return;
        }

        let mut min_ts = i64::MAX;
        let mut max_ts = i64::MIN;
        let mut min_v = 0.0_f64;
        let mut max_v = 0.0_f64;
        for (_, s) in &visible {
            for &(ts, v) in &s.points {
                min_ts = min_ts.min(ts);
                max_ts = max_ts.max(ts);
                min_v = min_v.min(v);
                max_v = max_v.max(v);
            }
        }
        let span_v = (max_v - min_v).max(0.5);
        min_v -= span_v * 0.12;
        max_v += span_v * 0.12;
        let span_ts = (max_ts - min_ts).max(1) as f32;

        let pad_left = 48.0_f32;
        let pad_right = 46.0_f32;
        let pad_top = 12.0_f32;
        let pad_bot = 20.0_f32;
        let plot = Rect::from_min_max(
            Pos2::new(rect.left() + pad_left, rect.top() + pad_top),
            Pos2::new(
                (rect.right() - pad_right).max(rect.left() + pad_left + 40.0),
                (rect.bottom() - pad_bot).max(rect.top() + pad_top + 40.0),
            ),
        );

        let map_x = |ts: i64| plot.left() + ((ts - min_ts) as f32 / span_ts) * plot.width();
        let map_y = |v: f64| {
            let norm = ((v - min_v) / (max_v - min_v)) as f32;
            plot.bottom() - norm * plot.height()
        };

        for frac in [0.0_f64, 0.5, 1.0] {
            let val = min_v + (max_v - min_v) * frac;
            let y = map_y(val);
            p.line_segment(
                [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
                Stroke::new(1.0, theme.line_2()),
            );
            let sign = if val > 0.005 { "+" } else { "" };
            p.text(
                Pos2::new(plot.left() - 6.0, y),
                Align2::RIGHT_CENTER,
                format!("{sign}{val:.1}%"),
                FontId::monospace(9.5),
                theme.muted(),
            );
        }

        if min_v <= 0.0 && max_v >= 0.0 {
            let zero_y = map_y(0.0);
            let mut x = plot.left();
            while x < plot.right() {
                let x2 = (x + 5.0).min(plot.right());
                p.line_segment(
                    [Pos2::new(x, zero_y), Pos2::new(x2, zero_y)],
                    Stroke::new(1.0, theme.muted()),
                );
                x += 9.0;
            }
        }

        let format_ts = |ts: i64| {
            DateTime::from_timestamp(ts, 0)
                .map(|dt| dt.format("%d %b %H:%M").to_string())
                .unwrap_or_default()
        };
        let mid_ts = min_ts + (max_ts - min_ts) / 2;
        p.text(
            Pos2::new(plot.left(), rect.bottom() - 4.0),
            Align2::LEFT_BOTTOM,
            format_ts(min_ts),
            FontId::monospace(9.5),
            theme.muted(),
        );
        p.text(
            Pos2::new(plot.center().x, rect.bottom() - 4.0),
            Align2::CENTER_BOTTOM,
            format_ts(mid_ts),
            FontId::monospace(9.5),
            theme.muted(),
        );
        p.text(
            Pos2::new(plot.right(), rect.bottom() - 4.0),
            Align2::RIGHT_BOTTOM,
            format_ts(max_ts),
            FontId::monospace(9.5),
            theme.muted(),
        );

        let plot_painter = p.with_clip_rect(plot.intersect(ui.clip_rect()));
        let mut end_tags: Vec<(f32, String, Color32)> = Vec::with_capacity(visible.len());
        for (idx, s) in &visible {
            let col = series_color(theme, *idx);
            let pts: Vec<Pos2> = s
                .points
                .iter()
                .map(|&(ts, v)| Pos2::new(map_x(ts), map_y(v)))
                .collect();
            plot_painter.add(Shape::line(pts.clone(), Stroke::new(2.0, col)));
            if let Some(&last_pt) = pts.last() {
                plot_painter.circle_filled(last_pt, 3.2, col);
                let y = last_pt.y.clamp(plot.top() + 5.0, plot.bottom() - 5.0);
                end_tags.push((y, s.short_label.clone(), col));
            }
        }

        end_tags.sort_by(|a, b| a.0.total_cmp(&b.0));
        let min_gap = 12.0_f32;
        let top_lim = plot.top() + 5.0;
        let bot_lim = plot.bottom() - 5.0;
        let mut ys: Vec<f32> = end_tags.iter().map(|(y, _, _)| *y).collect();
        for i in 1..ys.len() {
            if ys[i] < ys[i - 1] + min_gap {
                ys[i] = ys[i - 1] + min_gap;
            }
        }
        if let Some(last) = ys.last_mut() {
            if *last > bot_lim {
                let shift = *last - bot_lim;
                for y in &mut ys {
                    *y -= shift;
                }
            }
        }
        for (i, (_, lbl, col)) in end_tags.into_iter().enumerate() {
            let y = ys[i].clamp(top_lim, bot_lim);
            p.text(
                Pos2::new(plot.right() + 6.0, y),
                Align2::LEFT_CENTER,
                lbl,
                FontId::proportional(9.5),
                col,
            );
        }

        if let Some(pos) = resp.hover_pos() {
            if plot.contains(pos) {
                let ratio = ((pos.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
                let target_ts = min_ts + (ratio * span_ts) as i64;
                let cx = map_x(target_ts);
                p.line_segment(
                    [Pos2::new(cx, plot.top()), Pos2::new(cx, plot.bottom())],
                    Stroke::new(1.0, theme.s1().gamma_multiply(0.7)),
                );

                let mut readouts: Vec<(&str, f64, i64, Color32)> = visible
                    .iter()
                    .filter_map(|(idx, s)| {
                        s.points
                            .iter()
                            .min_by_key(|(ts, _)| (ts - target_ts).abs())
                            .map(|(ts, v)| (s.short_label.as_str(), *v, *ts, series_color(theme, *idx)))
                    })
                    .collect();
                for &(_, v, ts, col) in &readouts {
                    let pt = Pos2::new(map_x(ts), map_y(v));
                    plot_painter.circle_filled(pt, 3.6, col);
                    plot_painter.circle_stroke(pt, 3.6, Stroke::new(1.0, theme.panel()));
                }
                readouts.sort_by(|a, b| b.1.total_cmp(&a.1));

                let ts_label = DateTime::from_timestamp(target_ts, 0)
                    .map(|dt| dt.format("%d %b %H:%M UTC").to_string())
                    .unwrap_or_else(|| target_ts.to_string());
                let mut tip_lines = vec![ts_label];
                for (lbl, v, _, _) in readouts {
                    let sign = if v >= 0.0 { "+" } else { "" };
                    tip_lines.push(format!("{lbl}: {sign}{v:.2}%"));
                }
                resp.on_hover_text(tip_lines.join("\n"));
            }
        }
    });
}
