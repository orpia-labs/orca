use std::collections::BTreeMap;

use egui::{
    vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Label, Layout, Margin,
    Pos2, RichText, Sense, Stroke,
};
use orca_econ::analytics::{
    cagr, linear_regression, lttb_downsample, max_drawdown, rebase_index, sma, yoy_growth, z_score,
};
use orca_econ::models::Observation;

use super::{
    panel::{
        card, country_name, empty_state, format_econ_value, pill_button, soft_pill_button,
        split_layout, status_pill, table_row,
    },
    EconDeskAction, EconDeskState, Feed, SeriesTransform,
};
use crate::theme::{OrcaTheme, ResolvedTheme};

const PRESET_COUNTRIES: [&str; 10] = [
    "USA", "IDN", "CHN", "JPN", "DEU", "GBR", "IND", "BRA", "SGP", "KOR",
];

fn country_color(theme: &OrcaTheme, idx: usize) -> Color32 {
    if theme.resolved() == ResolvedTheme::Dark {
        const P: [Color32; 6] = [
            Color32::from_rgb(0x5b, 0x9c, 0xf6),
            Color32::from_rgb(0x08, 0xa8, 0x8a),
            Color32::from_rgb(0xf4, 0xc1, 0x6b),
            Color32::from_rgb(0xc6, 0x8b, 0xff),
            Color32::from_rgb(0xf7, 0x52, 0x5f),
            Color32::from_rgb(0x9a, 0xd8, 0x5c),
        ];
        P[idx % P.len()]
    } else {
        const P: [Color32; 6] = [
            Color32::from_rgb(0x1e, 0x53, 0xe5),
            Color32::from_rgb(0x06, 0x76, 0x63),
            Color32::from_rgb(0x9f, 0x5e, 0x00),
            Color32::from_rgb(0x6e, 0x36, 0xb5),
            Color32::from_rgb(0xc4, 0x23, 0x33),
            Color32::from_rgb(0x3a, 0x72, 0x16),
        ];
        P[idx % P.len()]
    }
}

fn format_axis_val(val: f64) -> String {
    if val.abs() >= 1e12 {
        format!("{:.1}T", val / 1e12)
    } else if val.abs() >= 1e9 {
        format!("{:.1}B", val / 1e9)
    } else if val.abs() >= 1e6 {
        format!("{:.1}M", val / 1e6)
    } else if val.abs() >= 1e4 {
        format!("{:.1}K", val / 1e3)
    } else {
        format!("{val:.1}")
    }
}

type PlottedSeries = (String, Vec<(f64, Option<f64>)>, Color32);

pub fn render(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut EconDeskState,
    actions: &mut Vec<EconDeskAction>,
) {
    let obs_arc = std::sync::Arc::clone(&state.observations);
    let mut grouped: BTreeMap<String, Vec<&Observation>> = BTreeMap::new();
    for o in obs_arc.iter() {
        if o.indicator_code == state.selected_indicator
            && state
                .selected_countries
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&o.country_iso3))
        {
            grouped.entry(o.country_iso3.clone()).or_default().push(o);
        }
    }
    for rows in grouped.values_mut() {
        rows.sort_by_key(|o| o.observation_date);
    }

    let snapshot_rows: Vec<(String, Option<String>, Option<String>, usize)> = state
        .selected_countries
        .iter()
        .enumerate()
        .map(|(idx, code)| {
            let latest = grouped.get(code).and_then(|rows| {
                rows.iter()
                    .rev()
                    .find(|o| o.value.is_some_and(f64::is_finite))
            });
            let date = latest.map(|o| o.observation_date.format("%Y").to_string());
            let formatted = latest.map(|o| format_econ_value(o.value.unwrap(), &o.unit));
            (code.clone(), date, formatted, idx)
        })
        .collect();

    let color_lookup: BTreeMap<String, Color32> = grouped
        .keys()
        .enumerate()
        .map(|(idx, k)| (k.clone(), country_color(theme, idx)))
        .collect();

    let indicator_title = state
        .indicators
        .iter()
        .find(|m| m.code == state.selected_indicator)
        .map(|m| m.name.clone())
        .unwrap_or_else(|| state.selected_indicator.clone());

    let sync_enabled = !state.offline_mode && !state.preview;

    let mut ctx = (state, actions);
    split_layout(
        ui,
        920.0,
        0.28,
        250.0,
        310.0,
        12.0,
        &mut ctx,
        |ui, (state, actions)| {
            card(ui, theme, "Indicators", Some("World Bank catalog"), |_| {}, |ui| {
                // Search filter input
                let search_w = ui.available_width().max(80.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let has_q = !state.indicator_query.is_empty();
                    let edit_w = (search_w - if has_q { 28.0 } else { 0.0 }).max(60.0);
                    ui.add_sized(
                        vec2(edit_w, 26.0),
                        egui::TextEdit::singleline(&mut state.indicator_query)
                            .hint_text("Filter indicators..."),
                    );
                    if has_q
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new("x").size(10.5).color(theme.muted()),
                                )
                                .fill(theme.bar())
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(6))
                                .min_size(vec2(24.0, 26.0)),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                    {
                        state.indicator_query.clear();
                    }
                });

                let q = state.indicator_query.trim().to_ascii_lowercase();
                let filtered: Vec<_> = state
                    .indicators
                    .iter()
                    .filter(|ind| {
                        q.is_empty()
                            || ind.name.to_ascii_lowercase().contains(&q)
                            || ind.code.to_ascii_lowercase().contains(&q)
                            || ind.category.to_ascii_lowercase().contains(&q)
                    })
                    .cloned()
                    .collect();

                const ROW_H: f32 = 42.0;
                const ROW_GAP: f32 = 4.0;
                let visible_rows = filtered.len().clamp(1, 5);
                let list_h = if filtered.is_empty() {
                    36.0
                } else {
                    visible_rows as f32 * ROW_H
                        + visible_rows.saturating_sub(1) as f32 * ROW_GAP
                        + 6.0
                };
                let gutter = if filtered.len() > 5 { 10.0 } else { 0.0 };

                egui::ScrollArea::vertical()
                    .id_salt("econ_ind_list")
                    .min_scrolled_height(list_h)
                    .max_height(240.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = ROW_GAP;
                        if filtered.is_empty() {
                            ui.small("No indicators match this filter.");
                        }
                        let item_w = (ui.available_width() - gutter).max(80.0);
                        for ind in &filtered {
                            let active = state.selected_indicator == ind.code;
                            let (rect, resp) =
                                ui.allocate_exact_size(vec2(item_w, ROW_H), Sense::click());
                            let p = ui.painter();
                            let bg = if active {
                                theme.sel()
                            } else if resp.hovered() {
                                theme.bar_2()
                            } else {
                                Color32::TRANSPARENT
                            };
                            p.rect_filled(rect, CornerRadius::same(7), bg);
                            if resp.has_focus() {
                                p.rect_stroke(
                                    rect,
                                    CornerRadius::same(7),
                                    Stroke::new(1.0, theme.s1()),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            let inner = rect.shrink2(vec2(8.0, 5.0));
                            let top = egui::Rect::from_min_max(inner.min, inner.right_center());
                            let bot = egui::Rect::from_min_max(inner.left_center(), inner.max);
                            p.with_clip_rect(p.clip_rect().intersect(top)).text(
                                Align2::LEFT_CENTER.pos_in_rect(&top),
                                Align2::LEFT_CENTER,
                                &ind.name,
                                FontId::proportional(11.5),
                                if active { theme.s1() } else { theme.text() },
                            );
                            p.with_clip_rect(p.clip_rect().intersect(bot)).text(
                                Align2::LEFT_CENTER.pos_in_rect(&bot),
                                Align2::LEFT_CENTER,
                                format!("{} · {}", ind.code, ind.category),
                                FontId::proportional(9.5),
                                theme.muted(),
                            );
                            if resp
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(format!("{} ({})", ind.name, ind.code))
                                .clicked()
                                && !active
                            {
                                state.selected_indicator = ind.code.clone();
                                actions.push(EconDeskAction::LoadLocal {
                                    dataset_id: state.selected_dataset.clone(),
                                    countries: state.selected_countries.clone(),
                                    indicator: state.selected_indicator.clone(),
                                });
                            }
                        }
                    });

                ui.add_space(2.0);
                let div_w = ui.available_width().max(60.0);
                let (div_r, _) = ui.allocate_exact_size(vec2(div_w, 1.0), Sense::hover());
                ui.painter().line_segment(
                    [div_r.left_center(), div_r.right_center()],
                    Stroke::new(1.0, theme.line_2()),
                );
                ui.add_space(2.0);

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Countries")
                            .size(11.5)
                            .strong()
                            .color(theme.text()),
                    );
                    if !state.hidden_countries.is_empty() {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Show all")
                                            .size(10.0)
                                            .color(theme.s1()),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                state.hidden_countries.clear();
                            }
                        });
                    }
                });

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
                    for code in PRESET_COUNTRIES {
                        let selected = state.selected_countries.iter().any(|c| c == code);
                        let dot = if selected {
                            color_lookup.get(code).copied()
                        } else {
                            None
                        };
                        if soft_pill_button(ui, theme, code, selected, dot) {
                            state.hidden_countries.clear();
                            if selected && state.selected_countries.len() > 1 {
                                state.selected_countries.retain(|c| c != code);
                            } else if !selected {
                                state.selected_countries.push(code.to_string());
                            }
                            actions.push(EconDeskAction::LoadLocal {
                                dataset_id: state.selected_dataset.clone(),
                                countries: state.selected_countries.clone(),
                                indicator: state.selected_indicator.clone(),
                            });
                        }
                    }
                });

                ui.add_space(2.0);
                ui.label(
                    RichText::new("Latest Snapshot (click to isolate)")
                        .size(10.0)
                        .color(theme.muted()),
                );

                for (code, year_opt, formatted_opt, idx) in &snapshot_rows {
                    let is_solo = !state.hidden_countries.is_empty()
                        && !state.hidden_countries.contains(code);
                    let is_hidden = state.hidden_countries.contains(code);
                    let dot_col = color_lookup
                        .get(code)
                        .copied()
                        .unwrap_or_else(|| country_color(theme, *idx));
                    let row_w = ui.available_width().max(80.0);
                    let row_inner_w = (row_w - 16.0).max(60.0);
                    let frame_resp = Frame::NONE
                        .fill(if is_solo { theme.sel() } else { theme.bar_2() })
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.set_width(row_inner_w);
                            ui.set_max_width(row_inner_w);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let (dr, _) =
                                    ui.allocate_exact_size(vec2(6.0, 6.0), Sense::hover());
                                let draw_dot = if is_hidden {
                                    theme.muted()
                                } else {
                                    dot_col
                                };
                                ui.painter().circle_filled(dr.center(), 3.0, draw_dot);
                                ui.label(
                                    RichText::new(code)
                                        .size(11.0)
                                        .strong()
                                        .color(if is_hidden {
                                            theme.muted()
                                        } else {
                                            theme.text()
                                        }),
                                );
                                if let Some(yr) = year_opt {
                                    ui.label(
                                        RichText::new(yr).size(9.5).color(theme.muted()),
                                    );
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let val_txt =
                                        formatted_opt.as_deref().unwrap_or("No data");
                                    ui.add(
                                        Label::new(
                                            RichText::new(val_txt)
                                                .size(11.0)
                                                .monospace()
                                                .color(if is_hidden {
                                                    theme.muted()
                                                } else {
                                                    theme.text()
                                                }),
                                        )
                                        .truncate(),
                                    );
                                });
                            });
                        })
                        .response;
                    let resp = ui.interact(
                        frame_resp.rect,
                        ui.make_persistent_id(("econ_snap_iso", code)),
                        Sense::click(),
                    );
                    if resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        if is_solo {
                            state.hidden_countries.clear();
                        } else {
                            state.hidden_countries.clear();
                            for c in &state.selected_countries {
                                if c != code {
                                    state.hidden_countries.insert(c.clone());
                                }
                            }
                        }
                    }
                }
            });
        },
        |ui, (state, actions)| {
            let sub = format!(
                "{} · World Bank Open Data (CC BY 4.0)",
                state.selected_indicator
            );
            card(ui, theme, &indicator_title, Some(&sub), |_| {}, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
                    for t in SeriesTransform::ALL {
                        if pill_button(ui, theme, t.label(), state.transform == t) {
                            state.transform = t;
                        }
                    }
                });

                if grouped.is_empty() {
                    if empty_state(
                        ui,
                        theme,
                        "No observations cached yet",
                        "Sync with your Economic Intelligence backend to load World Bank indicator history. Missing data is never fabricated.",
                        Some("Sync indicator"),
                        sync_enabled,
                    ) {
                        actions.push(EconDeskAction::SyncRemote {
                            dataset_id: state.selected_dataset.clone(),
                            countries: state.selected_countries.clone(),
                            indicator: state.selected_indicator.clone(),
                            force_full: false,
                        });
                    }
                } else {
                    let width = ui.available_width().max(120.0);
                    let chart_h = if width >= 560.0 { 320.0 } else { 230.0 };
                    let (rect, resp) =
                        ui.allocate_exact_size(vec2(width, chart_h), Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(rect, CornerRadius::same(8), theme.canvas());
                    p.rect_stroke(
                        rect,
                        CornerRadius::same(8),
                        Stroke::new(1.0, theme.line_2()),
                        egui::StrokeKind::Inside,
                    );
                    let right_pad = 60.0;
                    let plot = egui::Rect::from_min_max(
                        Pos2::new(rect.left() + 12.0, rect.top() + 18.0),
                        Pos2::new(rect.right() - right_pad, rect.bottom() - 24.0),
                    );

                    let mut transformed: Vec<PlottedSeries> = Vec::new();
                    let mut x_min = f64::INFINITY;
                    let mut x_max = f64::NEG_INFINITY;
                    let mut y_min = f64::INFINITY;
                    let mut y_max = f64::NEG_INFINITY;

                    for (idx, (country, rows)) in grouped.iter().enumerate() {
                        if state.hidden_countries.contains(country) {
                            continue;
                        }
                        let xs: Vec<f64> = rows
                            .iter()
                            .map(|o| o.observation_date.num_days_from_ce_f64())
                            .collect();
                        let raw_vals: Vec<Option<f64>> = rows.iter().map(|o| o.value).collect();
                        let ys: Vec<Option<f64>> = match state.transform {
                            SeriesTransform::Raw => raw_vals,
                            SeriesTransform::YoYPct => yoy_growth(&raw_vals, 1),
                            SeriesTransform::Rebase100 => rebase_index(&raw_vals, 100.0),
                            SeriesTransform::Sma3 => sma(&raw_vals, 3),
                            SeriesTransform::ZScore => z_score(&raw_vals),
                            SeriesTransform::LinearTrend => {
                                let pts: Vec<(f64, f64)> = xs
                                    .iter()
                                    .copied()
                                    .zip(raw_vals.iter().copied())
                                    .filter_map(|(x, y)| y.map(|v| (x, v)))
                                    .collect();
                                match linear_regression(&pts) {
                                    Some(fit) => xs
                                        .iter()
                                        .map(|x| Some(fit.slope * x + fit.intercept))
                                        .collect(),
                                    None => vec![None; xs.len()],
                                }
                            }
                        };
                        for (&x, &y) in xs.iter().zip(ys.iter()) {
                            if x < x_min {
                                x_min = x;
                            }
                            if x > x_max {
                                x_max = x;
                            }
                            if let Some(v) = y.filter(|v| v.is_finite()) {
                                if v < y_min {
                                    y_min = v;
                                }
                                if v > y_max {
                                    y_max = v;
                                }
                            }
                        }
                        let pairs: Vec<(f64, Option<f64>)> = xs.into_iter().zip(ys).collect();
                        transformed.push((country.clone(), pairs, country_color(theme, idx)));
                    }

                    if x_min.is_finite()
                        && x_max > x_min
                        && y_min.is_finite()
                        && y_max.is_finite()
                    {
                        let y_pad = ((y_max - y_min).abs() * 0.08).max(1e-6);
                        let y0 = if y_min >= 0.0 {
                            (y_min - y_pad).max(0.0)
                        } else {
                            y_min - y_pad
                        };
                        let y1 = y_max + y_pad;
                        let to_screen = |x: f64, y: f64| -> Pos2 {
                            let tx = ((x - x_min) / (x_max - x_min)) as f32;
                            let ty = ((y - y0) / (y1 - y0)) as f32;
                            Pos2::new(
                                plot.left() + tx * plot.width(),
                                plot.bottom() - ty * plot.height(),
                            )
                        };

                        for g in 0..=4 {
                            let t = g as f32 / 4.0;
                            let gy = plot.bottom() - t * plot.height();
                            p.line_segment(
                                [Pos2::new(plot.left(), gy), Pos2::new(plot.right(), gy)],
                                Stroke::new(1.0, theme.line_2()),
                            );
                            let val = y0 + (y1 - y0) * t as f64;
                            p.text(
                                Pos2::new(rect.right() - 6.0, gy),
                                Align2::RIGHT_CENTER,
                                format_axis_val(val),
                                FontId::monospace(9.5),
                                theme.muted(),
                            );
                        }

                        let x_mid = (x_min + x_max) * 0.5;
                        for (x, align) in [
                            (x_min, Align2::LEFT_TOP),
                            (x_mid, Align2::CENTER_TOP),
                            (x_max, Align2::RIGHT_TOP),
                        ] {
                            if align == Align2::CENTER_TOP && plot.width() < 240.0 {
                                continue;
                            }
                            if let Some(date) =
                                chrono::NaiveDate::from_num_days_from_ce_opt(x as i32)
                            {
                                p.text(
                                    Pos2::new(to_screen(x, y0).x, plot.bottom() + 4.0),
                                    align,
                                    date.to_string(),
                                    FontId::monospace(9.5),
                                    theme.muted(),
                                );
                            }
                        }

                        for (_, pairs, col) in &transformed {
                            let mut seg: Vec<(f64, f64)> = Vec::new();
                            let mut last_dot: Option<Pos2> = None;
                            let mut flush = |segment: &mut Vec<(f64, f64)>| {
                                if segment.len() >= 2 {
                                    let sampled = if segment.len() > 200 {
                                        lttb_downsample(segment, 200)
                                    } else {
                                        segment.clone()
                                    };
                                    let pts: Vec<Pos2> =
                                        sampled.iter().map(|(x, y)| to_screen(*x, *y)).collect();
                                    last_dot = pts.last().copied();
                                    p.add(egui::Shape::line(pts, Stroke::new(2.0, *col)));
                                }
                                segment.clear();
                            };
                            for &(x, y_opt) in pairs {
                                match y_opt.filter(|v| v.is_finite()) {
                                    Some(v) => seg.push((x, v)),
                                    None => flush(&mut seg),
                                }
                            }
                            flush(&mut seg);
                            if let Some(dot) = last_dot {
                                p.circle_filled(dot, 3.5, *col);
                            }
                        }

                        if let Some(pos) = resp.hover_pos() {
                            if plot.contains(pos) {
                                let ratio =
                                    ((pos.x - plot.left()) / plot.width()).clamp(0.0, 1.0) as f64;
                                let target_x = x_min + ratio * (x_max - x_min);
                                let cx = to_screen(target_x, y0).x;
                                p.line_segment(
                                    [Pos2::new(cx, plot.top()), Pos2::new(cx, plot.bottom())],
                                    Stroke::new(1.0, theme.s1().gamma_multiply(0.7)),
                                );
                                let mut tip_rows: Vec<(String, f64)> = Vec::new();
                                let mut hover_date: Option<String> = None;
                                for (country, pairs, col) in &transformed {
                                    if let Some((hx, Some(hv))) = pairs
                                        .iter()
                                        .filter(|(_, y)| y.is_some_and(f64::is_finite))
                                        .min_by(|(xa, _), (xb, _)| {
                                            (xa - target_x)
                                                .abs()
                                                .total_cmp(&(xb - target_x).abs())
                                        })
                                        .copied()
                                    {
                                        let pt = to_screen(hx, hv);
                                        p.circle_filled(pt, 4.0, *col);
                                        p.circle_stroke(
                                            pt,
                                            4.0,
                                            Stroke::new(1.2, theme.panel()),
                                        );
                                        if hover_date.is_none() {
                                            hover_date =
                                                chrono::NaiveDate::from_num_days_from_ce_opt(
                                                    hx as i32,
                                                )
                                                .map(|d| d.to_string());
                                        }
                                        tip_rows.push((country.clone(), hv));
                                    }
                                }
                                if !tip_rows.is_empty() {
                                    tip_rows.sort_by(|a, b| b.1.total_cmp(&a.1));
                                    let mut lines = vec![hover_date.unwrap_or_default()];
                                    for (c, v) in tip_rows {
                                        lines.push(format!("{c}: {}", format_axis_val(v)));
                                    }
                                    resp.on_hover_text(lines.join("\n"));
                                }
                            }
                        }
                    }

                    // Interactive country legend pills
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                        for (idx, country) in grouped.keys().enumerate() {
                            let visible = !state.hidden_countries.contains(country);
                            let col = country_color(theme, idx);
                            if soft_pill_button(
                                ui,
                                theme,
                                country,
                                visible,
                                Some(if visible { col } else { theme.muted() }),
                            ) {
                                if visible {
                                    state.hidden_countries.insert(country.clone());
                                } else {
                                    state.hidden_countries.remove(country);
                                }
                            }
                        }
                        ui.label(
                            RichText::new("Delayed official stats")
                                .size(9.5)
                                .color(theme.muted()),
                        );
                    });
                }
            });

            if !grouped.is_empty() {
                ui.add_space(10.0);
                let visible_countries: Vec<_> = grouped
                    .iter()
                    .enumerate()
                    .filter(|(_, (c, _))| !state.hidden_countries.contains(*c))
                    .collect();
                card(
                    ui,
                    theme,
                    "Country Summary",
                    Some("Raw observation basis"),
                    |_| {},
                    |ui| {
                        if visible_countries.is_empty() {
                            ui.small("All countries are hidden. Click a legend pill above to show series.");
                            return;
                        }
                        let avail = ui.available_width().max(80.0);
                        let cols = if avail >= 680.0 {
                            visible_countries.len().clamp(1, 3)
                        } else if avail >= 420.0 {
                            visible_countries.len().clamp(1, 2)
                        } else {
                            1
                        };
                        let gap = 8.0;
                        let tile_w = ((avail - gap * (cols - 1) as f32) / cols as f32)
                            .floor()
                            .max(80.0);
                        let tile_inner_w = (tile_w - 20.0).max(60.0);

                        for chunk in visible_countries.chunks(cols) {
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for &(idx, (country, rows)) in chunk {
                                    let mut valid = rows.iter().filter_map(|o| {
                                        o.value
                                            .filter(|v| v.is_finite())
                                            .map(|v| (o.observation_date, v, &o.unit))
                                    });
                                    let vals: Vec<_> = valid.clone().map(|(_, v, _)| v).collect();
                                    let latest = valid.clone().next_back();
                                    let cagr_val = valid
                                        .clone()
                                        .next()
                                        .zip(valid.next_back())
                                        .and_then(|((from, a, _), (to, b, _))| {
                                            let years = (to - from).num_days() as f64 / 365.2425;
                                            cagr(a, b, years)
                                        });
                                    let dd = max_drawdown(&vals);
                                    let dot_col = country_color(theme, idx);

                                    ui.allocate_ui_with_layout(
                                        vec2(tile_w, 0.0),
                                        Layout::top_down(Align::Min),
                                        |ui| {
                                            ui.set_width(tile_w);
                                            ui.set_max_width(tile_w);
                                            Frame::NONE
                                                .fill(theme.bar())
                                                .corner_radius(CornerRadius::same(8))
                                                .inner_margin(Margin::symmetric(10, 8))
                                                .show(ui, |ui| {
                                                    ui.set_width(tile_inner_w);
                                                    ui.set_max_width(tile_inner_w);
                                                    ui.spacing_mut().item_spacing.y = 3.0;
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 5.0;
                                                        let (dr, _) = ui.allocate_exact_size(
                                                            vec2(6.0, 6.0),
                                                            Sense::hover(),
                                                        );
                                                        ui.painter().circle_filled(
                                                            dr.center(),
                                                            3.0,
                                                            dot_col,
                                                        );
                                                        let full = country_name(country);
                                                        let title = if full.is_empty() {
                                                            country.clone()
                                                        } else {
                                                            format!("{full} · {country}")
                                                        };
                                                        if let Some((date, _, _)) = latest {
                                                            ui.with_layout(
                                                                Layout::right_to_left(Align::Center),
                                                                |ui| {
                                                                    ui.label(
                                                                        RichText::new(
                                                                            date.format("%Y")
                                                                                .to_string(),
                                                                        )
                                                                        .size(9.5)
                                                                        .color(theme.muted()),
                                                                    );
                                                                    ui.with_layout(
                                                                        Layout::left_to_right(
                                                                            Align::Center,
                                                                        ),
                                                                        |ui| {
                                                                            ui.add(
                                                                                Label::new(
                                                                                    RichText::new(
                                                                                        title,
                                                                                    )
                                                                                    .size(11.0)
                                                                                    .strong()
                                                                                    .color(
                                                                                        theme.text(),
                                                                                    ),
                                                                                )
                                                                                .truncate(),
                                                                            );
                                                                        },
                                                                    );
                                                                },
                                                            );
                                                        } else {
                                                            ui.add(
                                                                Label::new(
                                                                    RichText::new(title)
                                                                        .size(11.0)
                                                                        .strong()
                                                                        .color(theme.text()),
                                                                )
                                                                .truncate(),
                                                            );
                                                        }
                                                    });
                                                    let formatted = latest
                                                        .map(|(_, v, u)| format_econ_value(v, u))
                                                        .unwrap_or_else(|| "N/A".into());
                                                    let raw_hover = latest
                                                        .map(|(_, v, _)| {
                                                            format!("Raw latest: {v:.2}")
                                                        })
                                                        .unwrap_or_else(|| {
                                                            "Raw latest: N/A".into()
                                                        });
                                                    ui.add(
                                                        Label::new(
                                                            RichText::new(formatted)
                                                                .size(18.0)
                                                                .strong()
                                                                .monospace()
                                                                .color(theme.text()),
                                                        )
                                                        .truncate(),
                                                    )
                                                    .on_hover_text(raw_hover);
                                                    ui.label(
                                                        RichText::new("Raw latest")
                                                            .size(9.5)
                                                            .color(theme.muted()),
                                                    );
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.spacing_mut().item_spacing =
                                                            vec2(10.0, 2.0);
                                                        let cagr_col = match cagr_val {
                                                            Some(v) if v > 0.0 => theme.up(),
                                                            Some(v) if v < 0.0 => theme.down(),
                                                            _ => theme.muted(),
                                                        };
                                                        ui.label(
                                                            RichText::new(format!(
                                                                "CAGR {}",
                                                                cagr_val
                                                                    .map(|v| format!("{v:+.1}%"))
                                                                    .unwrap_or_else(|| "N/A".into())
                                                            ))
                                                            .size(10.0)
                                                            .monospace()
                                                            .color(cagr_col),
                                                        );
                                                        ui.label(
                                                            RichText::new(format!(
                                                                "Max DD {}",
                                                                dd.map(|v| format!("{v:.1}%"))
                                                                    .unwrap_or_else(|| "N/A".into())
                                                            ))
                                                            .size(10.0)
                                                            .monospace()
                                                            .color(theme.muted()),
                                                        );
                                                    });
                                                });
                                        },
                                    );
                                }
                            });
                        }
                    },
                );
            }
        },
    );
}

pub(super) fn render_sources(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut EconDeskState,
    actions: &mut Vec<EconDeskAction>,
) {
    let online = !state.offline_mode && !state.preview;
    let active_count = state
        .providers
        .iter()
        .filter(|p| {
            p.enabled
                && p.configured
                && p.available
                && p.last_success_at.is_some()
                && p.last_error.is_none()
        })
        .count();
    let total_providers = state.providers.len();
    let mode_label = if state.preview {
        "Offline Preview"
    } else if state.offline_mode {
        "Offline"
    } else {
        "Online"
    };

    let mut refresh_clicked = false;
    card(
        ui,
        theme,
        "Data Sources & Coverage",
        Some("Live backend connectivity and feed freshness"),
        |ui| {
            let btn = egui::Button::new(
                RichText::new("Refresh feeds")
                    .size(10.5)
                    .strong()
                    .color(if online {
                        Color32::WHITE
                    } else {
                        theme.muted()
                    }),
            )
            .fill(if online {
                theme.brand_blue()
            } else {
                theme.bar()
            })
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(8))
            .min_size(vec2(0.0, 24.0));
            if ui
                .add_enabled(online, btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                refresh_clicked = true;
            }
        },
        |ui| {
            let avail = ui.available_width().max(80.0);
            let cols = if avail >= 560.0 { 3 } else { 1 };
            let gap = 8.0;
            let tile_w = ((avail - gap * (cols - 1) as f32) / cols as f32)
                .floor()
                .max(80.0);

            let metrics = [
                ("Active Providers", format!("{active_count} / {total_providers}")),
                ("Cached Datasets", state.datasets.len().to_string()),
                ("Mode", mode_label.to_string()),
            ];
            if cols == 3 {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (label, value) in metrics {
                        render_stat_tile(ui, theme, tile_w, label, &value);
                    }
                });
            } else {
                for (label, value) in metrics {
                    render_stat_tile(ui, theme, tile_w, label, &value);
                }
            }

            ui.add_space(4.0);
            ui.label(
                RichText::new("Background Feeds")
                    .size(11.5)
                    .strong()
                    .color(theme.text()),
            );

            let feed_avail = ui.available_width().max(80.0);
            let feed_cols = if feed_avail >= 760.0 {
                4
            } else if feed_avail >= 440.0 {
                2
            } else {
                1
            };
            let feed_tile_w = ((feed_avail - gap * (feed_cols - 1) as f32) / feed_cols as f32)
                .floor()
                .max(80.0);
            let feed_inner_w = (feed_tile_w - 16.0).max(60.0);
            let feeds = [
                ("Inventory", Feed::Inventory),
                ("Production", Feed::Production),
                ("Energy Prices", Feed::Prices),
                ("Minerals", Feed::Minerals),
                ("Food Prices", Feed::Food),
                ("Nightlights", Feed::Lights),
                ("Entities", Feed::Entities),
                ("Relationships", Feed::Relationships),
            ];
            for chunk in feeds.chunks(feed_cols) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for &(name, feed) in chunk {
                        let note = state.feed_note(feed);
                        ui.allocate_ui_with_layout(
                            vec2(feed_tile_w, 0.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width(feed_tile_w);
                                ui.set_max_width(feed_tile_w);
                                Frame::NONE
                                    .fill(theme.bar_2())
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(8, 6))
                                    .show(ui, |ui| {
                                        ui.set_width(feed_inner_w);
                                        ui.set_max_width(feed_inner_w);
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        ui.label(
                                            RichText::new(name)
                                                .size(10.5)
                                                .strong()
                                                .color(theme.text()),
                                        );
                                        ui.add(
                                            Label::new(
                                                RichText::new(&note)
                                                    .size(9.5)
                                                    .color(theme.muted()),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(format!("{name}: {note}"));
                                    });
                            },
                        );
                    }
                });
            }
        },
    );

    ui.add_space(10.0);

    if refresh_clicked {
        state.schedule_feeds(actions);
    }

    card(
        ui,
        theme,
        "Providers, Licenses & Delays",
        Some("Official source attributions and cadence notes"),
        |_| {},
        |ui| {
            if state.providers.is_empty() {
                empty_state(
                    ui,
                    theme,
                    "No provider metadata loaded yet",
                    "Refresh feeds while connected to view provider status, licenses, and delay disclosures.",
                    None,
                    false,
                );
                return;
            }
            for p in &state.providers {
                let note = state.provider_note(&p.provider_id);
                let dot_col = if p.enabled
                    && p.configured
                    && p.available
                    && p.last_success_at.is_some()
                    && p.last_error.is_none()
                {
                    theme.up()
                } else if p.enabled {
                    theme.warn()
                } else {
                    theme.muted()
                };
                let outer_w = ui.available_width().max(80.0);
                let inner_w = (outer_w - 20.0).max(60.0);
                Frame::NONE
                    .fill(theme.bar_2())
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(inner_w);
                        ui.set_max_width(inner_w);
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(6.0, 3.0);
                            let (dr, _) =
                                ui.allocate_exact_size(vec2(6.0, 6.0), Sense::hover());
                            ui.painter().circle_filled(dr.center(), 3.0, dot_col);
                            ui.label(
                                RichText::new(&p.name)
                                    .size(12.0)
                                    .strong()
                                    .color(theme.text()),
                            );
                            status_pill(ui, &p.license_name, theme.text_2(), theme.bar(), false);
                        });
                        ui.add(
                            Label::new(
                                RichText::new(&note).size(10.0).color(theme.text_2()),
                            )
                            .wrap(),
                        );
                        ui.add(
                            Label::new(
                                RichText::new(&p.delay_disclosure)
                                    .size(9.5)
                                    .color(theme.muted()),
                            )
                            .wrap(),
                        );
                    });
            }
        },
    );

    if !state.datasets.is_empty() {
        ui.add_space(10.0);
        card(
            ui,
            theme,
            "Dataset Catalog",
            Some("Cached dataset snapshots"),
            |_| {},
            |ui| {
                table_row(
                    ui,
                    theme,
                    [("Dataset", 0.56), ("Version", 0.20), ("Observations", 0.24)],
                    true,
                    false,
                );
                for (idx, ds) in state.datasets.iter().enumerate() {
                    let ver = format!("v{}", ds.dataset_version);
                    let count = ds.observation_count.to_string();
                    table_row(
                        ui,
                        theme,
                        [(&ds.title, 0.56), (&ver, 0.20), (&count, 0.24)],
                        false,
                        idx % 2 == 1,
                    );
                }
            },
        );
    }
}

fn render_stat_tile(ui: &mut egui::Ui, theme: &OrcaTheme, tile_w: f32, label: &str, value: &str) {
    let inner_w = (tile_w - 20.0).max(60.0);
    ui.allocate_ui_with_layout(vec2(tile_w, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(tile_w);
        ui.set_max_width(tile_w);
        Frame::NONE
            .fill(theme.bar())
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(inner_w);
                ui.set_max_width(inner_w);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(label).size(10.0).color(theme.muted()));
                ui.add(
                    Label::new(
                        RichText::new(value)
                            .size(14.0)
                            .strong()
                            .monospace()
                            .color(theme.text()),
                    )
                    .truncate(),
                );
            });
    });
}

trait DateDaysExt {
    fn num_days_from_ce_f64(&self) -> f64;
}

impl DateDaysExt for chrono::NaiveDate {
    fn num_days_from_ce_f64(&self) -> f64 {
        use chrono::Datelike;
        self.num_days_from_ce() as f64
    }
}
