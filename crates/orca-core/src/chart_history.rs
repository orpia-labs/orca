//! Pure PIA candle history helpers and symbol alias normalization.

use serde_json::{json, Value};

pub use pia_sdk::WireCandleHistoryBar;

/// Normalizes common commodity aliases to canonical PIA symbols.
pub fn canonical(symbol: &str) -> String {
    match symbol.trim().to_uppercase().as_str() {
        "USOIL" | "WTI" | "XTI" => "XTIUSD".into(),
        "UKOIL" | "BRENT" => "XBRUSD".into(),
        "NATGAS" => "NAT.GAS".into(),
        other => other.into(),
    }
}

/// Returns `true` when `payload` contains at least one valid OHLC bar with a positive finite timestamp.
pub fn has_bars(payload: &Value) -> bool {
    crate::market_ipc::candle_rows(payload).is_some_and(|rows| {
        rows.iter().any(|row| {
            ["time", "open", "high", "low", "close"].iter().all(|key| {
                row[*key]
                    .as_f64()
                    .or_else(|| row[*key].as_str()?.parse().ok())
                    .is_some_and(|v| v.is_finite() && v > 0.0)
            })
        })
    })
}

/// Typed OHLCV history page returned from `OBC1` binary REST responses.
#[derive(Debug, Clone, PartialEq)]
pub struct CandleHistoryPage {
    pub bars: Vec<pia_sdk::WireCandleHistoryBar>,
    pub has_more: bool,
    pub next_before_ms: Option<i64>,
    pub source: String,
}

/// Wraps a typed PIA history page with source metadata.
pub fn page_from_pia(page: pia_sdk::WireCandleHistoryPage) -> CandleHistoryPage {
    CandleHistoryPage {
        bars: page.bars,
        has_more: page.has_more,
        next_before_ms: page.next_before_ms,
        source: "PIA".to_string(),
    }
}

/// Converts a JSON candle payload into a typed [`CandleHistoryPage`].
pub fn candle_history_from_json(payload: &Value, default_source: &str) -> CandleHistoryPage {
    let source = payload
        .get("source")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default_source)
        .to_string();
    match pia_sdk::WireCandleHistoryPage::from_json_value(payload, "1m") {
        Ok(page) => CandleHistoryPage {
            bars: page.bars,
            has_more: page.has_more,
            next_before_ms: page.next_before_ms,
            source,
        },
        Err(_) => CandleHistoryPage {
            bars: Vec::new(),
            has_more: false,
            next_before_ms: None,
            source,
        },
    }
}

/// Materializes typed history bars as JSON rows for legacy SQLite cache and UI event storage.
pub fn candle_history_to_json_rows(bars: &[pia_sdk::WireCandleHistoryBar]) -> Vec<Value> {
    bars.iter()
        .map(|bar| {
            json!({
                "time": bar.time_ms / 1000,
                "open": bar.open,
                "high": bar.high,
                "low": bar.low,
                "close": bar.close,
                "volume": bar.volume,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_aliases_and_bar_validation() {
        assert_eq!(canonical("usoil"), "XTIUSD");
        assert_eq!(canonical("BRENT"), "XBRUSD");
        assert_eq!(canonical("NATGAS"), "NAT.GAS");
        assert_eq!(canonical("btcusdt_perp"), "BTCUSDT_PERP");
        assert!(!has_bars(&json!({"items":[]})));
        assert!(!has_bars(&json!({"items":[{"open":null}]})));
        assert!(!has_bars(
            &json!({"items":[{"open":1,"high":2,"low":1,"close":2}]})
        ));
        assert!(has_bars(
            &json!({"items":[{"time":1700000000,"open":"1","high":2,"low":1,"close":2}]})
        ));
    }

    #[test]
    fn page_from_pia_and_json_roundtrip() {
        let payload = json!({
            "items": [
                {"time": 1700000000, "open": 100.0, "high": 105.0, "low": 99.0, "close": 102.0, "volume": 12.5}
            ]
        });
        let page = candle_history_from_json(&payload, "PIA");
        assert_eq!(page.source, "PIA");
        assert_eq!(page.bars.len(), 1);
        let rows = candle_history_to_json_rows(&page.bars);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["time"], 1700000000);
        assert_eq!(rows[0]["close"], 102.0);

        let wrapped = page_from_pia(pia_sdk::WireCandleHistoryPage {
            resolution: "1h".to_string(),
            has_more: true,
            live_stitched: false,
            volume_is_tick_count: false,
            next_before_ms: Some(1_700_000_000_000),
            server_ts_ms: 1_700_000_000_000,
            bars: page.bars,
        });
        assert_eq!(wrapped.source, "PIA");
        assert!(wrapped.has_more);
        assert_eq!(wrapped.next_before_ms, Some(1_700_000_000_000));
    }
}
