use std::collections::{BTreeMap, HashMap, HashSet};
use std::f32::consts::{FRAC_PI_2, TAU};

use egui::{
    vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Layout, Margin,
    PopupCloseBehavior, Pos2, Rect, RichText, Sense, Shape, Stroke, TextEdit,
};
use egui_charts::model::Bar;
use orca_core::market_ipc::MarketTick;

use crate::shell::format_price;
use crate::theme::OrcaTheme;
use crate::views::alpha::sidebar_watchlist_details::{
    compute_abs_change, format_abs_change, render_selected_symbol_details, WatchlistDetailsContext,
};
use crate::views::monitor::logos::{fallback_logo_badge, symbol_logo_uri};
use crate::views::monitor::models::{format_display_symbol, NewsWireItem, WatchlistRow};
use crate::views::watchlist_groups::{WatchlistGroupsState, GROUP_ALL_ID, GROUP_FAVORITES_ID};

#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum SidebarWatchlistAction {
    FocusSymbol(String),
    GroupsChanged,
    OpenSymbolSearch,
    OpenInspector,
    OpenNewsTab,
    OpenNewsArticle(NewsWireItem),
    OpenAlertsTab,
    OpenAiTechnicals,
    OpenCommunity(Option<String>),
}

#[derive(Debug, Clone)]
pub struct AlphaWatchlistSidebarState {
    pub filter_query: String,
    pub show_search: bool,
    pub group_by_category: bool,
    pub show_chg_column: bool,
    pub collapsed_categories: HashSet<String>,
    pub split_ratio: f32,
    pub community_carousel_idx: usize,
    pub cached_daily_symbol: String,
    pub cached_daily_bars: Vec<Bar>,
}

impl Default for AlphaWatchlistSidebarState {
    fn default() -> Self {
        Self {
            filter_query: String::new(),
            show_search: false,
            group_by_category: true,
            show_chg_column: true,
            collapsed_categories: HashSet::new(),
            split_ratio: 0.48,
            community_carousel_idx: 0,
            cached_daily_symbol: String::new(),
            cached_daily_bars: Vec::new(),
        }
    }
}

pub fn normalize_watchlist_category(raw: &str, symbol: &str) -> &'static str {
    let cat = raw.trim().to_ascii_uppercase();
    let sym = symbol.trim().to_ascii_uppercase();
    let base = sym
        .trim_end_matches("_PERP")
        .trim_end_matches("_SPOT")
        .trim_end_matches(".PERP");

    if cat.contains("INDEX")
        || cat.contains("INDICES")
        || matches!(
            base,
            "COMPC" | "COMPOSITE" | "IHSG" | "IDX30" | "SPX" | "NDX" | "NAS100" | "US30" | "DXY"
        )
        || base.starts_with("FH_SPX")
        || base.starts_with("FH_NAS")
        || base.starts_with("IDXB")
    {
        "INDICES"
    } else if cat.contains("STOCK")
        || cat.contains("EQUIT")
        || cat == "IDX"
        || cat.contains("SAHAM")
        || base.ends_with(".JK")
    {
        "STOCKS"
    } else if cat.contains("FOREX") || cat == "FX" || cat.contains("CURRENC") {
        "FOREX"
    } else if cat.contains("COMMODIT")
        || cat.contains("METAL")
        || cat.contains("ENERGY")
        || base.contains("XAU")
        || base.contains("XAG")
        || base.contains("XTI")
        || base.contains("WTI")
    {
        "COMMODITIES"
    } else if cat.contains("CRYPTO")
        || sym.ends_with("_PERP")
        || sym.ends_with("_SPOT")
        || base.ends_with("USDT")
        || base.ends_with("USDC")
    {
        "CRYPTO"
    } else if cat.contains("BOND") || cat.contains("RATE") || cat.contains("TREASURY") {
        "BONDS & RATES"
    } else {
        "OTHER"
    }
}

fn category_rank(cat: &str) -> u8 {
    match cat {
        "INDICES" => 0,
        "STOCKS" => 1,
        "FOREX" => 2,
        "COMMODITIES" => 3,
        "CRYPTO" => 4,
        "BONDS & RATES" => 5,
        _ => 6,
    }
}

#[derive(Debug, Clone)]
enum WatchlistListItem {
    SectionHeader {
        key: String,
        count: usize,
        collapsed: bool,
    },
    SymbolRow(usize),
}

/// Paints a crisp 5-point vector star without relying on font glyph fallback.
pub fn paint_vector_star(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    filled: bool,
    color: Color32,
) {
    let inner_r = radius * 0.44;
    let mut pts = [Pos2::ZERO; 10];
    for (k, pt) in pts.iter_mut().enumerate() {
        let angle = -FRAC_PI_2 + (k as f32) * (TAU / 10.0);
        let r = if k % 2 == 0 { radius } else { inner_r };
        *pt = Pos2::new(center.x + angle.cos() * r, center.y + angle.sin() * r);
    }

    if filled {
        let mut mesh = egui::Mesh::default();
        let c_idx = mesh.vertices.len() as u32;
        mesh.colored_vertex(center, color);
        for &p in &pts {
            mesh.colored_vertex(p, color);
        }
        for k in 0..10u32 {
            let a = c_idx + 1 + k;
            let b = c_idx + 1 + ((k + 1) % 10);
            mesh.add_triangle(c_idx, a, b);
        }
        painter.add(Shape::mesh(mesh));
    } else {
        painter.add(Shape::closed_line(pts.to_vec(), Stroke::new(1.05, color)));
    }
}

fn paint_chevron_down(painter: &egui::Painter, center: Pos2, half: f32, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    painter.add(Shape::line(
        vec![
            Pos2::new(center.x - half, center.y - half * 0.45),
            Pos2::new(center.x, center.y + half * 0.5),
            Pos2::new(center.x + half, center.y - half * 0.45),
        ],
        stroke,
    ));
}

fn paint_chevron_right(painter: &egui::Painter, center: Pos2, half: f32, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    painter.add(Shape::line(
        vec![
            Pos2::new(center.x - half * 0.45, center.y - half),
            Pos2::new(center.x + half * 0.5, center.y),
            Pos2::new(center.x - half * 0.45, center.y + half),
        ],
        stroke,
    ));
}

fn paint_plus_icon(painter: &egui::Painter, center: Pos2, half: f32, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    painter.line_segment(
        [Pos2::new(center.x - half, center.y), Pos2::new(center.x + half, center.y)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(center.x, center.y - half), Pos2::new(center.x, center.y + half)],
        stroke,
    );
}

fn paint_search_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    let c = Pos2::new(center.x - 1.2, center.y - 1.2);
    painter.circle_stroke(c, 4.3, Stroke::new(1.35, color));
    painter.line_segment(
        [Pos2::new(c.x + 3.0, c.y + 3.0), Pos2::new(center.x + 5.2, center.y + 5.2)],
        Stroke::new(1.45, color),
    );
}

fn paint_dots_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    for dx in [-4.5_f32, 0.0, 4.5] {
        painter.circle_filled(Pos2::new(center.x + dx, center.y), 1.35, color);
    }
}

fn active_group_label(groups: &WatchlistGroupsState) -> String {
    if groups.active_group_id == GROUP_ALL_ID {
        "Watchlist".to_string()
    } else if groups.active_group_id == GROUP_FAVORITES_ID {
        format!("Favorites ({})", groups.favorites.len())
    } else {
        groups
            .groups
            .iter()
            .find(|g| g.id == groups.active_group_id)
            .map(|g| g.name.clone())
            .unwrap_or_else(|| "Watchlist".to_string())
    }
}

fn build_watchlist_items(
    visible_rows: &[&WatchlistRow],
    group_by_category: bool,
    searching: bool,
    collapsed_categories: &HashSet<String>,
) -> (Vec<WatchlistListItem>, Vec<String>) {
    let mut bucket_map: BTreeMap<(u8, &'static str), Vec<usize>> = BTreeMap::new();
    for (idx, row) in visible_rows.iter().enumerate() {
        let cat = normalize_watchlist_category(&row.category, &row.symbol);
        bucket_map
            .entry((category_rank(cat), cat))
            .or_default()
            .push(idx);
    }
    let all_categories: Vec<String> = bucket_map.keys().map(|(_, c)| (*c).to_string()).collect();

    if !group_by_category || bucket_map.len() < 2 {
        let flat = (0..visible_rows.len())
            .map(WatchlistListItem::SymbolRow)
            .collect();
        return (flat, all_categories);
    }

    let mut items = Vec::with_capacity(visible_rows.len() + bucket_map.len());
    for ((_, cat), indices) in bucket_map {
        let collapsed = !searching && collapsed_categories.contains(cat);
        items.push(WatchlistListItem::SectionHeader {
            key: cat.to_string(),
            count: indices.len(),
            collapsed,
        });
        if !collapsed {
            for idx in indices {
                items.push(WatchlistListItem::SymbolRow(idx));
            }
        }
    }
    (items, all_categories)
}

#[allow(clippy::too_many_arguments)]
pub fn render_alpha_watchlist_sidebar(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    groups: &mut WatchlistGroupsState,
    rows: &[WatchlistRow],
    ticks: &HashMap<String, MarketTick>,
    active_symbol: &str,
    state: &mut AlphaWatchlistSidebarState,
    details_ctx: &WatchlistDetailsContext<'_>,
) -> Vec<SidebarWatchlistAction> {
    let mut actions = Vec::new();
    let mut groups_changed = false;
    let total_w = ui.available_width().max(180.0);

    // Filter visible rows up front so category expand/collapse menu knows all present categories.
    let q = state.filter_query.trim().to_ascii_lowercase();
    let visible_rows: Vec<&WatchlistRow> = groups
        .filter_rows(rows)
        .into_iter()
        .filter(|row| {
            q.is_empty()
                || row.symbol.to_ascii_lowercase().contains(&q)
                || row.name.to_ascii_lowercase().contains(&q)
        })
        .collect();
    let (items, all_categories) = build_watchlist_items(
        &visible_rows,
        state.group_by_category,
        !q.is_empty(),
        &state.collapsed_categories,
    );

    // 1. Top Header Bar (34px): Group dropdown + Add (+) + Search + Menu (...)
    let (top_rect, _) = ui.allocate_exact_size(vec2(total_w, 34.0), Sense::hover());
    ui.painter()
        .rect_filled(top_rect, CornerRadius::ZERO, theme.panel());
    let right_reserve = 86.0_f32;
    let left_rect = Rect::from_min_max(
        Pos2::new(top_rect.left() + 8.0, top_rect.top()),
        Pos2::new((top_rect.right() - right_reserve).max(top_rect.left() + 60.0), top_rect.bottom()),
    );
    let mut left_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("alpha_wl_hdr_left")
            .max_rect(left_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    left_ui.set_clip_rect(left_rect.intersect(ui.clip_rect()));

    let grp_label = active_group_label(groups);
    let grp_font = FontId::proportional(13.0);
    let grp_galley = left_ui
        .painter()
        .layout_no_wrap(grp_label.clone(), grp_font.clone(), theme.text());
    let drop_w = (grp_galley.size().x + 24.0).min(left_rect.width().max(48.0));
    let (drop_rect, drop_resp) =
        left_ui.allocate_exact_size(vec2(drop_w, 26.0), Sense::click());
    if drop_resp.hovered() {
        left_ui
            .painter()
            .rect_filled(drop_rect, CornerRadius::same(6), theme.bar());
    }
    let text_pos = Pos2::new(drop_rect.left() + 4.0, drop_rect.center().y);
    let max_lbl_w = (drop_rect.width() - 20.0).max(20.0);
    let clipped_lbl_rect = Rect::from_min_size(
        Pos2::new(drop_rect.left() + 4.0, drop_rect.top()),
        vec2(max_lbl_w, drop_rect.height()),
    );
    left_ui
        .painter()
        .with_clip_rect(clipped_lbl_rect)
        .text(text_pos, Align2::LEFT_CENTER, &grp_label, grp_font, theme.text());
    paint_chevron_down(
        left_ui.painter(),
        Pos2::new(drop_rect.right() - 8.0, drop_rect.center().y),
        3.6,
        theme.text_2(),
    );
    let drop_resp = drop_resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Switch watchlist");

    egui::Popup::menu(&drop_resp)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_min_width(180.0);
            if ui
                .selectable_label(
                    groups.active_group_id == GROUP_ALL_ID,
                    format!("Watchlist ({})", rows.len()),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                groups.active_group_id = GROUP_ALL_ID.to_string();
                groups_changed = true;
                ui.close();
            }
            if ui
                .selectable_label(
                    groups.active_group_id == GROUP_FAVORITES_ID,
                    format!("Favorites ({})", groups.favorites.len()),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                groups.active_group_id = GROUP_FAVORITES_ID.to_string();
                groups_changed = true;
                ui.close();
            }
            if !groups.groups.is_empty() {
                ui.separator();
                let group_list: Vec<(String, String, usize)> = groups
                    .groups
                    .iter()
                    .map(|g| (g.id.clone(), g.name.clone(), g.symbols.len()))
                    .collect();
                for (gid, gname, count) in group_list {
                    if ui
                        .selectable_label(
                            groups.active_group_id == gid,
                            format!("{gname} ({count})"),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        groups.active_group_id = gid;
                        groups_changed = true;
                        ui.close();
                    }
                }
            }
            if let Some(cid) = groups.active_custom_group_id().map(str::to_string) {
                ui.separator();
                if ui
                    .button(format!("+ Add {active_symbol} to group"))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    if groups.add_symbol_to_group(&cid, active_symbol) {
                        groups_changed = true;
                    }
                    ui.close();
                }
            }
        });

    let right_rect = Rect::from_min_max(
        Pos2::new(left_rect.right(), top_rect.top()),
        Pos2::new(top_rect.right() - 6.0, top_rect.bottom()),
    );
    let mut right_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("alpha_wl_hdr_right")
            .max_rect(right_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    right_ui.spacing_mut().item_spacing.x = 2.0;

    let (more_rect, more_resp) = right_ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    if more_resp.hovered() {
        right_ui
            .painter()
            .rect_filled(more_rect, CornerRadius::same(6), theme.bar());
    }
    paint_dots_icon(right_ui.painter(), more_rect.center(), theme.text_2());
    let more_resp = more_resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Watchlist options");
    egui::Popup::menu(&more_resp)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_min_width(175.0);
            if ui
                .checkbox(&mut state.group_by_category, "Group by category")
                .on_hover_cursor(CursorIcon::PointingHand)
                .changed()
            {
                ui.close();
            }
            if ui
                .checkbox(&mut state.show_chg_column, "Show Chg column")
                .on_hover_cursor(CursorIcon::PointingHand)
                .changed()
            {
                ui.close();
            }
            ui.separator();
            if ui
                .button("Expand all sections")
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                state.collapsed_categories.clear();
                ui.close();
            }
            if ui
                .button("Collapse all sections")
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                for cat in &all_categories {
                    state.collapsed_categories.insert(cat.clone());
                }
                ui.close();
            }
            ui.separator();
            if ui
                .button("Open Inspector")
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                actions.push(SidebarWatchlistAction::OpenInspector);
                ui.close();
            }
        });

    let (srch_rect, srch_resp) = right_ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    if state.show_search || srch_resp.hovered() {
        right_ui.painter().rect_filled(
            srch_rect,
            CornerRadius::same(6),
            if state.show_search {
                theme.sel()
            } else {
                theme.bar()
            },
        );
    }
    paint_search_icon(
        right_ui.painter(),
        srch_rect.center(),
        if state.show_search {
            theme.s1()
        } else {
            theme.text_2()
        },
    );
    if srch_resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Filter watchlist")
        .clicked()
    {
        state.show_search = !state.show_search;
        if !state.show_search {
            state.filter_query.clear();
        }
    }

    let (add_rect, add_resp) = right_ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    if add_resp.hovered() {
        right_ui
            .painter()
            .rect_filled(add_rect, CornerRadius::same(6), theme.bar());
    }
    paint_plus_icon(right_ui.painter(), add_rect.center(), 5.5, theme.text_2());
    if add_resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Add or search symbol")
        .clicked()
    {
        actions.push(SidebarWatchlistAction::OpenSymbolSearch);
    }

    // 2. Optional Filter Input Row
    if state.show_search || !state.filter_query.is_empty() {
        Frame::NONE
            .inner_margin(Margin::symmetric(8, 2))
            .show(ui, |ui| {
                let clear_w = if state.filter_query.is_empty() {
                    0.0
                } else {
                    24.0
                };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let input_w = (ui.available_width()
                        - clear_w
                        - if clear_w > 0.0 { 4.0 } else { 0.0 })
                    .max(80.0);
                    ui.add_sized(
                        [input_w, 26.0],
                        TextEdit::singleline(&mut state.filter_query)
                            .hint_text("Filter watchlist...")
                            .margin(egui::Margin::symmetric(8, 5))
                            .font(FontId::proportional(11.5)),
                    );
                    if clear_w > 0.0 {
                        let clr = egui::Button::new(RichText::new("×").size(12.0).color(theme.muted()))
                            .fill(theme.bar())
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(6))
                            .min_size(vec2(24.0, 26.0));
                        if ui
                            .add(clr)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text("Clear filter")
                            .clicked()
                        {
                            state.filter_query.clear();
                        }
                    }
                });
            });
        ui.add_space(2.0);
    }

    // 3. Responsive 4-Column Table Header (SYMBOL | LAST | [CHG] | CHG%)
    let hdr_w = ui.available_width().max(180.0);
    let show_chg = hdr_w >= 278.0 && state.show_chg_column;
    let pct_w = if show_chg { 52.0_f32 } else { 54.0_f32 };
    let chg_w = if show_chg { 52.0_f32 } else { 0.0_f32 };
    let last_w = if show_chg { 68.0_f32 } else { 72.0_f32 };
    let col_gap = 6.0_f32;

    let (hdr_rect, _) = ui.allocate_exact_size(vec2(hdr_w, 24.0), Sense::hover());
    let hp = ui.painter();
    hp.rect_filled(hdr_rect, CornerRadius::ZERO, theme.panel());
    hp.line_segment(
        [hdr_rect.left_bottom(), hdr_rect.right_bottom()],
        Stroke::new(1.0, theme.line_2()),
    );
    hp.text(
        Pos2::new(hdr_rect.left() + 10.0, hdr_rect.center().y),
        Align2::LEFT_CENTER,
        "SYMBOL",
        FontId::proportional(10.0),
        theme.muted(),
    );
    let pct_right = hdr_rect.right() - 10.0;
    let (chg_right, last_right) = if show_chg {
        let cr = pct_right - pct_w - col_gap;
        let lr = cr - chg_w - col_gap;
        (cr, lr)
    } else {
        (pct_right, pct_right - pct_w - col_gap)
    };
    hp.text(
        Pos2::new(pct_right, hdr_rect.center().y),
        Align2::RIGHT_CENTER,
        "CHG%",
        FontId::proportional(10.0),
        theme.muted(),
    );
    if show_chg {
        hp.text(
            Pos2::new(chg_right, hdr_rect.center().y),
            Align2::RIGHT_CENTER,
            "CHG",
            FontId::proportional(10.0),
            theme.muted(),
        );
    }
    hp.text(
        Pos2::new(last_right, hdr_rect.center().y),
        Align2::RIGHT_CENTER,
        "LAST",
        FontId::proportional(10.0),
        theme.muted(),
    );

    // 4. Split Layout Calculations
    let active_detail = rows
        .iter()
        .find(|r| r.symbol.eq_ignore_ascii_case(active_symbol));
    let total_remaining_h = ui.available_height().max(120.0);
    let show_detail_pane = active_detail.is_some() && total_remaining_h >= 300.0;
    let split_h = 7.0_f32;
    let top_list_h = if show_detail_pane {
        let min_top = 110.0_f32;
        let max_top = (total_remaining_h - 160.0).max(min_top);
        (total_remaining_h * state.split_ratio).clamp(min_top, max_top)
    } else {
        total_remaining_h
    };

    let mut focus_sym: Option<String> = None;
    let mut fav_toggle_sym: Option<String> = None;
    let mut toggle_cat: Option<String> = None;

    // 5. Virtualized Watchlist Rows with Collapsible Category Sections
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .id_salt("alpha_sidebar_wl")
            .max_height(top_list_h)
            .auto_shrink([false, false])
            .show_rows(ui, 32.0, items.len(), |ui, row_range| {
                let row_w = ui.available_width().max(180.0);
                if items.is_empty() {
                    ui.add_space(12.0);
                    Frame::NONE
                        .inner_margin(Margin::symmetric(12, 0))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new("No symbols match this watchlist filter.")
                                    .size(11.0)
                                    .color(theme.muted()),
                            );
                        });
                    return;
                }
                for item in &items[row_range] {
                    match item {
                        WatchlistListItem::SectionHeader {
                            key,
                            count,
                            collapsed,
                        } => {
                            let (sec_rect, sec_resp) =
                                ui.allocate_exact_size(vec2(row_w, 32.0), Sense::click());
                            let p = ui.painter();
                            let bg = if sec_resp.hovered() {
                                theme.bar_2()
                            } else {
                                theme.panel()
                            };
                            p.rect_filled(sec_rect, CornerRadius::ZERO, bg);
                            p.line_segment(
                                [sec_rect.left_bottom(), sec_rect.right_bottom()],
                                Stroke::new(1.0, theme.line_2()),
                            );
                            let chev_c = Pos2::new(sec_rect.left() + 14.0, sec_rect.center().y);
                            if *collapsed {
                                paint_chevron_right(p, chev_c, 3.2, theme.muted());
                            } else {
                                paint_chevron_down(p, chev_c, 3.2, theme.muted());
                            }
                            p.text(
                                Pos2::new(sec_rect.left() + 26.0, sec_rect.center().y),
                                Align2::LEFT_CENTER,
                                key,
                                FontId::proportional(10.0),
                                theme.muted(),
                            );
                            p.text(
                                Pos2::new(sec_rect.right() - 10.0, sec_rect.center().y),
                                Align2::RIGHT_CENTER,
                                count.to_string(),
                                FontId::monospace(9.5),
                                theme.muted(),
                            );
                            if sec_resp
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text("Toggle section")
                                .clicked()
                            {
                                toggle_cat = Some(key.clone());
                            }
                        }
                        WatchlistListItem::SymbolRow(idx) => {
                            let row = visible_rows[*idx];
                            let active = row.symbol.eq_ignore_ascii_case(active_symbol);
                            let is_fav = groups.is_favorite(&row.symbol);
                            let tick = ticks.get(&row.symbol).or_else(|| {
                                ticks
                                    .iter()
                                    .find(|(k, _)| k.eq_ignore_ascii_case(&row.symbol))
                                    .map(|(_, v)| v)
                            });
                            let last_price = tick
                                .map(|t| t.p)
                                .filter(|p| p.is_finite() && *p > 0.0)
                                .unwrap_or(row.last);
                            let pct = tick
                                .and_then(|t| t.chg24)
                                .filter(|v| v.is_finite())
                                .or_else(|| row.pct_24h.filter(|v| v.is_finite()));
                            let sym_key = row.symbol.trim().to_ascii_uppercase();
                            let baseline = details_ctx
                                .daily_cache
                                .get(&sym_key)
                                .and_then(|e| e.baseline_close);
                            let abs_chg = compute_abs_change(last_price, pct, baseline);
                            let (base, _) = format_display_symbol(&row.symbol);

                            let row_h = 32.0_f32;
                            let (row_rect, row_resp) =
                                ui.allocate_exact_size(vec2(row_w, row_h), Sense::click());
                            let star_rect = Rect::from_min_size(
                                Pos2::new(row_rect.left() + 2.0, row_rect.top()),
                                vec2(18.0, row_h),
                            );
                            let star_resp = ui.interact(
                                star_rect,
                                ui.scope_id().with(("wl_star", &row.symbol)),
                                Sense::click(),
                            );
                            let row_bg = if active {
                                theme.sel()
                            } else if row_resp.hovered() || star_resp.hovered() {
                                theme.bar_2()
                            } else {
                                Color32::TRANSPARENT
                            };
                            let p = ui.painter();
                            p.rect_filled(row_rect, CornerRadius::ZERO, row_bg);
                            p.line_segment(
                                [row_rect.left_bottom(), row_rect.right_bottom()],
                                Stroke::new(1.0, theme.line_2()),
                            );

                            if is_fav || row_resp.hovered() || star_resp.hovered() {
                                paint_vector_star(
                                    p,
                                    star_rect.center(),
                                    4.4,
                                    is_fav,
                                    if is_fav {
                                        theme.warn()
                                    } else if star_resp.hovered() {
                                        theme.text_2()
                                    } else {
                                        theme.muted()
                                    },
                                );
                            }

                            let logo_rect = Rect::from_center_size(
                                Pos2::new(star_rect.right() + 10.0, row_rect.center().y),
                                vec2(20.0, 20.0),
                            );
                            let uri = symbol_logo_uri(&row.symbol);
                            match ui.ctx().try_load_texture(
                                &uri,
                                egui::TextureOptions::LINEAR,
                                egui::SizeHint::default(),
                            ) {
                                Ok(egui::load::TexturePoll::Ready { texture }) => {
                                    egui::Image::from_texture(texture)
                                        .fit_to_exact_size(vec2(20.0, 20.0))
                                        .corner_radius(CornerRadius::same(10))
                                        .paint_at(ui, logo_rect);
                                }
                                _ => {
                                    let (bg, initials) = fallback_logo_badge(&row.symbol);
                                    p.circle_filled(logo_rect.center(), 10.0, bg);
                                    p.text(
                                        logo_rect.center(),
                                        Align2::CENTER_CENTER,
                                        initials,
                                        FontId::proportional(8.0),
                                        Color32::WHITE,
                                    );
                                }
                            }

                            let r_pct_right = row_rect.right() - 10.0;
                            let (r_chg_right, r_last_right) = if show_chg {
                                let cr = r_pct_right - pct_w - col_gap;
                                let lr = cr - chg_w - col_gap;
                                (cr, lr)
                            } else {
                                (r_pct_right, r_pct_right - pct_w - col_gap)
                            };
                            let pct_col = match pct {
                                Some(v) if v > 0.0 => theme.up(),
                                Some(v) if v < 0.0 => theme.down(),
                                _ => theme.muted(),
                            };
                            let pct_txt = match pct {
                                Some(v) => format!("{v:+.2}%"),
                                None => "—".to_string(),
                            };
                            p.text(
                                Pos2::new(r_pct_right, row_rect.center().y),
                                Align2::RIGHT_CENTER,
                                pct_txt,
                                FontId::monospace(10.5),
                                pct_col,
                            );
                            if show_chg {
                                let (chg_txt, chg_col) = match abs_chg {
                                    Some(c) if c > 0.0 => {
                                        (format_abs_change(c, last_price), theme.up())
                                    }
                                    Some(c) if c < 0.0 => {
                                        (format_abs_change(c, last_price), theme.down())
                                    }
                                    Some(c) => (format_abs_change(c, last_price), theme.muted()),
                                    None => ("—".to_string(), theme.muted()),
                                };
                                p.text(
                                    Pos2::new(r_chg_right, row_rect.center().y),
                                    Align2::RIGHT_CENTER,
                                    chg_txt,
                                    FontId::monospace(10.0),
                                    chg_col,
                                );
                            }
                            let last_col = match tick {
                                Some(t) if t.live == Some(true) && t.d > 0 => theme.up(),
                                Some(t) if t.live == Some(true) && t.d < 0 => theme.down(),
                                _ if active => theme.text(),
                                _ => theme.text_2(),
                            };
                            p.text(
                                Pos2::new(r_last_right, row_rect.center().y),
                                Align2::RIGHT_CENTER,
                                format_price(last_price),
                                FontId::monospace(10.8),
                                last_col,
                            );

                            let sym_left = logo_rect.right() + 7.0;
                            let sym_right = (r_last_right - last_w - 4.0).max(sym_left + 16.0);
                            let sym_rect = Rect::from_min_max(
                                Pos2::new(sym_left, row_rect.top()),
                                Pos2::new(sym_right, row_rect.bottom()),
                            );
                            let mut sym_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(sym_rect)
                                    .layout(Layout::left_to_right(Align::Center)),
                            );
                            sym_ui.set_clip_rect(sym_rect.intersect(ui.clip_rect()));
                            sym_ui.spacing_mut().item_spacing.x = 3.0;
                            sym_ui.add(
                                egui::Label::new(
                                    RichText::new(base)
                                        .size(11.5)
                                        .strong()
                                        .color(if active { theme.s1() } else { theme.text() }),
                                )
                                .truncate(),
                            );
                            if row.stale {
                                sym_ui.label(
                                    RichText::new("D")
                                        .size(8.5)
                                        .strong()
                                        .color(theme.warn()),
                                );
                            } else if tick.and_then(|t| t.live) == Some(true) {
                                let (dr, _) =
                                    sym_ui.allocate_exact_size(vec2(5.0, 5.0), Sense::hover());
                                sym_ui.painter().circle_filled(dr.center(), 2.2, theme.up());
                            }

                            if star_resp
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text("Toggle favorite")
                                .clicked()
                            {
                                fav_toggle_sym = Some(row.symbol.clone());
                            } else if row_resp
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                focus_sym = Some(row.symbol.clone());
                            }
                        }
                    }
                }
            });
    });

    // 6. Draggable Horizontal Split Divider + Bottom Sticky/Scrollable Symbol Details
    if show_detail_pane {
        if let Some(detail_row) = active_detail {
            let (split_rect, split_resp) =
                ui.allocate_exact_size(vec2(total_w, split_h), Sense::drag());
            let split_resp = split_resp.on_hover_cursor(CursorIcon::ResizeVertical);
            let highlight = split_resp.hovered() || split_resp.dragged();
            if split_resp.dragged() {
                let delta_y = split_resp.drag_delta().y;
                state.split_ratio = ((top_list_h + delta_y) / total_remaining_h).clamp(0.24, 0.76);
            }
            let p = ui.painter();
            let line_col = if highlight { theme.s1() } else { theme.line() };
            p.line_segment(
                [
                    Pos2::new(split_rect.left(), split_rect.center().y),
                    Pos2::new(split_rect.right(), split_rect.center().y),
                ],
                Stroke::new(if highlight { 2.0 } else { 1.0 }, line_col),
            );
            if highlight {
                let grip = Rect::from_center_size(split_rect.center(), vec2(28.0, 3.0));
                p.rect_filled(grip, CornerRadius::same(2), theme.s1());
            }

            let detail_tick = ticks.get(&detail_row.symbol).or_else(|| {
                ticks
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(&detail_row.symbol))
                    .map(|(_, v)| v)
            });
            let is_detail_fav = groups.is_favorite(&detail_row.symbol);
            let (detail_actions, detail_toggle_fav) = render_selected_symbol_details(
                ui,
                theme,
                detail_row,
                detail_tick,
                is_detail_fav,
                &mut state.community_carousel_idx,
                details_ctx,
            );
            actions.extend(detail_actions);
            if detail_toggle_fav {
                fav_toggle_sym = Some(detail_row.symbol.clone());
            }
        }
    }

    if let Some(cat) = toggle_cat {
        if !state.collapsed_categories.remove(&cat) {
            state.collapsed_categories.insert(cat);
        }
    }
    if let Some(sym) = fav_toggle_sym {
        groups.toggle_favorite(&sym);
        groups_changed = true;
    }
    if groups_changed {
        actions.push(SidebarWatchlistAction::GroupsChanged);
    }
    if let Some(sym) = focus_sym {
        actions.push(SidebarWatchlistAction::FocusSymbol(sym));
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemePreference;
    use crate::views::alpha::sidebar_watchlist_details::{
        compute_real_performance, compute_technicals_gauge,
    };
    use chrono::{DateTime, Duration as ChronoDuration, Utc};
    use orca_core::community::CommunityIdea;

    fn sample_row(symbol: &str, name: &str, category: &str, last: f64, pct: f64) -> WatchlistRow {
        WatchlistRow {
            symbol: symbol.into(),
            name: name.into(),
            category: category.into(),
            last,
            bid: None,
            ask: None,
            pct_24h: Some(pct),
            change_basis: None,
            high_24h: Some(last * 1.02),
            low_24h: Some(last * 0.98),
            volume_24h: Some(1_250_000.0),
            spark: Vec::new(),
            source: Some("PIA".into()),
            received_at_ms: Some(1_700_000_000_000),
            stale: false,
        }
    }

    fn make_bars(start_ts: i64, step_secs: i64, closes: &[f64]) -> Vec<Bar> {
        closes
            .iter()
            .enumerate()
            .map(|(i, &c)| {
                let time = DateTime::<Utc>::from_timestamp(start_ts + (i as i64) * step_secs, 0)
                    .unwrap();
                Bar::new(time, c * 0.999, c * 1.004, c * 0.996, c, 100.0)
            })
            .collect()
    }

    #[test]
    fn watchlist_sidebar_renders_single_row_pills_without_overflow() {
        let rows = vec![
            sample_row("BTCUSDT_PERP", "Bitcoin Perp", "CRYPTO", 46_380.0, -1.44),
            sample_row("XAUUSD", "Gold Spot", "COMMODITIES", 3_674.43, 0.45),
        ];
        let ticks = HashMap::new();
        let daily_cache = HashMap::new();
        let avatars = HashMap::new();
        let details_ctx = WatchlistDetailsContext {
            active_bars: &[],
            daily_bars: &[],
            active_tf: "1D",
            daily_cache: &daily_cache,
            news: &[],
            community_ideas: &[],
            community_avatars: &avatars,
            ws_connected: true,
        };

        for pref in [ThemePreference::Dark, ThemePreference::Light] {
            let mut theme = OrcaTheme::default();
            theme.set_preference(pref);
            for width in [240.0_f32, 310.0_f32] {
                let mut groups = WatchlistGroupsState::default();
                let mut state = AlphaWatchlistSidebarState::default();
                let ctx = egui::Context::default();
                let raw = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 640.0))),
                    ..Default::default()
                };
                let out = ctx.run_ui(raw, |ui| {
                    egui::Panel::right("wl_test_sidebar")
                        .exact_size(width)
                        .show(ui, |ui| {
                            let _ = render_alpha_watchlist_sidebar(
                                ui,
                                &theme,
                                &mut groups,
                                &rows,
                                &ticks,
                                "XAUUSD",
                                &mut state,
                                &details_ctx,
                            );
                        });
                });
                let dbg = format!("{:?}", out.shapes);
                out.drop_without_applying_deltas();
                assert!(dbg.contains("SYMBOL"));
                assert!(dbg.contains("LAST"));
                assert!(dbg.contains("CHG%"));
                if width >= 300.0 {
                    assert!(dbg.contains("\"CHG\""));
                }
            }
        }
    }

    #[test]
    fn collapsible_category_sections_hide_and_show_rows() {
        let rows = [
            sample_row("BTCUSDT_PERP", "Bitcoin", "CRYPTO", 46_000.0, 1.2),
            sample_row("XAUUSD", "Gold", "COMMODITIES", 3_600.0, 0.5),
            sample_row("BBRI.JK", "Bank Rakyat", "STOCKS", 4_200.0, -0.4),
        ];
        let refs: Vec<&WatchlistRow> = rows.iter().collect();

        let (expanded, cats) = build_watchlist_items(&refs, true, false, &HashSet::new());
        assert_eq!(cats, vec!["STOCKS", "COMMODITIES", "CRYPTO"]);
        assert_eq!(expanded.len(), 6); // 3 headers + 3 rows

        let mut collapsed = HashSet::new();
        collapsed.insert("CRYPTO".to_string());
        let (hidden, _) = build_watchlist_items(&refs, true, false, &collapsed);
        assert_eq!(hidden.len(), 5); // CRYPTO row hidden

        // Active search auto-expands collapsed sections
        let (searching, _) = build_watchlist_items(&refs, true, true, &collapsed);
        assert_eq!(searching.len(), 6);
    }

    #[test]
    fn compute_technicals_gauge_distinguishes_uptrend_downtrend_and_insufficient_bars() {
        let base_ts = 1_700_000_000_i64;
        let short_bars = make_bars(base_ts, 3600, &[100.0; 15]);
        assert!(compute_technicals_gauge(&short_bars).is_none());

        let up_closes: Vec<f64> = (0..60).map(|i| 100.0 + (i as f64) * 1.2).collect();
        let up_summary = compute_technicals_gauge(&make_bars(base_ts, 3600, &up_closes)).unwrap();
        assert!(
            up_summary.score > 0.15,
            "expected bullish score, got {}",
            up_summary.score
        );
        assert!(matches!(up_summary.label, "Buy" | "Strong buy"));

        let down_closes: Vec<f64> = (0..60).map(|i| 200.0 - (i as f64) * 1.5).collect();
        let down_summary =
            compute_technicals_gauge(&make_bars(base_ts, 3600, &down_closes)).unwrap();
        assert!(
            down_summary.score < -0.15,
            "expected bearish score, got {}",
            down_summary.score
        );
        assert!(matches!(down_summary.label, "Sell" | "Strong sell"));
    }

    #[test]
    fn compute_real_performance_only_reports_covered_horizons() {
        let end = Utc::now();
        let start_15d = (end - ChronoDuration::days(15)).timestamp();
        let closes_15d: Vec<f64> = (0..16).map(|i| 100.0 + (i as f64)).collect();
        let daily_15d = make_bars(start_15d, 86_400, &closes_15d);
        let tiles_short = compute_real_performance(115.0, Some(0.87), &daily_15d, &daily_15d);
        let map_short: HashMap<&str, Option<f64>> =
            tiles_short.iter().map(|t| (t.label, t.pct)).collect();
        assert!(map_short.get("1W").copied().flatten().is_some());
        assert!(map_short.get("1Y").copied().flatten().is_none());

        let start_40d = (end - ChronoDuration::days(40)).timestamp();
        let closes_40d: Vec<f64> = (0..41).map(|i| 100.0 + (i as f64) * 0.5).collect();
        let daily_40d = make_bars(start_40d, 86_400, &closes_40d);
        let tiles_40d = compute_real_performance(120.0, Some(0.4), &daily_40d, &daily_40d);
        assert_eq!(tiles_40d[0].label, "1W");
        assert_eq!(tiles_40d[1].label, "1M");
        assert!(tiles_40d[0].pct.is_some());
        assert!(tiles_40d[1].pct.is_some());
        assert_eq!(tiles_40d[5].label, "1Y");
        assert!(tiles_40d[5].pct.is_none());
    }

    #[test]
    fn watchlist_details_renders_sections_in_dark_and_light_modes() {
        let rows = vec![
            sample_row("XAUUSD", "Gold Spot", "COMMODITIES", 3_558.33, 0.49),
            sample_row("BBRI.JK", "Bank Rakyat", "STOCKS", 3_070.0, 0.99),
        ];
        let base_ts = (Utc::now() - ChronoDuration::days(60)).timestamp();
        let closes: Vec<f64> = (0..61).map(|i| 3_400.0 + (i as f64) * 2.5).collect();
        let bars = make_bars(base_ts, 86_400, &closes);
        let news = vec![NewsWireItem {
            id: "n1".into(),
            title: "Gold rises ahead of policy decision".into(),
            source: "Wire".into(),
            url: "https://example.invalid/gold".into(),
            media_url: None,
            published_at: Some(Utc::now().timestamp() - 1800),
            impact: None,
            sentiment: None,
            summary: "Bullion bids hold firm.".into(),
            content: String::new(),
            symbols: vec!["XAUUSD".into()],
            category: None,
        }];
        let ideas = vec![CommunityIdea {
            id: "i1".into(),
            author_id: "u1".into(),
            author_name: Some("analyst_id".into()),
            author_avatar_url: None,
            is_owner: false,
            symbol: "XAUUSD".into(),
            timeframe: "1D".into(),
            bias: "long".into(),
            title: "Gold structure holding higher lows".into(),
            body: String::new(),
            created_at_ms: Utc::now().timestamp_millis() - 3_600_000,
            news_card: None,
            chart_media_id: None,
        }];
        let ticks = HashMap::new();
        let daily_cache = HashMap::new();
        let avatars = HashMap::new();
        let details_ctx = WatchlistDetailsContext {
            active_bars: &bars,
            daily_bars: &bars,
            active_tf: "1D",
            daily_cache: &daily_cache,
            news: &news,
            community_ideas: &ideas,
            community_avatars: &avatars,
            ws_connected: true,
        };

        for pref in [ThemePreference::Dark, ThemePreference::Light] {
            let mut theme = OrcaTheme::default();
            theme.set_preference(pref);
            let mut groups = WatchlistGroupsState::default();
            let mut state = AlphaWatchlistSidebarState {
                split_ratio: 0.28, // Give generous room to scroll details
                ..Default::default()
            };
            let ctx = egui::Context::default();
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320.0, 1800.0))),
                ..Default::default()
            };
            let out = ctx.run_ui(raw, |ui| {
                egui::Panel::right("wl_details_test")
                    .exact_size(320.0)
                    .show(ui, |ui| {
                        let _ = render_alpha_watchlist_sidebar(
                            ui,
                            &theme,
                            &mut groups,
                            &rows,
                            &ticks,
                            "XAUUSD",
                            &mut state,
                            &details_ctx,
                        );
                    });
            });
            let dbg = format!("{:?}", out.shapes);
            out.drop_without_applying_deltas();
            assert!(dbg.contains("News"));
            assert!(dbg.contains("Performance"));
            assert!(dbg.contains("Technicals"));
            assert!(dbg.contains("Community"));
        }
    }
}
