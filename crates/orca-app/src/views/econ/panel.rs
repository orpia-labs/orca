use crate::theme::OrcaTheme;
use egui::{
    vec2, Align, Color32, CornerRadius, CursorIcon, Frame, Label, Layout, Margin, Pos2, Rect,
    RichText, Sense, Stroke, Ui,
};
use orca_econ::models::Unit;

pub(super) fn card(
    ui: &mut Ui,
    t: &OrcaTheme,
    title: &str,
    subtitle: Option<&str>,
    header_right: impl FnOnce(&mut Ui),
    body: impl FnOnce(&mut Ui),
) {
    let outer_w = ui.available_width().max(80.0);
    let frame_w = (outer_w - 2.0).max(80.0);
    let inner_w = (outer_w - 26.0).max(60.0);
    Frame::NONE
        .fill(t.panel())
        .stroke(Stroke::new(1.0, t.line()))
        .corner_radius(CornerRadius::same(10))
        .show(ui, |ui| {
            ui.set_width(frame_w);
            ui.set_max_width(frame_w);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let header = Frame::NONE
                .inner_margin(Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    if inner_w >= 480.0 {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.add(
                                    Label::new(
                                        RichText::new(title).size(13.0).strong().color(t.text()),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(title);
                                if let Some(sub) = subtitle {
                                    ui.add(
                                        Label::new(RichText::new(sub).size(10.0).color(t.muted()))
                                            .truncate(),
                                    )
                                    .on_hover_text(sub);
                                }
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                header_right(ui);
                            });
                        });
                    } else {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.add(
                                Label::new(
                                    RichText::new(title).size(13.0).strong().color(t.text()),
                                )
                                .wrap(),
                            );
                            if let Some(sub) = subtitle {
                                ui.add(
                                    Label::new(RichText::new(sub).size(10.0).color(t.muted()))
                                        .wrap(),
                                );
                            }
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                                header_right(ui);
                            });
                        });
                    }
                })
                .response
                .rect;
            ui.painter().line_segment(
                [header.left_bottom(), header.right_bottom()],
                Stroke::new(1.0, t.line_2()),
            );
            Frame::NONE
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    body(ui);
                });
        });
}

pub(super) fn tab_button(ui: &mut Ui, t: &OrcaTheme, label: &str, active: bool) -> bool {
    let fg = if active { t.text() } else { t.muted() };
    let font = egui::FontId::proportional(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), fg);
    let desired = vec2(galley.size().x + 20.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.hovered() && !active {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), t.bar_2());
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0, t.s1()),
            egui::StrokeKind::Inside,
        );
    }
    let text_pos = Pos2::new(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5 - 1.0,
    );
    ui.painter().galley(text_pos, galley, fg);
    if active {
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + 4.0, rect.bottom() - 2.5),
            Pos2::new(rect.right() - 4.0, rect.bottom()),
        );
        ui.painter()
            .rect_filled(bar, CornerRadius::same(2), t.brand_blue());
    }
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

pub(super) fn pill_button(ui: &mut Ui, t: &OrcaTheme, label: &str, active: bool) -> bool {
    let (fg, bg) = if active {
        (t.primary_btn_fg(), t.primary_btn_bg())
    } else {
        (t.text_2(), t.bar())
    };
    ui.add(
        egui::Button::new(RichText::new(label).size(10.5).strong().color(fg))
            .fill(bg)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(8))
            .min_size(vec2(0.0, 24.0)),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
    .clicked()
}

pub(super) fn soft_pill_button(
    ui: &mut Ui,
    t: &OrcaTheme,
    label: &str,
    active: bool,
    dot: Option<Color32>,
) -> bool {
    let (fg, bg) = if active {
        (t.s1(), t.brand_blue_tint())
    } else {
        (t.text_2(), t.bar())
    };
    let font = egui::FontId::proportional(10.5);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, fg);
    let dot_w = if dot.is_some() { 11.0 } else { 0.0 };
    let desired = vec2(galley.size().x + dot_w + 16.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let fill = if resp.hovered() && !active {
        t.sel()
    } else {
        bg
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(8), fill);
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0, t.s1()),
            egui::StrokeKind::Inside,
        );
    }
    let mut x = rect.left() + 8.0;
    if let Some(dot_col) = dot {
        ui.painter()
            .circle_filled(Pos2::new(x + 2.75, rect.center().y), 2.75, dot_col);
        x += dot_w;
    }
    ui.painter().galley(
        Pos2::new(x, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

pub(super) fn status_pill(ui: &mut Ui, label: &str, fg: Color32, bg: Color32, with_dot: bool) {
    Frame::NONE
        .fill(bg)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                if with_dot {
                    let (dr, _) = ui.allocate_exact_size(vec2(5.5, 5.5), Sense::hover());
                    ui.painter().circle_filled(dr.center(), 2.75, fg);
                }
                ui.label(RichText::new(label).size(10.0).strong().color(fg));
            });
        });
}

pub(super) fn empty_state(
    ui: &mut Ui,
    t: &OrcaTheme,
    title: &str,
    description: &str,
    action_label: Option<&str>,
    action_enabled: bool,
) -> bool {
    let w = ui.available_width().max(80.0);
    let inner_w = (w - 28.0).max(60.0);
    let mut clicked = false;
    Frame::NONE
        .fill(t.bar_2())
        .stroke(Stroke::new(1.0, t.line_2()))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            ui.spacing_mut().item_spacing.y = 5.0;
            ui.add(
                Label::new(RichText::new(title).size(12.5).strong().color(t.text())).wrap(),
            );
            ui.add(
                Label::new(RichText::new(description).size(10.5).color(t.muted())).wrap(),
            );
            if let Some(lbl) = action_label {
                ui.add_space(3.0);
                let btn = egui::Button::new(
                    RichText::new(lbl).size(11.0).strong().color(Color32::WHITE),
                )
                .fill(t.brand_blue())
                .stroke(Stroke::NONE)
                .corner_radius(CornerRadius::same(8))
                .min_size(vec2(0.0, 26.0));
                if ui
                    .add_enabled(action_enabled, btn)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    clicked = true;
                }
            }
        });
    clicked
}

#[allow(clippy::too_many_arguments)]
pub(super) fn split_layout<C>(
    ui: &mut Ui,
    breakpoint: f32,
    left_ratio: f32,
    left_min: f32,
    left_max: f32,
    gap: f32,
    ctx: &mut C,
    left: impl FnOnce(&mut Ui, &mut C),
    right: impl FnOnce(&mut Ui, &mut C),
) {
    let avail = ui.available_width().max(80.0);
    if avail >= breakpoint {
        let left_w = (avail * left_ratio)
            .clamp(left_min, left_max)
            .min((avail - gap - 180.0).max(left_min));
        let right_w = (avail - left_w - gap).max(160.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                vec2(left_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(left_w);
                    ui.set_max_width(left_w);
                    left(ui, ctx);
                },
            );
            ui.add_space(gap);
            ui.allocate_ui_with_layout(
                vec2(right_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(right_w);
                    ui.set_max_width(right_w);
                    right(ui, ctx);
                },
            );
        });
    } else {
        left(ui, ctx);
        ui.add_space(gap);
        right(ui, ctx);
    }
}

pub(super) fn rows<T>(ui: &mut Ui, id: &str, data: &[T], mut draw: impl FnMut(&mut Ui, &T)) {
    const PAGE: usize = 24;
    let key = ui.make_persistent_id(id);
    let mut page = ui.data(|d| d.get_temp::<usize>(key)).unwrap_or_default();
    let pages = data.len().div_ceil(PAGE);
    page = page.min(pages.saturating_sub(1));
    if pages > 1 {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
            let prev_btn = egui::Button::new(RichText::new("Prev").size(10.0).strong())
                .corner_radius(CornerRadius::same(6))
                .min_size(vec2(0.0, 22.0));
            if ui
                .add_enabled(page > 0, prev_btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                page -= 1;
            }
            let next_btn = egui::Button::new(RichText::new("Next").size(10.0).strong())
                .corner_radius(CornerRadius::same(6))
                .min_size(vec2(0.0, 22.0));
            if ui
                .add_enabled(page + 1 < pages, next_btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                page += 1;
            }
            ui.small(format!(
                "{}-{} / {}",
                page * PAGE + 1,
                ((page + 1) * PAGE).min(data.len()),
                data.len()
            ));
        });
        ui.data_mut(|d| d.insert_temp(key, page));
    }
    for item in data.iter().skip(page * PAGE).take(PAGE) {
        draw(ui, item);
    }
}

pub(super) fn table_row<const N: usize>(
    ui: &mut Ui,
    t: &OrcaTheme,
    fields: [(&str, f32); N],
    header: bool,
    striped: bool,
) {
    let width = ui.available_width().max(80.0);
    let h = if header { 24.0 } else { 28.0 };
    let bg = if header || striped {
        t.bar_2()
    } else {
        Color32::TRANSPARENT
    };
    let (row_rect, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
    ui.painter().rect_filled(
        row_rect,
        if header {
            CornerRadius::same(5)
        } else {
            CornerRadius::ZERO
        },
        bg,
    );
    let inner = row_rect.shrink2(vec2(6.0, 0.0));
    let mut cursor_x = inner.left();
    for (i, (text, fraction)) in fields.iter().enumerate() {
        let col_w = if i + 1 == N {
            (inner.right() - cursor_x).max(0.0)
        } else {
            (inner.width() * fraction).floor().max(0.0)
        };
        let cell_rect = Rect::from_min_size(Pos2::new(cursor_x, inner.top()), vec2(col_w, h));
        let layout = if i + 1 == N {
            Layout::right_to_left(Align::Center)
        } else {
            Layout::left_to_right(Align::Center)
        };
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(cell_rect).layout(layout));
        child.set_clip_rect(cell_rect.intersect(ui.clip_rect()));
        child.set_width(col_w);
        child.set_max_width(col_w);
        let label = if header {
            RichText::new(*text).size(10.0).strong().color(t.muted())
        } else if i + 1 == N {
            RichText::new(*text).size(11.0).monospace().color(t.text())
        } else {
            RichText::new(*text).size(11.0).color(t.text())
        };
        child
            .add(Label::new(label).truncate())
            .on_hover_text(*text);
        cursor_x += col_w;
    }
    ui.painter().line_segment(
        [row_rect.left_bottom(), row_rect.right_bottom()],
        Stroke::new(1.0, if header { t.line() } else { t.line_2() }),
    );
}

pub(super) fn country_name(iso3: &str) -> &'static str {
    match iso3 {
        "USA" => "United States",
        "IDN" => "Indonesia",
        "CHN" => "China",
        "JPN" => "Japan",
        "DEU" => "Germany",
        "GBR" => "United Kingdom",
        "IND" => "India",
        "BRA" => "Brazil",
        "SGP" => "Singapore",
        "KOR" => "South Korea",
        _ => "",
    }
}

pub(super) fn format_econ_value(value: f64, unit: &Unit) -> String {
    let abs = value.abs();
    match unit {
        Unit::Usd => {
            if abs >= 1e12 {
                format!("${:.2}T", value / 1e12)
            } else if abs >= 1e9 {
                format!("${:.2}B", value / 1e9)
            } else if abs >= 1e6 {
                format!("${:.2}M", value / 1e6)
            } else {
                format!("${value:.2}")
            }
        }
        Unit::UsdBillions => {
            if abs >= 1000.0 {
                format!("${:.2}T", value / 1000.0)
            } else {
                format!("${value:.2}B")
            }
        }
        Unit::Percent => format!("{value:.2}%"),
        _ => {
            if abs >= 1e9 {
                format!("{:.2}B {}", value / 1e9, unit.as_str())
            } else if abs >= 1e6 {
                format!("{:.2}M {}", value / 1e6, unit.as_str())
            } else {
                format!("{value:.2} {}", unit.as_str())
            }
        }
    }
}
