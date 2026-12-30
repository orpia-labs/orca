use egui::{Color32, CornerRadius, Stroke, Visuals};
use orca_core::Database;

pub const THEME_STORAGE_KEY: &str = "orca_theme";
pub const LEGACY_THEME_STORAGE_KEY: &str = "pia-theme";
pub const DARK_SURFACE_STORAGE_KEY: &str = "orca_pitch_black";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemePreference {
    #[default]
    Dark,
    Light,
    System,
}

impl ThemePreference {
    pub fn parse(raw: Option<&str>, legacy: Option<&str>) -> Self {
        match raw.map(str::trim) {
            Some("dark") => return Self::Dark,
            Some("light") => return Self::Light,
            Some("system") => return Self::System,
            _ => {}
        }
        match legacy.map(str::trim) {
            Some("light") => Self::Light,
            Some("dark") => Self::Dark,
            _ => Self::Dark,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::System => "system",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Dark => "DARK",
            Self::Light => "LIGHT",
            Self::System => "SYSTEM",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DarkSurface {
    #[default]
    Obsidian,
    PitchBlack,
}

impl DarkSurface {
    pub fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim) {
            Some("1" | "true" | "pitch-black" | "pitch_black") => Self::PitchBlack,
            _ => Self::Obsidian,
        }
    }

    pub const fn as_storage_str(self) -> &'static str {
        match self {
            Self::Obsidian => "0",
            Self::PitchBlack => "1",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Obsidian => "OBSIDIAN",
            Self::PitchBlack => "PITCH-BLACK",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedTheme {
    Dark,
    Light,
}

/// Terminal surfaces and semantic colours shared by all native workspaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeTokens {
    pub bg: Color32,
    pub panel: Color32,
    pub bar: Color32,
    pub bar_2: Color32,
    pub line: Color32,
    pub line_2: Color32,
    pub accent: Color32,
    pub accent_dim: Color32,
    pub on_accent: Color32,
    pub code_bg: Color32,
    pub text: Color32,
    pub text_2: Color32,
    pub muted: Color32,
    pub up: Color32,
    pub down: Color32,
    pub warn: Color32,
    pub warn_bg: Color32,
    pub crit_bg: Color32,
    pub sel: Color32,
    pub log_bg: Color32,
    pub s1: Color32,
    pub up_bg: [u8; 4],
    pub down_bg: [u8; 4],
    pub badge_perp_fg: Color32,
    pub badge_perp_bg: [u8; 4],
    pub badge_perp_border: [u8; 4],
    pub badge_spot_fg: Color32,
    pub badge_spot_bg: [u8; 4],
    pub badge_spot_border: [u8; 4],
}

impl ThemeTokens {
    pub const OBSIDIAN: Self = Self {
        bg: Color32::from_rgb(0x0c, 0x0f, 0x17),
        panel: Color32::from_rgb(0x13, 0x17, 0x22),
        bar: Color32::from_rgb(0x1e, 0x22, 0x2d),
        bar_2: Color32::from_rgb(0x17, 0x1b, 0x26),
        line: Color32::from_rgb(0x2a, 0x2e, 0x39),
        line_2: Color32::from_rgb(0x22, 0x26, 0x33),
        accent: Color32::from_rgb(0xf0, 0xf3, 0xfa),
        accent_dim: Color32::from_rgb(0xa3, 0xa8, 0xb8),
        on_accent: Color32::from_rgb(0x13, 0x17, 0x22),
        code_bg: Color32::from_rgb(0x1a, 0x1e, 0x29),
        text: Color32::from_rgb(0xe6, 0xe9, 0xf0),
        text_2: Color32::from_rgb(0xd1, 0xd4, 0xdc),
        muted: Color32::from_rgb(0x9a, 0xa0, 0xae),
        up: Color32::from_rgb(0x08, 0xa8, 0x8a),
        down: Color32::from_rgb(0xf7, 0x52, 0x5f),
        warn: Color32::from_rgb(0xf5, 0xb7, 0x49),
        warn_bg: Color32::from_rgb(0x29, 0x21, 0x12),
        crit_bg: Color32::from_rgb(0x2d, 0x16, 0x1b),
        sel: Color32::from_rgb(0x26, 0x2b, 0x38),
        log_bg: Color32::from_rgb(0x0c, 0x0f, 0x17),
        s1: Color32::from_rgb(0x6a, 0xa4, 0xff),
        up_bg: [8, 168, 138, 36],
        down_bg: [247, 82, 95, 38],
        badge_perp_fg: Color32::from_rgb(0xe6, 0xb3, 0x6a),
        badge_perp_bg: [230, 179, 106, 26],
        badge_perp_border: [230, 179, 106, 76],
        badge_spot_fg: Color32::from_rgb(0xc7, 0xcd, 0xd6),
        badge_spot_bg: [199, 205, 214, 24],
        badge_spot_border: [199, 205, 214, 68],
    };

    pub const PITCH_BLACK: Self = Self {
        bg: Color32::from_rgb(0x00, 0x00, 0x00),
        panel: Color32::from_rgb(0x0b, 0x0d, 0x12),
        bar: Color32::from_rgb(0x14, 0x18, 0x21),
        bar_2: Color32::from_rgb(0x0e, 0x11, 0x18),
        line: Color32::from_rgb(0x25, 0x29, 0x35),
        line_2: Color32::from_rgb(0x1a, 0x1e, 0x27),
        on_accent: Color32::from_rgb(0x0b, 0x0d, 0x12),
        code_bg: Color32::from_rgb(0x12, 0x15, 0x1e),
        sel: Color32::from_rgb(0x20, 0x24, 0x30),
        log_bg: Color32::from_rgb(0x00, 0x00, 0x00),
        ..Self::OBSIDIAN
    };

    pub const LIGHT: Self = Self {
        bg: Color32::from_rgb(0xeb, 0xeb, 0xeb),
        panel: Color32::WHITE,
        bar: Color32::from_rgb(0xf4, 0xf6, 0xfa),
        bar_2: Color32::from_rgb(0xf8, 0xf9, 0xfd),
        line: Color32::from_rgb(0xe0, 0xe3, 0xeb),
        line_2: Color32::from_rgb(0xeb, 0xed, 0xf4),
        accent: Color32::from_rgb(0x13, 0x17, 0x22),
        accent_dim: Color32::from_rgb(0x5d, 0x60, 0x6b),
        on_accent: Color32::WHITE,
        code_bg: Color32::from_rgb(0xf0, 0xf3, 0xfa),
        text: Color32::from_rgb(0x13, 0x17, 0x22),
        text_2: Color32::from_rgb(0x2a, 0x2e, 0x39),
        muted: Color32::from_rgb(0x5d, 0x60, 0x6b),
        up: Color32::from_rgb(0x06, 0x76, 0x63),
        down: Color32::from_rgb(0xc4, 0x23, 0x33),
        warn: Color32::from_rgb(0x8f, 0x51, 0x06),
        warn_bg: Color32::from_rgb(0xfb, 0xf2, 0xdd),
        crit_bg: Color32::from_rgb(0xfd, 0xec, 0xee),
        sel: Color32::from_rgb(0xe8, 0xee, 0xfb),
        log_bg: Color32::WHITE,
        s1: Color32::from_rgb(0x1e, 0x53, 0xe5),
        up_bg: [6, 118, 99, 24],
        down_bg: [196, 35, 51, 24],
        badge_perp_fg: Color32::from_rgb(0x8a, 0x4b, 0x08),
        badge_perp_bg: [138, 75, 8, 22],
        badge_perp_border: [138, 75, 8, 68],
        badge_spot_fg: Color32::from_rgb(0x4a, 0x52, 0x5d),
        badge_spot_bg: [74, 82, 93, 20],
        badge_spot_border: [74, 82, 93, 64],
    };
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrcaTheme {
    preference: ThemePreference,
    dark_surface: DarkSurface,
    system_dark: bool,
    tokens: ThemeTokens,
}

impl Default for OrcaTheme {
    fn default() -> Self {
        Self::new(ThemePreference::Dark, DarkSurface::Obsidian)
    }
}

impl OrcaTheme {
    pub fn new(preference: ThemePreference, dark_surface: DarkSurface) -> Self {
        let mut theme = Self {
            preference,
            dark_surface,
            system_dark: true,
            tokens: ThemeTokens::OBSIDIAN,
        };
        theme.recompute_tokens();
        theme
    }

    pub fn load_from_db(db: &Database) -> Self {
        let raw_pref = db
            .get_setting(THEME_STORAGE_KEY)
            .ok()
            .flatten()
            .map(|v| decode_setting_string(&v));
        let raw_legacy = db
            .get_setting(LEGACY_THEME_STORAGE_KEY)
            .ok()
            .flatten()
            .map(|v| decode_setting_string(&v));
        let raw_surface = db
            .get_setting(DARK_SURFACE_STORAGE_KEY)
            .ok()
            .flatten()
            .map(|v| decode_setting_string(&v));

        let preference = ThemePreference::parse(raw_pref.as_deref(), raw_legacy.as_deref());
        let dark_surface = DarkSurface::parse(raw_surface.as_deref());
        Self::new(preference, dark_surface)
    }

    #[cfg(test)]
    pub fn save_to_db(&self, db: &Database) -> Result<(), String> {
        let pref_json = serde_json::to_string(self.preference.as_str())
            .map_err(|e| format!("failed to serialize theme preference: {e}"))?;
        let surface_json = serde_json::to_string(self.dark_surface.as_storage_str())
            .map_err(|e| format!("failed to serialize dark surface: {e}"))?;
        db.set_setting(THEME_STORAGE_KEY, &pref_json)?;
        db.set_setting(DARK_SURFACE_STORAGE_KEY, &surface_json)?;
        Ok(())
    }

    pub const fn preference(&self) -> ThemePreference {
        self.preference
    }

    pub const fn dark_surface(&self) -> DarkSurface {
        self.dark_surface
    }

    pub const fn resolved(&self) -> ResolvedTheme {
        match self.preference {
            ThemePreference::Dark => ResolvedTheme::Dark,
            ThemePreference::Light => ResolvedTheme::Light,
            ThemePreference::System => {
                if self.system_dark {
                    ResolvedTheme::Dark
                } else {
                    ResolvedTheme::Light
                }
            }
        }
    }

    pub const fn tokens(&self) -> &ThemeTokens {
        &self.tokens
    }

    pub const fn bg(&self) -> Color32 {
        self.tokens.bg
    }

    pub const fn canvas(&self) -> Color32 {
        self.tokens.panel
    }

    pub const fn is_dark(&self) -> bool {
        matches!(self.resolved(), ResolvedTheme::Dark)
    }

    pub const fn brand_blue(&self) -> Color32 {
        Color32::from_rgb(0x29, 0x62, 0xff)
    }

    pub fn brand_blue_tint(&self) -> Color32 {
        if self.is_dark() {
            Color32::from_rgba_unmultiplied(41, 98, 255, 44)
        } else {
            Color32::from_rgb(0xe8, 0xee, 0xfb)
        }
    }

    pub const fn panel(&self) -> Color32 {
        self.tokens.panel
    }

    pub const fn bar(&self) -> Color32 {
        self.tokens.bar
    }

    pub const fn bar_2(&self) -> Color32 {
        self.tokens.bar_2
    }

    pub const fn line(&self) -> Color32 {
        self.tokens.line
    }

    pub const fn line_2(&self) -> Color32 {
        self.tokens.line_2
    }

    pub const fn accent(&self) -> Color32 {
        self.tokens.accent
    }

    pub const fn accent_dim(&self) -> Color32 {
        self.tokens.accent_dim
    }

    pub const fn on_accent(&self) -> Color32 {
        self.tokens.on_accent
    }

    pub const fn primary_btn_bg(&self) -> Color32 {
        self.tokens.accent
    }

    pub const fn primary_btn_fg(&self) -> Color32 {
        self.tokens.on_accent
    }

    pub const fn link(&self) -> Color32 {
        self.tokens.s1
    }

    pub const fn code_bg(&self) -> Color32 {
        self.tokens.code_bg
    }

    pub const fn text(&self) -> Color32 {
        self.tokens.text
    }

    pub const fn text_2(&self) -> Color32 {
        self.tokens.text_2
    }

    pub const fn muted(&self) -> Color32 {
        self.tokens.muted
    }

    pub const fn up(&self) -> Color32 {
        self.tokens.up
    }

    pub const fn down(&self) -> Color32 {
        self.tokens.down
    }

    pub const fn warn(&self) -> Color32 {
        self.tokens.warn
    }

    pub const fn warn_bg(&self) -> Color32 {
        self.tokens.warn_bg
    }

    pub const fn crit_bg(&self) -> Color32 {
        self.tokens.crit_bg
    }

    pub const fn sel(&self) -> Color32 {
        self.tokens.sel
    }

    pub const fn log_bg(&self) -> Color32 {
        self.tokens.log_bg
    }

    pub const fn s1(&self) -> Color32 {
        self.tokens.s1
    }

    pub fn up_bg(&self) -> Color32 {
        let [r, g, b, a] = self.tokens.up_bg;
        Color32::from_rgba_unmultiplied(r, g, b, a)
    }

    pub fn down_bg(&self) -> Color32 {
        let [r, g, b, a] = self.tokens.down_bg;
        Color32::from_rgba_unmultiplied(r, g, b, a)
    }

    pub const fn badge_perp_fg(&self) -> Color32 {
        self.tokens.badge_perp_fg
    }

    pub fn badge_perp_bg(&self) -> Color32 {
        let [r, g, b, a] = self.tokens.badge_perp_bg;
        Color32::from_rgba_unmultiplied(r, g, b, a)
    }

    pub fn badge_perp_border(&self) -> Color32 {
        let [r, g, b, a] = self.tokens.badge_perp_border;
        Color32::from_rgba_unmultiplied(r, g, b, a)
    }

    pub const fn badge_spot_fg(&self) -> Color32 {
        self.tokens.badge_spot_fg
    }

    pub fn badge_spot_bg(&self) -> Color32 {
        let [r, g, b, a] = self.tokens.badge_spot_bg;
        Color32::from_rgba_unmultiplied(r, g, b, a)
    }

    pub fn badge_spot_border(&self) -> Color32 {
        let [r, g, b, a] = self.tokens.badge_spot_border;
        Color32::from_rgba_unmultiplied(r, g, b, a)
    }

    pub fn set_preference(&mut self, preference: ThemePreference) {
        self.preference = preference;
        self.recompute_tokens();
    }

    pub fn set_dark_surface(&mut self, dark_surface: DarkSurface) {
        self.dark_surface = dark_surface;
        self.recompute_tokens();
    }

    pub fn toggle_light_dark(&mut self) {
        let next = match self.resolved() {
            ResolvedTheme::Dark => ThemePreference::Light,
            ResolvedTheme::Light => ThemePreference::Dark,
        };
        self.set_preference(next);
    }

    pub fn sync_system_theme(&mut self, system_theme: Option<egui::Theme>) -> bool {
        let next_system_dark = !matches!(system_theme, Some(egui::Theme::Light));
        if next_system_dark == self.system_dark {
            return false;
        }
        let prev = self.resolved();
        self.system_dark = next_system_dark;
        self.recompute_tokens();
        prev != self.resolved()
    }

    fn recompute_tokens(&mut self) {
        self.tokens = match self.resolved() {
            ResolvedTheme::Light => ThemeTokens::LIGHT,
            ResolvedTheme::Dark => match self.dark_surface {
                DarkSurface::Obsidian => ThemeTokens::OBSIDIAN,
                DarkSurface::PitchBlack => ThemeTokens::PITCH_BLACK,
            },
        };
    }

    pub fn to_visuals(&self) -> Visuals {
        visuals_for_tokens(self.resolved() == ResolvedTheme::Dark, &self.tokens)
    }

    pub fn apply_to_egui(&self, ctx: &egui::Context) {
        let dark_tokens = match self.dark_surface {
            DarkSurface::Obsidian => ThemeTokens::OBSIDIAN,
            DarkSurface::PitchBlack => ThemeTokens::PITCH_BLACK,
        };
        ctx.set_visuals_of(egui::Theme::Dark, visuals_for_tokens(true, &dark_tokens));
        ctx.set_visuals_of(
            egui::Theme::Light,
            visuals_for_tokens(false, &ThemeTokens::LIGHT),
        );
        ctx.set_theme(match self.preference {
            ThemePreference::Dark => egui::ThemePreference::Dark,
            ThemePreference::Light => egui::ThemePreference::Light,
            ThemePreference::System => egui::ThemePreference::System,
        });
        ctx.set_visuals(self.to_visuals());
    }
}

fn decode_setting_string(raw: &str) -> String {
    if let Ok(s) = serde_json::from_str::<String>(raw) {
        return s;
    }
    if let Ok(b) = serde_json::from_str::<bool>(raw) {
        return if b { "1" } else { "0" }.to_string();
    }
    raw.trim().trim_matches('"').to_string()
}

fn visuals_for_tokens(dark_mode: bool, tokens: &ThemeTokens) -> Visuals {
    let mut visuals = if dark_mode {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.dark_mode = dark_mode;
    visuals.panel_fill = tokens.bg;
    visuals.window_fill = tokens.panel;
    visuals.extreme_bg_color = tokens.panel;
    visuals.text_edit_bg_color = Some(tokens.panel);
    visuals.faint_bg_color = tokens.bar_2;
    visuals.code_bg_color = tokens.code_bg;
    visuals.hyperlink_color = tokens.s1;
    visuals.warn_fg_color = tokens.warn;
    visuals.error_fg_color = tokens.down;
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.menu_corner_radius = CornerRadius::same(10);
    let shadow_color = if dark_mode {
        Color32::from_black_alpha(110)
    } else {
        Color32::from_black_alpha(26)
    };
    let shadow_offset = if dark_mode { [0, 6] } else { [0, 4] };
    let shadow_blur = if dark_mode { 18 } else { 16 };
    visuals.window_shadow = egui::Shadow {
        offset: shadow_offset,
        blur: shadow_blur,
        spread: 0,
        color: shadow_color,
    };
    visuals.popup_shadow = egui::Shadow {
        offset: shadow_offset,
        blur: shadow_blur,
        spread: 0,
        color: shadow_color,
    };
    visuals.window_stroke = Stroke::new(1.0, tokens.line);
    visuals.selection.bg_fill = tokens.sel;
    visuals.selection.stroke = Stroke::new(1.5, tokens.s1);
    visuals.text_cursor.stroke = Stroke::new(1.5, tokens.s1);

    visuals.widgets.noninteractive.weak_bg_fill = tokens.panel;
    visuals.widgets.noninteractive.bg_fill = tokens.panel;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, tokens.line);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, tokens.text);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.weak_bg_fill = tokens.panel;
    visuals.widgets.inactive.bg_fill = tokens.bar;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, tokens.line);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, tokens.text_2);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.weak_bg_fill = tokens.sel;
    visuals.widgets.hovered.bg_fill = tokens.sel;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, tokens.line);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, tokens.text);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.weak_bg_fill = tokens.sel;
    visuals.widgets.active.bg_fill = tokens.sel;
    visuals.widgets.active.bg_stroke = Stroke::new(1.5, tokens.s1);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5, tokens.s1);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    visuals.widgets.open.weak_bg_fill = tokens.sel;
    visuals.widgets.open.bg_fill = tokens.panel;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, tokens.line);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, tokens.text);
    visuals.widgets.open.corner_radius = CornerRadius::same(6);

    visuals
}

#[allow(dead_code)]
pub fn card_frame(theme: &OrcaTheme) -> egui::Frame {
    egui::Frame::NONE
        .fill(theme.panel())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(8))
}

#[allow(dead_code)]
pub fn popup_frame(theme: &OrcaTheme) -> egui::Frame {
    egui::Frame::NONE
        .fill(theme.panel())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(12))
}

#[allow(dead_code)]
pub fn pill_button<'a>(theme: &OrcaTheme, label: &'a str, active: bool) -> egui::Button<'a> {
    let fg = if active { theme.s1() } else { theme.text_2() };
    let text = egui::RichText::new(label).size(11.5).color(fg);
    let text = if active { text.strong() } else { text };
    let mut btn = egui::Button::new(text)
        .corner_radius(CornerRadius::same(6))
        .selected(active);
    if active {
        btn = btn.fill(theme.brand_blue_tint()).stroke(Stroke::NONE);
    } else {
        btn = btn.fill(theme.bar()).stroke(Stroke::NONE);
    }
    btn
}

#[allow(dead_code)]
pub fn primary_cta_button<'a>(theme: &OrcaTheme, label: &'a str) -> egui::Button<'a> {
    egui::Button::new(
        egui::RichText::new(label)
            .size(12.0)
            .strong()
            .color(theme.primary_btn_fg()),
    )
    .fill(theme.primary_btn_bg())
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(8))
}

/// Registers crisp OS UI and monospace fonts at highest priority without wiping `egui-charts` emoji fallbacks.
pub fn install_system_ui_fonts(ctx: &egui::Context) {
    #[cfg(not(test))]
    {
        use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
        use egui::{FontData, FontFamily};

        let sans_candidates: &[&str] = if cfg!(target_os = "windows") {
            &[
                r"C:\Windows\Fonts\segoeui.ttf",
                r"C:\Windows\Fonts\arial.ttf",
            ]
        } else if cfg!(target_os = "macos") {
            &[
                "/System/Library/Fonts/SFNS.ttf",
                "/System/Library/Fonts/HelveticaNeue.ttc",
            ]
        } else {
            &[
                "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            ]
        };
        if let Some(bytes) = sans_candidates.iter().find_map(|p| std::fs::read(p).ok()) {
            ctx.add_font(FontInsert::new(
                "orca_system_ui",
                FontData::from_owned(bytes),
                vec![InsertFontFamily {
                    family: FontFamily::Proportional,
                    priority: FontPriority::Highest,
                }],
            ));
        }

        let mono_candidates: &[&str] = if cfg!(target_os = "windows") {
            &[
                r"C:\Windows\Fonts\CascadiaMono.ttf",
                r"C:\Windows\Fonts\consola.ttf",
            ]
        } else if cfg!(target_os = "macos") {
            &["/System/Library/Fonts/Menlo.ttc"]
        } else {
            &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
            ]
        };
        if let Some(bytes) = mono_candidates.iter().find_map(|p| std::fs::read(p).ok()) {
            ctx.add_font(FontInsert::new(
                "orca_system_mono",
                FontData::from_owned(bytes),
                vec![InsertFontFamily {
                    family: FontFamily::Monospace,
                    priority: FontPriority::Highest,
                }],
            ));
        }
    }
    #[cfg(test)]
    let _ = ctx;
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Color32;
    use orca_core::AppPaths;

    #[test]
    fn default_theme_is_obsidian_dark_and_pitch_black_switches_bg() {
        let mut theme = OrcaTheme::default();
        assert_eq!(theme.preference(), ThemePreference::Dark);
        assert_eq!(theme.dark_surface(), DarkSurface::Obsidian);
        assert_eq!(theme.bg(), Color32::from_rgb(0x0c, 0x0f, 0x17));
        assert_eq!(theme.panel(), Color32::from_rgb(0x13, 0x17, 0x22));
        assert_eq!(theme.accent(), Color32::from_rgb(0xf0, 0xf3, 0xfa));
        assert_eq!(theme.link(), Color32::from_rgb(0x6a, 0xa4, 0xff));
        assert_eq!(theme.canvas(), Color32::from_rgb(0x13, 0x17, 0x22));
        assert_eq!(theme.up(), Color32::from_rgb(0x08, 0xa8, 0x8a));
        assert_eq!(theme.down(), Color32::from_rgb(0xf7, 0x52, 0x5f));
        assert_eq!(theme.on_accent(), Color32::from_rgb(0x13, 0x17, 0x22));
        assert_eq!(theme.primary_btn_bg(), Color32::from_rgb(0xf0, 0xf3, 0xfa));
        assert_eq!(theme.primary_btn_fg(), Color32::from_rgb(0x13, 0x17, 0x22));

        theme.set_dark_surface(DarkSurface::PitchBlack);
        assert_eq!(theme.dark_surface(), DarkSurface::PitchBlack);
        assert_eq!(theme.bg(), Color32::from_rgb(0x00, 0x00, 0x00));
        assert_eq!(theme.panel(), Color32::from_rgb(0x0b, 0x0d, 0x12));
        assert_eq!(theme.canvas(), Color32::from_rgb(0x0b, 0x0d, 0x12));
    }

    #[test]
    fn light_and_system_themes_resolve_exact_tokens() {
        let mut theme = OrcaTheme::default();
        theme.set_preference(ThemePreference::Light);
        assert_eq!(theme.resolved(), ResolvedTheme::Light);
        assert_eq!(theme.bg(), Color32::from_rgb(0xeb, 0xeb, 0xeb));
        assert_eq!(theme.panel(), Color32::WHITE);
        assert_eq!(theme.canvas(), Color32::WHITE);
        assert_eq!(theme.accent(), Color32::from_rgb(0x13, 0x17, 0x22));
        assert_eq!(theme.link(), Color32::from_rgb(0x1e, 0x53, 0xe5));
        assert_eq!(theme.primary_btn_bg(), Color32::from_rgb(0x13, 0x17, 0x22));
        assert_eq!(theme.primary_btn_fg(), Color32::WHITE);
        let light_vis = theme.to_visuals();
        assert_eq!(light_vis.window_shadow.color, Color32::from_black_alpha(26));
        assert_eq!(light_vis.popup_shadow.color, Color32::from_black_alpha(26));

        theme.set_preference(ThemePreference::System);
        assert!(!theme.sync_system_theme(Some(egui::Theme::Dark)));
        assert_eq!(theme.resolved(), ResolvedTheme::Dark);
        assert!(theme.sync_system_theme(Some(egui::Theme::Light)));
        assert_eq!(theme.resolved(), ResolvedTheme::Light);
        assert_eq!(theme.bg(), Color32::from_rgb(0xeb, 0xeb, 0xeb));
    }

    fn contrast_ratio(fg: Color32, bg: Color32) -> f64 {
        fn lin(c: u8) -> f64 {
            let s = f64::from(c) / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        }
        fn lum(c: Color32) -> f64 {
            0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
        }
        let l1 = lum(fg).max(lum(bg));
        let l2 = lum(fg).min(lum(bg));
        (l1 + 0.05) / (l2 + 0.05)
    }

    #[test]
    fn tradingview_palettes_meet_wcag_aa_contrast() {
        for (name, theme) in [
            (
                "obsidian",
                OrcaTheme::new(ThemePreference::Dark, DarkSurface::Obsidian),
            ),
            (
                "pitch_black",
                OrcaTheme::new(ThemePreference::Dark, DarkSurface::PitchBlack),
            ),
            (
                "light",
                OrcaTheme::new(ThemePreference::Light, DarkSurface::Obsidian),
            ),
        ] {
            for (pair, fg, bg) in [
                ("text/panel", theme.text(), theme.panel()),
                ("text/bg", theme.text(), theme.bg()),
                ("text_2/panel", theme.text_2(), theme.panel()),
                ("text_2/sel", theme.text_2(), theme.sel()),
                ("muted/panel", theme.muted(), theme.panel()),
                ("muted/bg", theme.muted(), theme.bg()),
                ("muted/sel", theme.muted(), theme.sel()),
                ("accent/panel", theme.accent(), theme.panel()),
                ("accent/sel", theme.accent(), theme.sel()),
                ("accent_dim/panel", theme.accent_dim(), theme.panel()),
                ("accent_dim/bar", theme.accent_dim(), theme.bar()),
                ("link/panel", theme.link(), theme.panel()),
                ("link/sel", theme.link(), theme.sel()),
                ("on_accent/accent", theme.on_accent(), theme.accent()),
                (
                    "primary_btn",
                    theme.primary_btn_fg(),
                    theme.primary_btn_bg(),
                ),
                ("up/panel", theme.up(), theme.panel()),
                ("down/panel", theme.down(), theme.panel()),
                ("up/bar", theme.up(), theme.bar()),
                ("down/bar", theme.down(), theme.bar()),
                ("brand_blue_cta", Color32::WHITE, theme.brand_blue()),
            ] {
                let ratio = contrast_ratio(fg, bg);
                assert!(
                    ratio >= 4.5,
                    "{name} {pair} contrast {ratio:.2}:1 failed WCAG AA (4.5:1)"
                );
            }
        }
    }

    #[test]
    fn theme_preferences_persist_to_and_restore_from_db() {
        let dir = std::env::temp_dir().join(format!(
            "orca-theme-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let paths = AppPaths::from_data_dir(dir.clone());
        let db = Database::open_isolated(&paths).expect("open temp db");

        let default_loaded = OrcaTheme::load_from_db(&db);
        assert_eq!(default_loaded.preference(), ThemePreference::Dark);
        assert_eq!(default_loaded.dark_surface(), DarkSurface::Obsidian);

        let mut updated = OrcaTheme::default();
        updated.set_preference(ThemePreference::Light);
        updated.set_dark_surface(DarkSurface::PitchBlack);
        updated.save_to_db(&db).expect("save theme to db");

        let restored = OrcaTheme::load_from_db(&db);
        assert_eq!(restored.preference(), ThemePreference::Light);
        assert_eq!(restored.dark_surface(), DarkSurface::PitchBlack);
        assert_eq!(restored.bg(), Color32::from_rgb(0xeb, 0xeb, 0xeb));

        restored.save_to_db(&db).ok();
        let ctx = egui::Context::default();
        restored.apply_to_egui(&ctx);
        assert_eq!(ctx.theme(), egui::Theme::Light);

        let _ = std::fs::remove_dir_all(dir);
    }
}
