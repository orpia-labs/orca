use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Local};
use egui::{
    Align, Color32, ComboBox, CornerRadius, CursorIcon, Frame, Key, Layout, Margin, Pos2, Rect,
    RichText, Sense, Stroke, TextEdit, Vec2,
};
use orca_core::community::{
    CommunityComment, CommunityIdea, CommunityRoomMessage, CommunityStreamState, IdeaBias,
    IdeaReactionSummary, RelationshipAction, ReportKind, MARKET_ROOMS,
};

use crate::theme::OrcaTheme;

const TIMEFRAMES: [&str; 9] = ["1m", "5m", "15m", "30m", "1h", "4h", "1d", "1w", "1mo"];
const QUICK_SYMBOLS: [&str; 5] = ["XAUUSD", "BTCUSDT", "ETHUSDT", "EURUSD", "NAS100"];
const FEED_MAX_W: f32 = 660.0;
const ROOMS_MAX_W: f32 = 760.0;
const FEED_BODY_PREVIEW_CHARS: usize = 280;
const FEED_MEDIA_MAX_H: f32 = 460.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CommunityTab {
    #[default]
    Ideas,
    Bookmarks,
    Rooms,
}

#[derive(Debug, Clone)]
pub struct ReportDialogState {
    pub kind: ReportKind,
    pub target_id: String,
    pub room: Option<String>,
    pub reason: String,
}

pub fn alpha_tf_to_community_tf(tf: &str) -> &'static str {
    match tf.trim().to_ascii_lowercase().as_str() {
        "1" | "1m" => "1m",
        "5" | "5m" => "5m",
        "15" | "15m" => "15m",
        "30" | "30m" => "30m",
        "60" | "1h" => "1h",
        "240" | "4h" => "4h",
        "d" | "1d" => "1d",
        "w" | "1w" => "1w",
        "m" | "1mo" | "mo" => "1mo",
        _ => "1h",
    }
}

#[derive(Clone)]
pub struct DraftChartSnapshot {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub label: String,
    pub chart_meta: Option<orca_sync_protocol::dto::ChartSnapshotMeta>,
    pub preview: Option<egui::TextureHandle>,
}

impl std::fmt::Debug for DraftChartSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DraftChartSnapshot")
            .field("bytes_len", &self.bytes.len())
            .field("width", &self.width)
            .field("height", &self.height)
            .field("label", &self.label)
            .field("chart_meta", &self.chart_meta)
            .field("has_preview", &self.preview.is_some())
            .finish()
    }
}

#[derive(Clone)]
pub struct CommunityViewState {
    pub active_tab: CommunityTab,
    pub symbol_filter: String,
    pub ideas: Vec<CommunityIdea>,
    pub bookmarks: Vec<CommunityIdea>,
    pub selected_idea_id: Option<String>,
    pub comments_by_idea: HashMap<String, Vec<CommunityComment>>,
    pub summaries_by_idea: HashMap<String, IdeaReactionSummary>,
    pub composer_open: bool,
    pub editing_idea_id: Option<String>,
    pub editing_existing_media_id: Option<String>,
    pub editing_clear_media: bool,
    pub delete_confirm_idea: Option<(String, String)>,
    pub draft_symbol: String,
    pub draft_timeframe: String,
    pub draft_bias: IdeaBias,
    pub draft_title: String,
    pub draft_body: String,
    pub draft_news_id: String,
    pub draft_snapshot: Option<DraftChartSnapshot>,
    pub confirm_public: bool,
    pub comment_draft: String,
    pub comment_reply_to: Option<String>,
    pub active_room: String,
    pub room_messages: HashMap<String, Vec<CommunityRoomMessage>>,
    pub room_stream_state: CommunityStreamState,
    pub room_draft: String,
    pub room_reply_to: Option<String>,
    pub report_dialog: Option<ReportDialogState>,
    pub media_textures: HashMap<String, egui::TextureHandle>,
    pub pending_media_images: HashMap<String, egui::ColorImage>,
    pub media_loading: HashSet<String>,
    pub media_errors: HashMap<String, String>,
    pub author_avatars: HashMap<String, egui::TextureHandle>,
    pub author_avatars_requested: HashSet<String>,
    pub image_lightbox: Option<String>,
    pub expanded_bodies: HashSet<String>,
    pub scroll_to_top_requested: bool,
    pub loading: bool,
    pub status_notice: Option<String>,
    pub last_error: Option<String>,
}

impl std::fmt::Debug for CommunityViewState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommunityViewState")
            .field("active_tab", &self.active_tab)
            .field("symbol_filter", &self.symbol_filter)
            .field("ideas_len", &self.ideas.len())
            .field("bookmarks_len", &self.bookmarks.len())
            .field("selected_idea_id", &self.selected_idea_id)
            .field("composer_open", &self.composer_open)
            .field("editing_idea_id", &self.editing_idea_id)
            .field("editing_clear_media", &self.editing_clear_media)
            .field("delete_confirm_idea", &self.delete_confirm_idea)
            .field("draft_snapshot", &self.draft_snapshot)
            .field("media_textures_len", &self.media_textures.len())
            .field("pending_media_len", &self.pending_media_images.len())
            .field("media_loading_len", &self.media_loading.len())
            .field("media_errors_len", &self.media_errors.len())
            .field("author_avatars_len", &self.author_avatars.len())
            .field(
                "author_avatars_requested_len",
                &self.author_avatars_requested.len(),
            )
            .field("image_lightbox", &self.image_lightbox)
            .field("expanded_bodies_len", &self.expanded_bodies.len())
            .field("scroll_to_top_requested", &self.scroll_to_top_requested)
            .field("loading", &self.loading)
            .field("last_error", &self.last_error)
            .finish()
    }
}

impl Default for CommunityViewState {
    fn default() -> Self {
        Self {
            active_tab: CommunityTab::Ideas,
            symbol_filter: String::new(),
            ideas: Vec::new(),
            bookmarks: Vec::new(),
            selected_idea_id: None,
            comments_by_idea: HashMap::new(),
            summaries_by_idea: HashMap::new(),
            composer_open: false,
            editing_idea_id: None,
            editing_existing_media_id: None,
            editing_clear_media: false,
            delete_confirm_idea: None,
            draft_symbol: "BTCUSDT".to_string(),
            draft_timeframe: "1h".to_string(),
            draft_bias: IdeaBias::Neutral,
            draft_title: String::new(),
            draft_body: String::new(),
            draft_news_id: String::new(),
            draft_snapshot: None,
            confirm_public: false,
            comment_draft: String::new(),
            comment_reply_to: None,
            active_room: MARKET_ROOMS[0].to_string(),
            room_messages: HashMap::new(),
            room_stream_state: CommunityStreamState::Disconnected,
            room_draft: String::new(),
            room_reply_to: None,
            report_dialog: None,
            media_textures: HashMap::new(),
            pending_media_images: HashMap::new(),
            media_loading: HashSet::new(),
            media_errors: HashMap::new(),
            author_avatars: HashMap::new(),
            author_avatars_requested: HashSet::new(),
            image_lightbox: None,
            expanded_bodies: HashSet::new(),
            scroll_to_top_requested: false,
            loading: false,
            status_notice: None,
            last_error: None,
        }
    }
}

impl CommunityViewState {
    pub fn clear_account_data(&mut self) {
        *self = Self::default();
    }

    pub fn is_editing(&self) -> bool {
        self.editing_idea_id.is_some()
    }

    pub fn can_save_idea(&self) -> bool {
        !self.draft_symbol.trim().is_empty()
            && !self.draft_title.trim().is_empty()
            && !self.draft_body.trim().is_empty()
    }

    pub fn can_publish_idea(&self) -> bool {
        self.confirm_public && self.can_save_idea()
    }

    pub fn start_editing_idea(&mut self, idea: &CommunityIdea) {
        self.active_tab = CommunityTab::Ideas;
        self.composer_open = true;
        self.editing_idea_id = Some(idea.id.clone());
        self.editing_existing_media_id = idea.chart_media_id.clone();
        self.editing_clear_media = false;
        self.draft_symbol = idea.symbol.clone();
        self.draft_timeframe = idea.timeframe.clone();
        self.draft_bias = if idea.bias.eq_ignore_ascii_case("long") {
            IdeaBias::Long
        } else if idea.bias.eq_ignore_ascii_case("short") {
            IdeaBias::Short
        } else {
            IdeaBias::Neutral
        };
        self.draft_title = idea.title.clone();
        self.draft_body = idea.body.clone();
        self.draft_news_id.clear();
        self.draft_snapshot = None;
        self.confirm_public = true;
        self.scroll_to_top_requested = true;
    }

    pub fn cancel_composer(&mut self) {
        self.composer_open = false;
        self.editing_idea_id = None;
        self.editing_existing_media_id = None;
        self.editing_clear_media = false;
        self.draft_title.clear();
        self.draft_body.clear();
        self.draft_news_id.clear();
        self.draft_snapshot = None;
        self.confirm_public = false;
    }

    pub fn merge_room_messages(&mut self, room: &str, incoming: Vec<CommunityRoomMessage>) {
        if incoming.is_empty() {
            return;
        }
        let list = self.room_messages.entry(room.to_string()).or_default();
        for msg in incoming {
            if let Some(pos) = list.iter().position(|existing| existing.seq == msg.seq) {
                list[pos] = msg;
            } else {
                list.push(msg);
            }
        }
        list.sort_by_key(|m| m.seq);
    }

    pub fn latest_room_seq(&self, room: &str) -> Option<i64> {
        self.room_messages
            .get(room)
            .and_then(|list| list.last())
            .map(|m| m.seq)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommunityAction {
    RefreshIdeas {
        symbol: Option<String>,
        bookmarks_only: bool,
    },
    PublishIdea {
        symbol: String,
        timeframe: String,
        bias: IdeaBias,
        title: String,
        body: String,
        news_id: Option<String>,
    },
    UpdateIdea {
        idea_id: String,
        symbol: String,
        timeframe: String,
        bias: IdeaBias,
        title: String,
        body: String,
        clear_chart_media: bool,
    },
    DeleteIdea(String),
    SelectIdea(String),
    PostComment {
        idea_id: String,
        reply_to: Option<String>,
        body: String,
    },
    ToggleReaction {
        idea_id: String,
        enable: bool,
    },
    ToggleBookmark {
        idea_id: String,
        enable: bool,
    },
    SelectRoom(String),
    RefreshRoom(String),
    PostRoomMessage {
        room: String,
        reply_to: Option<String>,
        body: String,
        news_id: Option<String>,
    },
    SubmitReport {
        kind: ReportKind,
        target_id: String,
        room: Option<String>,
        reason: String,
    },
    SetRelationship {
        target_user_id: String,
        action: RelationshipAction,
        enable: bool,
    },
    OpenSymbolOnChart(String),
    CaptureActiveChart,
    AttachImagePath(std::path::PathBuf),
    RetryMedia(String),
    RequestSignIn,
}

pub fn render_community_view(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    signed_in: bool,
    active_symbol: &str,
) -> Vec<CommunityAction> {
    let mut actions = Vec::new();
    let pending_images: Vec<(String, egui::ColorImage)> =
        state.pending_media_images.drain().collect();
    for (media_id, color_image) in pending_images {
        let tex = ui.ctx().load_texture(
            format!("community-media-{media_id}"),
            color_image,
            egui::TextureOptions::LINEAR,
        );
        state.media_loading.remove(&media_id);
        state.media_errors.remove(&media_id);
        state.media_textures.insert(media_id, tex);
    }

    let escape_pressed = ui.input(|i| i.key_pressed(Key::Escape));

    if escape_pressed {
        if state.image_lightbox.is_some() {
            state.image_lightbox = None;
        } else if state.delete_confirm_idea.is_some() {
            state.delete_confirm_idea = None;
        } else if state.report_dialog.is_some() {
            state.report_dialog = None;
        } else if state.composer_open {
            state.cancel_composer();
        }
    }

    Frame::NONE
        .fill(theme.bg())
        .inner_margin(Margin::ZERO)
        .show(ui, |ui| {
                let header_resp = Frame::NONE
                .fill(theme.panel())
                .inner_margin(Margin::symmetric(20, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    render_header(ui, theme, state, signed_in, active_symbol, &mut actions);
                });
            let header_rect = header_resp.response.rect;
            ui.painter().line_segment(
                [
                    Pos2::new(header_rect.left(), header_rect.bottom()),
                    Pos2::new(header_rect.right(), header_rect.bottom()),
                ],
                Stroke::new(1.0, theme.line()),
            );

            if !signed_in {
                ui.add_space(24.0);
                centered_column(ui, 520.0, |ui, _| {
                    render_signed_out_card(ui, theme, &mut actions);
                });
                return;
            }

            match state.active_tab {
                CommunityTab::Ideas => {
                    render_ideas_tab(ui, theme, state, false, active_symbol, &mut actions);
                }
                CommunityTab::Bookmarks => {
                    render_ideas_tab(ui, theme, state, true, active_symbol, &mut actions);
                }
                CommunityTab::Rooms => {
                    render_rooms_tab(ui, theme, state, &mut actions);
                }
            }

            if state.delete_confirm_idea.is_some() {
                render_delete_confirm_dialog(ui, theme, state, &mut actions);
            }
            if state.report_dialog.is_some() {
                render_report_dialog(ui, theme, state, &mut actions);
            }
            if state.image_lightbox.is_some() {
                render_image_lightbox(ui, theme, state, &mut actions);
            }
        });
    actions
}

fn centered_column<R>(
    ui: &mut egui::Ui,
    max_w: f32,
    add_contents: impl FnOnce(&mut egui::Ui, f32) -> R,
) -> R {
    let inner_w = ui.available_width().max(1.0);
    let col_w = (inner_w - 24.0).min(max_w).max(260.0).min(inner_w);
    let side_pad = ((inner_w - col_w) * 0.5).max(0.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if side_pad > 0.0 {
            ui.add_space(side_pad);
        }
        let resp = ui.vertical(|ui| {
            ui.set_width(col_w);
            ui.set_max_width(col_w);
            add_contents(ui, col_w)
        });
        resp.inner
    })
    .inner
}

fn render_status_banners(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    actions: &mut Vec<CommunityAction>,
) {
    if let Some(err) = state.last_error.clone() {
        render_error_banner(ui, theme, state, &err, actions);
        ui.add_space(10.0);
    }
    if let Some(notice) = state.status_notice.clone() {
        Frame::NONE
            .fill(theme.panel())
            .stroke(Stroke::new(1.0, theme.line()))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(notice).size(12.5).color(theme.text()));
                    if ui
                        .add(outline_button(theme, "OK", 11.5))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        state.status_notice = None;
                    }
                });
            });
        ui.add_space(10.0);
    }
}

fn render_signed_out_card(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    actions: &mut Vec<CommunityAction>,
) {
    Frame::NONE
        .fill(theme.panel())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(24))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Sign in to access ORCA Community")
                    .size(17.0)
                    .strong()
                    .color(theme.text()),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Read published chart ideas, save bookmarks, and join live market rooms with your ORCA account.",
                )
                .size(13.0)
                .color(theme.text_2()),
            );
            ui.add_space(16.0);
            if ui
                .add(primary_button(theme, "Sign In", 13.0))
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                actions.push(CommunityAction::RequestSignIn);
            }
        });
}

fn render_error_banner(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    err: &str,
    actions: &mut Vec<CommunityAction>,
) {
    Frame::NONE
        .fill(theme.crit_bg())
        .stroke(Stroke::new(1.0, theme.down()))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(RichText::new(err).size(12.5).color(theme.down()));
                if ui
                    .add(outline_button(theme, "Retry", 11.5))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    push_refresh_for_tab(state, actions);
                }
                if ui
                    .add(outline_button(theme, "Dismiss", 11.5))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    state.last_error = None;
                }
            });
        });
}

fn render_header(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    signed_in: bool,
    active_symbol: &str,
    actions: &mut Vec<CommunityAction>,
) {
    let wide = ui.available_width() >= 680.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(
            RichText::new("Community")
                .size(18.0)
                .strong()
                .color(theme.text()),
        );
        ui.add_space(4.0);
        for (tab, label) in [
            (CommunityTab::Ideas, "Ideas"),
            (CommunityTab::Bookmarks, "Bookmarks"),
            (CommunityTab::Rooms, "Live Rooms"),
        ] {
            let active = state.active_tab == tab;
            if ui
                .add(pill_button(theme, label, active))
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
                && state.active_tab != tab
            {
                state.active_tab = tab;
                if signed_in {
                    push_refresh_for_tab(state, actions);
                }
            }
        }
        if signed_in && state.loading {
            let msg = match state.active_tab {
                CommunityTab::Rooms => "Loading room...",
                CommunityTab::Bookmarks => "Loading bookmarks...",
                CommunityTab::Ideas => "Loading ideas...",
            };
            ui.label(RichText::new(msg).size(12.0).color(theme.muted()));
        }

        if signed_in && wide {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if state.active_tab == CommunityTab::Ideas {
                    let composer_label = if state.composer_open {
                        "Close Composer"
                    } else {
                        "+ New Idea"
                    };
                    if ui
                        .add(primary_button(theme, composer_label, 12.0))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        toggle_composer(state, active_symbol);
                    }
                }
                if ui
                    .add(outline_button(theme, "Refresh", 12.0))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    push_refresh_for_tab(state, actions);
                }
            });
        }
    });

    if signed_in && !wide {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if state.active_tab == CommunityTab::Ideas {
                let composer_label = if state.composer_open {
                    "Close Composer"
                } else {
                    "+ New Idea"
                };
                if ui
                    .add(primary_button(theme, composer_label, 12.0))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    toggle_composer(state, active_symbol);
                }
            }
            if ui
                .add(outline_button(theme, "Refresh", 12.0))
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                push_refresh_for_tab(state, actions);
            }
        });
    }
}

fn render_ideas_tab(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    bookmarks_only: bool,
    active_symbol: &str,
    actions: &mut Vec<CommunityAction>,
) {
    let items: Vec<CommunityIdea> = if bookmarks_only {
        state.bookmarks.clone()
    } else {
        state.ideas.clone()
    };

    let avail_h = ui.available_height().max(320.0);
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("community_feed_scroll")
        .max_height(avail_h)
        .auto_shrink([false, false]);
    if state.scroll_to_top_requested {
        state.scroll_to_top_requested = false;
        scroll = scroll.vertical_scroll_offset(0.0);
    }

    scroll.show(ui, |ui| {
        centered_column(ui, FEED_MAX_W, |ui, col_w| {
            ui.add_space(14.0);
            render_status_banners(ui, theme, state, actions);

            if !bookmarks_only {
                render_filter_bar(ui, theme, state, actions);
                ui.add_space(12.0);
                if state.composer_open {
                    render_idea_composer(ui, theme, state, actions);
                    ui.add_space(14.0);
                }
            }

            if items.is_empty() {
                render_empty_ideas_card(ui, theme, state, bookmarks_only, active_symbol, actions);
            } else {
                for idea in &items {
                    render_idea_card(ui, theme, state, idea, col_w, actions);
                    ui.add_space(16.0);
                }
            }
            ui.add_space(12.0);
        });
    });
}

fn render_filter_bar(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    actions: &mut Vec<CommunityAction>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.spacing_mut().item_spacing.y = 6.0;
        let resp = ui.add(
            TextEdit::singleline(&mut state.symbol_filter)
                .desired_width(140.0)
                .margin(Margin::symmetric(10, 6))
                .hint_text("Filter symbol (e.g. XAUUSD)"),
        );
        let enter_submit = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if enter_submit
            || ui
                .add(outline_button(theme, "Filter", 12.0))
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
        {
            actions.push(CommunityAction::RefreshIdeas {
                symbol: non_empty(&state.symbol_filter),
                bookmarks_only: false,
            });
        }
        let is_all = state.symbol_filter.trim().is_empty();
        if ui
            .add(pill_button(theme, "All", is_all))
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
        {
            state.symbol_filter.clear();
            actions.push(CommunityAction::RefreshIdeas {
                symbol: None,
                bookmarks_only: false,
            });
        }
        for sym in QUICK_SYMBOLS {
            let active = state.symbol_filter.trim().eq_ignore_ascii_case(sym);
            if ui
                .add(pill_button(theme, sym, active))
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                state.symbol_filter = sym.to_string();
                actions.push(CommunityAction::RefreshIdeas {
                    symbol: Some(sym.to_string()),
                    bookmarks_only: false,
                });
            }
        }
    });
}

fn render_idea_composer(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    actions: &mut Vec<CommunityAction>,
) {
    Frame::NONE
        .fill(theme.panel())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            let editing = state.is_editing();
            let composer_heading = if editing {
                "Edit Chart Idea"
            } else {
                "Publish Public Chart Idea"
            };
            ui.label(
                RichText::new(composer_heading)
                    .size(14.5)
                    .strong()
                    .color(theme.text()),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.vertical(|ui| {
                    ui.label(RichText::new("Symbol").size(11.5).color(theme.muted()));
                    ui.add(
                        TextEdit::singleline(&mut state.draft_symbol)
                            .desired_width(120.0)
                            .margin(Margin::symmetric(8, 5))
                            .hint_text("BTCUSDT"),
                    );
                });
                ui.vertical(|ui| {
                    ui.label(RichText::new("Timeframe").size(11.5).color(theme.muted()));
                    ComboBox::from_id_salt("community_draft_tf")
                        .selected_text(&state.draft_timeframe)
                        .width(74.0)
                        .show_ui(ui, |ui| {
                            for tf in TIMEFRAMES {
                                ui.selectable_value(
                                    &mut state.draft_timeframe,
                                    tf.to_string(),
                                    tf,
                                );
                            }
                        });
                });
                ui.vertical(|ui| {
                    ui.label(RichText::new("Bias").size(11.5).color(theme.muted()));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for bias in IdeaBias::ALL {
                            let active = state.draft_bias == bias;
                            if ui
                                .add(pill_button(theme, bias.label(), active))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                state.draft_bias = bias;
                            }
                        }
                    });
                });
            });
            ui.add_space(8.0);
            ui.label(RichText::new("Title").size(11.5).color(theme.muted()));
            ui.add(
                TextEdit::singleline(&mut state.draft_title)
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(8, 6))
                    .hint_text("Key level reaction or breakout thesis"),
            );
            ui.add_space(8.0);
            ui.label(RichText::new("Analysis").size(11.5).color(theme.muted()));
            ui.add(
                TextEdit::multiline(&mut state.draft_body)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(8, 6))
                    .hint_text(
                        "Explain the setup clearly. Private workspace state and API keys are never shared.",
                    ),
            );
            ui.add_space(10.0);
            render_composer_snapshot_section(ui, theme, state, actions);
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                let editing = state.is_editing();
                if editing {
                    ui.label(
                        RichText::new("Editing your published idea.")
                            .size(12.0)
                            .color(theme.muted()),
                    );
                } else {
                    ui.checkbox(
                        &mut state.confirm_public,
                        "I confirm this idea will be visible to signed-in Community members.",
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let save_enabled = if editing {
                        state.can_save_idea()
                    } else {
                        state.can_publish_idea()
                    };
                    let save_label = if editing {
                        "Save Changes"
                    } else {
                        "Publish Idea"
                    };
                    let btn = egui::Button::new(
                        RichText::new(save_label)
                            .size(12.0)
                            .strong()
                            .color(if save_enabled {
                                theme.primary_btn_fg()
                            } else {
                                theme.muted()
                            }),
                    )
                    .fill(if save_enabled {
                        theme.primary_btn_bg()
                    } else {
                        theme.bar()
                    })
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(0.0, 28.0));
                    if ui
                        .add_enabled(save_enabled, btn)
                        .on_hover_cursor(if save_enabled {
                            CursorIcon::PointingHand
                        } else {
                            CursorIcon::NotAllowed
                        })
                        .clicked()
                    {
                        if let Some(idea_id) = state.editing_idea_id.clone() {
                            actions.push(CommunityAction::UpdateIdea {
                                idea_id,
                                symbol: state.draft_symbol.trim().to_ascii_uppercase(),
                                timeframe: state.draft_timeframe.clone(),
                                bias: state.draft_bias,
                                title: state.draft_title.trim().to_string(),
                                body: state.draft_body.trim().to_string(),
                                clear_chart_media: state.draft_snapshot.is_none()
                                    && state.editing_clear_media,
                            });
                        } else {
                            actions.push(CommunityAction::PublishIdea {
                                symbol: state.draft_symbol.trim().to_ascii_uppercase(),
                                timeframe: state.draft_timeframe.clone(),
                                bias: state.draft_bias,
                                title: state.draft_title.trim().to_string(),
                                body: state.draft_body.trim().to_string(),
                                news_id: non_empty(&state.draft_news_id),
                            });
                        }
                    }
                    if ui
                        .add(outline_button(theme, "Cancel", 12.0))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        state.cancel_composer();
                    }
                });
            });
        });
}

fn render_empty_ideas_card(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    bookmarks_only: bool,
    active_symbol: &str,
    actions: &mut Vec<CommunityAction>,
) {
    Frame::NONE
        .fill(theme.panel())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(24))
        .show(ui, |ui| {
            let filter = state.symbol_filter.trim().to_string();
            if bookmarks_only {
                ui.label(
                    RichText::new("No bookmarked ideas yet.")
                        .size(14.5)
                        .strong()
                        .color(theme.text()),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Save ideas from the Community feed to review them here.")
                        .size(12.5)
                        .color(theme.text_2()),
                );
                ui.add_space(12.0);
                if ui
                    .add(primary_button(theme, "Browse Ideas", 12.0))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    state.active_tab = CommunityTab::Ideas;
                    actions.push(CommunityAction::RefreshIdeas {
                        symbol: non_empty(&state.symbol_filter),
                        bookmarks_only: false,
                    });
                }
            } else if !filter.is_empty() {
                ui.label(
                    RichText::new(format!("No ideas match '{filter}'."))
                        .size(14.5)
                        .strong()
                        .color(theme.text()),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Clear the symbol filter or publish a new analysis for this market.")
                        .size(12.5)
                        .color(theme.text_2()),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui
                        .add(primary_button(theme, "Clear Filter", 12.0))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        state.symbol_filter.clear();
                        actions.push(CommunityAction::RefreshIdeas {
                            symbol: None,
                            bookmarks_only: false,
                        });
                    }
                    if ui
                        .add(outline_button(theme, "+ New Idea", 12.0))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        toggle_composer(state, active_symbol);
                    }
                });
            } else {
                ui.label(
                    RichText::new("No community ideas yet.")
                        .size(14.5)
                        .strong()
                        .color(theme.text()),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Publish the first chart thesis or refresh to check for new posts.")
                        .size(12.5)
                        .color(theme.text_2()),
                );
                ui.add_space(12.0);
                if ui
                    .add(primary_button(theme, "+ New Idea", 12.0))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    toggle_composer(state, active_symbol);
                }
            }
        });
}

fn render_idea_card(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    idea: &CommunityIdea,
    col_w: f32,
    actions: &mut Vec<CommunityAction>,
) {
    let is_comments_open = state.selected_idea_id.as_deref() == Some(&idea.id);
    let summary = state.summaries_by_idea.get(&idea.id).cloned();
    let comment_count = state.comments_by_idea.get(&idea.id).map(Vec::len);
    let compact_header = col_w < 460.0;
    let inner_pad_w = (col_w - 32.0).max(120.0);

    Frame::NONE
        .fill(theme.panel())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::ZERO)
        .show(ui, |ui| {
            ui.set_width(col_w);
            ui.set_max_width(col_w);
            ui.spacing_mut().item_spacing.y = 0.0;

            // 1. Header: author avatar/username on left, symbol/bias pills + menu on right.
            Frame::NONE
                .inner_margin(Margin::symmetric(16, 12))
                .show(ui, |ui| {
                    ui.set_width(inner_pad_w);
                    ui.set_max_width(inner_pad_w);
                    ui.horizontal(|ui| {
                        render_author_row_sized(
                            ui,
                            theme,
                            &idea.author_id,
                            idea.author_name.as_deref(),
                            idea.author_avatar_url.as_deref(),
                            &state.author_avatars,
                            idea.created_at_ms,
                            34.0,
                            13.5,
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.menu_button(
                                RichText::new("...").size(14.0).strong().color(theme.muted()),
                                |ui| {
                                    if ui.button("Open in Alpha Chart").clicked() {
                                        actions.push(CommunityAction::OpenSymbolOnChart(
                                            idea.symbol.clone(),
                                        ));
                                        ui.close();
                                    }
                                    ui.separator();
                                    if idea.is_owner {
                                        if ui.button("Edit Idea").clicked() {
                                            state.start_editing_idea(idea);
                                            ui.close();
                                        }
                                        if ui
                                            .button(RichText::new("Delete Idea").color(theme.down()))
                                            .clicked()
                                        {
                                            state.delete_confirm_idea =
                                                Some((idea.id.clone(), idea.title.clone()));
                                            ui.close();
                                        }
                                    } else {
                                        if ui.button("Report Idea").clicked() {
                                            state.report_dialog = Some(ReportDialogState {
                                                kind: ReportKind::Idea,
                                                target_id: idea.id.clone(),
                                                room: None,
                                                reason: String::new(),
                                            });
                                            ui.close();
                                        }
                                        if ui.button("Mute Author").clicked() {
                                            actions.push(CommunityAction::SetRelationship {
                                                target_user_id: idea.author_id.clone(),
                                                action: RelationshipAction::Mute,
                                                enable: true,
                                            });
                                            ui.close();
                                        }
                                        if ui.button("Block Author").clicked() {
                                            actions.push(CommunityAction::SetRelationship {
                                                target_user_id: idea.author_id.clone(),
                                                action: RelationshipAction::Block,
                                                enable: true,
                                            });
                                            ui.close();
                                        }
                                    }
                                },
                            );
                            if !compact_header {
                                render_bias_pill(ui, theme, &idea.bias);
                                render_symbol_pill(ui, theme, &idea.symbol, &idea.timeframe);
                            }
                        });
                    });
                    if compact_header {
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.spacing_mut().item_spacing.y = 4.0;
                            render_symbol_pill(ui, theme, &idea.symbol, &idea.timeframe);
                            render_bias_pill(ui, theme, &idea.bias);
                        });
                    }
                });

            // 2. Full-width edge-to-edge technical chart media (or compact live chart strip).
            render_feed_chart_media(ui, theme, state, idea, col_w, actions);

            // 3. Action bar: Boost, Comments, Save left; Open Chart (+ owner Edit/Delete) right.
            Frame::NONE
                .inner_margin(Margin {
                    left: 16,
                    right: 16,
                    top: 10,
                    bottom: 4,
                })
                .show(ui, |ui| {
                    ui.set_width(inner_pad_w);
                    ui.set_max_width(inner_pad_w);
                    let toggle_comments = |st: &mut CommunityViewState,
                                           acts: &mut Vec<CommunityAction>| {
                        if st.selected_idea_id.as_deref() == Some(&idea.id) {
                            st.selected_idea_id = None;
                            st.comment_reply_to = None;
                        } else {
                            st.selected_idea_id = Some(idea.id.clone());
                            st.comment_reply_to = None;
                            acts.push(CommunityAction::SelectIdea(idea.id.clone()));
                        }
                    };
                    let render_primary_actions =
                        |ui: &mut egui::Ui,
                         st: &mut CommunityViewState,
                         acts: &mut Vec<CommunityAction>| {
                            let reacted = summary.as_ref().is_some_and(|s| s.reacted);
                            let boost_label = match &summary {
                                Some(s) => format!("{}", s.reaction_count),
                                None => "Boost".to_string(),
                            };
                            if render_icon_action_btn(
                                ui,
                                theme,
                                ActionGlyph::Boost,
                                &boost_label,
                                reacted,
                            ) {
                                acts.push(CommunityAction::ToggleReaction {
                                    idea_id: idea.id.clone(),
                                    enable: !reacted,
                                });
                            }

                            let comment_label = match comment_count {
                                Some(n) => format!("{n}"),
                                None => "Comments".to_string(),
                            };
                            if render_icon_action_btn(
                                ui,
                                theme,
                                ActionGlyph::Comment,
                                &comment_label,
                                is_comments_open,
                            ) {
                                toggle_comments(st, acts);
                            }

                            let bookmarked = summary.as_ref().is_some_and(|s| s.bookmarked);
                            let bm_label = if bookmarked { "Saved" } else { "Save" };
                            if render_icon_action_btn(
                                ui,
                                theme,
                                ActionGlyph::Bookmark,
                                bm_label,
                                bookmarked,
                            ) {
                                acts.push(CommunityAction::ToggleBookmark {
                                    idea_id: idea.id.clone(),
                                    enable: !bookmarked,
                                });
                            }
                        };

                    let render_right_actions =
                        |ui: &mut egui::Ui,
                         st: &mut CommunityViewState,
                         acts: &mut Vec<CommunityAction>| {
                            if idea.is_owner {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Delete").size(11.5).color(theme.down()),
                                        )
                                        .fill(theme.panel())
                                        .stroke(Stroke::new(1.0, theme.down()))
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(Vec2::new(0.0, 28.0)),
                                    )
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    st.delete_confirm_idea =
                                        Some((idea.id.clone(), idea.title.clone()));
                                }
                                if ui
                                    .add(outline_button(theme, "Edit", 11.5))
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    st.start_editing_idea(idea);
                                }
                            }
                            if idea.chart_media_id.is_some()
                                && ui
                                    .add(
                                        egui::Label::new(
                                            RichText::new("Open Chart")
                                                .size(12.0)
                                                .color(theme.link()),
                                        )
                                        .sense(Sense::click()),
                                    )
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                            {
                                acts.push(CommunityAction::OpenSymbolOnChart(idea.symbol.clone()));
                            }
                        };

                    if col_w < 500.0 {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.spacing_mut().item_spacing.y = 6.0;
                            render_primary_actions(ui, state, actions);
                            render_right_actions(ui, state, actions);
                        });
                    } else {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            render_primary_actions(ui, state, actions);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                render_right_actions(ui, state, actions);
                            });
                        });
                    }
                });

            // 4. Caption block: bold title, expandable body, optional news link.
            Frame::NONE
                .inner_margin(Margin {
                    left: 16,
                    right: 16,
                    top: 6,
                    bottom: 14,
                })
                .show(ui, |ui| {
                    ui.set_width(inner_pad_w);
                    ui.set_max_width(inner_pad_w);
                    ui.label(
                        RichText::new(&idea.title)
                            .size(14.5)
                            .strong()
                            .color(theme.text()),
                    );
                    ui.add_space(4.0);
                    let is_long_body = idea.body.chars().count() > FEED_BODY_PREVIEW_CHARS;
                    let is_expanded = state.expanded_bodies.contains(&idea.id);
                    let body_text = if is_long_body && !is_expanded {
                        truncate_chars(&idea.body, FEED_BODY_PREVIEW_CHARS)
                    } else {
                        idea.body.clone()
                    };
                    ui.label(RichText::new(body_text).size(13.0).color(theme.text_2()));
                    if is_long_body {
                        ui.add_space(2.0);
                        let toggle_label = if is_expanded { "less" } else { "more" };
                        if ui
                            .add(
                                egui::Label::new(
                                    RichText::new(toggle_label).size(12.0).color(theme.muted()),
                                )
                                .sense(Sense::click()),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            if is_expanded {
                                state.expanded_bodies.remove(&idea.id);
                            } else {
                                state.expanded_bodies.insert(idea.id.clone());
                            }
                        }
                    }

                    if let Some(news) = &idea.news_card {
                        ui.add_space(8.0);
                        Frame::NONE
                            .fill(theme.bar())
                            .stroke(Stroke::new(1.0, theme.line()))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.hyperlink_to(
                                    RichText::new(format!("News: {}", news.title))
                                        .size(12.0)
                                        .color(theme.link()),
                                    &news.url,
                                );
                            });
                    }
                });

            // 5. Inline expandable comments drawer.
            if is_comments_open {
                render_inline_comments(ui, theme, state, idea, col_w, actions);
            }
        });
}

fn draw_card_divider(ui: &mut egui::Ui, theme: &OrcaTheme, col_w: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(col_w, 1.0), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.left() + 1.0, rect.center().y),
            Pos2::new((rect.right() - 1.0).max(rect.left() + 1.0), rect.center().y),
        ],
        Stroke::new(1.0, theme.line_2()),
    );
}

fn fit_feed_image_size(natural: Vec2, media_w: f32, max_h: f32) -> Vec2 {
    if natural.x <= 0.0 || natural.y <= 0.0 {
        return Vec2::new(media_w, max_h.min(260.0));
    }
    let scale = (media_w / natural.x).min(max_h / natural.y);
    Vec2::new(
        (natural.x * scale).clamp(60.0, media_w),
        (natural.y * scale).clamp(40.0, max_h),
    )
}

fn render_feed_chart_media(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    idea: &CommunityIdea,
    col_w: f32,
    actions: &mut Vec<CommunityAction>,
) {
    let Some(media_id) = idea.chart_media_id.as_deref() else {
        Frame::NONE
            .inner_margin(Margin::symmetric(16, 4))
            .show(ui, |ui| {
                ui.set_width((col_w - 32.0).max(120.0));
                if render_chart_context_strip(ui, theme, &idea.symbol, &idea.timeframe, &idea.bias)
                {
                    actions.push(CommunityAction::OpenSymbolOnChart(idea.symbol.clone()));
                }
            });
        return;
    };

    let media_w = (col_w - 2.0).max(120.0);
    draw_card_divider(ui, theme, col_w);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(1.0);
        if let Some(tex) = state.media_textures.get(media_id).cloned() {
            let display_size = fit_feed_image_size(tex.size_vec2(), media_w, FEED_MEDIA_MAX_H);
            let (stage_rect, _) =
                ui.allocate_exact_size(Vec2::new(media_w, display_size.y), Sense::hover());
            ui.painter()
                .rect_filled(stage_rect, CornerRadius::ZERO, theme.bg());
            let pad_x = ((media_w - display_size.x) * 0.5).max(0.0);
            let img_rect = Rect::from_min_size(
                Pos2::new(stage_rect.left() + pad_x, stage_rect.top()),
                display_size,
            );
            ui.painter().image(
                tex.id(),
                img_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            let resp = ui
                .interact(
                    img_rect,
                    ui.make_persistent_id(("community_feed_media", &idea.id, media_id)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("Click to expand chart snapshot");
            if resp.clicked() {
                state.image_lightbox = Some(media_id.to_string());
            }
        } else if let Some(err) = state.media_errors.get(media_id).cloned() {
            Frame::NONE
                .fill(theme.crit_bg())
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_min_size(Vec2::new((media_w - 32.0).max(100.0), 88.0));
                        ui.set_max_width((media_w - 32.0).max(100.0));
                        ui.label(
                            RichText::new("Chart snapshot unavailable")
                                .size(12.5)
                                .strong()
                                .color(theme.down()),
                        );
                        ui.add_space(4.0);
                        ui.label(RichText::new(err).size(11.5).color(theme.text_2()));
                        ui.add_space(8.0);
                        if ui
                            .add(outline_button(theme, "Retry Image", 11.5))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            actions.push(CommunityAction::RetryMedia(media_id.to_string()));
                        }
                    });
                });
        } else {
            Frame::NONE
                .fill(theme.bg())
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_min_size(Vec2::new((media_w - 32.0).max(100.0), 208.0));
                        ui.set_max_width((media_w - 32.0).max(100.0));
                        ui.centered_and_justified(|ui| {
                            ui.label(
                                RichText::new("Loading technical chart snapshot...")
                                    .size(12.0)
                                    .color(theme.muted()),
                            );
                        });
                    });
                });
        }
    });

    draw_card_divider(ui, theme, col_w);
}

fn render_inline_comments(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    idea: &CommunityIdea,
    col_w: f32,
    actions: &mut Vec<CommunityAction>,
) {
    draw_card_divider(ui, theme, col_w);
    let inner_bg_w = (col_w - 2.0).max(120.0);
    let inner_content_w = (inner_bg_w - 32.0).max(100.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(1.0);
        Frame::NONE
            .fill(theme.bg())
            .corner_radius(CornerRadius {
                nw: 0,
                ne: 0,
                sw: 11,
                se: 11,
            })
            .inner_margin(Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(inner_content_w);
                    ui.set_max_width(inner_content_w);
                    let comments = state
                        .comments_by_idea
                        .get(&idea.id)
                        .cloned()
                        .unwrap_or_default();
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("Comments ({})", comments.len()))
                                .size(12.5)
                                .strong()
                                .color(theme.text()),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Label::new(
                                        RichText::new("Hide").size(11.5).color(theme.muted()),
                                    )
                                    .sense(Sense::click()),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                state.selected_idea_id = None;
                                state.comment_reply_to = None;
                            }
                        });
                    });
                    ui.add_space(8.0);

                    if comments.is_empty() {
                        ui.label(
                            RichText::new(
                                "No comments yet. Share a question or counter-thesis below.",
                            )
                            .size(12.0)
                            .color(theme.muted()),
                        );
                        ui.add_space(8.0);
                    }

                    for comment in &comments {
                        let indent = if comment.reply_to.is_some() { 16.0 } else { 0.0 };
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            if indent > 0.0 {
                                ui.add_space(indent);
                            }
                            let comment_w = (inner_content_w - indent - 20.0).max(80.0);
                            Frame::NONE
                                .fill(theme.panel())
                                .stroke(Stroke::new(1.0, theme.line_2()))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.set_width(comment_w);
                                        ui.set_max_width(comment_w);
                                        render_author_row_sized(
                                            ui,
                                            theme,
                                            &comment.author_id,
                                            comment.author_name.as_deref(),
                                            comment.author_avatar_url.as_deref(),
                                            &state.author_avatars,
                                            comment.created_at_ms,
                                            24.0,
                                            12.0,
                                        );
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(&comment.body)
                                                .size(12.5)
                                                .color(theme.text_2()),
                                        );
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0;
                                            if ui
                                                .small_button("Reply")
                                                .on_hover_cursor(CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                state.comment_reply_to = Some(comment.id.clone());
                                            }
                                            if ui
                                                .small_button("Report")
                                                .on_hover_cursor(CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                state.report_dialog = Some(ReportDialogState {
                                                    kind: ReportKind::Comment,
                                                    target_id: comment.id.clone(),
                                                    room: None,
                                                    reason: String::new(),
                                                });
                                            }
                                        });
                                    });
                                });
                        });
                        ui.add_space(6.0);
                    }

                    if state.comment_reply_to.is_some() {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Replying to comment")
                                    .size(11.5)
                                    .color(theme.text_2()),
                            );
                            if ui
                                .small_button("Cancel")
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                state.comment_reply_to = None;
                            }
                        });
                        ui.add_space(4.0);
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let resp = ui.add(
                            TextEdit::singleline(&mut state.comment_draft)
                                .desired_width((inner_content_w - 72.0).max(80.0))
                                .margin(Margin::symmetric(10, 6))
                                .hint_text("Add a comment..."),
                        );
                        let ready = !state.comment_draft.trim().is_empty();
                        let enter_send =
                            ready && resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if enter_send
                            || ui
                                .add_enabled(ready, primary_button(theme, "Post", 12.0))
                                .on_hover_cursor(if ready {
                                    CursorIcon::PointingHand
                                } else {
                                    CursorIcon::NotAllowed
                                })
                                .clicked()
                        {
                            actions.push(CommunityAction::PostComment {
                                idea_id: idea.id.clone(),
                                reply_to: state.comment_reply_to.take(),
                                body: state.comment_draft.trim().to_string(),
                            });
                            state.comment_draft.clear();
                        }
                    });
                });
            });
    });
}

fn render_rooms_tab(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    actions: &mut Vec<CommunityAction>,
) {
    ui.add_space(14.0);
    centered_column(ui, ROOMS_MAX_W, |ui, _| {
        render_status_banners(ui, theme, state, actions);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.spacing_mut().item_spacing.y = 6.0;
            for room in MARKET_ROOMS {
                let active = state.active_room == room;
                if ui
                    .add(pill_button(theme, &format!("#{room}"), active))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                    && state.active_room != room
                {
                    state.active_room = room.to_string();
                    state.room_reply_to = None;
                    actions.push(CommunityAction::SelectRoom(room.to_string()));
                }
            }
            let status_color = match state.room_stream_state {
                CommunityStreamState::Live => theme.up(),
                CommunityStreamState::Connecting => theme.warn(),
                CommunityStreamState::Disconnected => theme.muted(),
                CommunityStreamState::Error(_) => theme.down(),
            };
            Frame::NONE
                .fill(theme.panel())
                .stroke(Stroke::new(1.0, theme.line()))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                        ui.painter().circle_filled(dot_rect.center(), 3.5, status_color);
                        ui.label(
                            RichText::new(format!("{}", state.room_stream_state))
                                .size(11.5)
                                .strong()
                                .color(status_color),
                        );
                    });
                });
        });

        ui.add_space(10.0);
        let room = state.active_room.clone();
        let msgs = state.room_messages.get(&room).cloned().unwrap_or_default();
        let reply_h = if state.room_reply_to.is_some() { 24.0 } else { 0.0 };
        let room_list_h = (ui.available_height() - 122.0 - reply_h).max(180.0);
        Frame::NONE
            .fill(theme.panel())
            .stroke(Stroke::new(1.0, theme.line()))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("community_room_messages_scroll")
                    .stick_to_bottom(true)
                    .max_height(room_list_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if msgs.is_empty() {
                            ui.label(
                                RichText::new(format!("No messages in #{room} yet."))
                                    .size(13.0)
                                    .strong()
                                    .color(theme.text()),
                            );
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new("Start the discussion using the message box below.")
                                    .size(12.0)
                                    .color(theme.muted()),
                            );
                        }
                        for msg in &msgs {
                            Frame::NONE
                                .fill(theme.bg())
                                .stroke(Stroke::new(1.0, theme.line_2()))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        render_author_row(
                                            ui,
                                            theme,
                                            &msg.author_id,
                                            msg.author_name.as_deref(),
                                            msg.author_avatar_url.as_deref(),
                                            &state.author_avatars,
                                            msg.created_at_ms,
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui.menu_button(
                                                RichText::new("...").size(12.0).color(theme.muted()),
                                                |ui| {
                                                    if ui.button("Reply").clicked() {
                                                        state.room_reply_to = Some(msg.id.clone());
                                                        ui.close();
                                                    }
                                                    if ui.button("Report").clicked() {
                                                        state.report_dialog =
                                                            Some(ReportDialogState {
                                                                kind: ReportKind::RoomMessage,
                                                                target_id: msg.id.clone(),
                                                                room: Some(room.clone()),
                                                                reason: String::new(),
                                                            });
                                                        ui.close();
                                                    }
                                                    if ui.button("Mute Author").clicked() {
                                                        actions.push(CommunityAction::SetRelationship {
                                                            target_user_id: msg.author_id.clone(),
                                                            action: RelationshipAction::Mute,
                                                            enable: true,
                                                        });
                                                        ui.close();
                                                    }
                                                    if ui.button("Block Author").clicked() {
                                                        actions.push(CommunityAction::SetRelationship {
                                                            target_user_id: msg.author_id.clone(),
                                                            action: RelationshipAction::Block,
                                                            enable: true,
                                                        });
                                                        ui.close();
                                                    }
                                                },
                                            );
                                            ui.label(
                                                RichText::new(format!("#{}", msg.seq))
                                                    .size(11.0)
                                                    .monospace()
                                                    .color(theme.muted()),
                                            );
                                        });
                                    });
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(&msg.body).size(13.0).color(theme.text_2()),
                                    );
                                    if let Some(news) = &msg.news_card {
                                        ui.add_space(4.0);
                                        ui.hyperlink_to(
                                            RichText::new(format!("News: {}", news.title))
                                                .size(11.5)
                                                .color(theme.link()),
                                            &news.url,
                                        );
                                    }
                                });
                            ui.add_space(6.0);
                        }
                    });
            });

        ui.add_space(10.0);
        if state.room_reply_to.is_some() {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Replying to message")
                        .size(11.5)
                        .color(theme.accent()),
                );
                if ui
                    .small_button("Cancel")
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    state.room_reply_to = None;
                }
            });
        }
        ui.label(
            RichText::new(format!("Message #{room}"))
                .size(11.5)
                .color(theme.muted()),
        );
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let resp = ui.add(
                TextEdit::singleline(&mut state.room_draft)
                    .desired_width((ui.available_width() - 82.0).max(80.0))
                    .margin(Margin::symmetric(10, 7))
                    .hint_text(format!("Share a market update in #{room}...")),
            );
            let ready = !state.room_draft.trim().is_empty();
            let enter_send = ready && resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if enter_send
                || ui
                    .add_enabled(ready, primary_button(theme, "Send", 12.0))
                    .on_hover_cursor(if ready {
                        CursorIcon::PointingHand
                    } else {
                        CursorIcon::NotAllowed
                    })
                    .clicked()
            {
                actions.push(CommunityAction::PostRoomMessage {
                    room,
                    reply_to: state.room_reply_to.take(),
                    body: state.room_draft.trim().to_string(),
                    news_id: None,
                });
                state.room_draft.clear();
            }
        });
    });
}

fn render_delete_confirm_dialog(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    actions: &mut Vec<CommunityAction>,
) {
    let mut close = false;
    let mut confirmed_id = None;
    if let Some((idea_id, title)) = state.delete_confirm_idea.clone() {
        egui::Window::new("Delete Idea")
            .collapsible(false)
            .resizable(false)
            .frame(
                Frame::NONE
                    .fill(theme.panel())
                    .stroke(Stroke::new(1.0, theme.line()))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(16)),
            )
            .show(ui.ctx(), |ui| {
                ui.label(
                    RichText::new("Delete this published idea?")
                        .size(13.5)
                        .strong()
                        .color(theme.text()),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(truncate_chars(&title, 96))
                        .size(12.5)
                        .color(theme.text_2()),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("It will be removed from the Community feed and bookmarks.")
                        .size(11.5)
                        .color(theme.muted()),
                );
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui
                        .add(outline_button(theme, "Cancel", 12.0))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        close = true;
                    }
                    let delete_bg = Color32::from_rgb(0xB9, 0x1C, 0x2B);
                    let delete_btn = egui::Button::new(
                        RichText::new("Delete")
                            .size(12.0)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(delete_bg)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(0.0, 28.0));
                    if ui
                        .add(delete_btn)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        confirmed_id = Some(idea_id);
                        close = true;
                    }
                });
            });
    }
    if let Some(id) = confirmed_id {
        actions.push(CommunityAction::DeleteIdea(id));
    }
    if close {
        state.delete_confirm_idea = None;
    }
}

fn render_report_dialog(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    actions: &mut Vec<CommunityAction>,
) {
    let mut open = true;
    let mut submit = None;
    if let Some(dialog) = state.report_dialog.as_mut() {
        egui::Window::new(format!("Report {}", dialog.kind.label()))
            .collapsible(false)
            .resizable(false)
            .frame(
                Frame::NONE
                    .fill(theme.panel())
                    .stroke(Stroke::new(1.0, theme.line()))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(16)),
            )
            .show(ui.ctx(), |ui| {
                ui.label(
                    RichText::new("Reason for moderator review")
                        .size(12.0)
                        .strong()
                        .color(theme.text()),
                );
                ui.add_space(6.0);
                ui.add(
                    TextEdit::multiline(&mut dialog.reason)
                        .desired_rows(3)
                        .desired_width(320.0)
                        .margin(Margin::symmetric(8, 6))
                        .hint_text("Describe the issue clearly..."),
                );
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui
                        .add(outline_button(theme, "Cancel", 12.0))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        open = false;
                    }
                    let ready = !dialog.reason.trim().is_empty();
                    let btn = egui::Button::new(
                        RichText::new("Submit Report")
                            .size(12.0)
                            .strong()
                            .color(if ready {
                                theme.primary_btn_fg()
                            } else {
                                theme.muted()
                            }),
                    )
                    .fill(if ready {
                        theme.primary_btn_bg()
                    } else {
                        theme.bar()
                    })
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(0.0, 28.0));
                    if ui
                        .add_enabled(ready, btn)
                        .on_hover_cursor(if ready {
                            CursorIcon::PointingHand
                        } else {
                            CursorIcon::NotAllowed
                        })
                        .clicked()
                    {
                        submit = Some(CommunityAction::SubmitReport {
                            kind: dialog.kind,
                            target_id: dialog.target_id.clone(),
                            room: dialog.room.clone(),
                            reason: dialog.reason.trim().to_string(),
                        });
                        open = false;
                    }
                });
            });
    }
    if let Some(action) = submit {
        actions.push(action);
    }
    if !open {
        state.report_dialog = None;
    }
}

pub fn resolve_author_display_name(author_id: &str, author_name: Option<&str>) -> String {
    if let Some(raw) = author_name.map(str::trim).filter(|s| !s.is_empty()) {
        let safe = raw.split('@').next().unwrap_or(raw).trim();
        if !safe.is_empty() {
            return safe.chars().take(32).collect();
        }
    }
    let short_id = author_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(6)
        .collect::<String>()
        .to_ascii_uppercase();
    if short_id.is_empty() {
        "Trader".to_string()
    } else {
        format!("Trader {short_id}")
    }
}

fn author_initials(display_name: &str) -> String {
    let parts: Vec<&str> = display_name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() >= 2 {
        let mut out = String::new();
        if let Some(c) = parts[0].chars().next() {
            out.extend(c.to_uppercase());
        }
        if let Some(c) = parts[1].chars().next() {
            out.extend(c.to_uppercase());
        }
        if !out.is_empty() {
            return out;
        }
    }
    let chars: String = display_name
        .chars()
        .filter(|c| c.is_alphanumeric())
        .take(2)
        .flat_map(|c| c.to_uppercase())
        .collect();
    if chars.is_empty() {
        "TR".to_string()
    } else {
        chars
    }
}

fn render_author_row(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    author_id: &str,
    author_name: Option<&str>,
    author_avatar_url: Option<&str>,
    avatars: &HashMap<String, egui::TextureHandle>,
    created_at_ms: i64,
) {
    render_author_row_sized(
        ui,
        theme,
        author_id,
        author_name,
        author_avatar_url,
        avatars,
        created_at_ms,
        30.0,
        13.0,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_author_row_sized(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    author_id: &str,
    author_name: Option<&str>,
    author_avatar_url: Option<&str>,
    avatars: &HashMap<String, egui::TextureHandle>,
    created_at_ms: i64,
    avatar_size: f32,
    name_size: f32,
) {
    let display_name = resolve_author_display_name(author_id, author_name);
    let initials = author_initials(&display_name);
    let radius = (avatar_size - 1.0) * 0.5;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(avatar_size), Sense::hover());
        let avatar_tex = author_avatar_url
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .and_then(|u| avatars.get(u));
        if let Some(tex) = avatar_tex {
            ui.painter().image(
                tex.id(),
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            ui.painter()
                .circle_stroke(rect.center(), radius, Stroke::new(1.0, theme.line()));
        } else {
            ui.painter()
                .circle(rect.center(), radius, theme.bar(), Stroke::new(1.0, theme.line()));
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                &initials,
                egui::FontId::proportional((avatar_size * 0.36).max(9.5)),
                theme.text(),
            );
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(
                RichText::new(display_name)
                    .size(name_size)
                    .strong()
                    .color(theme.text()),
            );
            ui.label(
                RichText::new(format_timestamp(created_at_ms))
                    .size(11.0)
                    .color(theme.muted()),
            );
        });
    });
}

fn render_symbol_pill(ui: &mut egui::Ui, theme: &OrcaTheme, symbol: &str, timeframe: &str) {
    let sym_galley = ui.painter().layout_no_wrap(
        symbol.to_string(),
        egui::FontId::proportional(11.5),
        theme.text(),
    );
    let tf_galley = ui.painter().layout_no_wrap(
        timeframe.to_string(),
        egui::FontId::proportional(11.0),
        theme.muted(),
    );
    let pad_x = 8.0;
    let dot_w = 8.0;
    let gap = 5.0;
    let w = pad_x + dot_w + gap + sym_galley.size().x + gap + tf_galley.size().x + pad_x;
    let h = 22.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(12),
        theme.bar(),
        Stroke::new(1.0, theme.line()),
        egui::StrokeKind::Inside,
    );
    let mut x = rect.left() + pad_x;
    painter.circle_filled(Pos2::new(x + dot_w * 0.5, rect.center().y), 3.0, theme.accent());
    x += dot_w + gap;
    let sym_w = sym_galley.size().x;
    painter.galley(
        Pos2::new(x, rect.center().y - sym_galley.size().y * 0.5),
        sym_galley,
        theme.text(),
    );
    x += sym_w + gap;
    painter.galley(
        Pos2::new(x, rect.center().y - tf_galley.size().y * 0.5),
        tf_galley,
        theme.muted(),
    );
}

fn render_bias_pill(ui: &mut egui::Ui, theme: &OrcaTheme, bias: &str) {
    let is_long = bias.eq_ignore_ascii_case("long");
    let is_short = bias.eq_ignore_ascii_case("short");
    let (fg, bg_color, label) = if is_long {
        (theme.up(), theme.up_bg(), "LONG")
    } else if is_short {
        (theme.down(), theme.down_bg(), "SHORT")
    } else {
        (theme.text_2(), theme.bar(), "NEUTRAL")
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), egui::FontId::proportional(10.5), fg);
    let pad_x = 8.0;
    let icon_w = 10.0;
    let gap = 4.0;
    let w = pad_x + icon_w + gap + galley.size().x + pad_x;
    let h = 22.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(12), bg_color);
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + pad_x + icon_w * 0.5, rect.center().y),
        Vec2::splat(icon_w),
    );
    let stroke = Stroke::new(1.5, fg);
    if is_long {
        painter.line_segment(
            [
                Pos2::new(icon_rect.left() + 1.0, icon_rect.bottom() - 2.0),
                Pos2::new(icon_rect.right() - 1.5, icon_rect.top() + 2.0),
            ],
            stroke,
        );
        painter.line_segment(
            [
                Pos2::new(icon_rect.center().x, icon_rect.top() + 2.0),
                Pos2::new(icon_rect.right() - 1.5, icon_rect.top() + 2.0),
            ],
            stroke,
        );
        painter.line_segment(
            [
                Pos2::new(icon_rect.right() - 1.5, icon_rect.top() + 2.0),
                Pos2::new(icon_rect.right() - 1.5, icon_rect.center().y),
            ],
            stroke,
        );
    } else if is_short {
        painter.line_segment(
            [
                Pos2::new(icon_rect.left() + 1.0, icon_rect.top() + 2.0),
                Pos2::new(icon_rect.right() - 1.5, icon_rect.bottom() - 2.0),
            ],
            stroke,
        );
        painter.line_segment(
            [
                Pos2::new(icon_rect.center().x, icon_rect.bottom() - 2.0),
                Pos2::new(icon_rect.right() - 1.5, icon_rect.bottom() - 2.0),
            ],
            stroke,
        );
        painter.line_segment(
            [
                Pos2::new(icon_rect.right() - 1.5, icon_rect.bottom() - 2.0),
                Pos2::new(icon_rect.right() - 1.5, icon_rect.center().y),
            ],
            stroke,
        );
    } else {
        painter.line_segment(
            [
                Pos2::new(icon_rect.left() + 1.0, icon_rect.center().y),
                Pos2::new(icon_rect.right() - 1.0, icon_rect.center().y),
            ],
            stroke,
        );
    }
    painter.galley(
        Pos2::new(
            icon_rect.right() + gap,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg,
    );
}

fn render_composer_snapshot_section(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    actions: &mut Vec<CommunityAction>,
) {
    if let Some(path) = ui.input(|i| {
        i.raw
            .dropped_files
            .first()
            .map(|file| file.path().to_path_buf())
    }) {
        actions.push(CommunityAction::AttachImagePath(path));
    }

    Frame::NONE
        .fill(theme.bg())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(
                    RichText::new("Chart Snapshot")
                        .size(12.0)
                        .strong()
                        .color(theme.text()),
                );
                let capture_label = if state.draft_snapshot.is_some()
                    || (state.editing_existing_media_id.is_some() && !state.editing_clear_media)
                {
                    "Replace with Active Chart"
                } else {
                    "Capture Active Chart"
                };
                if ui
                    .add(outline_button(theme, capture_label, 11.5))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    state.editing_clear_media = false;
                    actions.push(CommunityAction::CaptureActiveChart);
                }
                if state.draft_snapshot.is_some()
                    && ui
                        .add(outline_button(theme, "Remove", 11.5))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                {
                    state.draft_snapshot = None;
                } else if state.draft_snapshot.is_none()
                    && state.editing_existing_media_id.is_some()
                    && !state.editing_clear_media
                    && ui
                        .add(outline_button(theme, "Remove Chart", 11.5))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                {
                    state.editing_clear_media = true;
                } else if state.draft_snapshot.is_none()
                    && state.editing_existing_media_id.is_some()
                    && state.editing_clear_media
                    && ui
                        .add(outline_button(theme, "Keep Current", 11.5))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                {
                    state.editing_clear_media = false;
                }
            });
            ui.add_space(4.0);
            if let Some(snap) = state.draft_snapshot.clone() {
                ui.label(
                    RichText::new(format!("{} | {}x{}", snap.label, snap.width, snap.height))
                        .size(11.0)
                        .color(theme.muted()),
                );
                if let Some(tex) = snap.preview {
                    ui.add_space(6.0);
                    let display_size = fit_image_size(
                        tex.size_vec2(),
                        ui.available_width().max(120.0),
                        200.0,
                    );
                    let resp = ui
                        .add(
                            egui::Image::from_texture(egui::load::SizedTexture::new(
                                tex.id(),
                                display_size,
                            ))
                            .corner_radius(CornerRadius::same(10))
                            .sense(Sense::click()),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("Click to inspect chart snapshot");
                    if resp.clicked() {
                        state.image_lightbox = Some("__draft__".to_string());
                    }
                }
            } else if let Some(existing_id) = state
                .editing_existing_media_id
                .clone()
                .filter(|_| !state.editing_clear_media)
            {
                if let Some(tex) = state.media_textures.get(&existing_id).cloned() {
                    let display_size = fit_image_size(
                        tex.size_vec2(),
                        ui.available_width().max(120.0),
                        160.0,
                    );
                    ui.add(
                        egui::Image::from_texture(egui::load::SizedTexture::new(
                            tex.id(),
                            display_size,
                        ))
                        .corner_radius(CornerRadius::same(10)),
                    );
                } else {
                    ui.label(
                        RichText::new("Current chart snapshot attached.")
                            .size(11.5)
                            .color(theme.muted()),
                    );
                }
            } else if state.editing_existing_media_id.is_some() && state.editing_clear_media {
                ui.label(
                    RichText::new("Current chart snapshot will be removed when you save.")
                        .size(11.5)
                        .color(theme.muted()),
                );
            } else {
                ui.label(
                    RichText::new(
                        "Capture the active Alpha chart with drawings, or drop a PNG/JPEG chart screenshot here.",
                    )
                    .size(11.5)
                    .color(theme.muted()),
                );
            }
        });
}

fn fit_image_size(natural: Vec2, max_w: f32, max_h: f32) -> Vec2 {
    if natural.x <= 0.0 || natural.y <= 0.0 {
        return Vec2::new(max_w.min(320.0), max_h.min(180.0));
    }
    let scale = (max_w / natural.x).min(max_h / natural.y).min(1.0);
    Vec2::new((natural.x * scale).max(60.0), (natural.y * scale).max(40.0))
}

fn render_image_lightbox(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut CommunityViewState,
    actions: &mut Vec<CommunityAction>,
) {
    let Some(key) = state.image_lightbox.clone() else {
        return;
    };
    let viewport = ui.ctx().viewport_rect();
    let mut close = false;

    let (title, idea_symbol, texture) = if key == "__draft__" {
        let label = state
            .draft_snapshot
            .as_ref()
            .map(|s| format!("Draft Snapshot ({})", s.label))
            .unwrap_or_else(|| "Draft Chart Snapshot".to_string());
        let tex = state.draft_snapshot.as_ref().and_then(|s| s.preview.clone());
        (label, None, tex)
    } else {
        let idea = state
            .ideas
            .iter()
            .chain(state.bookmarks.iter())
            .find(|i| i.chart_media_id.as_deref() == Some(key.as_str()))
            .cloned();
        let title = idea
            .as_ref()
            .map(|i| format!("{} ({}) | {}", i.symbol, i.timeframe, i.title))
            .unwrap_or_else(|| "Chart Snapshot".to_string());
        let sym = idea.map(|i| i.symbol);
        let tex = state.media_textures.get(&key).cloned();
        (title, sym, tex)
    };

    egui::Area::new(egui::Id::unique("community_chart_lightbox_scrim"))
        .order(egui::Order::Foreground)
        .fixed_pos(viewport.min)
        .show(ui.ctx(), |ui| {
            let (_, resp) = ui.allocate_exact_size(viewport.size(), Sense::click());
            ui.painter()
                .rect_filled(viewport, CornerRadius::ZERO, Color32::from_black_alpha(190));
            if resp.clicked() {
                close = true;
            }
        });

    egui::Area::new(egui::Id::unique("community_chart_lightbox"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            Frame::NONE
                .fill(theme.panel())
                .stroke(Stroke::new(1.0, theme.line()))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    let max_img_w = (viewport.width() * 0.84).max(240.0);
                    let max_img_h = (viewport.height() * 0.74).max(180.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(
                            RichText::new(truncate_chars(&title, 72))
                                .size(13.5)
                                .strong()
                                .color(theme.text()),
                        );
                        if let Some(sym) = idea_symbol.clone() {
                            if ui
                                .add(primary_button(theme, "Open in Alpha Chart", 11.5))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                actions.push(CommunityAction::OpenSymbolOnChart(sym));
                                close = true;
                            }
                        }
                        if ui
                            .add(outline_button(theme, "Close", 11.5))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            close = true;
                        }
                    });
                    ui.add_space(10.0);
                    if let Some(tex) = texture {
                        let size = fit_image_size(tex.size_vec2(), max_img_w, max_img_h);
                        ui.add(
                            egui::Image::from_texture(egui::load::SizedTexture::new(
                                tex.id(),
                                size,
                            ))
                            .corner_radius(CornerRadius::same(8)),
                        );
                    } else {
                        ui.label(
                            RichText::new("Chart image is not loaded yet.")
                                .size(12.5)
                                .color(theme.muted()),
                        );
                    }
                });
        });

    if close {
        state.image_lightbox = None;
    }
}

fn render_chart_context_strip(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    symbol: &str,
    timeframe: &str,
    bias: &str,
) -> bool {
    let strip_h = 44.0;
    let width = ui.available_width().max(120.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, strip_h), Sense::click());
    let bg = if resp.hovered() {
        theme.sel()
    } else {
        theme.bg()
    };
    let border = if resp.hovered() {
        theme.muted()
    } else {
        theme.line()
    };
    let painter = ui.painter();
    painter.rect(rect, CornerRadius::same(8), bg, Stroke::new(1.0, border), egui::StrokeKind::Inside);

    // Paint minimal 3-candle vector motif on the left representing chart context.
    let base_x = rect.left() + 14.0;
    let mid_y = rect.center().y;
    let is_short = bias.eq_ignore_ascii_case("short");
    let candles: [(f32, f32, f32, Color32); 3] = if is_short {
        [
            (-8.0, 2.0, 12.0, theme.up()),
            (-2.0, 8.0, 14.0, theme.down()),
            (4.0, 12.0, 16.0, theme.down()),
        ]
    } else {
        [
            (-2.0, 8.0, 14.0, theme.down()),
            (-8.0, 2.0, 12.0, theme.up()),
            (-12.0, -3.0, 15.0, theme.up()),
        ]
    };
    for (idx, (top_off, bot_off, wick_h, color)) in candles.iter().enumerate() {
        let cx = base_x + (idx as f32) * 8.0;
        painter.line_segment(
            [
                Pos2::new(cx, mid_y - wick_h * 0.6),
                Pos2::new(cx, mid_y + wick_h * 0.6),
            ],
            Stroke::new(1.2, *color),
        );
        let body = Rect::from_min_max(
            Pos2::new(cx - 2.2, mid_y + *top_off * 0.7),
            Pos2::new(cx + 2.2, mid_y + *bot_off * 0.7),
        );
        painter.rect_filled(body, CornerRadius::same(1), *color);
    }

    let strip_label = if width < 340.0 {
        format!("Open {symbol} ({timeframe})")
    } else {
        format!("Open {symbol} ({timeframe}) in Alpha Chart")
    };
    let label_clip = Rect::from_min_max(
        Pos2::new(base_x + 30.0, rect.top()),
        Pos2::new((rect.right() - 82.0).max(base_x + 30.0), rect.bottom()),
    );
    painter.with_clip_rect(label_clip).text(
        Pos2::new(base_x + 32.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        strip_label,
        egui::FontId::proportional(12.5),
        theme.text(),
    );
    painter.text(
        Pos2::new(rect.right() - 14.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        "View Chart",
        egui::FontId::proportional(11.5),
        theme.link(),
    );

    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

#[derive(Clone, Copy)]
enum ActionGlyph {
    Boost,
    Comment,
    Bookmark,
}

fn render_icon_action_btn(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    glyph: ActionGlyph,
    label: &str,
    active: bool,
) -> bool {
    let fg = if active {
        theme.accent()
    } else {
        theme.text_2()
    };
    let border = if active {
        Stroke::new(1.2, theme.accent())
    } else {
        Stroke::new(1.0, theme.line())
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), egui::FontId::proportional(11.5), fg);
    let w = 28.0 + galley.size().x + 8.0;
    let h = 28.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let fill = if resp.hovered() {
        theme.sel()
    } else {
        theme.bg()
    };
    let painter = ui.painter();
    painter.rect(rect, CornerRadius::same(8), fill, border, egui::StrokeKind::Inside);

    let icon_c = Pos2::new(rect.left() + 14.0, rect.center().y);
    let stroke = Stroke::new(1.4, fg);
    match glyph {
        ActionGlyph::Boost => {
            painter.line_segment(
                [Pos2::new(icon_c.x, icon_c.y + 4.5), Pos2::new(icon_c.x, icon_c.y - 4.5)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(icon_c.x - 3.5, icon_c.y - 1.0), Pos2::new(icon_c.x, icon_c.y - 4.5)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(icon_c.x + 3.5, icon_c.y - 1.0), Pos2::new(icon_c.x, icon_c.y - 4.5)],
                stroke,
            );
        }
        ActionGlyph::Comment => {
            let box_r = Rect::from_center_size(Pos2::new(icon_c.x, icon_c.y - 0.5), Vec2::new(10.0, 8.0));
            painter.rect_stroke(box_r, CornerRadius::same(2), stroke, egui::StrokeKind::Inside);
            painter.line_segment(
                [Pos2::new(box_r.left() + 2.0, box_r.bottom()), Pos2::new(box_r.left() + 0.5, box_r.bottom() + 2.5)],
                stroke,
            );
        }
        ActionGlyph::Bookmark => {
            let top = icon_c.y - 5.0;
            let bot = icon_c.y + 5.0;
            let l = icon_c.x - 3.5;
            let r = icon_c.x + 3.5;
            let pts = [
                Pos2::new(l, top),
                Pos2::new(r, top),
                Pos2::new(r, bot),
                Pos2::new(icon_c.x, bot - 2.6),
                Pos2::new(l, bot),
            ];
            for pair in pts.windows(2) {
                painter.line_segment([pair[0], pair[1]], stroke);
            }
            painter.line_segment([pts[4], pts[0]], stroke);
        }
    }

    painter.galley(
        Pos2::new(rect.left() + 26.0, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn primary_button<'a>(theme: &OrcaTheme, label: &'a str, size: f32) -> egui::Button<'a> {
    egui::Button::new(
        RichText::new(label)
            .size(size)
            .strong()
            .color(theme.primary_btn_fg()),
    )
    .fill(theme.primary_btn_bg())
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(8))
    .min_size(Vec2::new(0.0, 28.0))
}

fn outline_button<'a>(theme: &OrcaTheme, label: &'a str, size: f32) -> egui::Button<'a> {
    egui::Button::new(RichText::new(label).size(size).color(theme.text_2()))
        .fill(theme.panel())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(8))
        .min_size(Vec2::new(0.0, 28.0))
}

fn pill_button<'a>(theme: &OrcaTheme, label: &'a str, active: bool) -> egui::Button<'a> {
    egui::Button::new(
        RichText::new(label)
            .size(11.5)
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
        Color32::TRANSPARENT
    })
    .stroke(Stroke::new(
        1.0,
        if active {
            theme.primary_btn_bg()
        } else {
            theme.line()
        },
    ))
    .corner_radius(CornerRadius::same(16))
    .min_size(Vec2::new(0.0, 26.0))
}

fn toggle_composer(state: &mut CommunityViewState, active_symbol: &str) {
    if state.composer_open {
        state.cancel_composer();
    } else {
        state.composer_open = true;
        state.scroll_to_top_requested = true;
        if !active_symbol.trim().is_empty() {
            state.draft_symbol = active_symbol.trim().to_ascii_uppercase();
        }
    }
}

fn push_refresh_for_tab(state: &CommunityViewState, actions: &mut Vec<CommunityAction>) {
    match state.active_tab {
        CommunityTab::Ideas => actions.push(CommunityAction::RefreshIdeas {
            symbol: non_empty(&state.symbol_filter),
            bookmarks_only: false,
        }),
        CommunityTab::Bookmarks => actions.push(CommunityAction::RefreshIdeas {
            symbol: None,
            bookmarks_only: true,
        }),
        CommunityTab::Rooms => actions.push(CommunityAction::RefreshRoom(state.active_room.clone())),
    }
}

fn format_timestamp(created_at_ms: i64) -> String {
    DateTime::from_timestamp_millis(created_at_ms)
        .map(|dt| dt.with_timezone(&Local).format("%b %d, %H:%M").to_string())
        .unwrap_or_else(|| "Unknown date".to_string())
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}...")
    } else {
        collected
    }
}

fn non_empty(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_idea() -> CommunityIdea {
        CommunityIdea {
            id: "00000000-0000-4000-8000-000000000001".to_string(),
            author_id: "11111111-1111-4111-8111-111111111111".to_string(),
            author_name: Some("Othinus".to_string()),
            author_avatar_url: None,
            is_owner: false,
            symbol: "BTCUSDT".to_string(),
            timeframe: "1h".to_string(),
            bias: "long".to_string(),
            title: "Range breakout watch".to_string(),
            body: "Waiting for retest above resistance.".to_string(),
            created_at_ms: 1_700_000_000_000,
            news_card: None,
            chart_media_id: None,
        }
    }

    #[test]
    fn community_edit_and_delete_controls_follow_owner_flag_and_escape_closes_delete_dialog() {
        let theme = OrcaTheme::new(
            crate::theme::ThemePreference::Dark,
            crate::theme::DarkSurface::default(),
        );
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0))),
            ..Default::default()
        };
        let collect_labels = |out: &egui::FullOutput| -> Vec<String> {
            out.shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                    _ => None,
                })
                .collect()
        };

        let mut owner_state = CommunityViewState::default();
        let mut owned = sample_idea();
        owned.is_owner = true;
        owner_state.ideas = vec![owned.clone()];
        owner_state.selected_idea_id = Some(owned.id.clone());
        let mut out = ctx.run_ui(raw.clone(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _ = render_community_view(ui, &theme, &mut owner_state, true, "BTCUSDT");
            });
        });
        out.textures_delta.clear();
        let owner_labels = collect_labels(&out);
        assert!(owner_labels.iter().any(|s| s == "Edit"));
        assert!(owner_labels.iter().any(|s| s == "Delete"));
        assert!(!owner_labels.iter().any(|s| s == "Report"));
        assert!(!owner_labels.iter().any(|s| s == "Mute"));
        assert!(!owner_labels.iter().any(|s| s == "Block"));

        owner_state.start_editing_idea(&owned);
        assert!(owner_state.is_editing());
        assert!(owner_state.composer_open);
        assert!(owner_state.scroll_to_top_requested);
        assert!(owner_state.can_save_idea());
        owner_state.confirm_public = false;
        assert!(owner_state.can_save_idea());
        owner_state.cancel_composer();
        assert!(!owner_state.is_editing());
        assert!(!owner_state.composer_open);

        let mut viewer_state = CommunityViewState::default();
        let other = sample_idea();
        viewer_state.ideas = vec![other.clone()];
        viewer_state.selected_idea_id = Some(other.id.clone());
        let mut out_v = ctx.run_ui(raw.clone(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _ = render_community_view(ui, &theme, &mut viewer_state, true, "BTCUSDT");
            });
        });
        out_v.textures_delta.clear();
        let viewer_labels = collect_labels(&out_v);
        assert!(!viewer_labels.iter().any(|s| s == "Edit"));
        assert!(!viewer_labels.iter().any(|s| s == "Delete"));
        assert!(viewer_labels.iter().any(|s| s == "Comments (0)"));
        assert!(viewer_labels.iter().any(|s| s == "Hide"));

        viewer_state.composer_open = true;
        viewer_state.report_dialog = Some(ReportDialogState {
            kind: ReportKind::Idea,
            target_id: other.id.clone(),
            room: None,
            reason: "spam".to_string(),
        });
        viewer_state.delete_confirm_idea = Some((other.id, other.title));
        let esc_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0))),
            events: vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut out_esc = ctx.run_ui(esc_input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _ = render_community_view(ui, &theme, &mut viewer_state, true, "BTCUSDT");
            });
        });
        out_esc.textures_delta.clear();
        assert!(viewer_state.delete_confirm_idea.is_none());
        assert!(viewer_state.report_dialog.is_some());
        assert!(viewer_state.composer_open);
    }

    #[test]
    fn resolve_author_display_name_prefers_profile_strips_email_domain_and_falls_back() {
        assert_eq!(
            resolve_author_display_name("4f21df99-aaaa", Some("Othinus")),
            "Othinus"
        );
        assert_eq!(
            resolve_author_display_name("4f21df99-aaaa", Some("bob.desk@example.com")),
            "bob.desk"
        );
        assert_eq!(
            resolve_author_display_name("4f21df99-aaaa", Some("   ")),
            "Trader 4F21DF"
        );
        assert_eq!(
            resolve_author_display_name("4f21df99-aaaa", None),
            "Trader 4F21DF"
        );
        assert_eq!(author_initials("Othinus"), "OT");
        assert_eq!(author_initials("Alice Trader"), "AT");
        assert_eq!(author_initials("bob.desk"), "BD");
    }

    #[test]
    fn community_author_avatar_renders_texture_cleanly_in_card() {
        let theme = OrcaTheme::default();
        let ctx = egui::Context::default();
        let avatar_url = "https://example.invalid/othinus.png".to_string();
        let mut idea = sample_idea();
        idea.author_avatar_url = Some(avatar_url.clone());
        let mut state = CommunityViewState::default();
        state.ideas = vec![idea];
        let tex = ctx.load_texture(
            "test-author-avatar",
            egui::ColorImage::filled([32, 32], Color32::from_rgb(0x2e, 0x2e, 0x2e)),
            egui::TextureOptions::LINEAR,
        );
        state.author_avatars.insert(avatar_url, tex);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _ = render_community_view(ui, &theme, &mut state, true, "BTCUSDT");
            });
        });
        out.textures_delta.clear();
        let saw_name = out.shapes.iter().any(|c| match &c.shape {
            egui::Shape::Text(t) => t.galley.text().contains("Othinus"),
            _ => false,
        });
        assert!(saw_name, "expected author profile name 'Othinus' in card");
    }

    #[test]
    fn alpha_tf_maps_to_community_timeframes() {
        assert_eq!(alpha_tf_to_community_tf("1"), "1m");
        assert_eq!(alpha_tf_to_community_tf("5"), "5m");
        assert_eq!(alpha_tf_to_community_tf("15"), "15m");
        assert_eq!(alpha_tf_to_community_tf("30"), "30m");
        assert_eq!(alpha_tf_to_community_tf("60"), "1h");
        assert_eq!(alpha_tf_to_community_tf("240"), "4h");
        assert_eq!(alpha_tf_to_community_tf("D"), "1d");
        assert_eq!(alpha_tf_to_community_tf("W"), "1w");
        assert_eq!(alpha_tf_to_community_tf("M"), "1mo");
    }

    #[test]
    fn community_escape_closes_lightbox_before_report_and_composer() {
        let theme = OrcaTheme::default();
        let mut state = CommunityViewState::default();
        state.composer_open = true;
        state.report_dialog = Some(ReportDialogState {
            kind: ReportKind::Idea,
            target_id: sample_idea().id,
            room: None,
            reason: "spam".to_string(),
        });
        state.image_lightbox = Some("__draft__".to_string());
        let ctx = egui::Context::default();
        let esc_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1024.0, 720.0))),
            events: vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut out = ctx.run_ui(esc_input.clone(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _ = render_community_view(ui, &theme, &mut state, true, "BTCUSDT");
            });
        });
        out.textures_delta.clear();
        assert!(state.image_lightbox.is_none());
        assert!(state.report_dialog.is_some());
        assert!(state.composer_open);

        let mut out2 = ctx.run_ui(esc_input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _ = render_community_view(ui, &theme, &mut state, true, "BTCUSDT");
            });
        });
        out2.textures_delta.clear();
        assert!(state.report_dialog.is_none());
        assert!(state.composer_open);
    }

    #[test]
    fn community_card_with_chart_media_renders_loading_error_and_texture_states_without_overflow() {
        let theme = OrcaTheme::new(
            crate::theme::ThemePreference::Dark,
            crate::theme::DarkSurface::default(),
        );
        let ctx = egui::Context::default();
        let mut loading_idea = sample_idea();
        loading_idea.chart_media_id = Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".to_string());
        let mut error_idea = sample_idea();
        error_idea.id = "00000000-0000-4000-8000-000000000002".to_string();
        error_idea.chart_media_id = Some("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".to_string());
        let mut loaded_idea = sample_idea();
        loaded_idea.id = "00000000-0000-4000-8000-000000000003".to_string();
        let loaded_media_id = "cccccccc-cccc-4ccc-8ccc-cccccccccccc".to_string();
        loaded_idea.chart_media_id = Some(loaded_media_id.clone());

        let mut state = CommunityViewState::default();
        state.ideas = vec![loaded_idea, loading_idea, error_idea];
        state.media_errors.insert(
            "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".to_string(),
            "HTTP 502".to_string(),
        );
        let color_img = egui::ColorImage::filled([32, 18], Color32::from_rgb(0x5b, 0x9c, 0xf6));
        state.pending_media_images.insert(loaded_media_id.clone(), color_img);

        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _ = render_community_view(ui, &theme, &mut state, true, "BTCUSDT");
                assert!(
                    ui.min_rect().width() <= 1280.0 + 24.0,
                    "chart media feed overflowed: {}",
                    ui.min_rect().width()
                );
            });
        });
        out.textures_delta.clear();
        assert!(state.media_textures.contains_key(&loaded_media_id));
        assert!(state.pending_media_images.is_empty());
    }

    #[test]
    fn community_composer_requires_public_confirmation_before_publish() {
        let mut state = CommunityViewState::default();
        state.draft_symbol = "BTCUSDT".to_string();
        state.draft_title = "Setup".to_string();
        state.draft_body = "Details".to_string();
        assert!(!state.can_publish_idea());
        state.confirm_public = true;
        assert!(state.can_publish_idea());
        state.draft_title.clear();
        assert!(!state.can_publish_idea());
    }

    #[test]
    fn community_escape_closes_report_dialog_and_composer() {
        let theme = OrcaTheme::default();
        let mut state = CommunityViewState::default();
        state.composer_open = true;
        state.report_dialog = Some(ReportDialogState {
            kind: ReportKind::Idea,
            target_id: sample_idea().id,
            room: None,
            reason: "spam".to_string(),
        });
        let ctx = egui::Context::default();
        let esc_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1024.0, 720.0))),
            events: vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut out = ctx.run_ui(esc_input.clone(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _ = render_community_view(ui, &theme, &mut state, true, "BTCUSDT");
            });
        });
        out.textures_delta.clear();
        assert!(state.report_dialog.is_none());
        assert!(state.composer_open);

        let mut out2 = ctx.run_ui(esc_input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _ = render_community_view(ui, &theme, &mut state, true, "BTCUSDT");
            });
        });
        out2.textures_delta.clear();
        assert!(!state.composer_open);
    }

    #[test]
    fn community_view_renders_all_tabs_and_states_dark_and_light_without_overflow() {
        for (dark, width, tab) in [
            (true, 620.0, CommunityTab::Ideas),
            (true, 1280.0, CommunityTab::Ideas),
            (false, 620.0, CommunityTab::Ideas),
            (false, 1280.0, CommunityTab::Ideas),
            (true, 1280.0, CommunityTab::Bookmarks),
            (false, 620.0, CommunityTab::Rooms),
        ] {
            let theme = if dark {
                OrcaTheme::new(
                    crate::theme::ThemePreference::Dark,
                    crate::theme::DarkSurface::default(),
                )
            } else {
                OrcaTheme::new(
                    crate::theme::ThemePreference::Light,
                    crate::theme::DarkSurface::default(),
                )
            };
            let mut state = CommunityViewState::default();
            state.active_tab = tab;
            state.ideas = vec![sample_idea()];
            state.selected_idea_id = Some(state.ideas[0].id.clone());
            state.last_error = Some("Community HTTP 404".to_string());
            let ctx = egui::Context::default();
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 720.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let _ = render_community_view(ui, &theme, &mut state, true, "BTCUSDT");
                    assert!(
                        ui.min_rect().width() <= width + 24.0,
                        "overflowed dark={dark} tab={tab:?} width={width} actual={}",
                        ui.min_rect().width()
                    );
                });
            });
            out.textures_delta.clear();
        }
    }

    #[test]
    fn community_wide_feed_renders_full_unclipped_card_height() {
        let theme = OrcaTheme::new(
            crate::theme::ThemePreference::Dark,
            crate::theme::DarkSurface::default(),
        );
        let mut state = CommunityViewState::default();
        state.ideas = vec![sample_idea()];
        state.selected_idea_id = None;
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw.clone(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _ = render_community_view(ui, &theme, &mut state, true, "BTCUSDT");
            });
        });
        out.textures_delta.clear();

        let feed_targets = ["Range breakout watch", "View Chart", "Boost"];
        let mut feed_clip_rect = None;
        for needle in feed_targets {
            let found = out.shapes.iter().find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text_shape) if text_shape.galley.text().contains(needle) => {
                    Some((clipped.clip_rect, text_shape.visual_bounding_rect()))
                }
                _ => None,
            });
            let (clip_rect, text_rect) = found.unwrap_or_else(|| {
                panic!("expected rendered text shape containing '{needle}' in wide community feed")
            });
            assert!(
                clip_rect.height() >= 350.0,
                "feed clip_rect collapsed for '{needle}': height={}",
                clip_rect.height()
            );
            assert!(
                text_rect.top() >= clip_rect.top() - 1.0
                    && text_rect.bottom() <= clip_rect.bottom() + 1.0,
                "text '{needle}' clipped vertically: text_rect={text_rect:?} clip_rect={clip_rect:?}"
            );
            feed_clip_rect = Some(clip_rect);
        }

        let feed_clip = feed_clip_rect.expect("feed clip rect recorded");
        let strip_label = "Open BTCUSDT (1h) in Alpha Chart";
        let (strip_clip, strip_text_rect) = out
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text_shape) if text_shape.galley.text().contains(strip_label) => {
                    Some((clipped.clip_rect, text_shape.visual_bounding_rect()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("expected rendered text shape containing '{strip_label}'"));
        assert!(
            strip_text_rect.top() >= strip_clip.top() - 1.0
                && strip_text_rect.bottom() <= strip_clip.bottom() + 1.0,
            "strip text clipped inside label clip: text_rect={strip_text_rect:?} strip_clip={strip_clip:?}"
        );
        assert!(
            strip_text_rect.top() >= feed_clip.top() - 1.0
                && strip_text_rect.bottom() <= feed_clip.bottom() + 1.0,
            "strip text clipped by feed scroll area: text_rect={strip_text_rect:?} feed_clip={feed_clip:?}"
        );

        let card_rect = out
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(r)
                    if r.rect.width() >= 600.0
                        && r.rect.width() <= FEED_MAX_W + 4.0
                        && r.rect.height() >= 150.0 =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .expect("expected centered Instagram-style card rect");
        let left_margin = card_rect.left();
        let right_margin = 1280.0 - card_rect.right();
        assert!(
            (left_margin - right_margin).abs() <= 24.0,
            "feed card is not centered: left={left_margin} right={right_margin} card_rect={card_rect:?}"
        );

        let find_text_rect = |output: &egui::FullOutput, needle: &str| -> Rect {
            output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text_shape)
                        if text_shape.galley.text().contains(needle) =>
                    {
                        Some(text_shape.visual_bounding_rect())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("expected rendered text containing '{needle}'"))
        };
        let sym_rect = out
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text_shape)
                    if text_shape.galley.text() == "BTCUSDT"
                        && card_rect.contains(text_shape.visual_bounding_rect().center()) =>
                {
                    Some(text_shape.visual_bounding_rect())
                }
                _ => None,
            })
            .expect("expected BTCUSDT pill inside card");
        let tf_rect = out
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text_shape)
                    if text_shape.galley.text() == "1h"
                        && card_rect.contains(text_shape.visual_bounding_rect().center()) =>
                {
                    Some(text_shape.visual_bounding_rect())
                }
                _ => None,
            })
            .expect("expected 1h pill inside card");
        assert!(
            sym_rect.left() < tf_rect.left() && sym_rect.left() > 650.0,
            "symbol pill should stay compact right-aligned and left-to-right: sym={sym_rect:?} tf={tf_rect:?} card={card_rect:?}"
        );

        let mut media_idea = sample_idea();
        let media_id = "dddddddd-dddd-4ddd-8ddd-dddddddddddd".to_string();
        media_idea.chart_media_id = Some(media_id.clone());
        let media_tex = ctx.load_texture(
            "test-landscape-chart",
            egui::ColorImage::filled([640, 360], Color32::from_rgb(0x20, 0x20, 0x20)),
            egui::TextureOptions::LINEAR,
        );
        state.ideas = vec![media_idea];
        state.media_textures.insert(media_id, media_tex);
        state.composer_open = true;
        state.selected_idea_id = Some(state.ideas[0].id.clone());
        let raw_tall = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 1600.0))),
            ..Default::default()
        };
        let mut out2 = ctx.run_ui(raw_tall.clone(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _ = render_community_view(ui, &theme, &mut state, true, "BTCUSDT");
                assert!(
                    ui.min_rect().width() <= 1280.0 + 24.0,
                    "wide composer + inline comments overflowed: width={}",
                    ui.min_rect().width()
                );
            });
        });
        out2.textures_delta.clear();
        let mesh_rect = out2
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Mesh(mesh) if mesh.vertices.len() == 4 => {
                    Some(mesh.calc_bounds())
                }
                _ => None,
            })
            .find(|r| r.width() >= 500.0)
            .expect("expected full-width chart snapshot mesh");
        assert!(
            mesh_rect.width() >= 600.0 && mesh_rect.width() <= FEED_MAX_W,
            "chart snapshot should fill centered IG feed column width, got {:?}",
            mesh_rect
        );
        let comments_header_rect = find_text_rect(&out2, "Comments (0)");
        let hide_rect = find_text_rect(&out2, "Hide");
        let empty_comments_rect = find_text_rect(&out2, "No comments yet");
        for (name, r) in [
            ("Comments (0)", comments_header_rect),
            ("Hide", hide_rect),
            ("No comments yet", empty_comments_rect),
        ] {
            assert!(
                r.left() >= card_rect.left() && r.right() <= card_rect.right() + 2.0,
                "{name} overflowed card bounds: text={r:?} card={card_rect:?}"
            );
        }
        assert!(
            empty_comments_rect.top() > comments_header_rect.bottom(),
            "empty comments text should stack below header: empty={empty_comments_rect:?} header={comments_header_rect:?}"
        );

        let root_comment_id = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee".to_string();
        state.comments_by_idea.insert(
            state.ideas[0].id.clone(),
            vec![
                CommunityComment {
                    id: root_comment_id.clone(),
                    idea_id: state.ideas[0].id.clone(),
                    author_id: "22222222-2222-4222-8222-222222222222".to_string(),
                    author_name: Some("Alice".to_string()),
                    author_avatar_url: None,
                    reply_to: None,
                    body: "Clean breakout structure on the 1h close.".to_string(),
                    created_at_ms: 1_700_000_010_000,
                },
                CommunityComment {
                    id: "ffffffff-ffff-4fff-8fff-ffffffffffff".to_string(),
                    idea_id: state.ideas[0].id.clone(),
                    author_id: "11111111-1111-4111-8111-111111111111".to_string(),
                    author_name: Some("Othinus".to_string()),
                    author_avatar_url: None,
                    reply_to: Some(root_comment_id),
                    body: "Agreed, watching the retest.".to_string(),
                    created_at_ms: 1_700_000_020_000,
                },
            ],
        );
        let mut out3 = ctx.run_ui(raw_tall, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _ = render_community_view(ui, &theme, &mut state, true, "BTCUSDT");
                assert!(
                    ui.min_rect().width() <= 1280.0 + 24.0,
                    "populated comments + reply overflowed: width={}",
                    ui.min_rect().width()
                );
            });
        });
        out3.textures_delta.clear();
        let populated_header = find_text_rect(&out3, "Comments (2)");
        assert!(
            populated_header.left() >= card_rect.left()
                && populated_header.right() <= card_rect.right() + 2.0,
            "populated comments header overflowed card: header={populated_header:?} card={card_rect:?}"
        );
    }
}
