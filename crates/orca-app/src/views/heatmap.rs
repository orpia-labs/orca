use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use egui::{
    vec2, Align, Align2, Button, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect,
    RichText, Sense, Stroke, TextEdit, Vec2,
};
use orca_core::market_ipc::MarketTick;

use crate::theme::{OrcaTheme, ResolvedTheme};
use crate::views::monitor::logos::{fallback_logo_badge, SymbolLogoCache};
use crate::views::monitor::models::{format_display_symbol, heatmap_tile_label, WatchlistRow};
use crate::views::monitor::DailyChangeCacheEntry;

const DAILY_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const DAILY_CACHE_RETRY_TTL: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HeatmapMarketFilter {
    #[default]
    All,
    Us,
    China,
    Indices,
    Idx,
    Crypto,
    Forex,
    Watchlist,
}

impl HeatmapMarketFilter {
    pub const ALL: [Self; 8] = [
        Self::All,
        Self::Us,
        Self::China,
        Self::Indices,
        Self::Idx,
        Self::Crypto,
        Self::Forex,
        Self::Watchlist,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All Markets",
            Self::Us => "US Stocks",
            Self::China => "China & Asia",
            Self::Indices => "Indices",
            Self::Idx => "IDX Stocks",
            Self::Crypto => "Crypto",
            Self::Forex => "Forex & Metals",
            Self::Watchlist => "Watchlist",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HeatmapSizingMetric {
    #[default]
    Rank,
    Equal,
    Volume24h,
    Volatility,
}

impl HeatmapSizingMetric {
    pub const ALL: [Self; 4] = [Self::Rank, Self::Equal, Self::Volume24h, Self::Volatility];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Rank => "Market cap / Rank",
            Self::Equal => "Equal size",
            Self::Volume24h => "Volume 24h",
            Self::Volatility => "Volatility |%Chg|",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HeatmapLayoutMode {
    #[default]
    Squarified,
    Spiral,
    Flat,
}

impl HeatmapLayoutMode {
    pub const ALL: [Self; 3] = [Self::Squarified, Self::Spiral, Self::Flat];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Squarified => "Grouped treemap",
            Self::Spiral => "Spiral treemap",
            Self::Flat => "No grouping",
        }
    }
}

const SCALE_OPTIONS: [f64; 3] = [1.5, 3.0, 5.0];

#[derive(Debug, Clone)]
pub struct HeatmapViewState {
    pub filter: HeatmapMarketFilter,
    pub focused_group: Option<String>,
    pub focused_subsector: Option<String>,
    pub sizing: HeatmapSizingMetric,
    pub layout: HeatmapLayoutMode,
    pub scale_pct: f64,
    pub live_only: bool,
    pub search: String,
    pub zoom: f32,
    pub pan: Vec2,
}

impl Default for HeatmapViewState {
    fn default() -> Self {
        Self {
            filter: HeatmapMarketFilter::All,
            focused_group: None,
            focused_subsector: None,
            sizing: HeatmapSizingMetric::Rank,
            layout: HeatmapLayoutMode::Squarified,
            scale_pct: 3.0,
            live_only: false,
            search: String::new(),
            zoom: 1.0,
            pan: Vec2::ZERO,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeatmapViewAction {
    SelectSymbol(String),
    OpenScreener,
    FetchSymbolLogos(Vec<String>),
    EnqueueDailyChanges(Vec<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FullHeatmapItem {
    pub symbol: String,
    pub name: String,
    pub category: String,
    pub subsector: String,
    pub value: f64,
    pub price: Option<f64>,
    pub change_pct: Option<f64>,
    pub volume_24h: Option<f64>,
    pub market_cap: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FullTreemapNode {
    pub item: FullHeatmapItem,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MarketGroupRect {
    pub category: String,
    pub label: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub count: usize,
}

#[derive(Clone, Copy)]
struct PresetSeed {
    symbol: &'static str,
    name: &'static str,
    category: &'static str,
    value: f64,
    price: f64,
    volume_24h: Option<f64>,
    market_cap: Option<f64>,
}

const fn seed(
    symbol: &'static str,
    name: &'static str,
    category: &'static str,
    value: f64,
    price: f64,
    volume_24h: Option<f64>,
    market_cap: Option<f64>,
) -> PresetSeed {
    PresetSeed {
        symbol,
        name,
        category,
        value,
        price,
        volume_24h,
        market_cap,
    }
}

const US_STOCKS_SEEDS: &[PresetSeed] = &[
    seed("NVDA", "NVIDIA Corporation", "stocks_us", 3450.0, 142.5, Some(62e9), Some(3450.0)),
    seed("AAPL", "Apple Inc.", "stocks_us", 3380.0, 228.4, Some(44e9), Some(3380.0)),
    seed("MSFT", "Microsoft Corporation", "stocks_us", 3120.0, 425.8, Some(32e9), Some(3120.0)),
    seed("GOOGL", "Alphabet Inc.", "stocks_us", 2180.0, 178.6, Some(24e9), Some(2180.0)),
    seed("AMZN", "Amazon.com Inc.", "stocks_us", 2140.0, 205.2, Some(27e9), Some(2140.0)),
    seed("META", "Meta Platforms Inc.", "stocks_us", 1450.0, 588.5, Some(19e9), Some(1450.0)),
    seed("TSLA", "Tesla Inc.", "stocks_us", 1120.0, 345.2, Some(38e9), Some(1120.0)),
    seed("BRKB", "Berkshire Hathaway Inc.", "stocks_us", 980.0, 465.0, Some(5.2e9), Some(980.0)),
    seed("TSM", "Taiwan Semiconductor (ADR)", "stocks_us", 920.0, 188.0, Some(14e9), Some(920.0)),
    seed("AVGO", "Broadcom Inc.", "stocks_us", 780.0, 168.0, Some(12e9), Some(780.0)),
    seed("LLY", "Eli Lilly and Company", "stocks_us", 720.0, 815.0, Some(8.1e9), Some(720.0)),
    seed("WMT", "Walmart Inc.", "stocks_us", 690.0, 92.4, Some(7.2e9), Some(690.0)),
    seed("JPM", "JPMorgan Chase & Co.", "stocks_us", 680.0, 242.0, Some(7.5e9), Some(680.0)),
    seed("V", "Visa Inc.", "stocks_us", 580.0, 312.0, Some(4.2e9), Some(580.0)),
    seed("UNH", "UnitedHealth Group Inc.", "stocks_us", 540.0, 588.0, Some(4.6e9), Some(540.0)),
    seed("MA", "Mastercard Inc.", "stocks_us", 490.0, 524.0, Some(3.9e9), Some(490.0)),
    seed("NVO", "Novo Nordisk (ADR)", "stocks_us", 480.0, 108.0, Some(3.9e9), Some(480.0)),
    seed("XOM", "Exxon Mobil Corp.", "stocks_us", 480.0, 118.2, Some(6.8e9), Some(480.0)),
    seed("COST", "Costco Wholesale Corp.", "stocks_us", 420.0, 965.0, Some(3.8e9), Some(420.0)),
    seed("PG", "Procter & Gamble Co.", "stocks_us", 410.0, 172.5, Some(3.1e9), Some(410.0)),
    seed("JNJ", "Johnson & Johnson", "stocks_us", 390.0, 161.4, Some(3.4e9), Some(390.0)),
    seed("NFLX", "Netflix Inc.", "stocks_us", 390.0, 890.0, Some(5.1e9), Some(390.0)),
    seed("HD", "Home Depot Inc.", "stocks_us", 380.0, 395.0, Some(3.8e9), Some(380.0)),
    seed("BAC", "Bank of America Corp.", "stocks_us", 360.0, 46.8, Some(6.1e9), Some(360.0)),
    seed("ORCL", "Oracle Corporation", "stocks_us", 360.0, 188.0, Some(5.2e9), Some(360.0)),
    seed("ABBV", "AbbVie Inc.", "stocks_us", 340.0, 192.5, Some(2.9e9), Some(340.0)),
    seed("CRM", "Salesforce Inc.", "stocks_us", 310.0, 328.0, Some(4.1e9), Some(310.0)),
    seed("ASML", "ASML Holding (ADR)", "stocks_us", 290.0, 720.0, Some(4.2e9), Some(290.0)),
    seed("CVX", "Chevron Corporation", "stocks_us", 290.0, 156.4, Some(3.9e9), Some(290.0)),
    seed("KO", "Coca-Cola Company", "stocks_us", 280.0, 65.2, Some(2.8e9), Some(280.0)),
    seed("TMUS", "T-Mobile US Inc.", "stocks_us", 270.0, 232.0, Some(3.1e9), Some(270.0)),
    seed("CSCO", "Cisco Systems Inc.", "stocks_us", 235.0, 59.2, Some(3.4e9), Some(235.0)),
    seed("AMD", "Advanced Micro Devices", "stocks_us", 230.0, 138.5, Some(9.5e9), Some(230.0)),
    seed("PEP", "PepsiCo Inc.", "stocks_us", 220.0, 162.8, Some(2.6e9), Some(220.0)),
    seed("QCOM", "Qualcomm Inc.", "stocks_us", 215.0, 168.5, Some(4.7e9), Some(215.0)),
    seed("AXP", "American Express Co.", "stocks_us", 210.0, 292.0, Some(2.4e9), Some(210.0)),
    seed("DIS", "Walt Disney Co.", "stocks_us", 210.0, 114.5, Some(4.2e9), Some(210.0)),
    seed("NOW", "ServiceNow Inc.", "stocks_us", 210.0, 1025.0, Some(2.9e9), Some(210.0)),
    seed("IBM", "International Business Machines", "stocks_us", 205.0, 218.0, Some(3.1e9), Some(205.0)),
    seed("MS", "Morgan Stanley", "stocks_us", 195.0, 124.0, Some(3.6e9), Some(195.0)),
    seed("GS", "Goldman Sachs Group", "stocks_us", 185.0, 585.0, Some(3.1e9), Some(185.0)),
    seed("INTU", "Intuit Inc.", "stocks_us", 185.0, 662.0, Some(2.1e9), Some(185.0)),
    seed("AMAT", "Applied Materials Inc.", "stocks_us", 165.0, 198.4, Some(3.8e9), Some(165.0)),
    seed("BLK", "BlackRock Inc.", "stocks_us", 160.0, 1045.0, Some(1.8e9), Some(160.0)),
    seed("SPGI", "S&P Global Inc.", "stocks_us", 160.0, 512.0, Some(2.2e9), Some(160.0)),
    seed("PLTR", "Palantir Technologies", "stocks_us", 155.0, 68.5, Some(8.5e9), Some(155.0)),
    seed("COP", "ConocoPhillips", "stocks_us", 135.0, 108.5, Some(2.9e9), Some(135.0)),
    seed("KKR", "KKR & Co. Inc.", "stocks_us", 130.0, 148.6, Some(2.4e9), Some(130.0)),
    seed("PANW", "Palo Alto Networks", "stocks_us", 130.0, 395.0, Some(2.7e9), Some(130.0)),
    seed("MU", "Micron Technology Inc.", "stocks_us", 125.0, 112.5, Some(5.4e9), Some(125.0)),
    seed("APP", "AppLovin Corp.", "stocks_us", 110.0, 325.0, Some(3.6e9), Some(110.0)),
    seed("INTC", "Intel Corporation", "stocks_us", 110.0, 24.8, Some(5.8e9), Some(110.0)),
    seed("MRVL", "Marvell Technology Inc.", "stocks_us", 85.0, 94.2, Some(3.8e9), Some(85.0)),
    seed("WELL", "Welltower Inc.", "stocks_us", 82.0, 135.0, Some(1.7e9), Some(82.0)),
    seed("FTNT", "Fortinet Inc.", "stocks_us", 75.0, 96.5, Some(1.8e9), Some(75.0)),
    seed("WDC", "Western Digital Corp.", "stocks_us", 75.0, 72.4, Some(2.8e9), Some(75.0)),
    seed("CEG", "Constellation Energy", "stocks_us", 74.0, 235.0, Some(1.8e9), Some(74.0)),
    seed("VRT", "Vertiv Holdings Co.", "stocks_us", 54.0, 138.2, Some(1.9e9), Some(54.0)),
    seed("DDOG", "Datadog Inc.", "stocks_us", 52.0, 142.5, Some(2.1e9), Some(52.0)),
    seed("OXY", "Occidental Petroleum", "stocks_us", 52.0, 54.0, Some(2.1e9), Some(52.0)),
    seed("TEL", "TE Connectivity Ltd.", "stocks_us", 48.0, 154.0, Some(1.4e9), Some(48.0)),
    seed("DAL", "Delta Air Lines Inc.", "stocks_us", 40.0, 62.5, Some(1.9e9), Some(40.0)),
    seed("HOOD", "Robinhood Markets", "stocks_us", 35.0, 36.8, Some(2.8e9), Some(35.0)),
    seed("HPE", "Hewlett Packard Enterprise", "stocks_us", 29.0, 21.8, Some(1.9e9), Some(29.0)),
];

const IDX_STOCKS_SEEDS: &[PresetSeed] = &[
    seed("BBCA", "Bank Central Asia Tbk", "stocks_idx", 1250.0, 9800.0, Some(94e6), Some(1250.0)),
    seed("BBRI", "Bank Rakyat Indonesia Tbk", "stocks_idx", 790.0, 4550.0, Some(165e6), Some(790.0)),
    seed("BMRI", "Bank Mandiri (Persero) Tbk", "stocks_idx", 680.0, 6350.0, Some(82e6), Some(680.0)),
    seed("BYAN", "Bayan Resources Tbk", "stocks_idx", 650.0, 16900.0, Some(12e6), Some(650.0)),
    seed("AMMN", "Amman Mineral Internasional Tbk", "stocks_idx", 610.0, 8900.0, Some(45e6), Some(610.0)),
    seed("BREN", "Barito Renewables Energy Tbk", "stocks_idx", 580.0, 6800.0, Some(53e6), Some(580.0)),
    seed("TLKM", "Telkom Indonesia Tbk", "stocks_idx", 390.0, 2980.0, Some(120e6), Some(390.0)),
    seed("MORA", "Mora Telematika Indonesia Tbk", "stocks_idx", 340.0, 420.0, Some(31e6), Some(340.0)),
    seed("DCII", "DCI Indonesia Tbk", "stocks_idx", 310.0, 41000.0, Some(4.2e6), Some(310.0)),
    seed("ASII", "Astra International Tbk", "stocks_idx", 235.0, 4850.0, Some(68e6), Some(235.0)),
    seed("BBNI", "Bank Negara Indonesia Tbk", "stocks_idx", 220.0, 5100.0, Some(51e6), Some(220.0)),
    seed("TPIA", "Chandra Asri Pacific Tbk", "stocks_idx", 205.0, 7900.0, Some(19e6), Some(205.0)),
    seed("EMAS", "Merdeka Copper Gold Tbk", "stocks_idx", 185.0, 2350.0, Some(42e6), Some(185.0)),
    seed("CASA", "Capital Financial Indonesia Tbk", "stocks_idx", 175.0, 780.0, Some(21e6), Some(175.0)),
    seed("UNTR", "United Tractors Tbk", "stocks_idx", 165.0, 25400.0, Some(15e6), Some(165.0)),
    seed("PANI", "Pantai Indah Kapuk Dua Tbk", "stocks_idx", 155.0, 11400.0, Some(38e6), Some(155.0)),
    seed("AADI", "Adaro Andalan Indonesia Tbk", "stocks_idx", 148.0, 8250.0, Some(29e6), Some(148.0)),
    seed("ICBP", "Indofood CBP Sukses Makmur Tbk", "stocks_idx", 138.0, 11200.0, Some(14e6), Some(138.0)),
    seed("DNET", "Indoritel Makmur Internasional Tbk", "stocks_idx", 125.0, 4200.0, Some(8.9e6), Some(125.0)),
    seed("DSSA", "Dian Swastatika Sentosa Tbk", "stocks_idx", 118.0, 38000.0, Some(7.5e6), Some(118.0)),
    seed("SRAJ", "Sejahteraraya Anugrahjaya Tbk", "stocks_idx", 105.0, 2150.0, Some(18e6), Some(105.0)),
    seed("MPRO", "Maha Properti Indonesia Tbk", "stocks_idx", 98.0, 3450.0, Some(11e6), Some(98.0)),
    seed("BRPT", "Barito Pacific Tbk", "stocks_idx", 92.0, 980.0, Some(88e6), Some(92.0)),
    seed("GOTO", "GoTo Gojek Tokopedia Tbk", "stocks_idx", 85.0, 68.0, Some(420e6), Some(85.0)),
    seed("KLBF", "Kalbe Farma Tbk", "stocks_idx", 82.0, 1540.0, Some(32e6), Some(82.0)),
    seed("UNVR", "Unilever Indonesia Tbk", "stocks_idx", 78.0, 2100.0, Some(28e6), Some(78.0)),
    seed("CPIN", "Charoen Pokphand Indonesia Tbk", "stocks_idx", 75.0, 4800.0, Some(17e6), Some(75.0)),
    seed("BRIS", "Bank Syariah Indonesia Tbk", "stocks_idx", 72.0, 2650.0, Some(44e6), Some(72.0)),
    seed("INDF", "Indofood Sukses Makmur Tbk", "stocks_idx", 68.0, 6850.0, Some(16e6), Some(68.0)),
    seed("ANTM", "Aneka Tambang Tbk", "stocks_idx", 65.0, 1580.0, Some(92e6), Some(65.0)),
    seed("MDKA", "Merdeka Battery Materials Tbk", "stocks_idx", 62.0, 2150.0, Some(58e6), Some(62.0)),
    seed("PGAS", "Perusahaan Gas Negara Tbk", "stocks_idx", 58.0, 1520.0, Some(47e6), Some(58.0)),
    seed("ADRO", "Adaro Energy Indonesia Tbk", "stocks_idx", 55.0, 3450.0, Some(64e6), Some(55.0)),
    seed("PTBA", "Bukit Asam Tbk", "stocks_idx", 52.0, 2750.0, Some(31e6), Some(52.0)),
    seed("MEDC", "Medco Energi Internasional Tbk", "stocks_idx", 48.0, 1280.0, Some(39e6), Some(48.0)),
    seed("ISAT", "Indosat Ooredoo Hutchison Tbk", "stocks_idx", 46.0, 2200.0, Some(22e6), Some(46.0)),
    seed("EXCL", "XL Axiata Tbk", "stocks_idx", 44.0, 2150.0, Some(26e6), Some(44.0)),
    seed("SMGR", "Semen Indonesia (Persero) Tbk", "stocks_idx", 42.0, 3950.0, Some(19e6), Some(42.0)),
    seed("INKP", "Indah Kiat Pulp & Paper Tbk", "stocks_idx", 40.0, 7850.0, Some(14e6), Some(40.0)),
    seed("TKIM", "Pabrik Kertas Tjiwi Kimia Tbk", "stocks_idx", 38.0, 6900.0, Some(12e6), Some(38.0)),
    seed("ARTO", "Bank Jago Tbk", "stocks_idx", 36.0, 2450.0, Some(27e6), Some(36.0)),
    seed("BUKA", "Bukalapak.com Tbk", "stocks_idx", 34.0, 122.0, Some(85e6), Some(34.0)),
    seed("ESSA", "ESSA Industries Indonesia Tbk", "stocks_idx", 32.0, 920.0, Some(31e6), Some(32.0)),
    seed("MBMA", "Merdeka Battery Materials Tbk", "stocks_idx", 30.0, 540.0, Some(42e6), Some(30.0)),
    seed("CUAN", "Petrindo Jaya Kreasi Tbk", "stocks_idx", 29.0, 7100.0, Some(16e6), Some(29.0)),
    seed("PTRO", "Petrosea Tbk", "stocks_idx", 28.0, 14200.0, Some(9.8e6), Some(28.0)),
    seed("PGEO", "Pertamina Geothermal Energy Tbk", "stocks_idx", 27.0, 1100.0, Some(33e6), Some(27.0)),
    seed("SMMA", "Sinarmas Multiartha Tbk", "stocks_idx", 26.0, 12500.0, Some(2.8e6), Some(26.0)),
    seed("TOWR", "Sarana Menara Nusantara Tbk", "stocks_idx", 25.0, 745.0, Some(34e6), Some(25.0)),
    seed("TBIG", "Tower Bersama Infrastructure Tbk", "stocks_idx", 24.0, 1780.0, Some(15e6), Some(24.0)),
    seed("INCO", "Vale Indonesia Tbk", "stocks_idx", 23.0, 3820.0, Some(23e6), Some(23.0)),
    seed("HRUM", "Harum Energy Tbk", "stocks_idx", 22.0, 1290.0, Some(29e6), Some(22.0)),
    seed("AKRA", "AKR Corporindo Tbk", "stocks_idx", 21.0, 1450.0, Some(21e6), Some(21.0)),
    seed("ACES", "Aspirasi Hidup Indonesia Tbk", "stocks_idx", 20.0, 820.0, Some(36e6), Some(20.0)),
    seed("MAPI", "Mitra Adiperkasa Tbk", "stocks_idx", 19.0, 1540.0, Some(18e6), Some(19.0)),
    seed("BSDE", "Bumi Serpong Damai Tbk", "stocks_idx", 18.0, 1080.0, Some(25e6), Some(18.0)),
    seed("CTRA", "Ciputra Development Tbk", "stocks_idx", 17.0, 1220.0, Some(22e6), Some(17.0)),
    seed("PWON", "Pakuwon Jati Tbk", "stocks_idx", 16.0, 430.0, Some(31e6), Some(16.0)),
    seed("SMRA", "Summarecon Agung Tbk", "stocks_idx", 15.0, 590.0, Some(24e6), Some(15.0)),
    seed("BBTN", "Bank Tabungan Negara Tbk", "stocks_idx", 14.5, 1280.0, Some(28e6), Some(14.5)),
    seed("BDMN", "Bank Danamon Indonesia Tbk", "stocks_idx", 14.0, 2750.0, Some(8.2e6), Some(14.0)),
    seed("BNGA", "Bank CIMB Niaga Tbk", "stocks_idx", 13.5, 1910.0, Some(11e6), Some(13.5)),
    seed("MYOR", "Mayora Indah Tbk", "stocks_idx", 13.0, 2480.0, Some(9.5e6), Some(13.0)),
    seed("CMRY", "Cisarua Mountain Dairy Tbk", "stocks_idx", 12.5, 5100.0, Some(6.4e6), Some(12.5)),
    seed("GGRM", "Gudang Garam Tbk", "stocks_idx", 12.0, 14200.0, Some(4.2e6), Some(12.0)),
    seed("HMSP", "HM Sampoerna Tbk", "stocks_idx", 11.5, 680.0, Some(38e6), Some(11.5)),
    seed("SILO", "Siloam International Hospitals Tbk", "stocks_idx", 11.0, 2780.0, Some(5.5e6), Some(11.0)),
    seed("MIKA", "Mitra Keluarga Karyasehat Tbk", "stocks_idx", 10.5, 2850.0, Some(7.8e6), Some(10.5)),
    seed("HEAL", "Medikaloka Hermina Tbk", "stocks_idx", 10.0, 1450.0, Some(8.9e6), Some(10.0)),
    seed("ENRG", "Energi Mega Persada Tbk", "stocks_idx", 9.5, 210.0, Some(44e6), Some(9.5)),
    seed("BRMS", "Bumi Resources Minerals Tbk", "stocks_idx", 9.0, 340.0, Some(125e6), Some(9.0)),
    seed("BUMI", "Bumi Resources Tbk", "stocks_idx", 8.5, 135.0, Some(180e6), Some(8.5)),
    seed("DOID", "Delta Dunia Makmur Tbk", "stocks_idx", 8.0, 620.0, Some(19e6), Some(8.0)),
    seed("INDY", "Indika Energy Tbk", "stocks_idx", 7.5, 1420.0, Some(14e6), Some(7.5)),
    seed("ITMG", "Indo Tambangraya Megah Tbk", "stocks_idx", 7.0, 25800.0, Some(3.1e6), Some(7.0)),
];

const CRYPTO_SEEDS: &[PresetSeed] = &[
    seed("BTCUSDT", "Bitcoin", "crypto", 1820.0, 92450.0, Some(48.5e9), Some(1820.0)),
    seed("ETHUSDT", "Ethereum", "crypto", 410.0, 3420.0, Some(24.1e9), Some(410.0)),
    seed("SOLUSDT", "Solana", "crypto", 115.0, 245.0, Some(9.2e9), Some(115.0)),
    seed("BNBUSDT", "Binance Coin", "crypto", 96.0, 655.0, Some(1.8e9), Some(96.0)),
    seed("XRPUSDT", "Ripple", "crypto", 84.0, 1.48, Some(7.5e9), Some(84.0)),
    seed("DOGEUSDT", "Dogecoin", "crypto", 58.0, 0.395, Some(4.2e9), Some(58.0)),
    seed("ADAUSDT", "Cardano", "crypto", 36.0, 1.02, Some(1.6e9), Some(36.0)),
    seed("AVAXUSDT", "Avalanche", "crypto", 24.0, 44.5, Some(890e6), Some(24.0)),
    seed("SUIUSDT", "Sui", "crypto", 21.0, 3.85, Some(1.95e9), Some(21.0)),
    seed("LINKUSDT", "Chainlink", "crypto", 18.0, 22.4, Some(680e6), Some(18.0)),
    seed("DOTUSDT", "Polkadot", "crypto", 15.0, 9.65, Some(420e6), Some(15.0)),
    seed("NEARUSDT", "Near Protocol", "crypto", 14.0, 7.42, Some(610e6), Some(14.0)),
    seed("APTUSDT", "Aptos", "crypto", 12.0, 14.8, Some(380e6), Some(12.0)),
    seed("PEPEUSDT", "Pepe", "crypto", 11.0, 0.000021, Some(1.8e9), Some(11.0)),
    seed("SHIBUSDT", "Shiba Inu", "crypto", 10.5, 0.000027, Some(920e6), Some(10.5)),
    seed("RENDERUSDT", "Render", "crypto", 9.8, 11.2, Some(490e6), Some(9.8)),
    seed("TAOUSDT", "Bittensor", "crypto", 9.2, 585.0, Some(310e6), Some(9.2)),
    seed("FETUSDT", "Artificial Superintelligence", "crypto", 8.5, 1.85, Some(340e6), Some(8.5)),
    seed("ARBUSDT", "Arbitrum", "crypto", 7.8, 1.15, Some(290e6), Some(7.8)),
    seed("OPUSDT", "Optimism", "crypto", 7.2, 2.45, Some(260e6), Some(7.2)),
    seed("INJUSDT", "Injective", "crypto", 6.8, 32.8, Some(220e6), Some(6.8)),
    seed("TIAUSDT", "Celestia", "crypto", 6.2, 6.45, Some(195e6), Some(6.2)),
    seed("SEIUSDT", "Sei", "crypto", 5.8, 0.68, Some(240e6), Some(5.8)),
    seed("KASUSDT", "Kaspa", "crypto", 5.4, 0.175, Some(95e6), Some(5.4)),
    seed("AAVEUSDT", "Aave", "crypto", 5.0, 215.0, Some(280e6), Some(5.0)),
    seed("UNIUSDT", "Uniswap", "crypto", 4.8, 12.4, Some(190e6), Some(4.8)),
    seed("FTMUSDT", "Sonic (Fantom)", "crypto", 4.5, 1.12, Some(310e6), Some(4.5)),
    seed("RUNEUSDT", "THORChain", "crypto", 4.2, 6.85, Some(175e6), Some(4.2)),
];

const FOREX_METALS_SEEDS: &[PresetSeed] = &[
    seed("EURUSD", "Euro / US Dollar", "forex", 480.0, 1.0542, Some(85e9), None),
    seed("USDJPY", "US Dollar / Japanese Yen", "forex", 390.0, 154.28, Some(72e9), None),
    seed("GBPUSD", "British Pound / US Dollar", "forex", 310.0, 1.2685, Some(58e9), None),
    seed("AUDUSD", "Australian Dollar / US Dollar", "forex", 240.0, 0.6515, Some(41e9), None),
    seed("USDCAD", "US Dollar / Canadian Dollar", "forex", 210.0, 1.4012, Some(38e9), None),
    seed("XAUUSD", "Gold / US Dollar", "metals", 210.0, 2748.5, Some(45e9), None),
    seed("USDCHF", "US Dollar / Swiss Franc", "forex", 170.0, 0.8845, Some(29e9), None),
    seed("XBRUSD", "Brent Crude Oil", "metals", 160.0, 74.2, Some(28e9), None),
    seed("XTIUSD", "WTI Crude Oil", "metals", 150.0, 70.15, Some(26e9), None),
    seed("NZDUSD", "New Zealand Dollar / US Dollar", "forex", 140.0, 0.5892, Some(22e9), None),
    seed("XAGUSD", "Silver / US Dollar", "metals", 95.0, 32.18, Some(16e9), None),
    seed("NAT.GAS", "Natural Gas", "metals", 85.0, 2.85, Some(12e9), None),
    seed("COPPER", "High Grade Copper", "metals", 75.0, 4.18, Some(11e9), None),
];

const CHINA_ADR_SEEDS: &[PresetSeed] = &[
    seed("BABA", "Alibaba Group Holding", "stocks_asia", 245.0, 99.8, Some(8.9e9), Some(245.0)),
    seed("PDD", "PDD Holdings (Temu/Pinduoduo)", "stocks_asia", 165.0, 79.0, Some(6.2e9), Some(165.0)),
    seed("NTES", "NetEase Inc.", "stocks_asia", 78.0, 118.8, Some(1.8e9), Some(78.0)),
    seed("JD", "JD.com Inc.", "stocks_asia", 52.0, 25.4, Some(2.9e9), Some(52.0)),
    seed("BIDU", "Baidu Inc.", "stocks_asia", 38.0, 77.2, Some(2.1e9), Some(38.0)),
    seed("LI", "Li Auto Inc.", "stocks_asia", 26.0, 11.4, Some(1.9e9), Some(26.0)),
    seed("BEKE", "KE Holdings Inc.", "stocks_asia", 24.0, 17.1, Some(920e6), Some(24.0)),
    seed("TME", "Tencent Music Entertainment", "stocks_asia", 22.0, 8.5, Some(850e6), Some(22.0)),
    seed("ZTO", "ZTO Express Inc.", "stocks_asia", 18.0, 20.0, Some(640e6), Some(18.0)),
    seed("YUMC", "Yum China Holdings", "stocks_asia", 17.0, 44.6, Some(780e6), Some(17.0)),
    seed("FUTU", "Futu Holdings Ltd.", "stocks_asia", 14.0, 99.6, Some(1.2e9), Some(14.0)),
    seed("XPEV", "XPeng Inc.", "stocks_asia", 11.0, 9.2, Some(1.1e9), Some(11.0)),
    seed("EDU", "New Oriental Education", "stocks_asia", 10.0, 58.4, Some(520e6), Some(10.0)),
    seed("NIO", "NIO Inc.", "stocks_asia", 9.0, 3.3, Some(1.4e9), Some(9.0)),
    seed("BILI", "Bilibili Inc.", "stocks_asia", 8.0, 13.5, Some(890e6), Some(8.0)),
    seed("TAL", "TAL Education Group", "stocks_asia", 7.0, 10.2, Some(410e6), Some(7.0)),
    seed("VIPS", "Vipshop Holdings Ltd.", "stocks_asia", 7.0, 12.6, Some(450e6), Some(7.0)),
];

const INDICES_SEEDS: &[PresetSeed] = &[
    seed("US500", "S&P 500 Cash Index (US)", "indices", 1350.0, 7330.0, Some(75e9), Some(1350.0)),
    seed("USTEC", "Nasdaq 100 Cash Index (US)", "indices", 1250.0, 27550.0, Some(82e9), Some(1250.0)),
    seed("FH_SPX500", "S&P 500 24x5 CFD (US)", "indices", 1100.0, 7300.0, Some(60e9), Some(1100.0)),
    seed("FH_NAS100", "Nasdaq 100 24x5 CFD (US)", "indices", 1020.0, 27410.0, Some(58e9), Some(1020.0)),
    seed("US30", "Dow Jones Cash Index (US)", "indices", 950.0, 49960.0, Some(35e9), Some(950.0)),
    seed("SSEC", "Shanghai Composite (China)", "indices", 900.0, 3610.0, Some(58e9), Some(900.0)),
    seed("N225", "Nikkei 225 (Japan)", "indices", 850.0, 61060.0, Some(42e9), Some(850.0)),
    seed("FH_US30", "Wall Street 30 24x5 CFD (US)", "indices", 820.0, 49740.0, Some(40e9), Some(820.0)),
    seed("FH_HK33", "Hang Seng Index (Hong Kong)", "indices", 760.0, 22700.0, Some(38e9), Some(760.0)),
    seed("DE30", "Germany 40 DAX", "indices", 640.0, 26585.0, Some(26e9), Some(640.0)),
    seed("UK100", "FTSE 100 (UK)", "indices", 600.0, 10955.0, Some(22e9), Some(600.0)),
    seed("FH_JP225", "Nikkei 225 24x5 CFD (Japan)", "indices", 540.0, 60250.0, Some(31e9), Some(540.0)),
    seed("NIFTY50", "Nifty 50 (India)", "indices", 460.0, 25310.0, Some(28e9), Some(460.0)),
    seed("FH_UK100", "UK 100 24x5 CFD (UK)", "indices", 440.0, 10950.0, Some(18e9), Some(440.0)),
    seed("FH_DE30", "Germany 40 24x5 CFD", "indices", 420.0, 26565.0, Some(20e9), Some(420.0)),
    seed("KOSPI", "KOSPI Composite (Korea)", "indices", 410.0, 5178.0, Some(21e9), Some(410.0)),
    seed("FCHI", "CAC 40 (France)", "indices", 390.0, 8362.0, Some(17e9), Some(390.0)),
    seed("ASX200", "ASX 200 (Australia)", "indices", 360.0, 8995.0, Some(14e9), Some(360.0)),
    seed("IHSG", "IHSG Composite (Indonesia)", "indices", 340.0, 5151.0, Some(12e9), Some(340.0)),
    seed("IXIC", "Nasdaq Composite (US)", "indices", 320.0, 24730.0, Some(25e9), Some(320.0)),
    seed("STI", "Straits Times (Singapore)", "indices", 290.0, 4847.0, Some(9.5e9), Some(290.0)),
    seed("RUT", "Russell 2000 (US)", "indices", 280.0, 2645.0, Some(15e9), Some(280.0)),
    seed("VIX", "CBOE Volatility Index", "indices", 250.0, 17.85, Some(18e9), Some(250.0)),
    seed("VXN", "CBOE Nasdaq Volatility", "indices", 210.0, 23.05, Some(10e9), Some(210.0)),
];

fn all_preset_seeds() -> impl Iterator<Item = &'static PresetSeed> {
    IDX_STOCKS_SEEDS
        .iter()
        .chain(CRYPTO_SEEDS.iter())
        .chain(FOREX_METALS_SEEDS.iter())
        .chain(US_STOCKS_SEEDS.iter())
        .chain(CHINA_ADR_SEEDS.iter())
        .chain(INDICES_SEEDS.iter())
}

fn strip_broker_suffix(sym: &str) -> &str {
    let s = sym
        .strip_suffix("_PERP")
        .or_else(|| sym.strip_suffix("_SPOT"))
        .or_else(|| sym.strip_suffix(".PERP"))
        .or_else(|| sym.strip_suffix(".SPOT"))
        .or_else(|| sym.strip_suffix("247M"))
        .or_else(|| sym.strip_suffix("247"))
        .unwrap_or(sym);
    if s.len() == 7 && s.ends_with('M') && s[..6].bytes().all(|b| b.is_ascii_alphabetic()) {
        &s[..6]
    } else {
        s
    }
}

fn is_iso_fx_pair(code: &str) -> bool {
    const CCY: &[&str] = &[
        "USD", "EUR", "GBP", "JPY", "CHF", "AUD", "NZD", "CAD", "SGD", "HKD", "CNH", "CNY", "IDR",
        "KRW", "INR", "MXN", "ZAR", "TRY", "SEK", "NOK", "DKK", "PLN", "THB", "MYR", "PHP", "BRL",
        "HUF", "CZK", "ILS",
    ];
    code.len() == 6
        && code.bytes().all(|b| b.is_ascii_alphabetic())
        && &code[..3] != &code[3..]
        && CCY.contains(&&code[..3])
        && CCY.contains(&&code[3..])
}

pub fn infer_category(raw_cat: &str, symbol: &str) -> &'static str {
    let sym = symbol.trim().to_ascii_uppercase();
    if let Some(found) = all_preset_seeds().find(|s| s.symbol == sym) {
        return found.category;
    }
    let bare = strip_broker_suffix(&sym);
    if let Some(found) = all_preset_seeds().find(|s| s.symbol == bare) {
        return found.category;
    }

    let t = raw_cat.trim().to_ascii_lowercase();
    if t.contains("crypto")
        || sym.ends_with("_PERP")
        || sym.ends_with("_SPOT")
        || bare.ends_with("USDT")
        || bare.ends_with("USDC")
        || bare.ends_with("BUSD")
        || matches!(bare, "BTCUSD" | "ETHUSD" | "SOLUSD" | "XRPUSD" | "BNBUSD" | "ADAUSD" | "DOGEUSD" | "LTCUSD" | "AVAXUSD")
    {
        return "crypto";
    }
    if t.contains("metal")
        || bare.starts_with("XAU")
        || bare.starts_with("XAG")
        || bare.starts_with("XPT")
        || bare.starts_with("XPD")
    {
        return "metals";
    }
    if t.contains("commodity")
        || t.contains("energy")
        || matches!(
            bare,
            "XTIUSD" | "XBRUSD" | "USOIL" | "UKOIL" | "WTI" | "BRENT" | "XNGUSD" | "NAT.GAS" | "NATGAS" | "XCUUSD" | "XALUSD" | "XNIUSD" | "COPPER"
        )
    {
        return "commodities";
    }
    if t.contains("index")
        || t.contains("indices")
        || bare.starts_with("FH_")
        || matches!(
            bare,
            "US100" | "US500" | "US30" | "USTEC" | "SPX500" | "NAS100" | "DE40" | "GER40" | "DE30" | "UK100" | "JP225" | "JPN225" | "HK50" | "AUS200" | "AU200" | "EU50" | "FR40" | "CAC40" | "ES35" | "IT40" | "STOXX50" | "DXY" | "VIX" | "IHSG" | "JKSE" | "NIFTY" | "NIFTY50"
        )
    {
        return "indices";
    }
    if t == "bond"
        || t == "credit"
        || matches!(bare, "US10Y" | "US02Y" | "US05Y" | "US30Y" | "DE10Y" | "JP10Y" | "UK10Y")
        || bare.contains("BOND")
        || bare.contains("TREASURY")
    {
        return "bonds";
    }
    if t == "fund" || t == "etf" || matches!(bare, "SPY" | "QQQ" | "IWM" | "DIA" | "GLD" | "SLV" | "TLT" | "HYG" | "EEM" | "XLK" | "XLF" | "XLE" | "XLV") {
        return "funds";
    }
    if t.contains("forex") || t.contains("fx") || t.contains("currency") || is_iso_fx_pair(bare) {
        return "forex";
    }
    if t.contains("idx") || t.contains("indonesia") || bare.ends_with(".JK") {
        return "stocks_idx";
    }
    if t.contains("china") || t.contains("asia") {
        return "stocks_asia";
    }
    if t.contains("equity") || t.contains("stock") {
        return "stocks_us";
    }
    if bare.len() <= 5 && bare.bytes().all(|b| b.is_ascii_alphabetic()) {
        return "stocks_us";
    }
    "other"
}

pub fn infer_subsector(category: &str, symbol: &str) -> &'static str {
    let bare = strip_broker_suffix(&symbol.trim().to_ascii_uppercase())
        .trim_end_matches(".JK")
        .to_string();
    let s = bare.as_str();
    match category {
        "stocks_us" => {
            if matches!(s, "NVDA" | "AAPL" | "AVGO" | "TSM" | "AMD" | "INTC" | "QCOM" | "AMAT" | "MU" | "ASML" | "MRVL" | "CSCO" | "WDC" | "TEL" | "HPE" | "ARM" | "TXN" | "ADI" | "KLAC" | "LRCX" | "DELL" | "SMCI" | "NXPI") {
                "Electronic technology"
            } else if matches!(s, "MSFT" | "GOOGL" | "GOOG" | "META" | "ORCL" | "CRM" | "NFLX" | "NOW" | "IBM" | "INTU" | "PLTR" | "PANW" | "APP" | "FTNT" | "DDOG" | "ADBE" | "CRWD" | "ADP" | "SNPS" | "CDNS" | "ACN" | "UBER" | "SNOW" | "SHOP" | "SQ" | "MSTR" | "COIN") {
                "Technology services"
            } else if matches!(s, "BRKB" | "BRK.B" | "JPM" | "V" | "MA" | "BAC" | "AXP" | "MS" | "GS" | "BLK" | "SPGI" | "KKR" | "HOOD" | "WFC" | "C" | "SCHW" | "BX" | "ICE" | "CME" | "PYPL") {
                "Finance"
            } else if matches!(s, "LLY" | "UNH" | "NVO" | "JNJ" | "ABBV" | "MRK" | "PFE" | "TMO" | "ABT" | "DHR" | "ISRG" | "AMGN" | "GILD" | "VRTX" | "BMY" | "CVS" | "MDT") {
                "Health technology"
            } else if matches!(s, "AMZN" | "WMT" | "COST" | "PG" | "HD" | "KO" | "PEP" | "DIS" | "TSLA" | "MCD" | "NKE" | "SBUX" | "TGT" | "LOW" | "PM" | "CL" | "MO") {
                "Retail & consumer"
            } else {
                "Energy & industrials"
            }
        }
        "crypto" => {
            if matches!(s, "BTCUSDT" | "ETHUSDT" | "SOLUSDT" | "BNBUSDT" | "XRPUSDT" | "ADAUSDT" | "AVAXUSDT" | "DOTUSDT" | "NEARUSDT" | "APTUSDT" | "SUIUSDT" | "KASUSDT" | "TRXUSDT" | "TONUSDT" | "LTCUSDT" | "BCHUSDT" | "ATOMUSDT" | "ICPUSDT" | "BTCUSD" | "ETHUSD" | "SOLUSD") {
                "Layer 1 & majors"
            } else if matches!(s, "AAVEUSDT" | "UNIUSDT" | "LINKUSDT" | "MKRUSDT" | "RUNEUSDT" | "LDOUSDT" | "CRVUSDT" | "COMPUSDT" | "SUSHIUSDT" | "DYDXUSDT" | "GMXUSDT") {
                "DeFi & infrastructure"
            } else if matches!(s, "ARBUSDT" | "OPUSDT" | "TIAUSDT" | "SEIUSDT" | "FETUSDT" | "RENDERUSDT" | "TAOUSDT" | "INJUSDT" | "POLUSDT" | "MATICUSDT" | "STRKUSDT" | "WLDUSDT") {
                "Layer 2 & AI"
            } else {
                "Perpetuals & alts"
            }
        }
        "stocks_idx" => {
            if matches!(s, "BBCA" | "BBRI" | "BMRI" | "BBNI" | "BRIS" | "ARTO" | "BBTN" | "BDMN" | "BNGA" | "CASA" | "SMMA") {
                "IDX Banking & finance"
            } else if matches!(s, "BYAN" | "AMMN" | "BREN" | "TPIA" | "EMAS" | "AADI" | "ADRO" | "PTBA" | "MEDC" | "ANTM" | "MDKA" | "PGAS" | "MBMA" | "CUAN" | "PTRO" | "PGEO" | "INCO" | "HRUM" | "ENRG" | "BRMS" | "BUMI" | "DOID" | "INDY" | "ITMG" | "ESSA") {
                "IDX Energy & mining"
            } else if matches!(s, "TLKM" | "MORA" | "DCII" | "ISAT" | "EXCL" | "TOWR" | "TBIG" | "GOTO" | "BUKA") {
                "IDX Infra & digital"
            } else if matches!(s, "ICBP" | "INDF" | "KLBF" | "UNVR" | "CPIN" | "MYOR" | "CMRY" | "GGRM" | "HMSP" | "SILO" | "MIKA" | "HEAL" | "ACES" | "MAPI" | "SRAJ") {
                "IDX Consumer & health"
            } else {
                "IDX Property & industrial"
            }
        }
        "forex" => {
            if matches!(s, "EURUSD" | "USDJPY" | "GBPUSD" | "AUDUSD" | "USDCAD" | "USDCHF" | "NZDUSD") {
                "Forex majors"
            } else {
                "Forex crosses"
            }
        }
        "metals" => "Precious metals",
        "commodities" => "Energy & commodities",
        _ => group_label(category),
    }
}

pub fn group_label(category: &str) -> &'static str {
    match category {
        "crypto" => "Crypto",
        "forex" => "Forex",
        "metals" => "Metals",
        "commodities" => "Commodities",
        "indices" => "Indices",
        "stocks_idx" => "Indonesia equities",
        "stocks_asia" => "Asia equities",
        "stocks_us" => "US equities",
        "bonds" => "Bonds & credit",
        "funds" => "Funds & benchmarks",
        _ => "Other instruments",
    }
}

fn find_preset_seed(sym: &str) -> Option<&'static PresetSeed> {
    all_preset_seeds().find(|s| s.symbol.eq_ignore_ascii_case(sym))
}

fn symbol_lookup_keys(sym: &str) -> Vec<String> {
    let up = sym.trim().to_ascii_uppercase();
    let mut keys = Vec::with_capacity(6);
    keys.push(up.clone());
    keys.push(format!("{up}_PERP"));
    keys.push(format!("{up}_SPOT"));
    if up == "BRKB" {
        keys.push("BRK.B".to_string());
        keys.push("BRK-B".to_string());
    }
    if let Some(base) = up.strip_suffix(".JK") {
        if !base.is_empty() {
            keys.push(base.to_string());
        }
    } else if up.len() == 4
        && up.bytes().all(|b| b.is_ascii_alphabetic())
        && IDX_STOCKS_SEEDS.iter().any(|s| s.symbol == up)
    {
        keys.push(format!("{up}.JK"));
    }
    keys
}

fn find_tick<'a>(ticks: &'a HashMap<String, MarketTick>, sym: &str) -> Option<&'a MarketTick> {
    for key in symbol_lookup_keys(sym) {
        if let Some(t) = ticks.get(&key) {
            return Some(t);
        }
    }
    ticks
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(sym))
        .map(|(_, v)| v)
}

fn find_row<'a>(rows: &'a [WatchlistRow], sym: &str) -> Option<&'a WatchlistRow> {
    let keys = symbol_lookup_keys(sym);
    rows.iter()
        .find(|r| keys.iter().any(|k| r.symbol.eq_ignore_ascii_case(k)))
}

fn find_daily_entry<'a>(
    daily_cache: &'a HashMap<String, DailyChangeCacheEntry>,
    sym: &str,
) -> Option<&'a DailyChangeCacheEntry> {
    for key in symbol_lookup_keys(sym) {
        if let Some(e) = daily_cache.get(&key) {
            return Some(e);
        }
    }
    None
}

fn filter_matches_category(filter: HeatmapMarketFilter, category: &str, in_watchlist: bool) -> bool {
    match filter {
        HeatmapMarketFilter::All => true,
        HeatmapMarketFilter::Watchlist => in_watchlist,
        HeatmapMarketFilter::Us => category == "stocks_us",
        HeatmapMarketFilter::China => category == "stocks_asia",
        HeatmapMarketFilter::Indices => category == "indices",
        HeatmapMarketFilter::Idx => category == "stocks_idx",
        HeatmapMarketFilter::Crypto => category == "crypto",
        HeatmapMarketFilter::Forex => {
            matches!(category, "forex" | "metals" | "commodities")
        }
    }
}

pub fn build_heatmap_items(
    state: &HeatmapViewState,
    watchlist_rows: &[WatchlistRow],
    daily_cache: &HashMap<String, DailyChangeCacheEntry>,
    ticks: &HashMap<String, MarketTick>,
    catalog_symbols: &[String],
    active_symbol: &str,
) -> Vec<FullHeatmapItem> {
    let mut watched_syms: HashSet<String> = watchlist_rows
        .iter()
        .map(|r| r.symbol.trim().to_ascii_uppercase())
        .collect();
    if watched_syms.is_empty() {
        for &sym in crate::shell::PRIORITY_SYMBOLS {
            watched_syms.insert(sym.trim().to_ascii_uppercase());
        }
    }
    if !active_symbol.trim().is_empty() {
        watched_syms.insert(active_symbol.trim().to_ascii_uppercase());
    }

    let mut all_symbols: BTreeMap<String, String> = BTreeMap::new();
    for seed in all_preset_seeds() {
        all_symbols
            .entry(seed.symbol.to_string())
            .or_insert_with(|| seed.symbol.to_string());
    }
    for row in watchlist_rows {
        let up = row.symbol.trim().to_ascii_uppercase();
        if !up.is_empty() {
            all_symbols.entry(up.clone()).or_insert(up);
        }
    }
    for sym in ticks.keys() {
        let up = sym.trim().to_ascii_uppercase();
        if !up.is_empty() {
            all_symbols.entry(up.clone()).or_insert(up);
        }
    }
    for sym in catalog_symbols {
        let up = sym.trim().to_ascii_uppercase();
        if !up.is_empty() {
            all_symbols.entry(up.clone()).or_insert(up);
        }
    }

    let q = state.search.trim().to_ascii_uppercase();
    let mut items = Vec::new();
    let mut seen_base = HashSet::new();

    for sym in all_symbols.into_keys() {
        // Avoid duplicating e.g. BTCUSDT_PERP alongside preset BTCUSDT unless it's distinct.
        let bare = sym
            .strip_suffix("_PERP")
            .or_else(|| sym.strip_suffix("_SPOT"))
            .unwrap_or(&sym);
        if bare != sym && find_preset_seed(bare).is_some() {
            continue;
        }
        if !seen_base.insert(sym.clone()) {
            continue;
        }

        let seed = find_preset_seed(&sym);
        let row = find_row(watchlist_rows, &sym);
        let tick = find_tick(ticks, &sym);

        let category = seed
            .map(|s| s.category)
            .unwrap_or_else(|| infer_category(row.map(|r| r.category.as_str()).unwrap_or(""), &sym));

        if let Some(focused) = state.focused_group.as_deref() {
            if category != focused {
                continue;
            }
        }

        let subsector = infer_subsector(category, &sym);
        if let Some(focused_sub) = state.focused_subsector.as_deref() {
            if subsector != focused_sub {
                continue;
            }
        }

        let in_watchlist = symbol_lookup_keys(&sym)
            .iter()
            .any(|k| watched_syms.contains(k));
        if !filter_matches_category(state.filter, category, in_watchlist) {
            continue;
        }

        let name = seed
            .map(|s| s.name.to_string())
            .or_else(|| row.map(|r| r.name.clone()).filter(|n| !n.is_empty()))
            .unwrap_or_else(|| sym.clone());

        if !q.is_empty() {
            let (disp_base, _) = format_display_symbol(&sym);
            let compact_label = heatmap_tile_label(&sym, 0.0);
            if !sym.contains(&q)
                && !name.to_ascii_uppercase().contains(&q)
                && !subsector.to_ascii_uppercase().contains(&q)
                && !disp_base.to_ascii_uppercase().contains(&q)
                && !compact_label.to_ascii_uppercase().contains(&q)
            {
                continue;
            }
        }

        let price = tick
            .map(|t| t.p)
            .filter(|p| p.is_finite() && *p > 0.0)
            .or_else(|| row.map(|r| r.last).filter(|p| p.is_finite() && *p > 0.0))
            .or_else(|| seed.map(|s| s.price));

        let daily_chg = price.and_then(|valid_price| {
            find_daily_entry(daily_cache, &sym)
                .and_then(|entry| entry.baseline_close)
                .and_then(|base| {
                    orca_core::daily_change::pct_change_from_baseline(valid_price, base)
                })
        });

        let change_pct = tick
            .and_then(|t| t.chg24)
            .filter(|c| c.is_finite())
            .or_else(|| daily_chg.filter(|c| c.is_finite()))
            .or_else(|| row.and_then(|r| r.pct_24h).filter(|c| c.is_finite()));

        if state.live_only && change_pct.is_none() {
            continue;
        }

        let volume_24h = row
            .and_then(|r| r.volume_24h)
            .filter(|v| v.is_finite() && *v > 0.0)
            .or_else(|| seed.and_then(|s| s.volume_24h));
        let market_cap = seed.and_then(|s| s.market_cap);
        let base_val = seed
            .map(|s| s.value)
            .or_else(|| volume_24h.map(|v| (v / 1e6).max(2.0)))
            .unwrap_or_else(|| {
                if change_pct.is_some() {
                    6.0
                } else {
                    2.5
                }
            });

        items.push(FullHeatmapItem {
            symbol: sym,
            name,
            category: category.to_string(),
            subsector: subsector.to_string(),
            value: base_val,
            price,
            change_pct,
            volume_24h,
            market_cap,
        });
    }

    match state.sizing {
        HeatmapSizingMetric::Equal => {
            for it in &mut items {
                it.value = 1.0;
            }
        }
        HeatmapSizingMetric::Volatility => {
            for it in &mut items {
                it.value = it
                    .change_pct
                    .filter(|c| c.is_finite())
                    .map(|c| c.abs().max(0.15))
                    .unwrap_or(0.15);
            }
        }
        HeatmapSizingMetric::Volume24h => {
            let min_vol = items
                .iter()
                .filter_map(|it| it.volume_24h.filter(|v| v.is_finite() && *v > 0.0))
                .fold(f64::INFINITY, f64::min);
            let fallback = if min_vol.is_finite() { min_vol } else { 1.0 };
            for it in &mut items {
                it.value = it
                    .volume_24h
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(fallback);
            }
        }
        HeatmapSizingMetric::Rank => {
            let mut by_cat: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for (idx, it) in items.iter().enumerate() {
                by_cat.entry(it.category.clone()).or_default().push(idx);
            }

            for indices in by_cat.values() {
                let mut anchored = Vec::new();
                let mut tail = Vec::new();
                for &idx in indices {
                    let it = &items[idx];
                    if it.market_cap.is_some() || find_preset_seed(&it.symbol).is_some() {
                        anchored.push(idx);
                    } else {
                        tail.push(idx);
                    }
                }

                let mut anchored_sum = 0.0_f64;
                let mut min_anchored = f64::INFINITY;
                for &idx in &anchored {
                    let raw = items[idx].market_cap.unwrap_or(items[idx].value).max(0.5);
                    let w = raw.powf(0.90);
                    items[idx].value = w;
                    anchored_sum += w;
                    min_anchored = min_anchored.min(w);
                }

                if tail.is_empty() {
                    continue;
                }

                tail.sort_by(|&ia, &ib| {
                    let a = &items[ia];
                    let b = &items[ib];
                    let a_has_pct = a.change_pct.is_some();
                    let b_has_pct = b.change_pct.is_some();
                    let a_vol = a.volume_24h.filter(|v| v.is_finite() && *v > 0.0);
                    let b_vol = b.volume_24h.filter(|v| v.is_finite() && *v > 0.0);
                    let a_tier = match (a_has_pct && a_vol.is_some(), a_has_pct, a.price.is_some()) {
                        (true, _, _) => 0u8,
                        (_, true, _) => 1u8,
                        (_, _, true) => 2u8,
                        _ => 3u8,
                    };
                    let b_tier = match (b_has_pct && b_vol.is_some(), b_has_pct, b.price.is_some()) {
                        (true, _, _) => 0u8,
                        (_, true, _) => 1u8,
                        (_, _, true) => 2u8,
                        _ => 3u8,
                    };
                    a_tier
                        .cmp(&b_tier)
                        .then_with(|| match a_tier {
                            0 => b_vol
                                .unwrap_or(0.0)
                                .partial_cmp(&a_vol.unwrap_or(0.0))
                                .unwrap_or(std::cmp::Ordering::Equal),
                            1 => b
                                .change_pct
                                .unwrap_or(0.0)
                                .abs()
                                .partial_cmp(&a.change_pct.unwrap_or(0.0).abs())
                                .unwrap_or(std::cmp::Ordering::Equal)
                                .then_with(|| {
                                    b.price
                                        .unwrap_or(0.0)
                                        .partial_cmp(&a.price.unwrap_or(0.0))
                                        .unwrap_or(std::cmp::Ordering::Equal)
                                }),
                            2 => b
                                .price
                                .unwrap_or(0.0)
                                .partial_cmp(&a.price.unwrap_or(0.0))
                                .unwrap_or(std::cmp::Ordering::Equal),
                            _ => std::cmp::Ordering::Equal,
                        })
                        .then_with(|| a.symbol.cmp(&b.symbol))
                });

                let tail_anchor = if min_anchored.is_finite() {
                    (min_anchored * 0.70).max(2.0)
                } else {
                    40.0 * 0.70
                };
                let any_tail_live = tail.iter().any(|&idx| items[idx].change_pct.is_some());
                let mut raw_weights = Vec::with_capacity(tail.len());
                let mut tail_sum = 0.0_f64;
                for (k, &idx) in tail.iter().enumerate() {
                    let decay = (tail_anchor / (1.0 + (k as f64) * 0.16).powf(1.30)).max(0.05);
                    let boost = if items[idx].change_pct.is_some() {
                        1.35
                    } else {
                        1.0
                    };
                    let w = decay * boost;
                    raw_weights.push(w);
                    tail_sum += w;
                }

                let scale = if anchored_sum > 0.0 && tail_sum > 0.0 {
                    let budget_ratio = if any_tail_live { 0.18 } else { 0.12 };
                    let max_tail_budget = anchored_sum * budget_ratio;
                    if tail_sum > max_tail_budget {
                        max_tail_budget / tail_sum
                    } else {
                        1.0
                    }
                } else {
                    1.0
                };
                for (idx, w) in tail.into_iter().zip(raw_weights) {
                    items[idx].value = (w * scale).max(1e-4);
                }
            }
        }
    }

    items.sort_by(|a, b| {
        b.value
            .partial_cmp(&a.value)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.symbol.cmp(&b.symbol))
    });
    items
}

pub fn compute_squarified_treemap_raw(
    items: &[FullHeatmapItem],
    width: f32,
    height: f32,
) -> Vec<FullTreemapNode> {
    if items.is_empty() || width <= 0.0 || height <= 0.0 {
        return Vec::new();
    }

    let mut sorted: Vec<FullHeatmapItem> = items
        .iter()
        .filter(|it| it.value.is_finite() && it.value > 0.0)
        .cloned()
        .collect();
    if sorted.is_empty() {
        return Vec::new();
    }
    sorted.sort_by(|a, b| {
        b.value
            .partial_cmp(&a.value)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.symbol.cmp(&b.symbol))
    });

    let total_val: f64 = sorted.iter().map(|it| it.value).sum();
    let total_area = (width as f64) * (height as f64);
    let areas: Vec<(FullHeatmapItem, f64)> = sorted
        .into_iter()
        .map(|it| {
            let area = (it.value / total_val.max(1e-9)) * total_area;
            (it, area)
        })
        .collect();

    #[derive(Clone, Copy)]
    struct WorkRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    }

    fn worst_ratio(row: &[(FullHeatmapItem, f64)], side: f64) -> f64 {
        if row.is_empty() || side <= 0.0 {
            return f64::INFINITY;
        }
        let s: f64 = row.iter().map(|(_, a)| *a).sum();
        if s <= 0.0 {
            return f64::INFINITY;
        }
        let l_sq = side * side;
        let s_sq = s * s;
        let mut worst = 0.0_f64;
        for (_, a) in row {
            let area = a.max(0.0001);
            let r = ((l_sq * area) / s_sq).max(s_sq / (l_sq * area));
            if r > worst {
                worst = r;
            }
        }
        worst
    }

    fn layout_row(
        row: &[(FullHeatmapItem, f64)],
        rect: WorkRect,
        bounds_w: f32,
        bounds_h: f32,
        out: &mut Vec<FullTreemapNode>,
    ) -> WorkRect {
        if row.is_empty() {
            return rect;
        }
        let is_horizontal = rect.w <= rect.h;
        let s: f64 = row.iter().map(|(_, a)| *a).sum();
        let len = if is_horizontal { rect.w } else { rect.h };
        let thickness = if len > 0.0 { s / len } else { 0.0 };

        if is_horizontal {
            let mut cur_x = rect.x;
            for (i, (item, area)) in row.iter().enumerate() {
                let is_last = i + 1 == row.len();
                let w = if is_last || thickness <= 0.0 {
                    (rect.x + rect.w - cur_x).max(0.0)
                } else {
                    area / thickness
                };
                let nx = (cur_x as f32).clamp(0.0, (bounds_w - 0.5).max(0.0));
                let ny = (rect.y as f32).clamp(0.0, (bounds_h - 0.5).max(0.0));
                let nw = (w as f32).clamp(0.5, (bounds_w - nx).max(0.5));
                let nh = (thickness as f32).clamp(0.5, (bounds_h - ny).max(0.5));
                out.push(FullTreemapNode {
                    item: item.clone(),
                    x: nx,
                    y: ny,
                    width: nw,
                    height: nh,
                });
                cur_x += w;
            }
            WorkRect {
                x: rect.x,
                y: rect.y + thickness,
                w: rect.w,
                h: (rect.h - thickness).max(0.0),
            }
        } else {
            let mut cur_y = rect.y;
            for (i, (item, area)) in row.iter().enumerate() {
                let is_last = i + 1 == row.len();
                let h = if is_last || thickness <= 0.0 {
                    (rect.y + rect.h - cur_y).max(0.0)
                } else {
                    area / thickness
                };
                let nx = (rect.x as f32).clamp(0.0, (bounds_w - 0.5).max(0.0));
                let ny = (cur_y as f32).clamp(0.0, (bounds_h - 0.5).max(0.0));
                let nw = (thickness as f32).clamp(0.5, (bounds_w - nx).max(0.5));
                let nh = (h as f32).clamp(0.5, (bounds_h - ny).max(0.5));
                out.push(FullTreemapNode {
                    item: item.clone(),
                    x: nx,
                    y: ny,
                    width: nw,
                    height: nh,
                });
                cur_y += h;
            }
            WorkRect {
                x: rect.x + thickness,
                y: rect.y,
                w: (rect.w - thickness).max(0.0),
                h: rect.h,
            }
        }
    }

    let mut nodes = Vec::with_capacity(areas.len());
    let mut remaining = WorkRect {
        x: 0.0,
        y: 0.0,
        w: width as f64,
        h: height as f64,
    };
    let mut current_row: Vec<(FullHeatmapItem, f64)> = Vec::new();

    for entry in areas {
        let side = remaining.w.min(remaining.h);
        if current_row.is_empty() {
            current_row.push(entry);
        } else {
            let cur_worst = worst_ratio(&current_row, side);
            let mut with_next = current_row.clone();
            with_next.push(entry.clone());
            let next_worst = worst_ratio(&with_next, side);
            if next_worst <= cur_worst {
                current_row = with_next;
            } else {
                remaining = layout_row(&current_row, remaining, width, height, &mut nodes);
                current_row = vec![entry];
            }
        }
    }

    if !current_row.is_empty() {
        layout_row(&current_row, remaining, width, height, &mut nodes);
    }

    nodes
}

pub fn compute_spiral_treemap(
    items: &[FullHeatmapItem],
    width: f32,
    height: f32,
) -> Vec<FullTreemapNode> {
    if items.is_empty() || width <= 0.0 || height <= 0.0 {
        return Vec::new();
    }
    let mut sorted: Vec<FullHeatmapItem> = items
        .iter()
        .filter(|it| it.value.is_finite() && it.value > 0.0)
        .cloned()
        .collect();
    if sorted.is_empty() {
        return Vec::new();
    }
    sorted.sort_by(|a, b| {
        b.value
            .partial_cmp(&a.value)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.symbol.cmp(&b.symbol))
    });

    let mut nodes = Vec::with_capacity(sorted.len());
    let mut rx = 0.0_f32;
    let mut ry = 0.0_f32;
    let mut rw = width;
    let mut rh = height;
    let mut index = 0usize;
    let mut turn = 0usize;

    while index < sorted.len() && rw > 0.0 && rh > 0.0 {
        if sorted.len() - index <= 8 || rw.min(rh) < 48.0 {
            for mut tail_node in compute_squarified_treemap_raw(&sorted[index..], rw, rh) {
                tail_node.x += rx;
                tail_node.y += ry;
                nodes.push(tail_node);
            }
            break;
        }

        let vertical = turn % 2 == 0;
        let span = if vertical { rh } else { rw };
        let remaining_weight: f64 = sorted[index..].iter().map(|it| it.value).sum();
        let mut count = 1usize;
        while count < 6 && index + count < sorted.len().saturating_sub(8) {
            let weight: f64 = sorted[index..index + count].iter().map(|it| it.value).sum();
            let thickness =
                (weight / remaining_weight.max(1e-9)) * (if vertical { rw } else { rh }) as f64;
            if (span as f64) * (sorted[index + count - 1].value / weight.max(1e-9))
                <= thickness * 1.5
            {
                break;
            }
            count += 1;
        }

        let strip = &sorted[index..index + count];
        let weight: f64 = strip.iter().map(|it| it.value).sum();
        let thickness = ((weight / remaining_weight.max(1e-9))
            * (if vertical { rw } else { rh }) as f64) as f32;
        let mut offset = 0.0_f32;

        for (i, item) in strip.iter().enumerate() {
            let length = if i + 1 == strip.len() {
                (span - offset).max(0.0)
            } else {
                span * ((item.value / weight.max(1e-9)) as f32)
            };
            let x = match turn % 4 {
                0 => rx,
                2 => rx + rw - thickness,
                1 => rx + offset,
                _ => rx + rw - offset - length,
            };
            let y = match turn % 4 {
                1 => ry,
                3 => ry + rh - thickness,
                0 => ry + offset,
                _ => ry + rh - offset - length,
            };
            nodes.push(FullTreemapNode {
                item: item.clone(),
                x,
                y,
                width: (if vertical { thickness } else { length }).max(1.0),
                height: (if vertical { length } else { thickness }).max(1.0),
            });
            offset += length;
        }

        match turn % 4 {
            0 => {
                rx += thickness;
                rw = (rw - thickness).max(0.0);
            }
            1 => {
                ry += thickness;
                rh = (rh - thickness).max(0.0);
            }
            2 => {
                rw = (rw - thickness).max(0.0);
            }
            _ => {
                rh = (rh - thickness).max(0.0);
            }
        }
        index += count;
        turn += 1;
    }

    nodes
}

fn compute_treemap_by_key<F, L>(
    items: &[FullHeatmapItem],
    width: f32,
    height: f32,
    mode: HeatmapLayoutMode,
    group_exp: f64,
    key_fn: F,
    label_fn: L,
) -> (Vec<MarketGroupRect>, Vec<FullTreemapNode>)
where
    F: Fn(&FullHeatmapItem) -> String,
    L: Fn(&str) -> String,
{
    if items.is_empty() || width <= 0.0 || height <= 0.0 {
        return (Vec::new(), Vec::new());
    }

    if mode == HeatmapLayoutMode::Flat {
        let nodes = compute_squarified_treemap_raw(items, width, height);
        return (Vec::new(), nodes);
    }

    let mut by_key: BTreeMap<String, Vec<FullHeatmapItem>> = BTreeMap::new();
    for item in items {
        by_key
            .entry(key_fn(item))
            .or_default()
            .push(item.clone());
    }

    let parent_items: Vec<FullHeatmapItem> = by_key
        .iter()
        .map(|(k, list)| {
            let sum = list
                .iter()
                .map(|it| it.value)
                .filter(|v| v.is_finite() && *v > 0.0)
                .sum::<f64>()
                .max(1e-6);
            FullHeatmapItem {
                symbol: k.clone(),
                name: label_fn(k),
                category: k.clone(),
                subsector: k.clone(),
                value: sum.powf(group_exp),
                price: None,
                change_pct: None,
                volume_24h: None,
                market_cap: None,
            }
        })
        .collect();

    let parent_rects = compute_squarified_treemap_raw(&parent_items, width, height);
    let mut groups = Vec::with_capacity(parent_rects.len());
    let mut nodes = Vec::with_capacity(items.len());

    for parent in parent_rects {
        let Some(cat_items) = by_key.get(&parent.item.symbol) else {
            continue;
        };
        let inset = 3.0_f32;
        let header = if parent.height >= 58.0 {
            24.0
        } else if parent.height >= 34.0 {
            16.0
        } else {
            0.0
        };
        let inner_w = (parent.width - inset * 2.0).max(0.0);
        let inner_h = (parent.height - header - inset * 2.0).max(0.0);

        groups.push(MarketGroupRect {
            category: parent.item.symbol.clone(),
            label: parent.item.name.clone(),
            x: parent.x,
            y: parent.y,
            width: parent.width,
            height: parent.height,
            count: cat_items.len(),
        });

        if inner_w <= 1.0 || inner_h <= 1.0 {
            continue;
        }

        let inner_nodes = match mode {
            HeatmapLayoutMode::Spiral => compute_spiral_treemap(cat_items, inner_w, inner_h),
            HeatmapLayoutMode::Squarified | HeatmapLayoutMode::Flat => {
                compute_squarified_treemap_raw(cat_items, inner_w, inner_h)
            }
        };
        for mut n in inner_nodes {
            n.x += parent.x + inset;
            n.y += parent.y + header + inset;
            nodes.push(n);
        }
    }

    (groups, nodes)
}

pub fn compute_grouped_heatmap_layout(
    items: &[FullHeatmapItem],
    width: f32,
    height: f32,
    mode: HeatmapLayoutMode,
) -> (Vec<MarketGroupRect>, Vec<FullTreemapNode>) {
    compute_treemap_by_key(
        items,
        width,
        height,
        mode,
        0.68,
        |it| it.category.clone(),
        |k| group_label(k).to_string(),
    )
}

pub fn tradingview_tile_colors_for_scale(
    change_pct: Option<f64>,
    scale_pct: f64,
    theme: &OrcaTheme,
) -> (Color32, Color32) {
    let rgb = |r: u8, g: u8, b: u8| Color32::from_rgb(r, g, b);
    let is_light = theme.resolved() == ResolvedTheme::Light;
    let neutral = if is_light {
        (rgb(0xc1, 0xc4, 0xcd), rgb(0x13, 0x17, 0x22))
    } else {
        (rgb(0x36, 0x3a, 0x45), rgb(0xd1, 0xd4, 0xdc))
    };
    let Some(p) = change_pct.filter(|v| v.is_finite()) else {
        return neutral;
    };
    let s = if scale_pct.is_finite() && scale_pct > 0.0 {
        scale_pct
    } else {
        3.0
    };
    let ratio = p / s;
    if ratio.abs() < 0.05 {
        neutral
    } else if ratio <= -1.0 {
        (rgb(0x99, 0x1f, 0x29), Color32::WHITE)
    } else if ratio <= -0.45 {
        (rgb(0xd9, 0x2d, 0x3b), Color32::WHITE)
    } else if ratio < 0.0 {
        (rgb(0xc7, 0x4a, 0x53), Color32::WHITE)
    } else if ratio < 0.45 {
        (rgb(0x25, 0x85, 0x5a), Color32::WHITE)
    } else if ratio < 1.0 {
        (rgb(0x08, 0x7a, 0x53), Color32::WHITE)
    } else {
        (rgb(0x05, 0x5e, 0x38), Color32::WHITE)
    }
}

fn legend_stops_for_scale(scale: f64, is_light: bool) -> [(String, Color32); 7] {
    let neutral = if is_light {
        Color32::from_rgb(0xc1, 0xc4, 0xcd)
    } else {
        Color32::from_rgb(0x36, 0x3a, 0x45)
    };
    let fmt = |v: f64| {
        if (v - v.round()).abs() < 0.05 {
            format!("{v:+.0}%")
        } else {
            format!("{v:+.1}%")
        }
    };
    [
        (fmt(-scale), Color32::from_rgb(0x99, 0x1f, 0x29)),
        (fmt(-scale * 0.66), Color32::from_rgb(0xd9, 0x2d, 0x3b)),
        (fmt(-scale * 0.33), Color32::from_rgb(0xc7, 0x4a, 0x53)),
        ("0%".to_string(), neutral),
        (fmt(scale * 0.33), Color32::from_rgb(0x25, 0x85, 0x5a)),
        (fmt(scale * 0.66), Color32::from_rgb(0x08, 0x7a, 0x53)),
        (fmt(scale), Color32::from_rgb(0x05, 0x5e, 0x38)),
    ]
}

fn format_tile_price(price: f64, category: &str) -> String {
    if category == "stocks_idx" {
        return format!("{:.0}", price.round());
    }
    crate::shell::format_price(price)
}

fn format_compact_cap(val: f64) -> String {
    if !val.is_finite() || val <= 0.0 {
        return "—".to_string();
    }
    if val >= 1e12 {
        format!("{:.2}T", val / 1e12)
    } else if val >= 1e9 {
        format!("{:.2}B", val / 1e9)
    } else if val >= 1e6 {
        format!("{:.2}M", val / 1e6)
    } else if val >= 1e3 {
        format!("{:.1}K", val / 1e3)
    } else {
        format!("{val:.2}")
    }
}

fn heat_pill_btn<'a>(theme: &OrcaTheme, label: &'a str, active: bool) -> Button<'a> {
    let (fg, bg) = if active {
        (theme.primary_btn_fg(), theme.primary_btn_bg())
    } else {
        (theme.text_2(), theme.bar())
    };
    Button::new(RichText::new(label).size(11.0).strong().color(fg))
        .fill(bg)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(8))
        .min_size(vec2(32.0, 26.0))
}

#[allow(clippy::too_many_arguments)]
pub fn render_heatmap_view(
    ui: &mut egui::Ui,
    theme: &OrcaTheme,
    state: &mut HeatmapViewState,
    watchlist_rows: &[WatchlistRow],
    daily_cache: &HashMap<String, DailyChangeCacheEntry>,
    ticks: &HashMap<String, MarketTick>,
    catalog_symbols: &[String],
    active_symbol: &str,
    logos: &mut SymbolLogoCache,
) -> Vec<HeatmapViewAction> {
    let mut actions = Vec::new();
    let items = build_heatmap_items(
        state,
        watchlist_rows,
        daily_cache,
        ticks,
        catalog_symbols,
        active_symbol,
    );

    let mut advancing = 0usize;
    let mut declining = 0usize;
    let mut unavailable = 0usize;
    for item in &items {
        match item.change_pct.filter(|c| c.is_finite()) {
            Some(c) if c > 0.0 => advancing += 1,
            Some(c) if c < 0.0 => declining += 1,
            _ => unavailable += 1,
        }
    }

    // Row 1: TradingView-style Header
    let bar_h = 38.0;
    let bar_w = ui.available_width().max(1.0);
    let (bar_rect, _) = ui.allocate_exact_size(vec2(bar_w, bar_h), Sense::hover());
    ui.painter()
        .rect_filled(bar_rect, CornerRadius::ZERO, theme.panel());

    let mut bar_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("f3_heatmap_toolbar")
            .max_rect(bar_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    bar_ui.set_clip_rect(bar_rect.intersect(ui.clip_rect()));
    bar_ui.spacing_mut().item_spacing.x = 10.0;
    bar_ui.add_space(12.0);
    bar_ui.label(
        RichText::new("MARKET HEATMAP")
            .size(15.5)
            .strong()
            .color(theme.text()),
    );
    Frame::NONE
        .fill(theme.bar())
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .show(&mut bar_ui, |ui| {
            ui.label(
                RichText::new(format!("{} pairs", items.len()))
                    .size(10.5)
                    .strong()
                    .color(theme.text_2()),
            );
        });
    if bar_w >= 860.0 {
        bar_ui.label(
            RichText::new(format!("▲ {advancing}"))
                .size(10.5)
                .strong()
                .monospace()
                .color(theme.up()),
        );
        bar_ui.label(
            RichText::new(format!("▼ {declining}"))
                .size(10.5)
                .strong()
                .monospace()
                .color(theme.down()),
        );
        if unavailable > 0 {
            bar_ui.label(
                RichText::new(format!("N/A {unavailable}"))
                    .size(10.0)
                    .monospace()
                    .color(theme.muted()),
            );
        }
    }

    bar_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.add_space(12.0);
        ui.spacing_mut().item_spacing.x = 8.0;

        let screener_btn = Button::new(
            RichText::new("Open in Screener")
                .size(11.0)
                .strong()
                .color(theme.text()),
        )
        .fill(theme.bar())
        .stroke(Stroke::new(1.0, theme.line()))
        .corner_radius(CornerRadius::same(8))
        .min_size(vec2(0.0, 26.0));
        if ui
            .add(screener_btn)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            actions.push(HeatmapViewAction::OpenScreener);
        }

        Frame::NONE
            .fill(theme.bar())
            .stroke(Stroke::new(1.0, theme.line()))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if !state.search.is_empty()
                        && ui
                            .add(
                                Button::new(
                                    RichText::new("×")
                                        .size(11.5)
                                        .color(theme.muted()),
                                )
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    {
                        state.search.clear();
                    }
                    ui.add(
                        TextEdit::singleline(&mut state.search)
                            .frame(Frame::NONE)
                            .desired_width(140.0)
                            .hint_text("Search pair…")
                            .font(FontId::proportional(11.5)),
                    );
                });
            });
    });

    // Row 2: Clean Filter Controls Bar
    Frame::NONE
        .fill(theme.panel())
        .stroke(Stroke::NONE)
        .inner_margin(Margin::symmetric(12, 4))
        .show(ui, |ui| {
            let strip_w = ui.available_width().max(1.0);
            ui.set_width(strip_w);
            ui.set_max_width(strip_w);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                if strip_w >= 1120.0 {
                    for filter in HeatmapMarketFilter::ALL {
                        let active = state.filter == filter && state.focused_group.is_none();
                        if ui
                            .add(heat_pill_btn(theme, filter.label(), active))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            state.filter = filter;
                            state.focused_group = None;
                            state.focused_subsector = None;
                            state.zoom = 1.0;
                            state.pan = Vec2::ZERO;
                        }
                    }
                } else {
                    let prev_filter = state.filter;
                    egui::ComboBox::from_id_salt("f3_heatmap_universe_combo")
                        .selected_text(RichText::new(state.filter.label()).size(11.0).strong())
                        .width(126.0)
                        .show_ui(ui, |ui| {
                            for filter in HeatmapMarketFilter::ALL {
                                ui.selectable_value(&mut state.filter, filter, filter.label());
                            }
                        });
                    if state.filter != prev_filter {
                        state.focused_group = None;
                        state.focused_subsector = None;
                        state.zoom = 1.0;
                        state.pan = Vec2::ZERO;
                    }
                }

                ui.add_space(6.0);
                egui::ComboBox::from_id_salt("f3_heatmap_sizing_combo")
                    .selected_text(RichText::new(state.sizing.label()).size(11.0))
                    .width(128.0)
                    .show_ui(ui, |ui| {
                        for opt in HeatmapSizingMetric::ALL {
                            ui.selectable_value(&mut state.sizing, opt, opt.label());
                        }
                    });

                egui::ComboBox::from_id_salt("f3_heatmap_scale_combo")
                    .selected_text(
                        RichText::new(format!("Change ±{:.1}%", state.scale_pct)).size(11.0),
                    )
                    .width(114.0)
                    .show_ui(ui, |ui| {
                        for scale in SCALE_OPTIONS {
                            ui.selectable_value(
                                &mut state.scale_pct,
                                scale,
                                format!("Change 24h ±{scale:.1}%"),
                            );
                        }
                    });

                egui::ComboBox::from_id_salt("f3_heatmap_layout_combo")
                    .selected_text(RichText::new(state.layout.label()).size(11.0))
                    .width(126.0)
                    .show_ui(ui, |ui| {
                        for opt in HeatmapLayoutMode::ALL {
                            ui.selectable_value(&mut state.layout, opt, opt.label());
                        }
                    });

                if ui
                    .add(heat_pill_btn(theme, "Live % only", state.live_only))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Hide pairs without live 24h change yet")
                    .clicked()
                {
                    state.live_only = !state.live_only;
                    state.zoom = 1.0;
                    state.pan = Vec2::ZERO;
                }
            });
        });

    let sep_r = ui.available_rect_before_wrap();
    ui.painter().rect_filled(
        Rect::from_min_size(sep_r.min, vec2(sep_r.width(), 1.0)),
        CornerRadius::ZERO,
        theme.line(),
    );

    // Optional interactive Breadcrumb Bar when drilled into a sector or sub-sector
    let drilled = state.focused_group.is_some()
        || state.focused_subsector.is_some()
        || !matches!(state.filter, HeatmapMarketFilter::All | HeatmapMarketFilter::Watchlist);
    if drilled {
        Frame::NONE
            .fill(theme.panel())
            .inner_margin(Margin::symmetric(12, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let all_btn = Button::new(
                        RichText::new("‹ All")
                            .size(11.5)
                            .strong()
                            .color(theme.s1()),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(6));
                    if ui
                        .add(all_btn)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        state.filter = HeatmapMarketFilter::All;
                        state.focused_group = None;
                        state.focused_subsector = None;
                        state.zoom = 1.0;
                        state.pan = Vec2::ZERO;
                    }

                    let group_txt = state
                        .focused_group
                        .as_deref()
                        .map(group_label)
                        .unwrap_or_else(|| state.filter.label());
                    ui.label(RichText::new("•").size(11.0).color(theme.muted()));
                    if let Some(sub) = state.focused_subsector.clone() {
                        let grp_btn = Button::new(
                            RichText::new(group_txt)
                                .size(11.5)
                                .strong()
                                .color(theme.s1()),
                        )
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(6));
                        if ui
                            .add(grp_btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            state.focused_subsector = None;
                            state.zoom = 1.0;
                            state.pan = Vec2::ZERO;
                        }
                        ui.label(RichText::new("•").size(11.0).color(theme.muted()));
                        ui.label(
                            RichText::new(sub)
                                .size(11.5)
                                .strong()
                                .color(theme.text()),
                        );
                    } else {
                        ui.label(
                            RichText::new(group_txt)
                                .size(11.5)
                                .strong()
                                .color(theme.text()),
                        );
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{} instruments", items.len()))
                                .size(10.5)
                                .color(theme.muted()),
                        );
                    });
                });
            });
    }

    // Row 3: Treemap Canvas (reserve 30px at bottom for TradingView color scale bar)
    let legend_h = 30.0_f32;
    let canvas_w = ui.available_width().floor().max(240.0);
    let canvas_h = (ui.available_height() - legend_h).floor().max(200.0);
    let (canvas_rect, response) =
        ui.allocate_exact_size(vec2(canvas_w, canvas_h), Sense::click_and_drag());
    ui.painter()
        .rect_filled(canvas_rect, CornerRadius::ZERO, theme.panel());

    if items.is_empty() {
        ui.painter().text(
            canvas_rect.center(),
            Align2::CENTER_CENTER,
            "No pairs match the current market filter or search query.",
            FontId::proportional(13.0),
            theme.muted(),
        );
        return actions;
    }

    let zoom_rect = Rect::from_min_size(
        Pos2::new(
            (canvas_rect.right() - 48.0).max(canvas_rect.left() + 4.0),
            (canvas_rect.bottom() - 122.0).max(canvas_rect.top() + 4.0),
        ),
        vec2(38.0, 110.0),
    );
    let pointer_pos = response.hover_pos();
    let over_zoom = pointer_pos.is_some_and(|p| zoom_rect.contains(p));

    if response.hovered() && !over_zoom {
        let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll_y.abs() > 0.1 {
            state.zoom = (state.zoom * (1.0 + scroll_y * 0.002)).clamp(0.5, 4.0);
        }
        crate::shell::consume_scroll_if_hovered(ui, canvas_rect);
    }
    if response.dragged() && state.zoom > 1.0 && !over_zoom {
        state.pan += response.drag_delta();
    }
    if state.zoom <= 1.0 {
        state.pan = Vec2::ZERO;
    } else {
        let max_pan_x = (canvas_w * (state.zoom - 1.0)).max(0.0);
        let max_pan_y = (canvas_h * (state.zoom - 1.0)).max(0.0);
        state.pan.x = state.pan.x.clamp(-max_pan_x, 0.0);
        state.pan.y = state.pan.y.clamp(-max_pan_y, 0.0);
    }

    // Multi-level TradingView grouping:
    // - Top-level All Markets -> group by category (US equities, Crypto, Indonesia equities, ...)
    // - Inside a single category/filter -> group by subsector (Electronic technology, Finance, ...)
    // - Inside a subsector -> fill 100% of canvas with individual pairs
    let drill_to_subsectors = state.focused_subsector.is_none()
        && (state.focused_group.is_some()
            || !matches!(state.filter, HeatmapMarketFilter::All | HeatmapMarketFilter::Watchlist));
    let (groups, nodes) = if state.focused_subsector.is_some() {
        compute_treemap_by_key(
            &items,
            canvas_w,
            canvas_h,
            HeatmapLayoutMode::Flat,
            0.88,
            |it| it.subsector.clone(),
            |k| k.to_string(),
        )
    } else if drill_to_subsectors {
        compute_treemap_by_key(
            &items,
            canvas_w,
            canvas_h,
            state.layout,
            0.88,
            |it| it.subsector.clone(),
            |k| k.to_string(),
        )
    } else {
        compute_grouped_heatmap_layout(&items, canvas_w, canvas_h, state.layout)
    };
    let painter = ui.painter_at(canvas_rect);

    let transform_rect = |x: f32, y: f32, w: f32, h: f32| -> Rect {
        Rect::from_min_size(
            canvas_rect.min + vec2(x, y) * state.zoom + state.pan,
            vec2(w, h) * state.zoom,
        )
    };

    // Draw group boundaries and clickable TradingView-style sector headers (`Sector ›`)
    let mut clicked_group: Option<String> = None;
    let mut header_hit_rects: Vec<Rect> = Vec::new();
    let clicked = response.clicked() && !over_zoom;

    for group in &groups {
        let grect = transform_rect(group.x, group.y, group.width, group.height);
        if !grect.intersects(canvas_rect) {
            continue;
        }
        let clipped_group = grect.intersect(canvas_rect);
        let gp = painter.with_clip_rect(clipped_group);
        gp.rect_filled(grect, CornerRadius::ZERO, theme.panel());

        let raw_hdr_h = if group.height >= 58.0 {
            24.0
        } else if group.height >= 34.0 {
            16.0
        } else {
            0.0
        };
        if raw_hdr_h > 0.0 && grect.width() >= 64.0 {
            let hdr_h = (raw_hdr_h * state.zoom).clamp(16.0, 28.0);
            let hdr_rect = Rect::from_min_size(
                Pos2::new(grect.left() + 3.0, grect.top() + 2.0),
                vec2((grect.width() - 6.0).max(1.0), hdr_h),
            )
            .intersect(canvas_rect);
            if hdr_rect.width() > 24.0 && hdr_rect.height() > 12.0 {
                let hdr_hovered =
                    !over_zoom && pointer_pos.is_some_and(|p| hdr_rect.contains(p));
                if hdr_hovered {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    painter.rect_filled(hdr_rect, CornerRadius::same(6), theme.sel());
                    if clicked {
                        clicked_group = Some(group.category.clone());
                    }
                }
                let lbl = format!("{}  ›", group.label);
                painter.with_clip_rect(hdr_rect).text(
                    Pos2::new(hdr_rect.left() + 6.0, hdr_rect.center().y),
                    Align2::LEFT_CENTER,
                    lbl,
                    FontId::proportional((11.0 * state.zoom).clamp(9.5, 13.0)),
                    if hdr_hovered {
                        theme.s1()
                    } else {
                        theme.text()
                    },
                );
                header_hit_rects.push(hdr_rect);
            }
        }
    }

    let over_group_header =
        pointer_pos.is_some_and(|p| header_hit_rects.iter().any(|r| r.contains(p)));
    let mut hovered_node: Option<FullHeatmapItem> = None;
    let mut visible_logo_symbols: Vec<String> = Vec::new();
    let mut stale_daily_candidates: Vec<(f32, String)> = Vec::new();

    for node in &nodes {
        let raw_rect = transform_rect(node.x, node.y, node.width, node.height);
        if !raw_rect.intersects(canvas_rect) {
            continue;
        }
        let tile_rect = raw_rect.intersect(canvas_rect);
        if tile_rect.width() <= 0.5 || tile_rect.height() <= 0.5 {
            continue;
        }

        if node.item.change_pct.is_none() {
            let needs_daily = match find_daily_entry(daily_cache, &node.item.symbol) {
                None => true,
                Some(entry) => {
                    let ttl = if entry.ok {
                        DAILY_CACHE_TTL
                    } else {
                        DAILY_CACHE_RETRY_TTL
                    };
                    entry.fetched_at.elapsed() >= ttl
                }
            };
            if needs_daily {
                let area = node.width * node.height;
                stale_daily_candidates.push((area, node.item.symbol.clone()));
            }
        }

        let is_hovered = !over_zoom
            && !over_group_header
            && pointer_pos.is_some_and(|p| tile_rect.contains(p));
        if is_hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let is_selected = node.item.symbol.eq_ignore_ascii_case(active_symbol);
        let (base_bg, fg) =
            tradingview_tile_colors_for_scale(node.item.change_pct, state.scale_pct, theme);
        let bg = if is_hovered {
            Color32::from_rgb(
                base_bg.r().saturating_add(20),
                base_bg.g().saturating_add(20),
                base_bg.b().saturating_add(20),
            )
        } else {
            base_bg
        };

        let tp = painter.with_clip_rect(tile_rect);
        tp.rect_filled(tile_rect, CornerRadius::ZERO, bg);
        tp.rect_stroke(
            tile_rect,
            CornerRadius::ZERO,
            Stroke::new(1.0, theme.panel()),
            egui::StrokeKind::Inside,
        );
        if is_hovered || is_selected {
            let hl_col = if theme.resolved() == ResolvedTheme::Light {
                theme.text()
            } else {
                Color32::WHITE
            };
            tp.rect_stroke(
                tile_rect.shrink(1.0),
                CornerRadius::ZERO,
                Stroke::new(2.0, hl_col),
                egui::StrokeKind::Inside,
            );
        }

        let min_dim = tile_rect.width().min(tile_rect.height());
        let disp_sym = heatmap_tile_label(&node.item.symbol, tile_rect.width());
        let cx = tile_rect.center().x;

        let mut paint_logo = |tp: &egui::Painter, cy: f32, logo_sz: f32, syms: &mut Vec<String>| {
            let r = logo_sz * 0.5;
            let logo_rect = Rect::from_center_size(Pos2::new(cx, cy), vec2(logo_sz, logo_sz));
            let uri = crate::views::monitor::logos::symbol_logo_uri(&node.item.symbol);
            match ui.ctx().try_load_texture(
                &uri,
                egui::TextureOptions::LINEAR,
                egui::SizeHint::default(),
            ) {
                Ok(egui::load::TexturePoll::Ready { texture }) => {
                    egui::Image::from_texture(texture)
                        .fit_to_exact_size(vec2(logo_sz, logo_sz))
                        .corner_radius(CornerRadius::same((r.round() as u8).max(4)))
                        .paint_at(ui, logo_rect);
                }
                _ => {
                    if let Some(tex) = logos.texture_for(&node.item.symbol) {
                        tp.image(
                            tex.id(),
                            logo_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        tp.circle_stroke(
                            Pos2::new(cx, cy),
                            r,
                            Stroke::new(0.8, Color32::from_white_alpha(65)),
                        );
                    } else {
                        syms.push(node.item.symbol.clone());
                        let (badge_bg, initials) = fallback_logo_badge(&node.item.symbol);
                        tp.circle_filled(Pos2::new(cx, cy), r, badge_bg);
                        tp.text(
                            Pos2::new(cx, cy),
                            Align2::CENTER_CENTER,
                            initials,
                            FontId::proportional((logo_sz * 0.40).max(7.0)),
                            Color32::WHITE,
                        );
                    }
                }
            }
        };

        let chg_txt = match node.item.change_pct.filter(|c| c.is_finite()) {
            Some(c) => format!("{c:+.2}%"),
            None => "—".to_string(),
        };

        if min_dim >= 92.0 {
            let logo_sz = (min_dim * 0.28).floor().clamp(40.0, 62.0);
            let base_sym_sz = (min_dim / 8.8).clamp(14.5, 20.0);
            let fit_sz = ((tile_rect.width() - 10.0)
                / (disp_sym.chars().count().max(1) as f32 * 0.58))
                .max(9.0);
            let sym_sz = base_sym_sz.min(fit_sz);
            let pct_sz = (base_sym_sz * 0.85).clamp(12.5, 16.5);
            let total_h = logo_sz + 8.0 + sym_sz * 1.15 + 4.0 + pct_sz * 1.15;
            let mut cur_y = tile_rect.center().y - total_h * 0.5;
            paint_logo(&tp, cur_y + logo_sz * 0.5, logo_sz, &mut visible_logo_symbols);
            cur_y += logo_sz + 8.0;
            tp.text(
                Pos2::new(cx, cur_y + sym_sz * 0.5),
                Align2::CENTER_CENTER,
                disp_sym,
                FontId::proportional(sym_sz),
                fg,
            );
            cur_y += sym_sz * 1.15 + 4.0;
            tp.text(
                Pos2::new(cx, cur_y + pct_sz * 0.5),
                Align2::CENTER_CENTER,
                chg_txt,
                FontId::monospace(pct_sz),
                fg,
            );
        } else if min_dim >= 54.0 {
            let logo_sz = (min_dim * 0.34).floor().clamp(22.0, 34.0);
            let base_sym_sz = (min_dim / 6.2).clamp(10.5, 13.0);
            let fit_sz = ((tile_rect.width() - 10.0)
                / (disp_sym.chars().count().max(1) as f32 * 0.58))
                .max(9.0);
            let sym_sz = base_sym_sz.min(fit_sz);
            let pct_sz = (base_sym_sz * 0.88).clamp(9.5, 11.5);
            let total_h = logo_sz + 3.0 + sym_sz * 1.1 + 2.0 + pct_sz * 1.1;
            let mut cur_y = tile_rect.center().y - total_h * 0.5;
            paint_logo(&tp, cur_y + logo_sz * 0.5, logo_sz, &mut visible_logo_symbols);
            cur_y += logo_sz + 3.0;
            tp.text(
                Pos2::new(cx, cur_y + sym_sz * 0.5),
                Align2::CENTER_CENTER,
                disp_sym,
                FontId::proportional(sym_sz),
                fg,
            );
            cur_y += sym_sz * 1.1 + 2.0;
            tp.text(
                Pos2::new(cx, cur_y + pct_sz * 0.5),
                Align2::CENTER_CENTER,
                chg_txt,
                FontId::monospace(pct_sz),
                fg,
            );
        } else if min_dim >= 34.0 {
            let logo_sz = (min_dim * 0.42).floor().clamp(16.0, 22.0);
            let total_h = logo_sz + 2.0 + 10.0;
            let cur_y = tile_rect.center().y - total_h * 0.5;
            paint_logo(&tp, cur_y + logo_sz * 0.5, logo_sz, &mut visible_logo_symbols);
            let sub_txt = if node.item.change_pct.is_some() {
                chg_txt.as_str()
            } else {
                disp_sym
            };
            tp.text(
                Pos2::new(cx, cur_y + logo_sz + 6.5),
                Align2::CENTER_CENTER,
                sub_txt,
                FontId::monospace(9.2),
                fg,
            );
        } else if min_dim >= 18.0 {
            let logo_sz = (min_dim - 4.0).clamp(13.0, 18.0);
            paint_logo(&tp, tile_rect.center().y, logo_sz, &mut visible_logo_symbols);
        }

        if is_hovered {
            hovered_node = Some(node.item.clone());
            if clicked {
                actions.push(HeatmapViewAction::SelectSymbol(node.item.symbol.clone()));
            }
        }
    }

    if let Some(cat) = clicked_group {
        if drill_to_subsectors {
            state.focused_subsector = Some(cat);
        } else {
            state.focused_group = Some(cat);
            state.focused_subsector = None;
        }
        state.zoom = 1.0;
        state.pan = Vec2::ZERO;
    }

    let missing_logos = logos.request_missing(visible_logo_symbols.iter().map(String::as_str));
    if !missing_logos.is_empty() {
        actions.push(HeatmapViewAction::FetchSymbolLogos(missing_logos));
    }
    if !stale_daily_candidates.is_empty() {
        stale_daily_candidates.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });
        let stale_daily_symbols: Vec<String> = stale_daily_candidates
            .into_iter()
            .take(160)
            .map(|(_, sym)| sym)
            .collect();
        actions.push(HeatmapViewAction::EnqueueDailyChanges(stale_daily_symbols));
    }

    if let Some(item) = hovered_node {
        response.on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(250.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            let (disp_base, disp_badge) = format_display_symbol(&item.symbol);
            let header = if !disp_base.eq_ignore_ascii_case(&item.symbol) {
                match disp_badge {
                    Some(b) => format!("{disp_base} {b} ({}) · {}", item.symbol, item.name),
                    None => format!("{disp_base} ({}) · {}", item.symbol, item.name),
                }
            } else {
                format!("{} · {}", item.symbol, item.name)
            };
            ui.label(
                RichText::new(header)
                    .size(12.0)
                    .strong()
                    .color(theme.text()),
            );
            ui.label(
                RichText::new(format!(
                    "{} · {}",
                    group_label(&item.category),
                    item.subsector
                ))
                .size(10.0)
                .color(theme.muted()),
            );
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(RichText::new("Price").size(10.5).color(theme.muted()));
                ui.label(
                    RichText::new(
                        item.price
                            .map(|p| format_tile_price(p, &item.category))
                            .unwrap_or_else(|| "—".to_string()),
                    )
                    .size(11.0)
                    .strong()
                    .monospace()
                    .color(theme.text()),
                );
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("24h Change").size(10.5).color(theme.muted()));
                let (txt, col) = match item.change_pct.filter(|c| c.is_finite()) {
                    Some(c) if c > 0.0 => (format!("{c:+.2}%"), theme.up()),
                    Some(c) if c < 0.0 => (format!("{c:+.2}%"), theme.down()),
                    Some(c) => (format!("{c:+.2}%"), theme.text_2()),
                    None => ("N/A".to_string(), theme.muted()),
                };
                ui.label(RichText::new(txt).size(11.0).strong().monospace().color(col));
            });
            if let Some(cap) = item.market_cap {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Market Cap").size(10.5).color(theme.muted()));
                    let unit = if item.category == "stocks_idx" {
                        "T IDR"
                    } else {
                        "B USD"
                    };
                    ui.label(
                        RichText::new(format!("{cap:.1}{unit}"))
                            .size(10.5)
                            .monospace()
                            .color(theme.text_2()),
                    );
                });
            }
            if let Some(vol) = item.volume_24h {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Volume 24h").size(10.5).color(theme.muted()));
                    ui.label(
                        RichText::new(format_compact_cap(vol))
                            .size(10.5)
                            .monospace()
                            .color(theme.text_2()),
                    );
                });
            }
            ui.label(
                RichText::new("Click to open live chart")
                    .size(10.0)
                    .strong()
                    .color(theme.s1()),
            );
        });
    }

    // Floating Zoom Pill (bottom-right, TradingView dark pill)
    let mut zoom_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("f3_heatmap_zoom")
            .max_rect(zoom_rect)
            .layout(Layout::top_down(Align::Center)),
    );
    zoom_ui.set_clip_rect(zoom_rect.intersect(ui.clip_rect()));
    Frame::NONE
        .fill(Color32::from_rgb(0x1e, 0x22, 0x2d))
        .stroke(Stroke::new(1.0, Color32::from_rgb(0x2a, 0x2e, 0x39)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(4))
        .show(&mut zoom_ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let z_btn = |lbl: &str| {
                Button::new(
                    RichText::new(lbl)
                        .size(12.0)
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE)
                .corner_radius(CornerRadius::same(6))
                .min_size(vec2(28.0, 24.0))
            };
            if ui
                .add(z_btn("+"))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Zoom in")
                .clicked()
            {
                state.zoom = (state.zoom + 0.25).min(4.0);
            }
            ui.label(
                RichText::new(format!("{:.0}%", state.zoom * 100.0))
                    .size(8.5)
                    .monospace()
                    .color(Color32::from_rgb(0x9a, 0xa0, 0xae)),
            );
            if ui
                .add(z_btn("−"))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Zoom out")
                .clicked()
            {
                state.zoom = (state.zoom - 0.25).max(0.5);
            }
            if ui
                .add(
                    Button::new(
                        RichText::new("Fit")
                            .size(10.0)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(6))
                    .min_size(vec2(28.0, 22.0)),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Reset view")
                .clicked()
            {
                state.zoom = 1.0;
                state.pan = Vec2::ZERO;
            }
        });

    // Bottom TradingView Continuous 7-Stop Color Legend Bar
    let is_light = theme.resolved() == ResolvedTheme::Light;
    let stops = legend_stops_for_scale(state.scale_pct, is_light);
    Frame::NONE
        .fill(theme.panel())
        .inner_margin(Margin::symmetric(12, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let seg_w = 46.0_f32;
                let bar_w_total = seg_w * stops.len() as f32;
                let (leg_rect, _) =
                    ui.allocate_exact_size(vec2(bar_w_total.min(ui.available_width()), 22.0), Sense::hover());
                let lp = ui.painter();
                let actual_seg_w = leg_rect.width() / stops.len() as f32;
                for (i, (label, col)) in stops.iter().enumerate() {
                    let x0 = leg_rect.left() + i as f32 * actual_seg_w;
                    lp.text(
                        Pos2::new(x0 + actual_seg_w * 0.5, leg_rect.top() + 5.5),
                        Align2::CENTER_CENTER,
                        label,
                        FontId::proportional(9.5),
                        theme.muted(),
                    );
                    let swatch = Rect::from_min_size(
                        Pos2::new(x0, leg_rect.bottom() - 7.0),
                        vec2(actual_seg_w, 6.0),
                    );
                    lp.rect_filled(swatch, CornerRadius::ZERO, *col);
                }

                if ui.available_width() >= 260.0 {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} pairs · Click sector to drill down · Click tile for chart",
                                items.len()
                            ))
                            .size(10.0)
                            .color(theme.muted()),
                        );
                    });
                }
            });
        });

    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_shape_texts(shape: &egui::epaint::Shape, out: &mut Vec<(String, Rect)>) {
        match shape {
            egui::epaint::Shape::Vec(list) => {
                for child in list {
                    push_shape_texts(child, out);
                }
            }
            egui::epaint::Shape::Text(t) => {
                out.push((t.galley.text().to_string(), t.visual_bounding_rect()));
            }
            _ => {}
        }
    }

    fn collect_text_rects(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, Rect)> {
        let mut out = Vec::new();
        for clipped in shapes {
            push_shape_texts(&clipped.shape, &mut out);
        }
        out
    }

    #[test]
    fn spiral_and_grouped_treemap_partition_without_overlap_or_nan() {
        let state = HeatmapViewState::default();
        let items = build_heatmap_items(&state, &[], &HashMap::new(), &HashMap::new(), &[], "");
        assert!(items.len() > 100);

        for mode in [HeatmapLayoutMode::Spiral, HeatmapLayoutMode::Squarified] {
            let (groups, nodes) = compute_grouped_heatmap_layout(&items, 1200.0, 720.0, mode);
            assert!(!groups.is_empty(), "groups should not be empty for {mode:?}");
            assert!(!nodes.is_empty(), "nodes should not be empty for {mode:?}");

            for g in &groups {
                assert!(g.x.is_finite() && g.y.is_finite());
                assert!(g.width > 0.0 && g.height > 0.0);
                assert!(g.x >= -0.5 && g.y >= -0.5);
                assert!(g.x + g.width <= 1200.5 && g.y + g.height <= 720.5);
            }
            for n in &nodes {
                assert!(n.x.is_finite() && n.y.is_finite());
                assert!(n.width > 0.0 && n.height > 0.0);
                assert!(n.x >= -0.5 && n.y >= -0.5);
                assert!(n.x + n.width <= 1200.5 && n.y + n.height <= 720.5);
            }
        }
    }

    #[test]
    fn heatmap_view_renders_cleanly_without_horizontal_overflow() {
        let theme = OrcaTheme::default();
        let mut logos = SymbolLogoCache::new();
        let mut ticks = HashMap::new();
        ticks.insert(
            "NVDA".to_string(),
            MarketTick {
                s: "NVDA".to_string(),
                p: 145.25,
                chg24: Some(3.45),
                t: 1_700_000_000_000,
                ..Default::default()
            },
        );
        ticks.insert(
            "BTCUSDT".to_string(),
            MarketTick {
                s: "BTCUSDT".to_string(),
                p: 95_000.0,
                chg24: Some(-1.8),
                t: 1_700_000_000_000,
                ..Default::default()
            },
        );

        let configs = [
            (HeatmapMarketFilter::All, None),
            (HeatmapMarketFilter::Crypto, None),
            (HeatmapMarketFilter::Idx, None),
            (HeatmapMarketFilter::All, Some("stocks_us".to_string())),
        ];

        for (filter, focused) in configs {
            for vw in [1440.0_f32, 1280.0_f32, 960.0_f32, 760.0_f32] {
                let mut state = HeatmapViewState {
                    filter,
                    focused_group: focused.clone(),
                    ..Default::default()
                };
                let ctx = egui::Context::default();
                let mut inner_w_observed = 0.0_f32;
                let mut texts = Vec::new();
                for _ in 0..2 {
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            Pos2::ZERO,
                            vec2(vw, 820.0),
                        )),
                        ..Default::default()
                    };
                    let full_output = ctx.run_ui(input, |ui| {
                        egui::CentralPanel::default()
                            .frame(Frame::NONE.inner_margin(Margin::symmetric(10, 6)))
                            .show(ui, |ui| {
                                let _ = render_heatmap_view(
                                    ui,
                                    &theme,
                                    &mut state,
                                    &[],
                                    &HashMap::new(),
                                    &ticks,
                                    &[],
                                    "BTCUSDT",
                                    &mut logos,
                                );
                                inner_w_observed = ui.min_rect().width();
                            });
                    });
                    texts = collect_text_rects(&full_output.shapes);
                    full_output.drop_without_applying_deltas();
                }

                let budget = vw - 20.0;
                assert!(
                    inner_w_observed <= budget + 0.5,
                    "heatmap overflow at vw={vw}, filter={filter:?}: inner_w={inner_w_observed}, budget={budget}"
                );
                assert!(
                    texts.iter().any(|(t, _)| t.contains("MARKET HEATMAP")),
                    "missing MARKET HEATMAP header at vw={vw}"
                );
                if filter == HeatmapMarketFilter::All && focused.is_none() && vw >= 1280.0 {
                    assert!(texts.iter().any(|(t, _)| t.contains("US equities")));
                    assert!(texts.iter().any(|(t, _)| t.contains("Crypto")));
                    assert!(texts.iter().any(|(t, _)| t.contains("NVDA")));
                }
            }
        }
    }

    #[test]
    fn build_heatmap_items_includes_all_catalog_pairs_even_without_ticks() {
        let catalog: Vec<String> = vec![
            "EURUSDM", "GBPUSDM", "USDJPYM", "AUDUSDM", "USDCADM", "USDCHFM", "NZDUSDM",
            "XAUUSDM", "XAGUSDM", "XTIUSDM", "XBRUSDM", "XAUUSD247",
            "BTCUSDT_PERP", "ETHUSDT_PERP", "SOLUSDT_PERP", "DOGEUSDT_PERP", "HYPEUSDT",
            "AAVEUSDT", "UNIUSDT", "ARBUSDT", "OPUSDT", "CUSTOMCOINUSDT",
            "BBCA", "BBRI", "BMRI", "TLKM", "GOTO", "AMMN.JK",
            "AAPL", "MSFT", "NVDA", "META", "GOOGL", "PLTR",
            "US10Y", "US02Y", "SPY", "QQQ", "US100", "DE40",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();

        let state = HeatmapViewState::default();
        let items = build_heatmap_items(&state, &[], &HashMap::new(), &HashMap::new(), &catalog, "");
        assert!(
            items.len() >= catalog.len(),
            "expected all catalog symbols represented, got {} vs {}",
            items.len(),
            catalog.len()
        );
        for sym in ["CUSTOMCOINUSDT", "HYPEUSDT", "US10Y", "SPY", "US100", "DE40", "AMMN.JK"] {
            assert!(
                items.iter().any(|it| it.symbol == sym),
                "missing catalog pair {sym} in heatmap items"
            );
        }
        assert_eq!(infer_category("", "EURUSDM"), "forex");
        assert_eq!(infer_category("", "XAUUSDM"), "metals");
        assert_eq!(infer_category("", "US100"), "indices");
        assert_eq!(infer_category("", "US10Y"), "bonds");
        assert_eq!(infer_category("", "SPY"), "funds");
        assert_eq!(infer_category("", "AMMN.JK"), "stocks_idx");

        let (groups, nodes) =
            compute_grouped_heatmap_layout(&items, 1280.0, 720.0, HeatmapLayoutMode::Squarified);
        assert!(!groups.is_empty());
        assert_eq!(nodes.len(), items.len());
    }

    #[test]
    fn sector_and_subsector_drilldown_filters_and_renders_breadcrumb() {
        let theme = OrcaTheme::default();
        let mut logos = SymbolLogoCache::new();
        let ctx = egui::Context::default();

        // Drill into US equities -> grouped by subsectors
        let mut state = HeatmapViewState {
            focused_group: Some("stocks_us".to_string()),
            ..Default::default()
        };
        let mut texts = Vec::new();
        for _ in 0..2 {
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 820.0))),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let _ = render_heatmap_view(
                            ui,
                            &theme,
                            &mut state,
                            &[],
                            &HashMap::new(),
                            &HashMap::new(),
                            &[],
                            "NVDA",
                            &mut logos,
                        );
                    });
                },
            );
            texts = collect_text_rects(&out.shapes);
            out.drop_without_applying_deltas();
        }
        assert!(texts.iter().any(|(t, _)| t.contains("All")));
        assert!(texts.iter().any(|(t, _)| t.contains("Electronic technology")));
        assert!(texts.iter().any(|(t, _)| t.contains("Technology services")));

        // Drill into Technology services -> only Technology services pairs
        state.focused_subsector = Some("Technology services".to_string());
        let sub_items =
            build_heatmap_items(&state, &[], &HashMap::new(), &HashMap::new(), &[], "MSFT");
        assert!(!sub_items.is_empty());
        assert!(sub_items
            .iter()
            .all(|it| it.subsector == "Technology services"));
        assert!(sub_items.iter().any(|it| it.symbol == "MSFT"));
        assert!(!sub_items.iter().any(|it| it.symbol == "JPM"));
    }

    #[test]
    fn rank_sizing_produces_smooth_power_law_tail_without_checkerboard_wall() {
        let watchlist: Vec<WatchlistRow> = (0..400)
            .map(|i| WatchlistRow {
                symbol: format!("SYN{i:03}"),
                name: format!("Synthetic {i}"),
                category: "stocks_us".to_string(),
                last: 50.0,
                bid: None,
                ask: None,
                pct_24h: None,
                change_basis: None,
                high_24h: None,
                low_24h: None,
                volume_24h: None,
                spark: Vec::new(),
                source: None,
                received_at_ms: None,
                stale: false,
            })
            .collect();
        let state = HeatmapViewState {
            focused_group: Some("stocks_us".to_string()),
            ..Default::default()
        };
        let items = build_heatmap_items(&state, &watchlist, &HashMap::new(), &HashMap::new(), &[], "");
        let (w, h) = (1280.0_f32, 720.0_f32);
        let nodes = compute_squarified_treemap_raw(&items, w, h);
        assert_eq!(nodes.len(), items.len());

        let total_area = (w * h) as f64;
        let nvda = nodes
            .iter()
            .find(|n| n.item.symbol == "NVDA")
            .expect("NVDA node");
        let nvda_pct = ((nvda.width * nvda.height) as f64 / total_area) * 100.0;
        assert!(
            nvda_pct >= 5.0,
            "expected NVDA >= 5.0% canvas area, got {nvda_pct:.2}%"
        );

        let syn_nodes: Vec<&FullTreemapNode> = nodes
            .iter()
            .filter(|n| n.item.symbol.starts_with("SYN"))
            .collect();
        assert_eq!(syn_nodes.len(), 400);
        let syn_area_pct: f64 = syn_nodes
            .iter()
            .map(|n| (n.width * n.height) as f64)
            .sum::<f64>()
            / total_area
            * 100.0;
        assert!(
            syn_area_pct <= 22.0,
            "expected unseeded tail <= 22% canvas area, got {syn_area_pct:.2}%"
        );

        let distinct_weights: HashSet<u64> = items
            .iter()
            .filter(|it| it.symbol.starts_with("SYN"))
            .map(|it| (it.value * 10_000.0).round() as u64)
            .collect();
        assert!(
            distinct_weights.len() >= 10,
            "expected smooth Zipf decay with >= 10 distinct weights, got {}",
            distinct_weights.len()
        );
    }

    #[test]
    fn daily_change_enqueue_prioritizes_largest_missing_tiles_and_skips_populated() {
        let theme = OrcaTheme::default();
        let mut logos = SymbolLogoCache::new();
        let mut ticks = HashMap::new();
        ticks.insert(
            "NVDA".to_string(),
            MarketTick {
                s: "NVDA".to_string(),
                p: 145.0,
                chg24: Some(1.5),
                t: 1_700_000_000_000,
                ..Default::default()
            },
        );
        let catalog = vec!["ZZZTL".to_string()];
        let mut state = HeatmapViewState {
            focused_group: Some("stocks_us".to_string()),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut emitted = Vec::new();
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 820.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    emitted = render_heatmap_view(
                        ui,
                        &theme,
                        &mut state,
                        &[],
                        &HashMap::new(),
                        &ticks,
                        &catalog,
                        "NVDA",
                        &mut logos,
                    );
                });
            },
        );
        out.drop_without_applying_deltas();

        let enqueued = emitted
            .into_iter()
            .find_map(|a| match a {
                HeatmapViewAction::EnqueueDailyChanges(syms) => Some(syms),
                _ => None,
            })
            .expect("expected EnqueueDailyChanges action");
        assert!(
            !enqueued.iter().any(|s| s == "NVDA"),
            "populated symbol NVDA should be skipped"
        );
        let aapl_pos = enqueued
            .iter()
            .position(|s| s == "AAPL")
            .expect("expected AAPL enqueued");
        let tail_pos = enqueued
            .iter()
            .position(|s| s == "ZZZTL")
            .expect("expected ZZZTL enqueued");
        assert!(
            aapl_pos < tail_pos,
            "expected AAPL (pos {aapl_pos}) before ZZZTL (pos {tail_pos})"
        );
    }

    #[test]
    fn live_only_toggle_filters_to_symbols_with_change_pct() {
        let mut ticks = HashMap::new();
        ticks.insert(
            "NVDA".to_string(),
            MarketTick {
                s: "NVDA".to_string(),
                p: 145.0,
                chg24: Some(2.1),
                t: 1_700_000_000_000,
                ..Default::default()
            },
        );
        ticks.insert(
            "BTCUSDT".to_string(),
            MarketTick {
                s: "BTCUSDT".to_string(),
                p: 95_000.0,
                chg24: Some(-1.4),
                t: 1_700_000_000_000,
                ..Default::default()
            },
        );
        let state = HeatmapViewState {
            live_only: true,
            ..Default::default()
        };
        let items = build_heatmap_items(&state, &[], &HashMap::new(), &ticks, &[], "");
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|it| it.change_pct.is_some()));
    }

    #[test]
    fn indices_seeds_use_live_canonical_symbols_without_dead_duplicates() {
        let syms: HashSet<&str> = INDICES_SEEDS.iter().map(|s| s.symbol).collect();
        for dead in ["SPX", "NDX", "DJI", "HSI", "HK50", "FTSE", "JP225"] {
            assert!(!syms.contains(dead), "dead duplicate index seed remained: {dead}");
        }
        for live in ["US500", "USTEC", "US30", "FH_SPX500", "FH_NAS100", "FH_US30", "FH_HK33"] {
            assert!(syms.contains(live), "missing canonical index seed: {live}");
        }
    }

    #[test]
    fn heatmap_search_matches_friendly_index_labels_and_legacy_aliases() {
        for (query, expected) in [
            ("S&P 500", "US500"),
            ("SPX", "FH_SPX500"),
            ("Nasdaq 100", "USTEC"),
            ("NDX", "FH_NAS100"),
        ] {
            let state = HeatmapViewState {
                search: query.to_string(),
                ..Default::default()
            };
            let items = build_heatmap_items(&state, &[], &HashMap::new(), &HashMap::new(), &[], "");
            assert!(
                items.iter().any(|it| it.symbol == expected),
                "expected query '{query}' to match {expected}, got {:?}",
                items.iter().map(|i| i.symbol.as_str()).collect::<Vec<_>>()
            );
        }
    }
}
