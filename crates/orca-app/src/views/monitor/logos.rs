use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use egui::Color32;
use image::imageops::FilterType;
use image::{GenericImageView, ImageReader};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

pub const LOGO_DECODE_SIZE: u32 = 128;
pub const MAX_LOGO_CACHE: usize = 160;
pub const MAX_CONCURRENT_LOGO_FETCHES: usize = 8;
pub const SYMBOL_LOGO_URI_PREFIX: &str = "orca-logo://";
const MAX_LOCAL_LOGO_BYTES: u64 = 2 * 1024 * 1024;
const MAX_SYNC_LOCAL_PER_PASS: usize = 24;
const LOADER_MAX_CACHE: usize = 640;
const LOADER_MAX_CONCURRENT: usize = 12;

pub type LogoFetchOutcome = (String, Result<egui::ColorImage, String>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendIconSpec {
    pub url: String,
    pub hash: String,
}

pub type BackendIconRegistry = Arc<std::sync::RwLock<HashMap<String, BackendIconSpec>>>;

pub fn lookup_backend_icon(
    registry: &BackendIconRegistry,
    symbol: &str,
) -> Option<BackendIconSpec> {
    let norm = normalize_logo_key(symbol);
    let base = strip_market_suffix(&norm);
    let guard = registry.read().ok()?;
    guard.get(&norm).or_else(|| guard.get(base)).cloned()
}

fn has_exact_backend_icon(registry: &BackendIconRegistry, key: &str) -> bool {
    registry
        .read()
        .ok()
        .is_some_and(|reg| reg.contains_key(key))
}

fn safe_remote_symbol_key(symbol: &str) -> Option<String> {
    let mut out = String::with_capacity(symbol.len().min(48));
    for c in normalize_logo_key(symbol).chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
            out.push(c);
        } else {
            out.push('_');
        }
        if out.len() >= 48 {
            break;
        }
    }
    let trimmed = out.trim_matches(|c| c == '_' || c == '-');
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn is_safe_hash(hash: &str) -> bool {
    !hash.is_empty()
        && hash.len() <= 32
        && hash.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Loads a hash-versioned backend icon cached under `<app_data_dir>/symbol-icons/remote/`.
pub fn load_remote_cached_logo_bytes(
    symbol: &str,
    hash: &str,
    app_data_dir: &Path,
) -> Option<Vec<u8>> {
    let safe_sym = safe_remote_symbol_key(symbol)?;
    if !is_safe_hash(hash) {
        return None;
    }
    let path = app_data_dir
        .join("symbol-icons")
        .join("remote")
        .join(format!("{safe_sym}-{hash}.png"));
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_LOCAL_LOGO_BYTES {
        return None;
    }
    std::fs::read(&path).ok().filter(|b| !b.is_empty())
}

/// Atomically stores a hash-versioned backend icon and prunes older hashes for the same symbol.
pub fn save_remote_cached_logo_bytes(
    symbol: &str,
    hash: &str,
    app_data_dir: &Path,
    bytes: &[u8],
) {
    if bytes.is_empty() || bytes.len() as u64 > MAX_LOCAL_LOGO_BYTES {
        return;
    }
    let Some(safe_sym) = safe_remote_symbol_key(symbol) else {
        return;
    };
    if !is_safe_hash(hash) {
        return;
    }
    let dir = app_data_dir.join("symbol-icons").join("remote");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let filename = format!("{safe_sym}-{hash}.png");
    let target = dir.join(&filename);
    let tmp = dir.join(format!(".{filename}.tmp.{}", std::process::id()));
    if std::fs::write(&tmp, bytes).is_ok() {
        #[cfg(windows)]
        if target.exists() {
            let _ = std::fs::remove_file(&target);
        }
        if std::fs::rename(&tmp, &target).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return;
        }
    }
    let prefix = format!("{safe_sym}-");
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if name_str != filename && name_str.starts_with(&prefix) && name_str.ends_with(".png") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

pub fn symbol_logo_uri(symbol: &str) -> String {
    format!("{SYMBOL_LOGO_URI_PREFIX}{}", normalize_logo_key(symbol))
}

const FIAT_CURRENCIES: &[&str] = &[
    "USD", "EUR", "GBP", "JPY", "AUD", "CAD", "CHF", "NZD", "CNY", "CNH", "HKD", "SGD", "SEK",
    "NOK", "DKK", "ZAR", "TRY", "MXN", "INR", "BRL", "KRW", "PLN", "THB", "IDR", "HUF", "CZK",
    "ILS", "CLP", "PHP", "AED", "SAR", "MYR",
];

const KNOWN_CRYPTO_TICKERS: &[&str] = &[
    "BTC", "ETH", "SOL", "XRP", "DOGE", "ADA", "BNB", "AVAX", "DOT", "LINK", "NEAR", "SUI", "APT",
    "PEPE", "TAO", "ARB", "MATIC", "SHIB", "TRX", "UNI", "LTC",
];

pub fn normalize_logo_key(symbol: &str) -> String {
    symbol.trim().to_ascii_uppercase()
}

fn canonical_loader_key(raw: &str) -> String {
    let norm = normalize_logo_key(raw);
    strip_market_suffix(&norm).to_string()
}

fn strip_market_suffix(sym: &str) -> &str {
    for suffix in ["_PERP", ".PERP", "_SPOT", ".SPOT"] {
        if let Some(base) = sym.strip_suffix(suffix) {
            if !base.is_empty() {
                return base;
            }
        }
    }
    sym
}

fn alias_target(sym: &str) -> Option<&'static str> {
    match sym {
        "FH_SPX500" | "SPX500" => Some("US500"),
        "FH_NAS100" | "NAS100" | "NDX" => Some("USTEC"),
        "FH_US30" => Some("US30"),
        "FH_US2000" | "US2000" => Some("RUT"),
        "FH_UK100" => Some("UK100"),
        "FH_DE30" => Some("DE30"),
        "FH_FR40" => Some("FR40"),
        "FH_EU50" | "EU50" => Some("STOXX50"),
        "FH_HK33" | "HK33" => Some("HK50"),
        "XBRUSD" => Some("BRENT"),
        "XTIUSD" => Some("WTI"),
        "NAT.GAS" | "NATGAS" => Some("XNGUSD"),
        "COPPER" => Some("XCUUSD"),
        _ => None,
    }
}

fn is_forex_pair(sym: &str) -> bool {
    sym.len() == 6 && FIAT_CURRENCIES.contains(&&sym[..3]) && FIAT_CURRENCIES.contains(&&sym[3..6])
}

/// Resolves `(coin_lower, clean_sym_upper)` for local/CDN logo lookup.
pub fn resolve_logo_tokens(symbol: &str) -> (String, String) {
    let mut s = normalize_logo_key(symbol);
    if s.is_empty() {
        return (String::new(), String::new());
    }
    if let Some((_, right)) = s.rsplit_once(':') {
        if !right.is_empty() {
            s = right.to_string();
        }
    }
    if let Some(alias) = alias_target(&s) {
        return (alias.to_ascii_lowercase(), alias.to_string());
    }
    if let Some(stripped_fh) = s.strip_prefix("FH_") {
        if !stripped_fh.is_empty() {
            s = stripped_fh.to_string();
        }
    }
    if let Some(alias) = alias_target(&s) {
        return (alias.to_ascii_lowercase(), alias.to_string());
    }

    let s = strip_market_suffix(&s).to_string();
    if is_forex_pair(&s) {
        return (s.to_ascii_lowercase(), s);
    }

    if s.starts_with("XAU") {
        return ("xau".to_string(), "XAU".to_string());
    }
    if s.starts_with("XAG") {
        return ("xag".to_string(), "XAG".to_string());
    }
    if s.starts_with("XBR") {
        return ("brent".to_string(), "BRENT".to_string());
    }
    if s.starts_with("XTI") {
        return ("wti".to_string(), "WTI".to_string());
    }

    for suffix in ["USDT", "USDC", "BUSD"] {
        if s.len() > suffix.len() {
            if let Some(base) = s.strip_suffix(suffix) {
                if base.len() >= 2 {
                    return (base.to_ascii_lowercase(), base.to_string());
                }
            }
        }
    }

    (s.to_ascii_lowercase(), s)
}

/// Returns ordered, deduplicated PNG filename stems (without `.png`) to probe locally.
pub fn local_logo_stems(symbol: &str) -> Vec<String> {
    let norm = normalize_logo_key(symbol);
    if norm.is_empty() {
        return Vec::new();
    }
    let mut stems = Vec::new();
    let mut push_unique = |candidate: &str| {
        let clean = candidate.trim();
        if !clean.is_empty() && !stems.iter().any(|s: &String| s == clean) {
            stems.push(clean.to_string());
        }
    };

    push_unique(&norm);
    if let Some(alias) = alias_target(&norm) {
        push_unique(alias);
    }
    let no_suffix = strip_market_suffix(&norm);
    push_unique(no_suffix);
    if let Some(alias) = alias_target(no_suffix) {
        push_unique(alias);
    }
    let (_, clean_sym) = resolve_logo_tokens(&norm);
    push_unique(&clean_sym);
    if !clean_sym.is_empty() && clean_sym.len() <= 6 {
        push_unique(&format!("{clean_sym}USDT"));
        push_unique(&format!("{clean_sym}USD"));
    }
    stems
}

fn candidate_icon_dirs(app_data_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            dirs.push(exe_dir.join("symbol-icons"));
            dirs.push(exe_dir.join("resources").join("symbol-icons"));
        }
    }
    if let Some(data_dir) = app_data_dir {
        dirs.push(data_dir.join("symbol-icons"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(
            cwd.join("crates")
                .join("orca-app")
                .join("assets")
                .join("symbol-icons"),
        );
    }
    dirs.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/symbol-icons"));
    dirs
}

/// Reads pre-bundled or cached PNG bytes for `symbol` from local disk directories.
pub fn load_local_logo_bytes(symbol: &str, app_data_dir: Option<&Path>) -> Option<Vec<u8>> {
    let stems = local_logo_stems(symbol);
    if stems.is_empty() {
        return None;
    }
    for dir in candidate_icon_dirs(app_data_dir) {
        if !dir.is_dir() {
            continue;
        }
        for stem in &stems {
            let candidate = dir.join(format!("{stem}.png"));
            let Ok(meta) = std::fs::metadata(&candidate) else {
                continue;
            };
            if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_LOCAL_LOGO_BYTES {
                continue;
            }
            if let Ok(bytes) = std::fs::read(&candidate) {
                if !bytes.is_empty() {
                    return Some(bytes);
                }
            }
        }
    }
    None
}

fn is_safe_logo_filename(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Persists downloaded PNG bytes into `<app_data_dir>/symbol-icons/<SYMBOL>.png` for instant reuse.
pub fn save_cached_logo_bytes(symbol: &str, app_data_dir: &Path, bytes: &[u8]) {
    if bytes.is_empty() || bytes.len() as u64 > MAX_LOCAL_LOGO_BYTES {
        return;
    }
    let key = normalize_logo_key(symbol);
    if !is_safe_logo_filename(&key) {
        return;
    }
    let dir = app_data_dir.join("symbol-icons");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let target = dir.join(format!("{key}.png"));
    let tmp = dir.join(format!(".{key}.png.tmp.{}", std::process::id()));
    if std::fs::write(&tmp, bytes).is_ok() {
        #[cfg(windows)]
        if target.exists() {
            let _ = std::fs::remove_file(&target);
        }
        if std::fs::rename(&tmp, &target).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

fn is_likely_crypto(raw_upper: &str, clean_sym: &str) -> bool {
    raw_upper.ends_with("USDT")
        || raw_upper.ends_with("USDC")
        || raw_upper.ends_with("BUSD")
        || raw_upper.ends_with("PERP")
        || raw_upper.ends_with("_SPOT")
        || KNOWN_CRYPTO_TICKERS.contains(&clean_sym)
}

fn cdn_alias_fallbacks(clean_sym: &str) -> &'static [&'static str] {
    match clean_sym {
        "SPX" | "SPX500" | "US500" => &["SPY"],
        "NDX" | "NAS100" | "USTEC" => &["QQQ"],
        "DJI" | "US30" => &["DIA"],
        "WTI" | "BRENT" => &["OIL"],
        _ => &[],
    }
}

/// Returns ordered PNG CDN URLs matching `SymbolLogo.tsx` fallback tiers.
pub fn cdn_logo_candidates(symbol: &str) -> Vec<String> {
    let norm = normalize_logo_key(symbol);
    let (coin, clean_sym) = resolve_logo_tokens(&norm);
    if coin.is_empty() || clean_sym.is_empty() || !is_safe_logo_filename(&clean_sym) {
        return Vec::new();
    }

    let mut urls = Vec::new();
    let mut push_unique = |u: String| {
        if !urls.contains(&u) {
            urls.push(u);
        }
    };

    if clean_sym == "XAU" {
        push_unique("https://cdn.jsdelivr.net/gh/nvstly/icons@main/forex_icons/XAU.png".into());
        push_unique("https://cdn.jsdelivr.net/gh/nvstly/icons@main/ticker_icons/GOLD.png".into());
    } else if clean_sym == "XAG" {
        push_unique("https://cdn.jsdelivr.net/gh/nvstly/icons@main/forex_icons/XAG.png".into());
        push_unique("https://cdn.jsdelivr.net/gh/nvstly/icons@main/ticker_icons/SILVER.png".into());
    } else if is_likely_crypto(&norm, &clean_sym) {
        push_unique(format!(
            "https://cdn.jsdelivr.net/gh/nvstly/icons@main/crypto_icons/{clean_sym}.png"
        ));
        push_unique(format!(
            "https://cdn.jsdelivr.net/gh/spothq/cryptocurrency-icons@master/128/color/{coin}.png"
        ));
        push_unique(format!(
            "https://cdn.jsdelivr.net/gh/nvstly/icons@main/ticker_icons/{clean_sym}.png"
        ));
    } else {
        push_unique(format!(
            "https://cdn.jsdelivr.net/gh/nvstly/icons@main/ticker_icons/{clean_sym}.png"
        ));
        push_unique(format!(
            "https://cdn.jsdelivr.net/gh/ahmeterenodaci/Nasdaq-Stock-Exchange-including-Symbols-and-Logos@main/logos/{clean_sym}.png"
        ));
    }

    for alias in cdn_alias_fallbacks(&clean_sym) {
        push_unique(format!(
            "https://cdn.jsdelivr.net/gh/nvstly/icons@main/ticker_icons/{alias}.png"
        ));
        push_unique(format!(
            "https://cdn.jsdelivr.net/gh/nvstly/icons@main/forex_icons/{alias}.png"
        ));
    }

    urls
}

fn mids_opaque(img: &image::RgbaImage) -> bool {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return false;
    }
    let y_top = 2.min(h.saturating_sub(1));
    let y_bot = h.saturating_sub(3);
    let x_left = 2.min(w.saturating_sub(1));
    let x_right = w.saturating_sub(3);
    img.get_pixel(w / 2, y_top)[3] >= 180
        && img.get_pixel(w / 2, y_bot)[3] >= 180
        && img.get_pixel(x_left, h / 2)[3] >= 180
        && img.get_pixel(x_right, h / 2)[3] >= 180
}

fn sample_ring_metrics(img: &image::RgbaImage, radius_factor: f32) -> (f32, [u8; 3]) {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return (0.0, [255, 255, 255]);
    }
    let cx = (w as f32 - 1.0) * 0.5;
    let cy = (h as f32 - 1.0) * 0.5;
    let rad = (w.min(h) as f32 * 0.5) * radius_factor;
    let mut opaque = 0_usize;
    let mut r_sum = 0_u64;
    let mut g_sum = 0_u64;
    let mut b_sum = 0_u64;
    const SAMPLES: usize = 72;
    for step in 0..SAMPLES {
        let angle = (step as f32) * (std::f32::consts::TAU / SAMPLES as f32);
        let sx = (cx + angle.cos() * rad).round().clamp(0.0, (w - 1) as f32) as u32;
        let sy = (cy + angle.sin() * rad).round().clamp(0.0, (h - 1) as f32) as u32;
        let px = img.get_pixel(sx, sy);
        if px[3] >= 180 {
            opaque += 1;
            r_sum += u64::from(px[0]);
            g_sum += u64::from(px[1]);
            b_sum += u64::from(px[2]);
        }
    }
    let ratio = opaque as f32 / SAMPLES as f32;
    let avg = if opaque > 0 {
        [
            (r_sum / opaque as u64) as u8,
            (g_sum / opaque as u64) as u8,
            (b_sum / opaque as u64) as u8,
        ]
    } else {
        [255, 255, 255]
    };
    (ratio, avg)
}

fn classify_and_trim_logo(
    decoded: &image::DynamicImage,
) -> Result<(image::DynamicImage, bool, [u8; 3], [u8; 3]), String> {
    let orig = decoded.to_rgba8();
    let (w, h) = orig.dimensions();
    if w == 0 || h == 0 {
        return Err("Decoded logo has zero dimensions".to_string());
    }

    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0_u32;
    let mut max_y = 0_u32;
    let mut orig_opaque = 0_usize;
    for y in 0..h {
        for x in 0..w {
            let a = orig.get_pixel(x, y)[3];
            if a >= 16 {
                if x < min_x {
                    min_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if x > max_x {
                    max_x = x;
                }
                if y > max_y {
                    max_y = y;
                }
            }
            if a >= 128 {
                orig_opaque += 1;
            }
        }
    }
    if min_x > max_x || min_y > max_y {
        return Err("Decoded logo is fully transparent".to_string());
    }

    let bw = max_x - min_x + 1;
    let bh = max_y - min_y + 1;
    let trimmed = decoded.crop_imm(min_x, min_y, bw, bh);
    let trimmed_rgba = trimmed.to_rgba8();

    let mut trimmed_opaque = 0_usize;
    let mut opaque_weight = 0.0_f32;
    let mut weighted_lum = 0.0_f32;
    for px in trimmed_rgba.pixels() {
        if px[3] >= 128 {
            trimmed_opaque += 1;
        }
        if px[3] >= 38 {
            let a = px[3] as f32 / 255.0;
            let lum = 0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32;
            opaque_weight += a;
            weighted_lum += lum * a;
        }
    }

    let orig_opaque_ratio = orig_opaque as f32 / (w as f32 * h as f32).max(1.0);
    let trimmed_opaque_ratio = trimmed_opaque as f32 / (bw as f32 * bh as f32).max(1.0);
    let aspect_min_over_max = (bw.min(bh) as f32) / (bw.max(bh).max(1) as f32);
    let orig_mids = mids_opaque(&orig);
    let trimmed_mids = mids_opaque(&trimmed_rgba);
    let (ring90_ratio, _) = sample_ring_metrics(&trimmed_rgba, 0.90);
    let (_, edge_rgb) = sample_ring_metrics(&trimmed_rgba, 0.88);

    // Case 1: Full opaque square icon (TradingView standard: NVDA, AAPL, MSFT, IHSG, BTC).
    let case_opaque_square = orig_opaque_ratio >= 0.96 && orig_mids;
    // Case 2: Full-bleed rectangular flag centered inside transparent bars (e.g. DE30).
    let case_rect_flag = (bw >= w.saturating_sub(2) || bh >= h.saturating_sub(2))
        && aspect_min_over_max <= 0.85
        && trimmed_opaque_ratio >= 0.96
        && trimmed_mids;
    // Case 3: Pre-masked circular badge touching canvas edges (e.g. bundled BBCA.png).
    let case_masked_circle = (bw as f32) >= (w as f32) * 0.90
        && (bh as f32) >= (h as f32) * 0.90
        && aspect_min_over_max >= 0.92
        && trimmed_opaque_ratio >= 0.72
        && ring90_ratio >= 0.92
        && trimmed_mids;
    let is_full_bleed = case_opaque_square || case_rect_flag || case_masked_circle;

    let backdrop_rgb = if opaque_weight > 0.0 && (weighted_lum / opaque_weight) > 205.0 {
        [24_u8, 28_u8, 36_u8]
    } else {
        [255_u8, 255_u8, 255_u8]
    };

    Ok((trimmed, is_full_bleed, edge_rgb, backdrop_rgb))
}

/// Decodes logo bytes onto a TradingView-style circular icon with crisp 1px AA masking.
/// Full-bleed squares, rectangular flags, and pre-masked circles fill edge-to-edge with zero
/// white slivers; transparent brand marks are auto-trimmed to a uniform 64% safe-zone.
pub fn decode_circular_logo(bytes: &[u8], size: u32) -> Result<egui::ColorImage, String> {
    if bytes.is_empty() || size == 0 {
        return Err("Empty logo payload or zero size".to_string());
    }
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("Failed inspecting logo format: {e}"))?;
    let decoded = reader
        .decode()
        .map_err(|e| format!("Failed decoding logo image: {e}"))?;

    let (trimmed, is_full_bleed, edge_rgb, backdrop_rgb) = classify_and_trim_logo(&decoded)?;

    let s = size as usize;
    let mut out = vec![0_u8; s * s * 4];

    if is_full_bleed {
        let [bg_r, bg_g, bg_b] = edge_rgb;
        let overscan = size.saturating_add(2);
        let filled = trimmed
            .resize_to_fill(overscan, overscan, FilterType::Lanczos3)
            .crop_imm(1, 1, size, size)
            .to_rgba8();
        for y in 0..size {
            for x in 0..size {
                let px = filled.get_pixel(x, y);
                let a = px[3] as f32 / 255.0;
                let inv = 1.0 - a;
                let idx = (y as usize * s + x as usize) * 4;
                out[idx] = (px[0] as f32 * a + bg_r as f32 * inv).round().clamp(0.0, 255.0) as u8;
                out[idx + 1] =
                    (px[1] as f32 * a + bg_g as f32 * inv).round().clamp(0.0, 255.0) as u8;
                out[idx + 2] =
                    (px[2] as f32 * a + bg_b as f32 * inv).round().clamp(0.0, 255.0) as u8;
                out[idx + 3] = 255;
            }
        }
    } else {
        let [bg_r, bg_g, bg_b] = backdrop_rgb;
        for pixel in out.chunks_exact_mut(4) {
            pixel[0] = bg_r;
            pixel[1] = bg_g;
            pixel[2] = bg_b;
            pixel[3] = 255;
        }
        let inner = ((size as f32) * 0.64).round().max(1.0) as u32;
        let resized = trimmed.resize(inner, inner, FilterType::Lanczos3);
        let (rw, rh) = resized.dimensions();
        let src_rgba = resized.to_rgba8();
        let ox = (size.saturating_sub(rw)) / 2;
        let oy = (size.saturating_sub(rh)) / 2;

        for y in 0..rh {
            for x in 0..rw {
                let px = src_rgba.get_pixel(x, y);
                let a = px[3] as f32 / 255.0;
                let inv = 1.0 - a;
                let dx = (ox + x) as usize;
                let dy = (oy + y) as usize;
                let idx = (dy * s + dx) * 4;
                out[idx] = (px[0] as f32 * a + bg_r as f32 * inv).round().clamp(0.0, 255.0) as u8;
                out[idx + 1] =
                    (px[1] as f32 * a + bg_g as f32 * inv).round().clamp(0.0, 255.0) as u8;
                out[idx + 2] =
                    (px[2] as f32 * a + bg_b as f32 * inv).round().clamp(0.0, 255.0) as u8;
                out[idx + 3] = 255;
            }
        }
    }

    let center = (size as f32 - 1.0) * 0.5;
    let radius = (size as f32 * 0.5) - 0.5;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let coverage = if dist <= radius - 0.5 {
                1.0
            } else if dist >= radius + 0.5 {
                0.0
            } else {
                (radius + 0.5 - dist).clamp(0.0, 1.0)
            };
            let idx = (y as usize * s + x as usize) * 4;
            out[idx + 3] = (coverage * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    Ok(egui::ColorImage::from_rgba_unmultiplied([s, s], &out))
}

/// Deterministic category color and 1-2 char initials matching `SymbolLogo.tsx:405-451`.
pub fn fallback_logo_badge(symbol: &str) -> (Color32, String) {
    let s = normalize_logo_key(symbol);
    let (_, clean_sym) = resolve_logo_tokens(&s);
    let initials: String = if clean_sym.is_empty() {
        "?".to_string()
    } else {
        clean_sym.chars().take(2).collect()
    };

    let bg = if is_likely_crypto(&s, &clean_sym) {
        Color32::from_rgb(0xf7, 0x93, 0x1a)
    } else if s.starts_with("XAU")
        || s.starts_with("XAG")
        || s.contains("GOLD")
        || s.contains("SILVER")
    {
        Color32::from_rgb(0xd9, 0x77, 0x06)
    } else if s.contains("OIL")
        || s.contains("GAS")
        || matches!(s.as_str(), "WTI" | "BRENT" | "COPPER" | "XBRUSD" | "XTIUSD")
    {
        Color32::from_rgb(0xea, 0x58, 0x0c)
    } else if matches!(
        s.as_str(),
        "SPX"
            | "NDX"
            | "DJI"
            | "DAX"
            | "DXY"
            | "VIX"
            | "RUT"
            | "SSEC"
            | "N225"
            | "HSI"
            | "DE30"
            | "FTSE"
            | "KOSPI"
            | "IHSG"
    ) || s.starts_with("FH_")
        || s.contains("500")
        || s.contains("100")
        || s.contains("2000")
    {
        Color32::from_rgb(0x63, 0x66, 0xf1)
    } else if is_forex_pair(&s) {
        Color32::from_rgb(0x29, 0x62, 0xff)
    } else {
        const HUES: [Color32; 8] = [
            Color32::from_rgb(0x08, 0x99, 0x81),
            Color32::from_rgb(0x29, 0x62, 0xff),
            Color32::from_rgb(0x7c, 0x3a, 0xed),
            Color32::from_rgb(0x02, 0x84, 0xc7),
            Color32::from_rgb(0x05, 0x96, 0x69),
            Color32::from_rgb(0xd9, 0x77, 0x06),
            Color32::from_rgb(0xec, 0x48, 0x99),
            Color32::from_rgb(0xf2, 0x36, 0x45),
        ];
        let mut hash = 0_i32;
        for byte in s.bytes() {
            hash = hash
                .wrapping_shl(5)
                .wrapping_sub(hash)
                .wrapping_add(byte as i32);
        }
        let idx = hash.unsigned_abs() as usize % HUES.len();
        HUES[idx]
    };

    (bg, initials)
}

enum LogoEntry {
    InFlight,
    Ready(egui::TextureHandle),
    Failed,
}

struct LogoSlot {
    entry: LogoEntry,
    last_used: u64,
}

pub struct SymbolLogoCache {
    entries: HashMap<String, LogoSlot>,
    seq: u64,
    max_entries: usize,
    max_concurrent: usize,
    tx: UnboundedSender<LogoFetchOutcome>,
    rx: UnboundedReceiver<LogoFetchOutcome>,
}

impl Default for SymbolLogoCache {
    fn default() -> Self {
        Self::new()
    }
}

impl SymbolLogoCache {
    pub fn new() -> Self {
        Self::with_limits(MAX_LOGO_CACHE, MAX_CONCURRENT_LOGO_FETCHES)
    }

    pub fn with_limits(max_entries: usize, max_concurrent: usize) -> Self {
        let (tx, rx) = unbounded_channel();
        Self {
            entries: HashMap::new(),
            seq: 0,
            max_entries: max_entries.max(1),
            max_concurrent: max_concurrent.max(1),
            tx,
            rx,
        }
    }

    pub fn sender(&self) -> UnboundedSender<LogoFetchOutcome> {
        self.tx.clone()
    }

    pub fn invalidate(&mut self, symbol: &str) {
        let key = normalize_logo_key(symbol);
        let base = strip_market_suffix(&key).to_string();
        self.entries.remove(&key);
        self.entries.remove(&base);
    }

    fn bump_seq(&mut self) -> u64 {
        self.seq = self.seq.saturating_add(1);
        self.seq
    }

    fn in_flight_count(&self) -> usize {
        self.entries
            .values()
            .filter(|slot| matches!(slot.entry, LogoEntry::InFlight))
            .count()
    }

    fn evict_if_needed(&mut self) {
        while self.entries.len() > self.max_entries {
            let Some(oldest_key) = self
                .entries
                .iter()
                .filter(|(_, slot)| !matches!(slot.entry, LogoEntry::InFlight))
                .min_by_key(|(_, slot)| slot.last_used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.entries.remove(&oldest_key);
        }
    }

    pub fn texture_for(&mut self, symbol: &str) -> Option<&egui::TextureHandle> {
        let key = normalize_logo_key(symbol);
        let next_seq = self.seq.saturating_add(1);
        let slot = self.entries.get_mut(&key)?;
        match &slot.entry {
            LogoEntry::Ready(_) => {
                self.seq = next_seq;
                slot.last_used = next_seq;
                if let LogoEntry::Ready(handle) = &slot.entry {
                    Some(handle)
                } else {
                    None
                }
            }
            LogoEntry::InFlight | LogoEntry::Failed => None,
        }
    }

    pub fn request_missing<'a>(
        &mut self,
        symbols: impl IntoIterator<Item = &'a str>,
    ) -> Vec<String> {
        let mut to_fetch = Vec::new();
        let mut seen = HashSet::new();
        let mut in_flight = self.in_flight_count();
        for raw in symbols {
            if in_flight >= self.max_concurrent {
                break;
            }
            let key = normalize_logo_key(raw);
            if key.is_empty() || !seen.insert(key.clone()) || self.entries.contains_key(&key) {
                continue;
            }
            let seq = self.bump_seq();
            self.entries.insert(
                key.clone(),
                LogoSlot {
                    entry: LogoEntry::InFlight,
                    last_used: seq,
                },
            );
            to_fetch.push(key);
            in_flight += 1;
            self.evict_if_needed();
        }
        to_fetch
    }

    pub fn poll_uploads(&mut self, ctx: &egui::Context) {
        while let Ok((raw_key, outcome)) = self.rx.try_recv() {
            let key = normalize_logo_key(&raw_key);
            if key.is_empty() {
                continue;
            }
            let seq = self.bump_seq();
            let entry = match outcome {
                Ok(color_image) => {
                    let tex = ctx.load_texture(
                        format!("symbol-logo:{key}"),
                        color_image,
                        egui::TextureOptions::LINEAR,
                    );
                    LogoEntry::Ready(tex)
                }
                Err(_) => LogoEntry::Failed,
            };
            self.entries.insert(
                key,
                LogoSlot {
                    entry,
                    last_used: seq,
                },
            );
            self.evict_if_needed();
        }
    }

    #[cfg(test)]
    pub(crate) fn is_in_flight(&self, symbol: &str) -> bool {
        matches!(
            self.entries
                .get(&normalize_logo_key(symbol))
                .map(|s| &s.entry),
            Some(LogoEntry::InFlight)
        )
    }

    #[cfg(test)]
    pub(crate) fn is_failed(&self, symbol: &str) -> bool {
        matches!(
            self.entries
                .get(&normalize_logo_key(symbol))
                .map(|s| &s.entry),
            Some(LogoEntry::Failed)
        )
    }
}

enum LoaderEntry {
    Pending,
    Ready(egui::TextureHandle),
    Failed,
}

struct LoaderSlot {
    entry: LoaderEntry,
    last_used: u64,
}

struct LoaderCache {
    entries: HashMap<String, LoaderSlot>,
    seq: u64,
    sync_local_this_pass: usize,
    max_entries: usize,
    max_concurrent: usize,
}

impl LoaderCache {
    fn new(max_entries: usize, max_concurrent: usize) -> Self {
        Self {
            entries: HashMap::new(),
            seq: 0,
            sync_local_this_pass: 0,
            max_entries: max_entries.max(1),
            max_concurrent: max_concurrent.max(1),
        }
    }

    fn bump_seq(&mut self) -> u64 {
        self.seq = self.seq.saturating_add(1);
        self.seq
    }

    fn in_flight_count(&self) -> usize {
        self.entries
            .values()
            .filter(|slot| matches!(slot.entry, LoaderEntry::Pending))
            .count()
    }

    fn evict_if_needed(&mut self) {
        while self.entries.len() > self.max_entries {
            let Some(oldest_key) = self
                .entries
                .iter()
                .filter(|(_, slot)| !matches!(slot.entry, LoaderEntry::Pending))
                .min_by_key(|(_, slot)| slot.last_used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.entries.remove(&oldest_key);
        }
    }

    fn insert_entry(&mut self, key: String, entry: LoaderEntry) {
        let seq = self.bump_seq();
        self.entries.insert(
            key,
            LoaderSlot {
                entry,
                last_used: seq,
            },
        );
        self.evict_if_needed();
    }
}

/// `egui` texture loader serving `orca-logo://<SYMBOL>` URIs for `SymbolSearchDialog`.
/// Decodes bundled local PNGs immediately (up to a small per-pass budget) and falls back
/// to background CDN fetches cached into `<app_data_dir>/symbol-icons/`.
pub struct OrcaSymbolLogoLoader {
    cache: Arc<Mutex<LoaderCache>>,
    app_data_dir: PathBuf,
    core: Option<Arc<orca_core::CoreServices>>,
    repaint: Option<orca_core::RepaintHook>,
    offline_preview: Arc<AtomicBool>,
    backend_icons: BackendIconRegistry,
}

impl OrcaSymbolLogoLoader {
    pub const LOADER_ID: &str = concat!(module_path!(), "::OrcaSymbolLogoLoader");

    pub fn new(
        app_data_dir: PathBuf,
        core: Option<Arc<orca_core::CoreServices>>,
        repaint: Option<orca_core::RepaintHook>,
        offline_preview: Arc<AtomicBool>,
        backend_icons: BackendIconRegistry,
    ) -> Self {
        Self {
            cache: Arc::new(Mutex::new(LoaderCache::new(
                LOADER_MAX_CACHE,
                LOADER_MAX_CONCURRENT,
            ))),
            app_data_dir,
            core,
            repaint,
            offline_preview,
            backend_icons,
        }
    }

    /// Replaces the backend icon registry and evicts any changed, added, or removed entries
    /// from the texture cache so `egui` reloads updated icons immediately.
    pub fn sync_backend_icons(&self, next: HashMap<String, BackendIconSpec>) -> Vec<String> {
        let normalized: HashMap<String, BackendIconSpec> = next
            .into_iter()
            .filter_map(|(sym, spec)| {
                let key = normalize_logo_key(&sym);
                (!key.is_empty() && !spec.url.is_empty() && is_safe_hash(&spec.hash))
                    .then_some((key, spec))
            })
            .collect();

        let mut changed = Vec::new();
        if let Ok(mut reg) = self.backend_icons.write() {
            for (k, v) in &normalized {
                if reg.get(k) != Some(v) {
                    changed.push(k.clone());
                }
            }
            for k in reg.keys() {
                if !normalized.contains_key(k) {
                    changed.push(k.clone());
                }
            }
            *reg = normalized;
        }

        if !changed.is_empty() {
            if let Ok(mut cache) = self.cache.lock() {
                let changed_canon: HashSet<String> =
                    changed.iter().map(|sym| canonical_loader_key(sym)).collect();
                cache
                    .entries
                    .retain(|existing, _| !changed_canon.contains(&canonical_loader_key(existing)));
            }
        }
        changed
    }

    fn spawn_async_fetch(
        &self,
        ctx: &egui::Context,
        key: String,
        texture_options: egui::TextureOptions,
    ) -> egui::load::TextureLoadResult {
        let Some(core) = self.core.as_ref() else {
            if let Ok(mut cache) = self.cache.lock() {
                cache.insert_entry(key, LoaderEntry::Failed);
            }
            return Err(egui::load::LoadError::Loading("logo unavailable".into()));
        };

        let offline = self.offline_preview.load(Ordering::Relaxed);
        let should_queue = {
            let Ok(mut cache) = self.cache.lock() else {
                return Err(egui::load::LoadError::Loading(
                    "logo cache unavailable".into(),
                ));
            };
            if let Some(slot) = cache.entries.get_mut(&key) {
                return match &slot.entry {
                    LoaderEntry::Ready(tex) => {
                        let texture = egui::load::SizedTexture::new(tex.id(), tex.size_vec2());
                        let seq = cache.bump_seq();
                        if let Some(slot) = cache.entries.get_mut(&key) {
                            slot.last_used = seq;
                        }
                        Ok(egui::load::TexturePoll::Ready { texture })
                    }
                    LoaderEntry::Pending => Ok(egui::load::TexturePoll::Pending {
                        size: Some(egui::vec2(36.0, 36.0)),
                    }),
                    LoaderEntry::Failed => {
                        Err(egui::load::LoadError::Loading("logo unavailable".into()))
                    }
                };
            }
            if cache.in_flight_count() >= cache.max_concurrent {
                false
            } else {
                cache.insert_entry(key.clone(), LoaderEntry::Pending);
                true
            }
        };

        if !should_queue {
            return Ok(egui::load::TexturePoll::Pending {
                size: Some(egui::vec2(36.0, 36.0)),
            });
        }

        let cache = Arc::clone(&self.cache);
        let app_data_dir = self.app_data_dir.clone();
        let backend_icons = Arc::clone(&self.backend_icons);
        let cancel = core.cancel_flag();
        let repaint = self.repaint.clone();
        let egui_ctx = ctx.clone();
        let key_task = key.clone();

        core.spawn(async move {
            if cancel.load(Ordering::SeqCst) {
                if let Ok(mut guard) = cache.lock() {
                    guard.entries.remove(&key_task);
                }
                return;
            }

            let backend_spec = lookup_backend_icon(&backend_icons, &key_task);
            let mut decoded: Option<egui::ColorImage> = None;

            if let Some(spec) = backend_spec {
                let sym_cache = key_task.clone();
                let hash_cache = spec.hash.clone();
                let dir_cache = app_data_dir.clone();
                let cached_img = tokio::task::spawn_blocking(move || {
                    load_remote_cached_logo_bytes(&sym_cache, &hash_cache, &dir_cache)
                        .and_then(|bytes| decode_circular_logo(&bytes, LOGO_DECODE_SIZE).ok())
                })
                .await
                .ok()
                .flatten();

                if let Some(img) = cached_img {
                    decoded = Some(img);
                } else if !offline && !cfg!(test) {
                    if let Ok(bytes) = orca_core::news_reader::fetch_image_bytes(&spec.url).await {
                        if !cancel.load(Ordering::SeqCst) {
                            let sym_save = key_task.clone();
                            let hash_save = spec.hash.clone();
                            let dir_save = app_data_dir.clone();
                            decoded = tokio::task::spawn_blocking(move || {
                                let img = decode_circular_logo(&bytes, LOGO_DECODE_SIZE).ok()?;
                                save_remote_cached_logo_bytes(
                                    &sym_save,
                                    &hash_save,
                                    &dir_save,
                                    &bytes,
                                );
                                Some(img)
                            })
                            .await
                            .ok()
                            .flatten();
                        }
                    }
                }
            }

            if decoded.is_none() {
                let sym_local = key_task.clone();
                let dir_local = app_data_dir.clone();
                let local_img = tokio::task::spawn_blocking(move || {
                    load_local_logo_bytes(&sym_local, Some(&dir_local))
                        .and_then(|bytes| decode_circular_logo(&bytes, LOGO_DECODE_SIZE).ok())
                })
                .await
                .ok()
                .flatten();

                decoded = if let Some(img) = local_img {
                    Some(img)
                } else if offline || cfg!(test) {
                    None
                } else {
                    let mut found = None;
                    for url in cdn_logo_candidates(&key_task) {
                        if cancel.load(Ordering::SeqCst) {
                            if let Ok(mut guard) = cache.lock() {
                                guard.entries.remove(&key_task);
                            }
                            return;
                        }
                        if let Ok(bytes) = orca_core::news_reader::fetch_image_bytes(&url).await {
                            if cancel.load(Ordering::SeqCst) {
                                if let Ok(mut guard) = cache.lock() {
                                    guard.entries.remove(&key_task);
                                }
                                return;
                            }
                            let sym_save = key_task.clone();
                            let dir_save = app_data_dir.clone();
                            let img = tokio::task::spawn_blocking(move || {
                                let img = decode_circular_logo(&bytes, LOGO_DECODE_SIZE).ok()?;
                                save_cached_logo_bytes(&sym_save, &dir_save, &bytes);
                                Some(img)
                            })
                            .await
                            .ok()
                            .flatten();
                            if let Some(img) = img {
                                found = Some(img);
                                break;
                            }
                        }
                    }
                    found
                };
            }

            if cancel.load(Ordering::SeqCst) {
                if let Ok(mut guard) = cache.lock() {
                    guard.entries.remove(&key_task);
                }
                return;
            }

            let next_entry = match decoded {
                Some(color_image) => {
                    let tex = egui_ctx.load_texture(
                        format!("orca-symbol-logo:{key_task}"),
                        color_image,
                        texture_options,
                    );
                    LoaderEntry::Ready(tex)
                }
                None => LoaderEntry::Failed,
            };

            if let Ok(mut guard) = cache.lock() {
                guard.insert_entry(key_task, next_entry);
            }
            egui_ctx.request_repaint();
            if let Some(wake) = repaint {
                wake();
            }
        });

        Ok(egui::load::TexturePoll::Pending {
            size: Some(egui::vec2(36.0, 36.0)),
        })
    }
}

impl egui::load::TextureLoader for OrcaSymbolLogoLoader {
    fn id(&self) -> &str {
        Self::LOADER_ID
    }

    fn load(
        &self,
        ctx: &egui::Context,
        uri: &str,
        texture_options: egui::TextureOptions,
        _size_hint: egui::SizeHint,
    ) -> egui::load::TextureLoadResult {
        let Some(raw) = uri.strip_prefix(SYMBOL_LOGO_URI_PREFIX) else {
            return Err(egui::load::LoadError::NotSupported);
        };
        let exact_key = normalize_logo_key(raw);
        if exact_key.is_empty() {
            return Err(egui::load::LoadError::Loading("empty symbol".into()));
        }
        let key = if has_exact_backend_icon(&self.backend_icons, &exact_key) {
            exact_key
        } else {
            canonical_loader_key(raw)
        };

        let try_sync_local = {
            let Ok(mut cache) = self.cache.lock() else {
                return Err(egui::load::LoadError::Loading(
                    "logo cache unavailable".into(),
                ));
            };
            if let Some(slot) = cache.entries.get(&key) {
                match &slot.entry {
                    LoaderEntry::Ready(tex) => {
                        let texture = egui::load::SizedTexture::new(tex.id(), tex.size_vec2());
                        let seq = cache.bump_seq();
                        if let Some(slot) = cache.entries.get_mut(&key) {
                            slot.last_used = seq;
                        }
                        return Ok(egui::load::TexturePoll::Ready { texture });
                    }
                    LoaderEntry::Pending => {
                        return Ok(egui::load::TexturePoll::Pending {
                            size: Some(egui::vec2(36.0, 36.0)),
                        });
                    }
                    LoaderEntry::Failed => {
                        return Err(egui::load::LoadError::Loading("logo unavailable".into()));
                    }
                }
            }
            if cache.sync_local_this_pass < MAX_SYNC_LOCAL_PER_PASS {
                cache.sync_local_this_pass += 1;
                true
            } else {
                false
            }
        };

        if try_sync_local {
            if let Some(spec) = lookup_backend_icon(&self.backend_icons, &key) {
                if let Some(bytes) =
                    load_remote_cached_logo_bytes(&key, &spec.hash, &self.app_data_dir)
                {
                    if let Ok(color_image) = decode_circular_logo(&bytes, LOGO_DECODE_SIZE) {
                        let tex = ctx.load_texture(
                            format!("orca-symbol-logo:{key}"),
                            color_image,
                            texture_options,
                        );
                        let texture = egui::load::SizedTexture::new(tex.id(), tex.size_vec2());
                        if let Ok(mut cache) = self.cache.lock() {
                            cache.insert_entry(key, LoaderEntry::Ready(tex));
                        }
                        return Ok(egui::load::TexturePoll::Ready { texture });
                    }
                }
                if !self.offline_preview.load(Ordering::Relaxed) && self.core.is_some() {
                    return self.spawn_async_fetch(ctx, key, texture_options);
                }
            }
            if let Some(bytes) = load_local_logo_bytes(&key, Some(&self.app_data_dir)) {
                if let Ok(color_image) = decode_circular_logo(&bytes, LOGO_DECODE_SIZE) {
                    let tex = ctx.load_texture(
                        format!("orca-symbol-logo:{key}"),
                        color_image,
                        texture_options,
                    );
                    let texture = egui::load::SizedTexture::new(tex.id(), tex.size_vec2());
                    if let Ok(mut cache) = self.cache.lock() {
                        cache.insert_entry(key, LoaderEntry::Ready(tex));
                    }
                    return Ok(egui::load::TexturePoll::Ready { texture });
                }
            }
            if cdn_logo_candidates(&key).is_empty()
                || cfg!(test)
                || self.offline_preview.load(Ordering::Relaxed)
                || self.core.is_none()
            {
                if let Ok(mut cache) = self.cache.lock() {
                    cache.insert_entry(key, LoaderEntry::Failed);
                }
                return Err(egui::load::LoadError::Loading("logo unavailable".into()));
            }
        }

        self.spawn_async_fetch(ctx, key, texture_options)
    }

    fn forget(&self, uri: &str) {
        if let Some(raw) = uri.strip_prefix(SYMBOL_LOGO_URI_PREFIX) {
            let exact_key = normalize_logo_key(raw);
            let canon_key = canonical_loader_key(raw);
            if let Ok(mut cache) = self.cache.lock() {
                cache.entries.remove(&exact_key);
                cache.entries.remove(&canon_key);
            }
        }
    }

    fn forget_all(&self) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.entries.clear();
        }
    }

    fn end_pass(&self, _pass_index: u64) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.sync_local_this_pass = 0;
        }
    }

    fn byte_size(&self) -> usize {
        self.cache
            .lock()
            .map(|cache| {
                cache
                    .entries
                    .values()
                    .map(|slot| match &slot.entry {
                        LoaderEntry::Ready(tex) => tex.byte_size(),
                        LoaderEntry::Pending | LoaderEntry::Failed => 0,
                    })
                    .sum()
            })
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};

    fn encode_test_png(w: u32, h: u32, rgba: Rgba<u8>) -> Vec<u8> {
        let mut img = RgbaImage::new(w, h);
        for (_, _, p) in img.enumerate_pixels_mut() {
            *p = rgba;
        }
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut out, ImageFormat::Png)
            .expect("encode png");
        out.into_inner()
    }

    #[test]
    fn resolve_logo_tokens_and_cdn_candidates_map_crypto_metals_and_equities() {
        assert_eq!(
            resolve_logo_tokens("SOLUSDT"),
            ("sol".to_string(), "SOL".to_string())
        );
        assert_eq!(
            resolve_logo_tokens("BTCUSDT_PERP"),
            ("btc".to_string(), "BTC".to_string())
        );
        assert_eq!(
            resolve_logo_tokens("XAUUSD"),
            ("xau".to_string(), "XAU".to_string())
        );
        assert_eq!(
            resolve_logo_tokens("XBRUSD"),
            ("brent".to_string(), "BRENT".to_string())
        );
        assert_eq!(
            resolve_logo_tokens("PLTR"),
            ("pltr".to_string(), "PLTR".to_string())
        );

        let sol_urls = cdn_logo_candidates("SOLUSDT");
        assert!(sol_urls[0].contains("crypto_icons/SOL.png"));
        assert!(sol_urls.iter().any(|u| u.contains("128/color/sol.png")));

        let pltr_urls = cdn_logo_candidates("PLTR");
        assert!(pltr_urls[0].contains("ticker_icons/PLTR.png"));
        assert!(pltr_urls.iter().any(|u| u.contains("/logos/PLTR.png")));

        let xau_urls = cdn_logo_candidates("XAUUSD");
        assert!(xau_urls[0].contains("forex_icons/XAU.png"));
    }

    #[test]
    fn decode_circular_logo_creates_white_circle_with_transparent_corners() {
        let s = LOGO_DECODE_SIZE as usize;

        // 1. Full-bleed solid opaque icon fills edge-to-edge with zero white halo.
        let solid_png = encode_test_png(32, 32, Rgba([20, 120, 220, 255]));
        let solid_img = decode_circular_logo(&solid_png, LOGO_DECODE_SIZE).expect("solid decode");
        assert_eq!(solid_img.size, [s, s]);
        assert_eq!(solid_img.pixels[0].a(), 0);
        let center_idx = (s / 2) * s + (s / 2);
        assert_eq!(solid_img.pixels[center_idx].a(), 255);
        let edge_idx = 2 * s + (s / 2);
        assert_eq!(solid_img.pixels[edge_idx].r(), 20);
        assert_eq!(solid_img.pixels[edge_idx].g(), 120);
        assert_eq!(solid_img.pixels[edge_idx].b(), 220);

        // 2. Transparent dark brand mark gets centered in a white circular backdrop.
        let mut mark = RgbaImage::new(32, 32);
        for y in 8..24 {
            for x in 8..24 {
                mark.put_pixel(x, y, Rgba([20, 30, 40, 255]));
            }
        }
        let mut mark_buf = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(mark)
            .write_to(&mut mark_buf, ImageFormat::Png)
            .unwrap();
        let mark_img =
            decode_circular_logo(&mark_buf.into_inner(), LOGO_DECODE_SIZE).expect("mark decode");
        assert_eq!(mark_img.pixels[0].a(), 0);
        assert_eq!(mark_img.pixels[edge_idx].r(), 255);
        assert_eq!(mark_img.pixels[edge_idx].g(), 255);
        assert_eq!(mark_img.pixels[edge_idx].b(), 255);
    }

    #[test]
    fn decode_circular_logo_fills_pre_masked_circle_and_rect_flag_without_white_bars() {
        // Pre-masked circular green badge (transparent corners).
        let mut circle = RgbaImage::new(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                let dx = x as f32 - 31.5;
                let dy = y as f32 - 31.5;
                if (dx * dx + dy * dy).sqrt() <= 31.0 {
                    circle.put_pixel(x, y, Rgba([119, 185, 0, 255]));
                }
            }
        }
        let mut cbuf = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(circle)
            .write_to(&mut cbuf, ImageFormat::Png)
            .unwrap();
        let cimg = decode_circular_logo(&cbuf.into_inner(), 64).expect("circle decode");
        assert_eq!(cimg[(0, 0)].a(), 0);
        let rim = cimg[(32, 2)];
        assert!(rim.g() > 150 && rim.r() < 160 && rim.b() < 40, "unexpected rim: {rim:?}");

        // Rectangular flag (128x77 opaque) centered in 128x128 transparent canvas.
        let mut flag = RgbaImage::new(128, 128);
        for y in 25..102 {
            for x in 0..128 {
                flag.put_pixel(x, y, Rgba([180, 20, 30, 255]));
            }
        }
        let mut fbuf = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(flag)
            .write_to(&mut fbuf, ImageFormat::Png)
            .unwrap();
        let fimg = decode_circular_logo(&fbuf.into_inner(), 64).expect("flag decode");
        assert_eq!(fimg[(0, 0)].a(), 0);
        let f_rim = fimg[(32, 2)];
        assert!(f_rim.r() > 150 && f_rim.g() < 60, "unexpected flag rim: {f_rim:?}");
    }

    #[test]
    fn load_local_logo_bytes_finds_bundled_nvda_and_alias_xbrusd() {
        let nvda = load_local_logo_bytes("NVDA", None);
        assert!(
            nvda.is_some(),
            "expected bundled NVDA.png in crates/orca-app/assets/symbol-icons"
        );
        let brent = load_local_logo_bytes("XBRUSD", None);
        assert!(
            brent.is_some(),
            "expected XBRUSD alias to resolve bundled BRENT.png"
        );
    }

    #[test]
    fn symbol_logo_cache_requests_uploads_and_evicts_lru() {
        let ctx = egui::Context::default();
        let mut cache = SymbolLogoCache::with_limits(2, 2);

        let queued = cache.request_missing(["nvda", "NVDA", "aapl", "msft"]);
        assert_eq!(queued, vec!["NVDA".to_string(), "AAPL".to_string()]);
        assert!(cache.is_in_flight("NVDA"));
        assert!(cache.is_in_flight("AAPL"));
        assert!(cache.request_missing(["MSFT"]).is_empty());

        let tx = cache.sender();
        let img = egui::ColorImage::new([4, 4], vec![Color32::WHITE; 16]);
        tx.send(("NVDA".to_string(), Ok(img))).unwrap();
        tx.send(("AAPL".to_string(), Err("404".to_string())))
            .unwrap();

        cache.poll_uploads(&ctx);
        assert!(cache.texture_for("NVDA").is_some());
        assert!(cache.is_failed("AAPL"));

        // Touch NVDA so AAPL becomes LRU, then request MSFT -> AAPL is evicted.
        assert!(cache.texture_for("NVDA").is_some());
        let next = cache.request_missing(["MSFT"]);
        assert_eq!(next, vec!["MSFT".to_string()]);
        assert_eq!(cache.entries.len(), 2);
        assert!(!cache.entries.contains_key("AAPL"));
    }

    #[test]
    fn cdn_logo_candidates_rejects_non_ticker_bond_names() {
        assert!(cdn_logo_candidates("20+ YEAR TREASURY BOND").is_empty());
        assert!(cdn_logo_candidates("US 10Y / NOTE").is_empty());
    }

    #[test]
    fn orca_symbol_logo_loader_serves_bundled_logos_and_caches_results() {
        use egui::load::{LoadError, TextureLoader, TexturePoll};

        let ctx = egui::Context::default();
        let loader = OrcaSymbolLogoLoader::new(
            std::env::temp_dir().join("orca-logo-loader-test"),
            None,
            None,
            Arc::new(AtomicBool::new(true)),
            Arc::new(std::sync::RwLock::new(HashMap::new())),
        );

        let unsupported = loader.load(
            &ctx,
            "https://example.com/logo.png",
            egui::TextureOptions::LINEAR,
            egui::SizeHint::default(),
        );
        assert!(matches!(unsupported, Err(LoadError::NotSupported)));

        let xau = loader
            .load(
                &ctx,
                &symbol_logo_uri("XAUUSD"),
                egui::TextureOptions::LINEAR,
                egui::SizeHint::default(),
            )
            .expect("XAUUSD bundled logo loads");
        let xau_id = match xau {
            TexturePoll::Ready { texture } => texture.id,
            TexturePoll::Pending { .. } => panic!("expected immediate bundled texture"),
        };

        let btc = loader
            .load(
                &ctx,
                &symbol_logo_uri("BTCUSDT_PERP"),
                egui::TextureOptions::LINEAR,
                egui::SizeHint::default(),
            )
            .expect("BTCUSDT_PERP bundled logo loads");
        assert!(matches!(btc, TexturePoll::Ready { .. }));

        // Cached hit returns identical TextureId
        let xau_cached = loader
            .load(
                &ctx,
                &symbol_logo_uri("xauusd"),
                egui::TextureOptions::LINEAR,
                egui::SizeHint::default(),
            )
            .expect("cached XAUUSD hit");
        match xau_cached {
            TexturePoll::Ready { texture } => assert_eq!(texture.id, xau_id),
            TexturePoll::Pending { .. } => panic!("expected cached texture"),
        }
        assert!(loader.byte_size() > 0);
    }

    #[test]
    fn decode_circular_logo_uses_dark_backdrop_for_light_transparent_png() {
        fn encode_png(rgb: [u8; 3]) -> Vec<u8> {
            let mut img = image::RgbaImage::new(32, 32);
            for y in 8..24 {
                for x in 8..24 {
                    img.put_pixel(x, y, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
                }
            }
            let mut buf = Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut buf, image::ImageFormat::Png)
                .expect("png encodes");
            buf.into_inner()
        }

        let light_decoded = decode_circular_logo(&encode_png([250, 250, 250]), 32)
            .expect("light logo decodes");
        let corner_bg = light_decoded[(16, 4)];
        assert_eq!(corner_bg, Color32::from_rgb(24, 28, 36));

        let dark_decoded = decode_circular_logo(&encode_png([20, 20, 20]), 32)
            .expect("dark logo decodes");
        let dark_corner_bg = dark_decoded[(16, 4)];
        assert_eq!(dark_corner_bg, Color32::WHITE);
    }

    #[test]
    fn orca_symbol_logo_loader_shares_cache_entry_across_perp_spot_and_base() {
        use egui::load::{TextureLoader, TexturePoll};

        let ctx = egui::Context::default();
        let loader = OrcaSymbolLogoLoader::new(
            std::env::temp_dir().join("orca-logo-loader-canon-test"),
            None,
            None,
            Arc::new(AtomicBool::new(true)),
            Arc::new(std::sync::RwLock::new(HashMap::new())),
        );

        let load_id = |sym: &str| match loader
            .load(
                &ctx,
                &symbol_logo_uri(sym),
                egui::TextureOptions::LINEAR,
                egui::SizeHint::default(),
            )
            .expect("bundled BTC logo loads")
        {
            TexturePoll::Ready { texture } => texture.id,
            TexturePoll::Pending { .. } => panic!("expected immediate bundled texture"),
        };

        let perp_id = load_id("BTCUSDT_PERP");
        let spot_id = load_id("BTCUSDT_SPOT");
        let base_id = load_id("BTCUSDT");

        assert_eq!(perp_id, spot_id);
        assert_eq!(spot_id, base_id);
        assert_eq!(loader.cache.lock().unwrap().entries.len(), 1);
    }

    #[test]
    fn versioned_remote_cache_saves_replaces_and_prunes_old_hashes() {
        let dir = std::env::temp_dir().join(format!(
            "orca-remote-icon-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        save_remote_cached_logo_bytes("BBCA.JK", "111111111111", &dir, b"v1");
        assert_eq!(
            load_remote_cached_logo_bytes("BBCA.JK", "111111111111", &dir).as_deref(),
            Some(&b"v1"[..])
        );
        save_remote_cached_logo_bytes("BBCA.JK", "222222222222", &dir, b"v2");
        assert!(load_remote_cached_logo_bytes("BBCA.JK", "111111111111", &dir).is_none());
        assert_eq!(
            load_remote_cached_logo_bytes("BBCA.JK", "222222222222", &dir).as_deref(),
            Some(&b"v2"[..])
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_backend_icons_evicts_changed_and_removed_symbols() {
        use egui::load::TextureLoader;

        let ctx = egui::Context::default();
        let registry: BackendIconRegistry = Arc::new(std::sync::RwLock::new(HashMap::new()));
        let loader = OrcaSymbolLogoLoader::new(
            std::env::temp_dir().join("orca-logo-sync-test"),
            None,
            None,
            Arc::new(AtomicBool::new(true)),
            Arc::clone(&registry),
        );
        let _ = loader.load(
            &ctx,
            &symbol_logo_uri("BTCUSDT_PERP"),
            egui::TextureOptions::LINEAR,
            egui::SizeHint::default(),
        );
        assert_eq!(loader.cache.lock().unwrap().entries.len(), 1);

        let mut next = HashMap::new();
        next.insert(
            "BTCUSDT".to_string(),
            BackendIconSpec {
                url: "https://api-engine.wign.dev/assets/icons/btcusdt-111111111111.png".into(),
                hash: "111111111111".into(),
            },
        );
        let changed = loader.sync_backend_icons(next);
        assert!(changed.contains(&"BTCUSDT".to_string()));
        assert_eq!(loader.cache.lock().unwrap().entries.len(), 0);
    }

    #[test]
    fn suffixed_backend_icon_loads_from_remote_cache_without_stripping_suffix() {
        use egui::load::{TextureLoader, TexturePoll};

        let dir = std::env::temp_dir().join(format!(
            "orca-suffixed-backend-icon-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let png = encode_test_png(32, 32, Rgba([10, 200, 120, 255]));
        save_remote_cached_logo_bytes("BTCUSDT_PERP", "abcdef012345", &dir, &png);

        let registry: BackendIconRegistry = Arc::new(std::sync::RwLock::new(HashMap::new()));
        registry.write().unwrap().insert(
            "BTCUSDT_PERP".to_string(),
            BackendIconSpec {
                url: "https://api-engine.wign.dev/assets/icons/btcusdt_perp-abcdef012345.png"
                    .into(),
                hash: "abcdef012345".into(),
            },
        );
        let ctx = egui::Context::default();
        let loader = OrcaSymbolLogoLoader::new(
            dir.clone(),
            None,
            None,
            Arc::new(AtomicBool::new(true)),
            registry,
        );

        let res = loader.load(
            &ctx,
            &symbol_logo_uri("BTCUSDT_PERP"),
            egui::TextureOptions::LINEAR,
            egui::SizeHint::default(),
        );
        assert!(matches!(res, Ok(TexturePoll::Ready { .. })));
        assert!(loader.cache.lock().unwrap().entries.contains_key("BTCUSDT_PERP"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
