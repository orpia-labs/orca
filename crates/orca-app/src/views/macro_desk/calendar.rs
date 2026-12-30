use chrono::Utc;
use egui::{
    Align, Color32, CornerRadius, CursorIcon, Frame, Layout, Margin, RichText, Sense, Stroke,
    TextEdit,
};

use super::analytics::{format_countdown, next_high_impact_event};
use super::MacroDeskAction;
use crate::theme::OrcaTheme;
use crate::views::monitor::feeds::{available_calendar_countries, CalendarPanelFilter};
use crate::views::monitor::models::{
    calendar_item_phase, filter_calendar_items, CalendarImpact, CalendarPhase, MacroCalendarItem,
};

fn clean_metric(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "—" {
        "—"
    } else {
        trimmed
    }
}

fn impact_colors(theme: &OrcaTheme, impact: CalendarImpact) -> (Color32, Color32) {
    match impact {
        CalendarImpact::High => (theme.down(), theme.down_bg()),
        CalendarImpact::Medium => (theme.warn(), theme.warn_bg()),
        CalendarImpact::Low => (theme.text_2(), theme.bar()),
        CalendarImpact::Unknown => (theme.muted(), theme.bar()),
    }
}

fn impact_pill(ui: &mut egui::Ui, theme: &OrcaTheme, impact: CalendarImpact) {
    let (fg, bg) = impact_colors(theme, impact);
    Frame::NONE
        .fill(bg)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(5, 2))
        .show(ui, |ui| {
            ui.label(
                RichText::new(impact.as_str())
                    .size(9.0)
                    .strong()
                    .color(fg),
            );
        });
}

fn render_cell_left(ui: &mut egui::Ui, width: f32, height: f32, text: RichText) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add(egui::Label::new(text).truncate());
        },
    );
}

fn render_cell_right(ui: &mut egui::Ui, width: f32, height: f32, text: RichText) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.add(egui::Label::new(text).truncate());
        },
    );
}

#[allow(clippy::too_many_arguments)]
pub fn render_calendar_desk_card(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    items: &[MacroCalendarItem],
    filter: &mut CalendarPanelFilter,
    query: &mut String,
    width: f32,
    height: f32,
    actions: &mut Vec<MacroDeskAction>,
) {
    let now_ms = Utc::now().timestamp_millis();
    let countries = available_calendar_countries(items);
    let q_lower = query.trim().to_ascii_lowercase();

    let filtered: Vec<&MacroCalendarItem> =
        filter_calendar_items(items, filter.country.as_deref(), filter.impact)
            .into_iter()
            .filter(|item| {
                if q_lower.is_empty() {
                    return true;
                }
                item.title.to_ascii_lowercase().contains(&q_lower)
                    || item
                        .country
                        .as_deref()
                        .is_some_and(|c| c.to_ascii_lowercase().contains(&q_lower))
                    || item
                        .currency
                        .as_deref()
                        .is_some_and(|c| c.to_ascii_lowercase().contains(&q_lower))
            })
            .collect();

    let (card_rect, _) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    let p = ui.painter();
    p.rect_filled(card_rect, CornerRadius::same(10), theme.panel());
    p.rect_stroke(
        card_rect,
        CornerRadius::same(10),
        Stroke::new(1.0, theme.line()),
        egui::StrokeKind::Inside,
    );

    let inner_rect = card_rect.shrink2(egui::vec2(12.0, 10.0));
    let inner_w = inner_rect.width().max(200.0);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(inner_rect.intersect(ui.clip_rect()));
    let ui = &mut child;

    // Header
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(
            RichText::new("Economic Calendar")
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
                    RichText::new(format!("{}/{}", filtered.len(), items.len()))
                        .size(10.0)
                        .monospace()
                        .color(theme.muted()),
                );
            });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let btn = egui::Button::new(
                RichText::new("Refresh")
                    .size(10.5)
                    .strong()
                    .color(theme.text_2()),
            )
            .fill(theme.bar())
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(8))
            .min_size(egui::vec2(0.0, 24.0));
            if ui
                .add(btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                actions.push(MacroDeskAction::RefreshCalendar);
            }
        });
    });
    ui.add_space(8.0);

    // Next High-Impact release spotlight banner
    if let Some((ev, delta_secs)) = next_high_impact_event(items, now_ms) {
        let (imp_fg, imp_bg) = impact_colors(theme, ev.impact);
        Frame::NONE
            .fill(imp_bg)
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_min_width((inner_w - 20.0).max(120.0));
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    Frame::NONE
                        .fill(theme.panel())
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(6, 2))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format_countdown(delta_secs))
                                    .size(10.5)
                                    .strong()
                                    .monospace()
                                    .color(imp_fg),
                            );
                        });
                    impact_pill(ui, theme, ev.impact);
                    let ccy = ev
                        .currency
                        .as_deref()
                        .or(ev.country.as_deref())
                        .unwrap_or("GLB");
                    ui.label(
                        RichText::new(ccy.to_ascii_uppercase())
                            .size(10.0)
                            .strong()
                            .color(theme.text()),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(&ev.time_label)
                                .size(9.5)
                                .monospace()
                                .color(theme.muted()),
                        );
                    });
                });
                ui.label(
                    RichText::new(&ev.title)
                        .size(12.5)
                        .strong()
                        .color(theme.text()),
                );
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(
                        RichText::new(format!("Fcst {}", clean_metric(&ev.forecast)))
                            .size(10.0)
                            .monospace()
                            .color(theme.text_2()),
                    );
                    ui.label(
                        RichText::new(format!("Prev {}", clean_metric(&ev.previous)))
                            .size(10.0)
                            .monospace()
                            .color(theme.muted()),
                    );
                });
            });
        ui.add_space(8.0);
    }

    // Filters row
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
        for (imp, lbl) in [
            (None, "All"),
            (Some(CalendarImpact::High), "High"),
            (Some(CalendarImpact::Medium), "Medium"),
        ] {
            let active = filter.impact == imp;
            let btn = egui::Button::new(
                RichText::new(lbl)
                    .size(10.5)
                    .strong()
                    .color(if active {
                        theme.primary_btn_fg()
                    } else {
                        theme.text_2()
                    }),
            )
            .fill(if active {
                theme.primary_btn_bg()
            } else {
                theme.bar()
            })
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(8))
            .min_size(egui::vec2(0.0, 26.0));
            if ui
                .add(btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                filter.impact = imp;
            }
        }

        let selected_country = filter.country.as_deref().unwrap_or("All CCY");
        egui::ComboBox::from_id_salt("orca_macro_calendar_country")
            .selected_text(RichText::new(selected_country).size(10.5))
            .width(80.0)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(filter.country.is_none(), "All CCY")
                    .clicked()
                {
                    filter.country = None;
                }
                for c in &countries {
                    let active = filter
                        .country
                        .as_deref()
                        .is_some_and(|sel| sel.eq_ignore_ascii_case(c));
                    if ui.selectable_label(active, c).clicked() {
                        filter.country = Some(c.clone());
                    }
                }
            });

        let clear_w = if query.is_empty() { 0.0 } else { 24.0 };
        let search_w = (inner_w - 260.0 - clear_w).clamp(90.0, 240.0);
        ui.add_sized(
            [search_w, 26.0],
            TextEdit::singleline(query)
                .hint_text("Search events…")
                .margin(Margin::symmetric(8, 5))
                .font(egui::FontId::proportional(11.0)),
        );
        if clear_w > 0.0 {
            let clr = egui::Button::new(RichText::new("×").size(12.0).color(theme.muted()))
                .fill(theme.bar())
                .stroke(Stroke::NONE)
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(22.0, 26.0));
            if ui
                .add(clr)
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("Clear search")
                .clicked()
            {
                query.clear();
            }
        }
    });
    ui.add_space(8.0);

    // Column widths & header row
    let col_time = 68.0_f32;
    let col_ccy = 36.0_f32;
    let col_imp = 42.0_f32;
    let col_num = 52.0_f32;
    let col_gap = 6.0_f32;
    let row_pad_x = 6.0_f32;
    let col_event = (inner_w
        - col_time
        - col_ccy
        - col_imp
        - col_num * 3.0
        - col_gap * 6.0
        - row_pad_x * 2.0
        - 8.0)
        .max(80.0);

    let hdr_h = 24.0_f32;
    let (hdr_rect, _) = ui.allocate_exact_size(egui::vec2(inner_w, hdr_h), Sense::hover());
    ui.painter()
        .rect_filled(hdr_rect, CornerRadius::same(6), theme.bar_2());
    ui.painter().line_segment(
        [hdr_rect.left_bottom(), hdr_rect.right_bottom()],
        Stroke::new(1.0, theme.line()),
    );
    let hdr_inner = hdr_rect.shrink2(egui::vec2(row_pad_x, 0.0));
    let mut hdr_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(hdr_inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    hdr_ui.spacing_mut().item_spacing.x = col_gap;
    render_cell_left(
        &mut hdr_ui,
        col_time,
        hdr_h,
        RichText::new("TIME").size(10.0).strong().color(theme.muted()),
    );
    render_cell_left(
        &mut hdr_ui,
        col_ccy,
        hdr_h,
        RichText::new("CCY").size(10.0).strong().color(theme.muted()),
    );
    render_cell_left(
        &mut hdr_ui,
        col_imp,
        hdr_h,
        RichText::new("IMP").size(10.0).strong().color(theme.muted()),
    );
    render_cell_left(
        &mut hdr_ui,
        col_event,
        hdr_h,
        RichText::new("EVENT")
            .size(10.0)
            .strong()
            .color(theme.muted()),
    );
    render_cell_right(
        &mut hdr_ui,
        col_num,
        hdr_h,
        RichText::new("ACTUAL")
            .size(10.0)
            .strong()
            .color(theme.muted()),
    );
    render_cell_right(
        &mut hdr_ui,
        col_num,
        hdr_h,
        RichText::new("FCST").size(10.0).strong().color(theme.muted()),
    );
    render_cell_right(
        &mut hdr_ui,
        col_num,
        hdr_h,
        RichText::new("PREV").size(10.0).strong().color(theme.muted()),
    );

    let table_h = ui.available_height().max(90.0);
    egui::ScrollArea::vertical()
        .id_salt("orca_macro_calendar_scroll")
        .max_height(table_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if filtered.is_empty() {
                ui.add_space(18.0);
                ui.label(
                    RichText::new(if items.is_empty() {
                        "No calendar events loaded yet. Press Refresh or sign in to sync."
                    } else {
                        "No events match the active filters."
                    })
                    .size(11.0)
                    .color(theme.muted()),
                );
                return;
            }

            let row_h = 32.0_f32;
            let row_w = ui.available_width().max(200.0);
            for item in filtered {
                let phase = calendar_item_phase(item, now_ms);
                let time_col = match phase {
                    CalendarPhase::Upcoming => theme.text_2(),
                    CalendarPhase::AwaitingActual => theme.warn(),
                    CalendarPhase::ActualReported => theme.muted(),
                    CalendarPhase::TimeUnverified => theme.muted(),
                };
                let ccy = item
                    .currency
                    .as_deref()
                    .or(item.country.as_deref())
                    .unwrap_or("—")
                    .to_ascii_uppercase();
                let actual_txt = clean_metric(&item.actual);
                let actual_col = if actual_txt == "—" {
                    theme.muted()
                } else {
                    theme.s1()
                };

                let (row_rect, row_resp) =
                    ui.allocate_exact_size(egui::vec2(row_w, row_h), Sense::hover());
                let p = ui.painter();
                if row_resp.hovered() {
                    p.rect_filled(row_rect, CornerRadius::same(6), theme.bar_2());
                }
                p.line_segment(
                    [row_rect.left_bottom(), row_rect.right_bottom()],
                    Stroke::new(1.0, theme.line_2()),
                );

                let row_inner = row_rect.shrink2(egui::vec2(row_pad_x, 0.0));
                let mut row_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(row_inner)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                row_ui.set_clip_rect(row_inner.intersect(ui.clip_rect()));
                row_ui.spacing_mut().item_spacing.x = col_gap;

                render_cell_left(
                    &mut row_ui,
                    col_time,
                    row_h,
                    RichText::new(&item.time_label)
                        .size(10.0)
                        .monospace()
                        .color(time_col),
                );
                render_cell_left(
                    &mut row_ui,
                    col_ccy,
                    row_h,
                    RichText::new(ccy)
                        .size(10.0)
                        .strong()
                        .color(theme.text()),
                );
                row_ui.allocate_ui_with_layout(
                    egui::vec2(col_imp, row_h),
                    Layout::left_to_right(Align::Center),
                    |ui| impact_pill(ui, theme, item.impact),
                );
                render_cell_left(
                    &mut row_ui,
                    col_event,
                    row_h,
                    RichText::new(&item.title).size(11.5).color(theme.text()),
                );
                render_cell_right(
                    &mut row_ui,
                    col_num,
                    row_h,
                    RichText::new(actual_txt)
                        .size(10.5)
                        .strong()
                        .monospace()
                        .color(actual_col),
                );
                render_cell_right(
                    &mut row_ui,
                    col_num,
                    row_h,
                    RichText::new(clean_metric(&item.forecast))
                        .size(10.5)
                        .monospace()
                        .color(theme.text_2()),
                );
                render_cell_right(
                    &mut row_ui,
                    col_num,
                    row_h,
                    RichText::new(clean_metric(&item.previous))
                        .size(10.5)
                        .monospace()
                        .color(theme.muted()),
                );

                row_resp.on_hover_text(format!(
                    "{}\nPhase: {}\nTime: {} | Actual: {} | Forecast: {} | Previous: {}",
                    item.title,
                    phase.label(),
                    item.time_label,
                    clean_metric(&item.actual),
                    clean_metric(&item.forecast),
                    clean_metric(&item.previous),
                ));
            }
        });
}
