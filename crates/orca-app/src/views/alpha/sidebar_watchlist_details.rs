use std::collections::{BTreeMap, HashMap};
use std::f32::consts::PI;

use chrono::{DateTime, Datelike, Local, Utc};
use egui::{
    vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Layout, Margin,
    PopupCloseBehavior, Pos2, Rect, RichText, Sense, Shape, Stroke,
};
use egui_charts::model::Bar;
use orca_core::community::CommunityIdea;
use orca_core::market_ipc::MarketTick;

use crate::shell::format_price;
use crate::theme::OrcaTheme;
use crate::views::alpha::sidebar_watchlist::SidebarWatchlistAction;
use crate::views::inspector::infer_instrument_facts;
use crate::views::monitor::logos::{fallback_logo_badge, symbol_logo_uri};
use crate::views::monitor::models::{
    format_display_symbol, split_symbol_label, NewsWireItem, WatchlistRow,
};
use crate::views::monitor::DailyChangeCacheEntry;

pub struct WatchlistDetailsContext<'a> {
    pub active_bars: &'a [Bar],
    pub daily_bars: &'a [Bar],
    pub active_tf: &'a str,
    pub daily_cache: &'a HashMap<String, DailyChangeCacheEntry>,
    pub news: &'a [NewsWireItem],
    pub community_ideas: &'a [CommunityIdea],
    pub community_avatars: &'a HashMap<String, egui::TextureHandle>,
    pub ws_connected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PerformanceTile {
    pub label: &'static str,
    pub pct: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TechnicalsSummary {
    pub score: f32,
    pub label: &'static str,
    pub sell_votes: usize,
    pub neutral_votes: usize,
    pub buy_votes: usize,
    pub bar_count: usize,
}

pub fn compute_abs_change(
    last: f64,
    pct: Option<f64>,
    baseline_close: Option<f64>,
) -> Option<f64> {
    if !last.is_finite() || last <= 0.0 {
        return None;
    }
    if let Some(base) = baseline_close.filter(|b| b.is_finite() && *b > 0.0) {
        return Some(last - base);
    }
    if let Some(p) = pct.filter(|v| v.is_finite()) {
        let denom = 1.0 + p / 100.0;
        if denom.abs() > 1e-9 {
            let prev = last / denom;
            if prev.is_finite() && prev > 0.0 {
                return Some(last - prev);
            }
        }
    }
    None
}

pub fn format_abs_change(chg: f64, price_ref: f64) -> String {
    if !chg.is_finite() {
        return "—".to_string();
    }
    if chg.abs() < 1e-9 {
        return "0".to_string();
    }
    let abs_ref = price_ref.abs();
    let decimals = if abs_ref >= 1000.0 && (chg - chg.round()).abs() < 1e-4 {
        0
    } else if abs_ref >= 100.0 {
        2
    } else if abs_ref >= 1.0 {
        3
    } else {
        5
    };
    format!("{chg:+.*}", decimals)
}

pub fn infer_quote_unit(symbol: &str) -> &'static str {
    let up = symbol.trim().to_ascii_uppercase();
    let clean = up
        .trim_end_matches("_PERP")
        .trim_end_matches("_SPOT")
        .trim_end_matches(".PERP");
    if clean.ends_with("USDT") {
        "USDT"
    } else if clean.ends_with("USDC") {
        "USDC"
    } else if clean.ends_with(".JK")
        || clean == "IHSG"
        || clean == "COMPOSITE"
        || clean == "COMPC"
        || clean.starts_with("IDX")
    {
        "IDR"
    } else if clean.ends_with("JPY") {
        "JPY"
    } else if clean.ends_with("EUR") && clean.len() >= 6 {
        "EUR"
    } else if clean.ends_with("GBP") && clean.len() >= 6 {
        "GBP"
    } else if clean.ends_with("USD")
        || clean.contains("XAU")
        || clean.contains("XAG")
        || clean.contains("SPX")
        || clean.contains("NAS100")
        || clean.contains("NDX")
        || clean.contains("US30")
        || clean == "DXY"
    {
        "USD"
    } else {
        ""
    }
}

pub fn format_relative_age_secs(ts_secs: Option<i64>, now_secs: i64) -> Option<String> {
    let secs = ts_secs.filter(|&s| s > 0)?;
    let delta = now_secs.saturating_sub(secs);
    if delta < 60 {
        Some("just now".to_string())
    } else if delta < 3600 {
        Some(format!("{}m ago", delta / 60))
    } else if delta < 86_400 {
        Some(format!("{}h ago", delta / 3600))
    } else {
        Some(format!("{}d ago", delta / 86_400))
    }
}

pub fn format_relative_age_ms(ts_ms: i64, now_ms: i64) -> String {
    if ts_ms <= 0 {
        return "recent".to_string();
    }
    format_relative_age_secs(Some(ts_ms / 1000), now_ms / 1000).unwrap_or_else(|| "recent".into())
}

fn format_quote_timestamp(ts_ms: Option<i64>) -> String {
    let Some(ms) = ts_ms.filter(|&t| t > 0) else {
        return "Waiting for live quote".to_string();
    };
    let Some(dt_utc) = DateTime::<Utc>::from_timestamp_millis(ms) else {
        return "Waiting for live quote".to_string();
    };
    let dt_local = dt_utc.with_timezone(&Local);
    let now_local = Local::now();
    if dt_local.date_naive() == now_local.date_naive() {
        format!("As of today at {}", dt_local.format("%H:%M %Z"))
    } else {
        format!("Updated {}", dt_local.format("%b %d, %H:%M %Z"))
    }
}

fn format_compact_volume(vol: f64) -> String {
    let abs = vol.abs();
    if abs >= 1e12 {
        format!("{:.2}T", vol / 1e12)
    } else if abs >= 1e9 {
        format!("{:.2}B", vol / 1e9)
    } else if abs >= 1e6 {
        format!("{:.2}M", vol / 1e6)
    } else if abs >= 1e3 {
        format!("{:.1}K", vol / 1e3)
    } else {
        format!("{vol:.2}")
    }
}

fn pct_from_horizon_bars(last_price: f64, bars: &[Bar], horizon_secs: i64) -> Option<f64> {
    if !last_price.is_finite() || last_price <= 0.0 || bars.len() < 2 || horizon_secs <= 0 {
        return None;
    }
    let first_ts = bars.first()?.time.timestamp();
    let last_ts = bars.last()?.time.timestamp();
    let span = last_ts.saturating_sub(first_ts);
    if span < (horizon_secs as f64 * 0.80) as i64 {
        return None;
    }
    let target_ts = last_ts.saturating_sub(horizon_secs);
    let base_bar = bars
        .iter()
        .rev()
        .find(|b| b.time.timestamp() <= target_ts)
        .or_else(|| bars.first())?;
    let base_close = base_bar.close;
    if !base_close.is_finite() || base_close <= 0.0 {
        return None;
    }
    Some(((last_price - base_close) / base_close) * 100.0)
}

fn pct_ytd_from_bars(last_price: f64, bars: &[Bar]) -> Option<f64> {
    if !last_price.is_finite() || last_price <= 0.0 || bars.len() < 2 {
        return None;
    }
    let year = bars.last()?.time.year();
    let first_in_year = bars.iter().find(|b| b.time.year() == year)?;
    // Require the bar series to actually reach into the start of the year (<= Jan 15)
    // so a mid-year fetch is never falsely labeled YTD.
    if first_in_year.time.ordinal() > 15 {
        return None;
    }
    let base = first_in_year.close;
    if !base.is_finite() || base <= 0.0 {
        return None;
    }
    Some(((last_price - base) / base) * 100.0)
}

pub fn compute_real_performance(
    last_price: f64,
    pct_24h: Option<f64>,
    active_bars: &[Bar],
    daily_bars: &[Bar],
) -> Vec<PerformanceTile> {
    let source_bars = if daily_bars.len() >= 5 {
        daily_bars
    } else {
        active_bars
    };

    let day = 86_400_i64;
    let p_1w = pct_from_horizon_bars(last_price, source_bars, 7 * day)
        .or_else(|| pct_from_horizon_bars(last_price, active_bars, 7 * day));
    let p_1m = pct_from_horizon_bars(last_price, source_bars, 30 * day)
        .or_else(|| pct_from_horizon_bars(last_price, active_bars, 30 * day));
    let p_3m = pct_from_horizon_bars(last_price, source_bars, 90 * day);
    let p_6m = pct_from_horizon_bars(last_price, source_bars, 180 * day);
    let p_ytd = pct_ytd_from_bars(last_price, source_bars);
    let p_1y = pct_from_horizon_bars(last_price, source_bars, 365 * day);

    let multi_week_count = [p_1w, p_1m, p_3m, p_6m, p_ytd, p_1y]
        .iter()
        .filter(|v| v.is_some())
        .count();

    if multi_week_count >= 2 {
        return vec![
            PerformanceTile {
                label: "1W",
                pct: p_1w,
            },
            PerformanceTile {
                label: "1M",
                pct: p_1m,
            },
            PerformanceTile {
                label: "3M",
                pct: p_3m,
            },
            PerformanceTile {
                label: "6M",
                pct: p_6m,
            },
            PerformanceTile {
                label: "YTD",
                pct: p_ytd,
            },
            PerformanceTile {
                label: "1Y",
                pct: p_1y,
            },
        ];
    }

    let p_1d = pct_24h
        .filter(|v| v.is_finite())
        .or_else(|| pct_from_horizon_bars(last_price, active_bars, day))
        .or_else(|| pct_from_horizon_bars(last_price, daily_bars, day));
    let p_1h = pct_from_horizon_bars(last_price, active_bars, 3600);
    let p_4h = pct_from_horizon_bars(last_price, active_bars, 4 * 3600);
    let p_24h = pct_from_horizon_bars(last_price, active_bars, day).or(p_1d);
    let p_range = if active_bars.len() >= 2 && last_price.is_finite() && last_price > 0.0 {
        let base = active_bars[0].close;
        (base.is_finite() && base > 0.0).then_some(((last_price - base) / base) * 100.0)
    } else {
        None
    };

    vec![
        PerformanceTile {
            label: "1D",
            pct: p_1d,
        },
        PerformanceTile {
            label: "1H",
            pct: p_1h,
        },
        PerformanceTile {
            label: "4H",
            pct: p_4h,
        },
        PerformanceTile {
            label: "24H",
            pct: p_24h,
        },
        PerformanceTile {
            label: "1W",
            pct: p_1w,
        },
        PerformanceTile {
            label: "Range",
            pct: p_range,
        },
    ]
}

fn ema_series(values: &[f64], period: usize) -> Vec<f64> {
    if values.is_empty() || period == 0 {
        return Vec::new();
    }
    let k = 2.0 / (period as f64 + 1.0);
    let mut out = Vec::with_capacity(values.len());
    out.push(values[0]);
    for &v in &values[1..] {
        let prev = *out.last().unwrap_or(&v);
        out.push(v * k + prev * (1.0 - k));
    }
    out
}

fn sma_last(values: &[f64], period: usize) -> Option<f64> {
    if period == 0 || values.len() < period {
        return None;
    }
    let slice = &values[values.len() - period..];
    Some(slice.iter().sum::<f64>() / period as f64)
}

fn rsi_last(closes: &[f64], period: usize) -> Option<f64> {
    if closes.len() <= period || period == 0 {
        return None;
    }
    let mut gains = 0.0;
    let mut losses = 0.0;
    for i in 1..=period {
        let diff = closes[i] - closes[i - 1];
        if diff >= 0.0 {
            gains += diff;
        } else {
            losses -= diff;
        }
    }
    let mut avg_gain = gains / period as f64;
    let mut avg_loss = losses / period as f64;
    for i in (period + 1)..closes.len() {
        let diff = closes[i] - closes[i - 1];
        if diff >= 0.0 {
            avg_gain = (avg_gain * (period - 1) as f64 + diff) / period as f64;
            avg_loss = (avg_loss * (period - 1) as f64) / period as f64;
        } else {
            avg_gain = (avg_gain * (period - 1) as f64) / period as f64;
            avg_loss = (avg_loss * (period - 1) as f64 - diff) / period as f64;
        }
    }
    if avg_loss <= 1e-12 {
        return Some(100.0);
    }
    let rs = avg_gain / avg_loss;
    Some(100.0 - 100.0 / (1.0 + rs))
}

fn macd_histogram_last(closes: &[f64]) -> Option<f64> {
    if closes.len() < 35 {
        return None;
    }
    let fast = ema_series(closes, 12);
    let slow = ema_series(closes, 26);
    let macd_line: Vec<f64> = fast.iter().zip(slow.iter()).map(|(f, s)| f - s).collect();
    let signal = ema_series(&macd_line, 9);
    let last_macd = *macd_line.last()?;
    let last_sig = *signal.last()?;
    Some(last_macd - last_sig)
}

fn stoch_k_last(bars: &[Bar], period: usize) -> Option<f64> {
    if bars.len() < period || period == 0 {
        return None;
    }
    let win = &bars[bars.len() - period..];
    let hi = win.iter().map(|b| b.high).fold(f64::NEG_INFINITY, f64::max);
    let lo = win.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
    let range = hi - lo;
    if !range.is_finite() || range <= 1e-12 {
        return None;
    }
    Some(((bars.last()?.close - lo) / range) * 100.0)
}

pub fn compute_technicals_gauge(bars: &[Bar]) -> Option<TechnicalsSummary> {
    if bars.len() < 20 {
        return None;
    }
    let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let last = *closes.last()?;
    if !last.is_finite() || last <= 0.0 {
        return None;
    }

    let mut sell_votes = 0usize;
    let mut neutral_votes = 0usize;
    let mut buy_votes = 0usize;

    let mut record = |vote: i8| match vote {
        1 => buy_votes += 1,
        -1 => sell_votes += 1,
        _ => neutral_votes += 1,
    };

    for period in [10usize, 20, 50, 100, 200] {
        if closes.len() >= period {
            if let Some(ema) = ema_series(&closes, period).last().copied() {
                if ema.is_finite() && ema > 0.0 {
                    if last > ema * 1.0005 {
                        record(1);
                    } else if last < ema * 0.9995 {
                        record(-1);
                    } else {
                        record(0);
                    }
                }
            }
        }
    }
    for period in [10usize, 20, 50] {
        if let Some(sma) = sma_last(&closes, period) {
            if sma.is_finite() && sma > 0.0 {
                if last > sma * 1.0005 {
                    record(1);
                } else if last < sma * 0.9995 {
                    record(-1);
                } else {
                    record(0);
                }
            }
        }
    }

    if let Some(rsi) = rsi_last(&closes, 14) {
        if rsi < 30.0 {
            record(1);
        } else if rsi > 70.0 {
            record(-1);
        } else {
            record(0);
        }
    }

    if let Some(hist) = macd_histogram_last(&closes) {
        if hist > 0.0 {
            record(1);
        } else if hist < 0.0 {
            record(-1);
        } else {
            record(0);
        }
    }

    if closes.len() >= 11 {
        let mom = last - closes[closes.len() - 11];
        if mom > 0.0 {
            record(1);
        } else if mom < 0.0 {
            record(-1);
        } else {
            record(0);
        }
    }

    if let Some(stoch) = stoch_k_last(bars, 14) {
        if stoch < 20.0 {
            record(1);
        } else if stoch > 80.0 {
            record(-1);
        } else {
            record(0);
        }
    }

    let total = (buy_votes + neutral_votes + sell_votes).max(1) as f32;
    let score = ((buy_votes as f32 - sell_votes as f32) / total).clamp(-1.0, 1.0);
    let label = if score <= -0.50 {
        "Strong sell"
    } else if score <= -0.15 {
        "Sell"
    } else if score < 0.15 {
        "Neutral"
    } else if score < 0.50 {
        "Buy"
    } else {
        "Strong buy"
    };

    Some(TechnicalsSummary {
        score,
        label,
        sell_votes,
        neutral_votes,
        buy_votes,
        bar_count: bars.len(),
    })
}

fn asset_aliases(symbol_up: &str) -> &'static [&'static str] {
    if symbol_up.contains("XAU") {
        &["gold", "xau", "bullion"]
    } else if symbol_up.contains("XAG") {
        &["silver", "xag"]
    } else if symbol_up.contains("BTC") {
        &["bitcoin", "btc"]
    } else if symbol_up.contains("ETH") {
        &["ethereum", "ether", "eth"]
    } else if symbol_up.contains("SOL") {
        &["solana", "sol"]
    } else if symbol_up.contains("XTI") || symbol_up.contains("WTI") || symbol_up.contains("BRENT")
    {
        &["oil", "crude", "wti", "brent"]
    } else if symbol_up == "DXY" {
        &["dollar", "dxy", "greenback"]
    } else if symbol_up.contains("NAS100") || symbol_up.contains("NDX") {
        &["nasdaq", "ndx", "nas100"]
    } else if symbol_up.contains("SPX") {
        &["s&p", "spx", "sp500"]
    } else if symbol_up.contains("IHSG") || symbol_up.contains("COMPC") {
        &["ihsg", "idx", "jakarta composite"]
    } else {
        &[]
    }
}

pub fn related_news_for_watch_symbol<'a>(
    symbol: &str,
    name: &str,
    news: &'a [NewsWireItem],
) -> Option<(&'a NewsWireItem, bool)> {
    if news.is_empty() {
        return None;
    }
    let up = symbol.trim().to_ascii_uppercase();
    let (base_raw, _) = split_symbol_label(&up);
    let base = base_raw
        .trim_end_matches("USDT")
        .trim_end_matches("USDC")
        .trim_end_matches(".JK");
    let aliases = asset_aliases(&up);
    let name_word = name
        .split_whitespace()
        .next()
        .map(str::to_ascii_lowercase)
        .filter(|w| w.len() >= 4);

    if let Some(hit) = news.iter().find(|item| {
        if item.symbols.iter().any(|s| {
            let su = s.trim().to_ascii_uppercase();
            su == up || (!base.is_empty() && base.len() >= 3 && su.contains(base))
        }) {
            return true;
        }
        let hay = format!("{} {}", item.title, item.summary).to_ascii_lowercase();
        if aliases.iter().any(|a| hay.contains(a)) {
            return true;
        }
        if base.len() >= 3 && hay.contains(&base.to_ascii_lowercase()) {
            return true;
        }
        if let Some(ref w) = name_word {
            if hay.contains(w) {
                return true;
            }
        }
        false
    }) {
        return Some((hit, true));
    }
    Some((&news[0], false))
}

pub fn matching_community_ideas<'a>(
    symbol: &str,
    ideas: &'a [CommunityIdea],
) -> (Vec<&'a CommunityIdea>, bool) {
    if ideas.is_empty() {
        return (Vec::new(), false);
    }
    let up = symbol.trim().to_ascii_uppercase();
    let (base_raw, _) = split_symbol_label(&up);
    let base = base_raw
        .trim_end_matches("USDT")
        .trim_end_matches("USDC")
        .trim_end_matches(".JK");
    let matched: Vec<&CommunityIdea> = ideas
        .iter()
        .filter(|idea| {
            let isu = idea.symbol.trim().to_ascii_uppercase();
            isu == up || (!base.is_empty() && base.len() >= 3 && isu.contains(base))
        })
        .take(10)
        .collect();
    if !matched.is_empty() {
        return (matched, true);
    }
    (ideas.iter().take(10).collect(), false)
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let clean = text.trim();
    if clean.chars().count() <= max_chars {
        return clean.to_string();
    }
    let mut out: String = clean.chars().take(max_chars.saturating_sub(1)).collect();
    if let Some(pos) = out.rfind(' ') {
        if pos > max_chars / 2 {
            out.truncate(pos);
        }
    }
    out.push('…');
    out
}

fn paint_inspector_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let box_rect = Rect::from_center_size(rect.center(), vec2(13.0, 12.0));
    painter.rect_stroke(
        box_rect,
        CornerRadius::same(2),
        Stroke::new(1.3, color),
        egui::StrokeKind::Inside,
    );
    painter.line_segment(
        [
            Pos2::new(box_rect.left() + 3.0, box_rect.top() + 4.0),
            Pos2::new(box_rect.right() - 3.0, box_rect.top() + 4.0),
        ],
        Stroke::new(1.1, color),
    );
    painter.line_segment(
        [
            Pos2::new(box_rect.left() + 3.0, box_rect.top() + 7.5),
            Pos2::new(box_rect.right() - 4.5, box_rect.top() + 7.5),
        ],
        Stroke::new(1.1, color),
    );
}

fn paint_dots_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    for dx in [-4.5_f32, 0.0, 4.5] {
        painter.circle_filled(Pos2::new(c.x + dx, c.y), 1.35, color);
    }
}

fn paint_symbol_logo(ui: &mut egui::Ui, rect: Rect, symbol: &str, size: f32) {
    let uri = symbol_logo_uri(symbol);
    match ui.ctx().try_load_texture(
        &uri,
        egui::TextureOptions::LINEAR,
        egui::SizeHint::default(),
    ) {
        Ok(egui::load::TexturePoll::Ready { texture }) => {
            egui::Image::from_texture(texture)
                .fit_to_exact_size(vec2(size, size))
                .corner_radius(CornerRadius::same((size * 0.5).round() as u8))
                .paint_at(ui, rect);
        }
        _ => {
            let (bg, initials) = fallback_logo_badge(symbol);
            ui.painter().circle_filled(rect.center(), size * 0.5, bg);
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                initials,
                FontId::proportional((size * 0.34).max(7.5)),
                Color32::WHITE,
            );
        }
    }
}

fn paint_arc_segment(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    start_angle: f32,
    end_angle: f32,
    stroke: Stroke,
) {
    let steps = 16usize;
    let pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let a = start_angle + (end_angle - start_angle) * t;
            Pos2::new(center.x + a.cos() * radius, center.y - a.sin() * radius)
        })
        .collect();
    painter.add(Shape::line(pts, stroke));
}

fn paint_dashed_hline(painter: &egui::Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    let mut x = x0;
    let dash = 4.0_f32;
    let gap = 3.0_f32;
    while x < x1 {
        let seg_end = (x + dash).min(x1);
        painter.line_segment(
            [Pos2::new(x, y), Pos2::new(seg_end, y)],
            Stroke::new(1.0, color),
        );
        x += dash + gap;
    }
}

fn pill_outline_button(ui: &mut egui::Ui, theme: &OrcaTheme, label: &str) -> egui::Response {
    let btn = egui::Button::new(RichText::new(label).size(11.0).strong().color(theme.text()))
        .fill(theme.panel())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(14))
        .min_size(vec2(118.0, 26.0));
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
}

struct SeasonalSeries {
    year: i32,
    pts: Vec<(f32, f32)>,
    color: Color32,
    stroke_w: f32,
}

fn render_trend_or_seasonals_card(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    active_bars: &[Bar],
    daily_bars: &[Bar],
    spark: &[f64],
    active_tf: &str,
    actions: &mut Vec<SidebarWatchlistAction>,
) {
    let mut by_year: BTreeMap<i32, Vec<(u32, f64)>> = BTreeMap::new();
    for bar in daily_bars {
        if bar.close.is_finite() && bar.close > 0.0 {
            by_year
                .entry(bar.time.year())
                .or_default()
                .push((bar.time.ordinal(), bar.close));
        }
    }
    let multi_years: Vec<(i32, Vec<(u32, f64)>)> = by_year
        .into_iter()
        .filter(|(_, pts)| pts.len() >= 10)
        .rev()
        .take(3)
        .collect();

    let is_seasonals = multi_years.len() >= 2;
    let heading = if is_seasonals {
        "Seasonals"
    } else {
        "Price trend"
    };

    ui.label(RichText::new(heading).size(13.0).strong().color(theme.text()));

    Frame::NONE
        .fill(theme.panel())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            let w = ui.available_width().max(120.0);
            if is_seasonals {
                let (plot_rect, _) = ui.allocate_exact_size(vec2(w, 108.0), Sense::hover());
                let chart_rect = Rect::from_min_max(
                    Pos2::new(plot_rect.left() + 2.0, plot_rect.top() + 4.0),
                    Pos2::new(plot_rect.right() - 2.0, plot_rect.bottom() - 18.0),
                );
                let mut norm_series: Vec<SeasonalSeries> = Vec::new();
                let palette = [
                    theme.s1(),
                    Color32::from_rgb(0x08, 0x99, 0x81),
                    Color32::from_rgb(0xf5, 0x9e, 0x0b),
                ];
                let mut min_y = 0.0_f32;
                let mut max_y = 0.0_f32;
                for (idx, (year, pts)) in multi_years.iter().enumerate() {
                    let base = pts[0].1;
                    let mapped: Vec<(f32, f32)> = pts
                        .iter()
                        .map(|(ord, close)| {
                            let x = ((*ord as f32) - 1.0) / 365.0;
                            let y = (((*close - base) / base) * 100.0) as f32;
                            min_y = min_y.min(y);
                            max_y = max_y.max(y);
                            (x.clamp(0.0, 1.0), y)
                        })
                        .collect();
                    let stroke_w = if idx == 0 {
                        2.1
                    } else if idx == 1 {
                        1.4
                    } else {
                        1.2
                    };
                    norm_series.push(SeasonalSeries {
                        year: *year,
                        pts: mapped,
                        color: palette[idx.min(2)],
                        stroke_w,
                    });
                }
                let span_y = (max_y - min_y).max(0.5);
                let pad_y = span_y * 0.1;
                let lo = min_y - pad_y;
                let hi = max_y + pad_y;
                let to_pos = |nx: f32, val: f32| {
                    let px = chart_rect.left() + nx * chart_rect.width();
                    let py = chart_rect.bottom() - ((val - lo) / (hi - lo)) * chart_rect.height();
                    Pos2::new(px, py)
                };

                let p = ui.painter();
                for frac in [0.0_f32, 0.33, 0.67] {
                    let gx = chart_rect.left() + frac * chart_rect.width();
                    p.line_segment(
                        [Pos2::new(gx, chart_rect.top()), Pos2::new(gx, chart_rect.bottom())],
                        Stroke::new(1.0, theme.line_2()),
                    );
                }
                let zero_y = to_pos(0.0, 0.0).y;
                paint_dashed_hline(p, chart_rect.left(), chart_rect.right(), zero_y, theme.line());

                for series in norm_series.iter().rev() {
                    let screen_pts: Vec<Pos2> =
                        series.pts.iter().map(|&(nx, v)| to_pos(nx, v)).collect();
                    if screen_pts.len() >= 2 {
                        p.add(Shape::line(
                            screen_pts.clone(),
                            Stroke::new(series.stroke_w, series.color),
                        ));
                    }
                    if let Some(&last_pt) = screen_pts.last() {
                        p.circle_filled(last_pt, 3.0, series.color);
                    }
                }

                let label_y = plot_rect.bottom() - 2.0;
                p.text(
                    Pos2::new(chart_rect.left(), label_y),
                    Align2::LEFT_BOTTOM,
                    "Jan",
                    FontId::proportional(9.5),
                    theme.muted(),
                );
                p.text(
                    Pos2::new(chart_rect.left() + chart_rect.width() * 0.33, label_y),
                    Align2::CENTER_BOTTOM,
                    "May",
                    FontId::proportional(9.5),
                    theme.muted(),
                );
                p.text(
                    Pos2::new(chart_rect.left() + chart_rect.width() * 0.67, label_y),
                    Align2::CENTER_BOTTOM,
                    "Sep",
                    FontId::proportional(9.5),
                    theme.muted(),
                );

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for series in &norm_series {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let (dr, _) = ui.allocate_exact_size(vec2(7.0, 7.0), Sense::hover());
                            ui.painter().circle_filled(dr.center(), 3.2, series.color);
                            ui.label(
                                RichText::new(series.year.to_string())
                                    .size(10.0)
                                    .color(theme.muted()),
                            );
                        });
                    }
                });
            } else {
                let (vals, start_lbl, end_lbl, legend_lbl) = if active_bars.len() >= 2 {
                    let tail_start = active_bars.len().saturating_sub(120);
                    let slice = &active_bars[tail_start..];
                    let closes: Vec<f64> = slice
                        .iter()
                        .map(|b| b.close)
                        .filter(|c| c.is_finite() && *c > 0.0)
                        .collect();
                    let fmt = if slice.last().unwrap().time.timestamp()
                        - slice.first().unwrap().time.timestamp()
                        >= 3 * 86_400
                    {
                        "%b %d"
                    } else {
                        "%H:%M"
                    };
                    (
                        closes,
                        slice.first().unwrap().time.format(fmt).to_string(),
                        slice.last().unwrap().time.format(fmt).to_string(),
                        format!("Loaded {active_tf} · {} bars", slice.len()),
                    )
                } else {
                    let clean_spark: Vec<f64> = spark
                        .iter()
                        .copied()
                        .filter(|v| v.is_finite() && *v > 0.0)
                        .collect();
                    (
                        clean_spark,
                        "Start".to_string(),
                        "Now".to_string(),
                        "Intraday spark".to_string(),
                    )
                };

                if vals.len() < 2 {
                    ui.add_space(10.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("Load chart bars to view trend")
                                .size(11.0)
                                .color(theme.muted()),
                        );
                    });
                    ui.add_space(10.0);
                } else {
                    let base = vals[0];
                    let mut min_y = 0.0_f32;
                    let mut max_y = 0.0_f32;
                    let pcts: Vec<f32> = vals
                        .iter()
                        .map(|&v| {
                            let y = (((v - base) / base) * 100.0) as f32;
                            min_y = min_y.min(y);
                            max_y = max_y.max(y);
                            y
                        })
                        .collect();
                    let span_y = (max_y - min_y).max(0.05);
                    let pad = span_y * 0.12;
                    let lo = min_y - pad;
                    let hi = max_y + pad;

                    let (plot_rect, _) = ui.allocate_exact_size(vec2(w, 96.0), Sense::hover());
                    let chart_rect = Rect::from_min_max(
                        Pos2::new(plot_rect.left() + 2.0, plot_rect.top() + 4.0),
                        Pos2::new(plot_rect.right() - 2.0, plot_rect.bottom() - 18.0),
                    );
                    let p = ui.painter();
                    for frac in [0.0_f32, 0.5] {
                        let gx = chart_rect.left() + frac * chart_rect.width();
                        p.line_segment(
                            [Pos2::new(gx, chart_rect.top()), Pos2::new(gx, chart_rect.bottom())],
                            Stroke::new(1.0, theme.line_2()),
                        );
                    }
                    let zero_y = chart_rect.bottom()
                        - ((0.0 - lo) / (hi - lo)) * chart_rect.height();
                    paint_dashed_hline(p, chart_rect.left(), chart_rect.right(), zero_y, theme.line());

                    let line_col = if *pcts.last().unwrap_or(&0.0) >= 0.0 {
                        theme.up()
                    } else {
                        theme.down()
                    };
                    let denom = (pcts.len() - 1).max(1) as f32;
                    let pts: Vec<Pos2> = pcts
                        .iter()
                        .enumerate()
                        .map(|(i, &val)| {
                            let x = chart_rect.left() + (i as f32 / denom) * chart_rect.width();
                            let y = chart_rect.bottom()
                                - ((val - lo) / (hi - lo)) * chart_rect.height();
                            Pos2::new(x, y)
                        })
                        .collect();
                    p.add(Shape::line(pts.clone(), Stroke::new(1.9, line_col)));
                    if let Some(&last_pt) = pts.last() {
                        p.circle_filled(last_pt, 3.0, line_col);
                    }
                    let label_y = plot_rect.bottom() - 2.0;
                    p.text(
                        Pos2::new(chart_rect.left(), label_y),
                        Align2::LEFT_BOTTOM,
                        start_lbl,
                        FontId::proportional(9.5),
                        theme.muted(),
                    );
                    p.text(
                        Pos2::new(chart_rect.right(), label_y),
                        Align2::RIGHT_BOTTOM,
                        end_lbl,
                        FontId::proportional(9.5),
                        theme.muted(),
                    );

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let (dr, _) = ui.allocate_exact_size(vec2(7.0, 7.0), Sense::hover());
                        ui.painter().circle_filled(dr.center(), 3.2, line_col);
                        let end_pct = *pcts.last().unwrap_or(&0.0);
                        ui.label(
                            RichText::new(format!("{legend_lbl} ({end_pct:+.2}%)"))
                                .size(10.0)
                                .color(theme.muted()),
                        );
                    });
                }
            }
        });

    ui.vertical_centered(|ui| {
        if pill_outline_button(ui, theme, "Inspect symbol").clicked() {
            actions.push(SidebarWatchlistAction::OpenInspector);
        }
    });
}

fn render_technicals_gauge_card(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    summary: Option<TechnicalsSummary>,
    actions: &mut Vec<SidebarWatchlistAction>,
) {
    ui.label(
        RichText::new("Technicals")
            .size(13.0)
            .strong()
            .color(theme.text()),
    );

    Frame::NONE
        .fill(theme.panel())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            let w = ui.available_width().max(120.0);
            let (gauge_rect, _) = ui.allocate_exact_size(vec2(w, 92.0), Sense::hover());
            let center = Pos2::new(gauge_rect.center().x, gauge_rect.bottom() - 8.0);
            let radius = (w * 0.34).clamp(48.0, 68.0);
            let gap = 0.075_f32;
            let seg_span = (PI - gap * 4.0) / 5.0;

            let seg_colors = if theme.is_dark() {
                [
                    Color32::from_rgb(0xb2, 0x28, 0x33),
                    Color32::from_rgb(0xf7, 0x52, 0x5f),
                    Color32::from_rgb(0x4c, 0x52, 0x5e),
                    Color32::from_rgb(0x5b, 0x9c, 0xf6),
                    Color32::from_rgb(0x29, 0x62, 0xff),
                ]
            } else {
                [
                    Color32::from_rgb(0x99, 0x1b, 0x26),
                    Color32::from_rgb(0xf2, 0x36, 0x45),
                    Color32::from_rgb(0xb2, 0xb5, 0xbe),
                    Color32::from_rgb(0x29, 0x62, 0xff),
                    Color32::from_rgb(0x18, 0x48, 0xcc),
                ]
            };

            let p = ui.painter();
            for (idx, col) in seg_colors.iter().enumerate() {
                let start = PI - (idx as f32) * (seg_span + gap);
                let end = start - seg_span;
                paint_arc_segment(p, center, radius, start, end, Stroke::new(6.5, *col));
            }

            let score = summary.map(|s| s.score).unwrap_or(0.0);
            let angle = PI * (1.0 - (score + 1.0) * 0.5);
            let needle_len = radius - 10.0;
            let dir = vec2(angle.cos(), -angle.sin());
            let perp = vec2(-dir.y, dir.x);
            let tip = center + dir * needle_len;
            let base_l = center - dir * 4.0 + perp * 3.4;
            let base_r = center - dir * 4.0 - perp * 3.4;
            p.add(Shape::convex_polygon(
                vec![tip, base_l, base_r],
                theme.text(),
                Stroke::NONE,
            ));
            p.circle_filled(center, 4.5, theme.text());

            ui.add_space(2.0);
            let (verdict, verdict_color) = match summary {
                Some(s) if s.score <= -0.15 => (s.label, theme.down()),
                Some(s) if s.score >= 0.15 => (s.label, theme.s1()),
                Some(s) => (s.label, theme.muted()),
                None => ("Need 20+ bars", theme.muted()),
            };
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(verdict)
                        .size(15.0)
                        .strong()
                        .color(verdict_color),
                );
                if let Some(s) = summary {
                    ui.label(
                        RichText::new(format!(
                            "Sell {} · Neutral {} · Buy {} ({} bars)",
                            s.sell_votes, s.neutral_votes, s.buy_votes, s.bar_count
                        ))
                        .size(9.8)
                        .color(theme.muted()),
                    );
                } else {
                    ui.label(
                        RichText::new("Waiting for chart history")
                            .size(9.8)
                            .color(theme.muted()),
                    );
                }
                ui.add_space(6.0);
                if pill_outline_button(ui, theme, "More technicals").clicked() {
                    actions.push(SidebarWatchlistAction::OpenAiTechnicals);
                }
            });
        });
}

fn author_initials(name: &str) -> String {
    let parts: Vec<char> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter_map(|p| p.chars().next())
        .take(2)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if parts.is_empty() {
        "?".to_string()
    } else {
        parts.into_iter().collect()
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_selected_symbol_details(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    row: &WatchlistRow,
    tick: Option<&MarketTick>,
    is_fav: bool,
    community_carousel_idx: &mut usize,
    ctx: &WatchlistDetailsContext<'_>,
) -> (Vec<SidebarWatchlistAction>, bool) {
    let mut actions = Vec::new();
    let mut toggle_fav = false;

    let last_price = tick
        .map(|t| t.p)
        .filter(|p| p.is_finite() && *p > 0.0)
        .unwrap_or(row.last);
    let pct = tick
        .and_then(|t| t.chg24)
        .filter(|v| v.is_finite())
        .or_else(|| row.pct_24h.filter(|v| v.is_finite()));
    let sym_key = row.symbol.trim().to_ascii_uppercase();
    let baseline_close = ctx.daily_cache.get(&sym_key).and_then(|e| e.baseline_close);
    let abs_chg = compute_abs_change(last_price, pct, baseline_close);
    let (base, _) = format_display_symbol(&row.symbol);
    let quote_unit = infer_quote_unit(&row.symbol);

    // 1. Sticky Symbol Header (outside ScrollArea)
    Frame::NONE
        .fill(theme.panel())
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (logo_rect, _) = ui.allocate_exact_size(vec2(38.0, 38.0), Sense::hover());
                paint_symbol_logo(ui, logo_rect, &row.symbol, 38.0);

                let btn_reserve = 58.0_f32;
                let text_w = (ui.available_width() - btn_reserve).max(40.0);
                ui.allocate_ui_with_layout(
                    vec2(text_w, 38.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(
                            egui::Label::new(
                                RichText::new(base)
                                    .size(15.5)
                                    .strong()
                                    .color(theme.text()),
                            )
                            .truncate(),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(&row.name).size(11.0).color(theme.muted()),
                            )
                            .truncate(),
                        );
                    },
                );

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let (menu_rect, menu_resp) =
                        ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                    let menu_bg = if menu_resp.hovered() {
                        theme.bar()
                    } else {
                        Color32::TRANSPARENT
                    };
                    ui.painter()
                        .rect_filled(menu_rect, CornerRadius::same(6), menu_bg);
                    paint_dots_icon(ui.painter(), menu_rect, theme.text_2());
                    let menu_resp = menu_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("Symbol actions");
                    egui::Popup::menu(&menu_resp)
                        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                            ui.set_min_width(160.0);
                            if ui
                                .button("Open Inspector")
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                actions.push(SidebarWatchlistAction::OpenInspector);
                                ui.close();
                            }
                            if ui
                                .button("Set Price Alert")
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                actions.push(SidebarWatchlistAction::OpenAlertsTab);
                                ui.close();
                            }
                            if ui
                                .button("Ask AI Technicals")
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                actions.push(SidebarWatchlistAction::OpenAiTechnicals);
                                ui.close();
                            }
                            if ui
                                .button("Open News")
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                actions.push(SidebarWatchlistAction::OpenNewsTab);
                                ui.close();
                            }
                            ui.separator();
                            let fav_lbl = if is_fav {
                                "Remove Favorite"
                            } else {
                                "Add to Favorites"
                            };
                            if ui
                                .button(fav_lbl)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                toggle_fav = true;
                                ui.close();
                            }
                        });

                    let (insp_rect, insp_resp) =
                        ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                    let insp_bg = if insp_resp.hovered() {
                        theme.bar()
                    } else {
                        Color32::TRANSPARENT
                    };
                    ui.painter()
                        .rect_filled(insp_rect, CornerRadius::same(6), insp_bg);
                    paint_inspector_icon(ui.painter(), insp_rect, theme.text_2());
                    if insp_resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("Open Instrument Inspector")
                        .clicked()
                    {
                        actions.push(SidebarWatchlistAction::OpenInspector);
                    }
                });
            });
        });

    let (sep_rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width().max(1.0), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(sep_rect, CornerRadius::ZERO, theme.line_2());

    // 2. Scrollable Details Body
    egui::ScrollArea::vertical()
        .id_salt("alpha_sidebar_wl_details")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::NONE
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;

                    // Venue chip + Status pill
                    let venue_label = tick
                        .and_then(|t| t.src.as_deref())
                        .or(row.source.as_deref())
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| s.trim().to_ascii_uppercase())
                        .unwrap_or_else(|| infer_instrument_facts(&row.symbol).1.to_string());
                    let (status_lbl, status_fg, status_bg) = if row.stale {
                        ("Delayed", theme.warn(), theme.warn_bg())
                    } else if ctx.ws_connected || tick.and_then(|t| t.live) == Some(true) {
                        ("Live", theme.up(), theme.up_bg())
                    } else {
                        ("Standby", theme.muted(), theme.bar())
                    };
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        Frame::NONE
                            .fill(theme.bar())
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(8, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(venue_label)
                                        .size(10.0)
                                        .strong()
                                        .color(theme.text_2()),
                                );
                            });
                        Frame::NONE
                            .fill(status_bg)
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(8, 2))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    let (dr, _) =
                                        ui.allocate_exact_size(vec2(6.0, 6.0), Sense::hover());
                                    ui.painter().circle_filled(dr.center(), 2.8, status_fg);
                                    ui.label(
                                        RichText::new(status_lbl)
                                            .size(10.0)
                                            .strong()
                                            .color(status_fg),
                                    );
                                });
                            });
                    });

                    // Hero live quote
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(
                            RichText::new(format_price(last_price))
                                .size(22.0)
                                .strong()
                                .monospace()
                                .color(theme.text()),
                        );
                        if !quote_unit.is_empty() {
                            ui.label(
                                RichText::new(quote_unit)
                                    .size(10.5)
                                    .strong()
                                    .color(theme.muted()),
                            );
                        }
                        if abs_chg.is_some() || pct.is_some() {
                            let is_neg = pct.map(|v| v < 0.0).unwrap_or_else(|| {
                                abs_chg.map(|c| c < 0.0).unwrap_or(false)
                            });
                            let chg_col = if is_neg { theme.down() } else { theme.up() };
                            let mut parts = Vec::new();
                            if let Some(c) = abs_chg {
                                parts.push(format_abs_change(c, last_price));
                            }
                            if let Some(p) = pct {
                                parts.push(format!("{p:+.2}%"));
                            }
                            ui.label(
                                RichText::new(parts.join("  "))
                                    .size(12.0)
                                    .strong()
                                    .monospace()
                                    .color(chg_col),
                            );
                        }
                    });

                    let ts_ms = tick
                        .map(|t| t.t)
                        .filter(|&t| t > 0)
                        .or(row.received_at_ms);
                    ui.label(
                        RichText::new(format_quote_timestamp(ts_ms))
                            .size(10.5)
                            .color(theme.muted()),
                    );

                    // Related News Card
                    let news_tint = if theme.is_dark() {
                        Color32::from_rgba_unmultiplied(41, 98, 255, 26)
                    } else {
                        Color32::from_rgba_unmultiplied(41, 98, 255, 18)
                    };
                    let now_secs = Utc::now().timestamp();
                    let news_hit = related_news_for_watch_symbol(&row.symbol, &row.name, ctx.news);
                    Frame::NONE
                        .fill(news_tint)
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.set_width(ui.available_width());
                            if let Some((item, matched)) = news_hit {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    ui.label(
                                        RichText::new(if matched {
                                            "News"
                                        } else {
                                            "Market Wire"
                                        })
                                        .size(10.5)
                                        .strong()
                                        .color(theme.s1()),
                                    );
                                    if let Some(age) =
                                        format_relative_age_secs(item.published_at, now_secs)
                                    {
                                        ui.label(
                                            RichText::new(format!("· {age}"))
                                                .size(10.0)
                                                .color(theme.muted()),
                                        );
                                    }
                                });
                                let hl_resp = ui
                                    .add(
                                        egui::Label::new(
                                            RichText::new(truncate_chars(&item.title, 110))
                                                .size(11.5)
                                                .strong()
                                                .color(theme.text()),
                                        )
                                        .wrap()
                                        .sense(Sense::click()),
                                    )
                                    .on_hover_cursor(CursorIcon::PointingHand);
                                if hl_resp.clicked() {
                                    actions.push(SidebarWatchlistAction::OpenNewsArticle(
                                        item.clone(),
                                    ));
                                }
                                let more_resp = ui
                                    .add(
                                        egui::Label::new(
                                            RichText::new("More news ›")
                                                .size(10.5)
                                                .color(theme.muted()),
                                        )
                                        .sense(Sense::click()),
                                    )
                                    .on_hover_cursor(CursorIcon::PointingHand);
                                if more_resp.clicked() {
                                    actions.push(SidebarWatchlistAction::OpenNewsTab);
                                }
                            } else {
                                ui.label(
                                    RichText::new("No headlines loaded")
                                        .size(11.0)
                                        .color(theme.muted()),
                                );
                                let more_resp = ui
                                    .add(
                                        egui::Label::new(
                                            RichText::new("Open News ›")
                                                .size(10.5)
                                                .color(theme.s1()),
                                        )
                                        .sense(Sense::click()),
                                    )
                                    .on_hover_cursor(CursorIcon::PointingHand);
                                if more_resp.clicked() {
                                    actions.push(SidebarWatchlistAction::OpenNewsTab);
                                }
                            }
                        });

                    // Performance 3x2 Tiles
                    let perf_tiles = compute_real_performance(
                        last_price,
                        pct,
                        ctx.active_bars,
                        ctx.daily_bars,
                    );
                    ui.label(
                        RichText::new("Performance")
                            .size(13.0)
                            .strong()
                            .color(theme.text()),
                    );
                    let grid_w = ui.available_width().max(120.0);
                    let gap = 6.0_f32;
                    let tile_w = ((grid_w - gap * 2.0) / 3.0).max(36.0);
                    let tile_h = 44.0_f32;
                    for chunk in perf_tiles.chunks(3) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for tile in chunk {
                                let (rect, _) =
                                    ui.allocate_exact_size(vec2(tile_w, tile_h), Sense::hover());
                                let (bg, fg, val_txt) = match tile.pct {
                                    Some(v) if v >= 0.0 => {
                                        (theme.up_bg(), theme.up(), format!("{v:+.2}%"))
                                    }
                                    Some(v) => (theme.down_bg(), theme.down(), format!("{v:+.2}%")),
                                    None => (theme.bar(), theme.muted(), "—".to_string()),
                                };
                                let p = ui.painter();
                                p.rect_filled(rect, CornerRadius::same(8), bg);
                                p.text(
                                    Pos2::new(rect.center().x, rect.top() + 16.0),
                                    Align2::CENTER_CENTER,
                                    val_txt,
                                    FontId::monospace(11.0),
                                    fg,
                                );
                                p.text(
                                    Pos2::new(rect.center().x, rect.bottom() - 10.0),
                                    Align2::CENTER_CENTER,
                                    tile.label,
                                    FontId::proportional(9.5),
                                    theme.muted(),
                                );
                            }
                        });
                    }

                    // Seasonals / Price Trend Card
                    render_trend_or_seasonals_card(
                        ui,
                        theme,
                        ctx.active_bars,
                        ctx.daily_bars,
                        &row.spark,
                        ctx.active_tf,
                        &mut actions,
                    );

                    // Technicals 5-Segment Gauge
                    let tech_bars = if ctx.active_bars.len() >= 20 {
                        ctx.active_bars
                    } else {
                        ctx.daily_bars
                    };
                    let tech_summary = compute_technicals_gauge(tech_bars);
                    render_technicals_gauge_card(ui, theme, tech_summary, &mut actions);

                    // Real Key Stats
                    let mut stats: Vec<(&str, String)> = Vec::new();
                    if let Some(h) = tick
                        .and_then(|t| t.hi24)
                        .or(row.high_24h)
                        .filter(|v| v.is_finite() && *v > 0.0)
                    {
                        stats.push(("High 24h", format_price(h)));
                    }
                    if let Some(l) = tick
                        .and_then(|t| t.lo24)
                        .or(row.low_24h)
                        .filter(|v| v.is_finite() && *v > 0.0)
                    {
                        stats.push(("Low 24h", format_price(l)));
                    }
                    if let Some(b) = tick
                        .and_then(|t| t.bid)
                        .or(row.bid)
                        .filter(|v| v.is_finite() && *v > 0.0)
                    {
                        stats.push(("Bid", format_price(b)));
                    }
                    if let Some(a) = tick
                        .and_then(|t| t.ask)
                        .or(row.ask)
                        .filter(|v| v.is_finite() && *v > 0.0)
                    {
                        stats.push(("Ask", format_price(a)));
                    }
                    if let Some(v) = tick
                        .and_then(|t| t.vol24)
                        .or(row.volume_24h)
                        .filter(|v| v.is_finite() && *v > 0.0)
                    {
                        stats.push(("Volume 24h", format_compact_volume(v)));
                    }
                    if !stats.is_empty() {
                        ui.label(
                            RichText::new("Key stats")
                                .size(13.0)
                                .strong()
                                .color(theme.text()),
                        );
                        egui::Grid::new("alpha_wl_detail_stats")
                            .num_columns(2)
                            .spacing([14.0, 4.0])
                            .min_col_width(72.0)
                            .show(ui, |ui| {
                                for (k, v) in stats {
                                    ui.label(RichText::new(k).size(10.5).color(theme.muted()));
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(v)
                                                .size(10.5)
                                                .monospace()
                                                .color(theme.text_2()),
                                        );
                                    });
                                    ui.end_row();
                                }
                            });
                    }

                    // Community Ideas Carousel
                    let (ideas, ideas_matched) =
                        matching_community_ideas(&row.symbol, ctx.community_ideas);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Community")
                                .size(13.0)
                                .strong()
                                .color(theme.text()),
                        );
                        if ideas.len() > 1 {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                let next_btn = egui::Button::new(
                                    RichText::new("›").size(13.0).color(theme.text_2()),
                                )
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(6))
                                .min_size(vec2(22.0, 22.0));
                                if ui
                                    .add(next_btn)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text("Next idea")
                                    .clicked()
                                {
                                    *community_carousel_idx =
                                        (*community_carousel_idx + 1) % ideas.len();
                                }
                                let prev_btn = egui::Button::new(
                                    RichText::new("‹").size(13.0).color(theme.text_2()),
                                )
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(6))
                                .min_size(vec2(22.0, 22.0));
                                if ui
                                    .add(prev_btn)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text("Previous idea")
                                    .clicked()
                                {
                                    *community_carousel_idx = (*community_carousel_idx
                                        + ideas.len()
                                        - 1)
                                        % ideas.len();
                                }
                            });
                        }
                    });

                    if !ideas.is_empty() {
                        let idx = *community_carousel_idx % ideas.len();
                        let idea = ideas[idx];
                        let now_ms = Utc::now().timestamp_millis();
                        let author = idea
                            .author_name
                            .as_deref()
                            .filter(|n| !n.trim().is_empty())
                            .unwrap_or_else(|| {
                                if idea.author_id.len() > 10 {
                                    &idea.author_id[..10]
                                } else {
                                    &idea.author_id
                                }
                            });
                        let card_resp = Frame::NONE
                            .fill(theme.panel())
                            .stroke(Stroke::new(1.0, theme.line()))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 6.0;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let (av_rect, _) =
                                        ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                                    if let Some(tex) = ctx.community_avatars.get(&idea.author_id) {
                                        egui::Image::from_texture(tex)
                                            .fit_to_exact_size(vec2(22.0, 22.0))
                                            .corner_radius(CornerRadius::same(11))
                                            .paint_at(ui, av_rect);
                                    } else {
                                        let (bg, _) = fallback_logo_badge(author);
                                        ui.painter().circle_filled(av_rect.center(), 11.0, bg);
                                        ui.painter().text(
                                            av_rect.center(),
                                            Align2::CENTER_CENTER,
                                            author_initials(author),
                                            FontId::proportional(8.5),
                                            Color32::WHITE,
                                        );
                                    }
                                    ui.label(
                                        RichText::new(author)
                                            .size(11.0)
                                            .strong()
                                            .color(theme.text()),
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "· {}",
                                            format_relative_age_ms(idea.created_at_ms, now_ms)
                                        ))
                                        .size(10.0)
                                        .color(theme.muted()),
                                    );
                                    if !ideas_matched {
                                        Frame::NONE
                                            .fill(theme.bar())
                                            .corner_radius(CornerRadius::same(4))
                                            .inner_margin(Margin::symmetric(4, 1))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new("Latest")
                                                        .size(8.5)
                                                        .color(theme.muted()),
                                                );
                                            });
                                    }
                                });
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(truncate_chars(&idea.title, 95))
                                            .size(11.5)
                                            .color(theme.text()),
                                    )
                                    .wrap(),
                                );
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let bias_up = idea.bias.to_ascii_uppercase();
                                    let (b_fg, b_bg) = match bias_up.as_str() {
                                        "LONG" => (theme.up(), theme.up_bg()),
                                        "SHORT" => (theme.down(), theme.down_bg()),
                                        _ => (theme.muted(), theme.bar()),
                                    };
                                    Frame::NONE
                                        .fill(b_bg)
                                        .corner_radius(CornerRadius::same(4))
                                        .inner_margin(Margin::symmetric(5, 1))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(bias_up)
                                                    .size(9.0)
                                                    .strong()
                                                    .color(b_fg),
                                            );
                                        });
                                    ui.label(
                                        RichText::new(format!(
                                            "{} · {}",
                                            idea.symbol, idea.timeframe
                                        ))
                                        .size(9.5)
                                        .color(theme.muted()),
                                    );
                                });
                            })
                            .response
                            .interact(Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand);
                        if card_resp.clicked() {
                            actions.push(SidebarWatchlistAction::OpenCommunity(Some(
                                idea.id.clone(),
                            )));
                        }
                    } else {
                        Frame::NONE
                            .fill(theme.panel())
                            .stroke(Stroke::new(1.0, theme.line()))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new("No community ideas loaded yet")
                                        .size(11.0)
                                        .color(theme.muted()),
                                );
                                let open_resp = ui
                                    .add(
                                        egui::Label::new(
                                            RichText::new("Open Community ›")
                                                .size(10.5)
                                                .color(theme.s1()),
                                        )
                                        .sense(Sense::click()),
                                    )
                                    .on_hover_cursor(CursorIcon::PointingHand);
                                if open_resp.clicked() {
                                    actions.push(SidebarWatchlistAction::OpenCommunity(None));
                                }
                            });
                    }
                    ui.add_space(6.0);
                });
        });

    (actions, toggle_fav)
}
