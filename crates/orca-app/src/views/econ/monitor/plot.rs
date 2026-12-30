use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Label, Margin, Painter,
    Rect, RichText, Sense, Stroke, Ui,
};

use super::super::panel::table_row;
use super::{mono, OrcaTheme, Series};

pub(super) fn delta(s: &Series, i: usize) -> String {
    match s.change(i) {
        Some((v, Some(p))) => format!("{v:+.3}  {p:+.2}%"),
        Some((v, None)) => format!("{v:+.3}"),
        None => "N/A".into(),
    }
}

fn x(s: &Series, r: Rect, i: usize) -> f32 {
    let start = s.points[0].0;
    let days = (s.latest().0 - start).num_days();
    if days == 0 {
        return r.center().x;
    }
    r.left() + r.width() * (s.points[i].0 - start).num_days() as f32 / days as f32
}

fn line(p: &Painter, s: &Series, r: Rect, ink: Color32, small: bool) {
    let mut prev = None;
    for (i, &(_, v)) in s.points.iter().enumerate() {
        let point = pos2(x(s, r, i), r.bottom() - r.height() * s.position(v));
        if let Some(start) = prev {
            if s.change(i).is_some() {
                p.line_segment(
                    [start, point],
                    Stroke::new(if small { 1.4 } else { 2.0 }, ink),
                );
            }
        }
        let last = i + 1 == s.points.len();
        if last || !small || s.change(i).is_none() {
            p.circle_filled(
                point,
                if small {
                    1.8
                } else if last {
                    4.0
                } else {
                    2.5
                },
                ink,
            );
        }
        prev = Some(point);
    }
}

pub(super) fn watchlist_row(ui: &mut Ui, t: &OrcaTheme, s: &Series, active: bool) -> bool {
    let row_w = ui.available_width().max(80.0);
    let (r, response) = ui.allocate_exact_size(vec2(row_w, 52.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(
        r,
        CornerRadius::same(8),
        if active {
            t.sel()
        } else if response.hovered() {
            t.bar_2()
        } else {
            Color32::TRANSPARENT
        },
    );
    if response.has_focus() {
        p.rect_stroke(
            r,
            CornerRadius::same(8),
            Stroke::new(1.0, t.s1()),
            egui::StrokeKind::Inside,
        );
    }
    p.line_segment(
        [r.left_bottom(), r.right_bottom()],
        Stroke::new(1.0, t.line_2()),
    );

    let inner = r.shrink2(vec2(8.0, 6.0));
    let show_spark = inner.width() >= 270.0;
    let right_w = 88.0;
    let spark_w = if show_spark { 54.0 } else { 0.0 };
    let left_w = (inner.width() - right_w - spark_w - if show_spark { 12.0 } else { 6.0 }).max(70.0);

    let left_rect = Rect::from_min_size(inner.min, vec2(left_w, inner.height()));
    let top_l = Rect::from_min_max(left_rect.min, left_rect.right_center());
    let bot_l = Rect::from_min_max(left_rect.left_center(), left_rect.max);

    let name_col = if active { t.s1() } else { t.text() };
    p.with_clip_rect(p.clip_rect().intersect(top_l)).text(
        Align2::LEFT_CENTER.pos_in_rect(&top_l),
        Align2::LEFT_CENTER,
        s.name(),
        FontId::proportional(11.5),
        name_col,
    );

    // Paint series ID as its own standalone text shape for clarity and direct lookup
    let id_galley = p.layout_no_wrap(s.key.id.clone(), FontId::monospace(9.5), t.muted());
    let id_w = id_galley.size().x;
    let id_pos = pos2(bot_l.left(), bot_l.center().y - id_galley.size().y * 0.5);
    p.with_clip_rect(p.clip_rect().intersect(bot_l))
        .galley(id_pos, id_galley, t.muted());
    let cadence = if s.weekly {
        "1W"
    } else {
        s.key.frequency.as_str()
    };
    let meta_rect = Rect::from_min_max(pos2(bot_l.left() + id_w + 4.0, bot_l.top()), bot_l.max);
    if meta_rect.width() > 24.0 {
        p.with_clip_rect(p.clip_rect().intersect(meta_rect)).text(
            Align2::LEFT_CENTER.pos_in_rect(&meta_rect),
            Align2::LEFT_CENTER,
            format!("· {} · {cadence}", s.key.region),
            FontId::monospace(9.0),
            t.muted(),
        );
    }

    let i = s.points.len() - 1;
    let change_opt = s.change(i);
    let d_col = match change_opt {
        Some((v, _)) if v > 0.0 => t.up(),
        Some((v, _)) if v < 0.0 => t.down(),
        _ => t.muted(),
    };

    if show_spark {
        let spark_rect = Rect::from_min_size(
            pos2(left_rect.right() + 6.0, inner.center().y - 10.0),
            vec2(spark_w, 20.0),
        );
        line(
            p,
            s,
            spark_rect,
            if active {
                t.s1()
            } else {
                match change_opt {
                    Some((v, _)) if v > 0.0 => t.up(),
                    Some((v, _)) if v < 0.0 => t.down(),
                    _ => t.text_2(),
                }
            },
            true,
        );
    }

    let right_rect = Rect::from_min_size(
        pos2(inner.right() - right_w, inner.top()),
        vec2(right_w, inner.height()),
    );
    let top_r = Rect::from_min_max(right_rect.min, right_rect.right_center());
    let bot_r = Rect::from_min_max(right_rect.left_center(), right_rect.max);

    p.with_clip_rect(p.clip_rect().intersect(top_r)).text(
        Align2::RIGHT_CENTER.pos_in_rect(&top_r),
        Align2::RIGHT_CENTER,
        format!("{:.3}", s.latest().1),
        FontId::monospace(11.5),
        t.text(),
    );

    let chg_txt = match change_opt {
        Some((v, Some(pct))) => format!("{v:+.3} ({pct:+.1}%)"),
        Some((v, None)) => format!("{v:+.3}"),
        None => "N/A".into(),
    };
    p.with_clip_rect(p.clip_rect().intersect(bot_r)).text(
        Align2::RIGHT_CENTER.pos_in_rect(&bot_r),
        Align2::RIGHT_CENTER,
        chg_txt,
        FontId::monospace(9.5),
        d_col,
    );

    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(format!(
            "{} ({}) · {}\n{}  {:.3} {}\nDelta: {}   Range: {:.3} .. {:.3}",
            s.name(),
            s.key.id,
            s.key.region,
            s.latest().0,
            s.latest().1,
            s.key.unit,
            delta(s, i),
            s.low,
            s.high
        ))
        .clicked()
}

pub(super) fn statistics(ui: &mut Ui, t: &OrcaTheme, s: &Series) {
    let last = s.latest().1;
    let first = s.points[0].1;
    let change_num = (s.points.len() > 1).then_some(last - first);
    let change = change_num
        .map(|d| format!("{d:+.3}"))
        .unwrap_or_else(|| "N/A".into());
    let change_col = match change_num {
        Some(d) if d > 0.0 => t.up(),
        Some(d) if d < 0.0 => t.down(),
        _ => t.text(),
    };

    let stats = [
        ("High", format!("{:.3}", s.high), t.text()),
        ("Low", format!("{:.3}", s.low), t.text()),
        ("Average", format!("{:.3}", s.mean), t.text()),
        ("Range Pos", format!("{:.1}%", s.position(last) * 100.0), t.text()),
        ("Start", format!("{first:.3}"), t.text()),
        ("Change", change, change_col),
    ];

    let avail = ui.available_width().max(80.0);
    let cols = if avail >= 600.0 { 6 } else if avail >= 320.0 { 3 } else { 2 };
    let gap = 6.0;
    let tile_w = ((avail - gap * (cols - 1) as f32) / cols as f32)
        .floor()
        .max(60.0);
    let inner_w = (tile_w - 16.0).max(40.0);

    for chunk in stats.chunks(cols) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (name, val, val_col) in chunk {
                ui.allocate_ui_with_layout(
                    vec2(tile_w, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(tile_w);
                        ui.set_max_width(tile_w);
                        Frame::NONE
                            .fill(t.bar())
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(8, 6))
                            .show(ui, |ui| {
                                ui.set_width(inner_w);
                                ui.set_max_width(inner_w);
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(RichText::new(*name).size(9.5).color(t.muted()));
                                ui.add(
                                    Label::new(mono(val.as_str(), 11.5, *val_col).strong())
                                        .truncate(),
                                )
                                .on_hover_text(val.as_str());
                            });
                    },
                );
            }
        });
    }
}

pub(super) fn table(ui: &mut Ui, t: &OrcaTheme, s: &Series) {
    table_row(
        ui,
        t,
        [("Date", 0.32), ("Value", 0.32), ("Delta", 0.36)],
        true,
        false,
    );
    for (idx, (i, &(date, value))) in s.points.iter().enumerate().rev().enumerate() {
        let d_col = match s.change(i) {
            Some((v, _)) if v > 0.0 => t.up(),
            Some((v, _)) if v < 0.0 => t.down(),
            _ => t.text(),
        };
        let width = ui.available_width().max(80.0);
        let (row_rect, _) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
        if idx % 2 == 1 {
            ui.painter()
                .rect_filled(row_rect, CornerRadius::ZERO, t.bar_2());
        }
        let inner = row_rect.shrink2(vec2(6.0, 0.0));
        let date_w = (inner.width() * 0.32).floor();
        let val_w = (inner.width() * 0.32).floor();
        let date_r = Rect::from_min_size(inner.min, vec2(date_w, inner.height()));
        let val_r = Rect::from_min_size(pos2(date_r.right(), inner.top()), vec2(val_w, inner.height()));
        let chg_r = Rect::from_min_max(pos2(val_r.right(), inner.top()), inner.max);

        let p = ui.painter();
        p.with_clip_rect(p.clip_rect().intersect(date_r)).text(
            Align2::LEFT_CENTER.pos_in_rect(&date_r),
            Align2::LEFT_CENTER,
            date.to_string(),
            FontId::monospace(10.5),
            t.text(),
        );
        p.with_clip_rect(p.clip_rect().intersect(val_r)).text(
            Align2::LEFT_CENTER.pos_in_rect(&val_r),
            Align2::LEFT_CENTER,
            format!("{value:.3}"),
            FontId::monospace(10.5),
            t.text(),
        );
        p.with_clip_rect(p.clip_rect().intersect(chg_r)).text(
            Align2::RIGHT_CENTER.pos_in_rect(&chg_r),
            Align2::RIGHT_CENTER,
            delta(s, i),
            FontId::monospace(10.5),
            d_col,
        );
        p.line_segment(
            [row_rect.left_bottom(), row_rect.right_bottom()],
            Stroke::new(1.0, t.line_2()),
        );
    }
}

use egui_charts::{
    config::{ChartConfig, NavigationButtons},
    model::{Bar, ChartType, LineStyle, PriceLine, Timeframe},
    widget::SeriesId,
    Chart, ChartBuilder,
};

#[derive(Default)]
pub(super) struct LevelChart {
    widget: Option<Box<Chart>>,
    key: Option<super::Key>,
    points: Vec<(chrono::NaiveDate, f64)>,
    surface: Color32,
    average: bool,
}

impl std::fmt::Debug for LevelChart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LevelChart")
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl LevelChart {
    fn build(t: &OrcaTheme, s: &Series) -> Chart {
        let theme = crate::charts::to_egui_charts_theme(t);
        let mut cfg = ChartConfig::default().with_theme(&theme);
        cfg.show_volume = false;
        cfg.show_ohlc_info = false;
        cfg.show_ohlc_change = false;
        cfg.show_ohlc_change_percent = false;
        cfg.show_quote_boxes = false;
        cfg.show_countdown = false;
        cfg.show_watermark = false;
        cfg.show_market_status = false;
        cfg.show_plus_button = false;
        cfg.show_scale_mode_buttons = false;
        cfg.show_realtime_btn = false;
        cfg.show_symbol_labels = false;
        cfg.show_currency = false;
        cfg.navigation_buttons = NavigationButtons::Never;
        cfg.pane_buttons = NavigationButtons::Never;
        cfg.grid_color = t.line_2();
        cfg.right_axis_width = 68.0;
        let tf = if s.weekly {
            Timeframe::Week1
        } else {
            match s.key.frequency {
                orca_econ::models::Frequency::Monthly => Timeframe::Month1,
                orca_econ::models::Frequency::Quarterly => {
                    Timeframe::Custom(std::num::NonZeroU64::new(90 * 86400).unwrap())
                }
                orca_econ::models::Frequency::Annual => {
                    Timeframe::Custom(std::num::NonZeroU64::new(365 * 86400).unwrap())
                }
                _ => Timeframe::Day1,
            }
        };
        let mut chart = ChartBuilder::new()
            .with_symbol(&s.key.id)
            .with_timeframe(tf)
            .with_theme(theme)
            .with_chart_type(ChartType::Line)
            .with_visible_candles(s.points.len() + 1)
            .with_config(cfg)
            .build();
        chart.set_settings_buttons_visible(false);
        chart.set_watermark(None);
        chart.drawings_mut().set_locked(true);
        let mut options = chart.chart_options().clone();
        options.handle_scroll.mouse_wheel = false;
        options.handle_scale.mouse_wheel = false;
        options.time_scale.right_offset = 0.5;
        options.time_scale.lock_visible_time_range_on_resize = true;
        chart.set_chart_options(options);
        chart.set_data(
            SeriesId::MAIN,
            s.points
                .iter()
                .map(|&(date, v)| {
                    Bar::new(date.and_hms_opt(0, 0, 0).unwrap().and_utc(), v, v, v, v, 0.0)
                })
                .collect(),
        );
        chart
    }

    pub(super) fn show(&mut self, ui: &mut Ui, t: &OrcaTheme, s: &Series, average: bool) {
        if s.points.len() < 2 {
            ui.label("One observation available. Trend charts require two distinct dates.");
            return;
        }
        let changed = self.key.as_ref() != Some(&s.key)
            || self.points != s.points
            || self.surface != t.panel();
        if changed {
            self.widget = Some(Box::new(Self::build(t, s)));
            self.points.clone_from(&s.points);
            self.key = Some(s.key.clone());
            self.surface = t.panel();
        }
        let chart = self.widget.as_mut().unwrap();
        if changed || self.average != average {
            self.average = average;
            let lines = if average {
                vec![PriceLine::new(s.mean, t.warn())
                    .with_style(LineStyle::Dashed)
                    .with_title("AVG")]
            } else {
                vec![]
            };
            chart.set_price_lines(SeriesId::MAIN, lines);
        }
        if s.weekly
            && s.points
                .windows(2)
                .any(|w| (w[1].0 - w[0].0).num_days() != 7)
        {
            ui.small("Missing weekly periods detected. Chart shows reported dates only.");
        }
        ui.allocate_ui(vec2(ui.available_width(), 230.0), |ui| {
            chart.show(ui);
        });
        chart.drain_events().for_each(drop);
        changes(ui, t, s);
    }
}

fn changes(ui: &mut Ui, t: &OrcaTheme, s: &Series) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 104.0), Sense::hover());
    let p = ui.painter_at(r);
    p.rect_filled(r, CornerRadius::same(8), t.canvas());
    p.rect_stroke(
        r,
        CornerRadius::same(8),
        Stroke::new(1.0, t.line_2()),
        egui::StrokeKind::Inside,
    );
    let plot = Rect::from_min_max(r.min + vec2(10.0, 14.0), r.right_bottom() - vec2(73.0, 16.0));
    let font = FontId::monospace(9.5);
    let base = r.top() + 50.0;
    let max = (1..s.points.len())
        .filter_map(|i| s.change(i))
        .map(|(v, _)| v.abs())
        .fold(0.0, f64::max);
    p.text(
        pos2(plot.left(), base - 38.0),
        Align2::LEFT_CENTER,
        if s.weekly { "DELTA 1W" } else { "DELTA / OBS" },
        font.clone(),
        t.muted(),
    );
    p.line_segment(
        [pos2(plot.left(), base), pos2(plot.right(), base)],
        Stroke::new(1.0, t.line()),
    );
    p.text(
        pos2(r.right() - 6.0, base),
        Align2::RIGHT_CENTER,
        "0",
        font.clone(),
        t.muted(),
    );
    if max > 0.0 {
        p.text(
            pos2(r.right() - 6.0, base - 28.0),
            Align2::RIGHT_CENTER,
            format!("+{max:.3}"),
            font.clone(),
            t.muted(),
        );
        p.text(
            pos2(r.right() - 6.0, base + 28.0),
            Align2::RIGHT_CENTER,
            format!("-{max:.3}"),
            font.clone(),
            t.muted(),
        );
        for i in 1..s.points.len() {
            let Some((v, _)) = s.change(i) else { continue };
            let cx = x(s, plot, i);
            let half = ((cx - x(s, plot, i - 1)) * 0.34).clamp(0.8, 9.0);
            let bar = Rect::from_two_pos(
                pos2(cx - half, base),
                pos2(cx + half, base - 28.0 * (v / max) as f32),
            );
            p.rect_filled(
                bar,
                CornerRadius::same(2),
                if v > 0.0 { t.up() } else { t.down() },
            );
        }
    }
    p.text(
        pos2(plot.left(), r.bottom() - 4.0),
        Align2::LEFT_BOTTOM,
        s.points[0].0.to_string(),
        font.clone(),
        t.muted(),
    );
    p.text(
        pos2(plot.right(), r.bottom() - 4.0),
        Align2::RIGHT_BOTTOM,
        s.latest().0.to_string(),
        font,
        t.text_2(),
    );
    if let Some(pos) = resp.hover_pos() {
        let i = (0..s.points.len())
            .min_by(|&a, &b| {
                (x(s, plot, a) - pos.x)
                    .abs()
                    .total_cmp(&(x(s, plot, b) - pos.x).abs())
            })
            .unwrap();
        let cx = x(s, plot, i);
        p.line_segment(
            [pos2(cx, plot.top()), pos2(cx, base + 32.0)],
            Stroke::new(1.0, t.text_2()),
        );
        let (date, v) = s.points[i];
        resp.on_hover_text(format!(
            "{date}  {v:.3} {}\nDelta: {}",
            s.key.unit,
            delta(s, i)
        ));
    }
}
