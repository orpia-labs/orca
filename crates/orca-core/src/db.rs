use std::io::Read;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::{params, Connection, OptionalExtension};

use crate::paths::AppPaths;

/// Standard 16-byte SQLite database file header magic.
pub const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StoredIndicator {
    pub id: String,
    pub symbol: String,
    pub name: String,
    pub pane_id: String,
    pub calc_params_json: String,
    pub visible: bool,
    pub styles_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StoredAlert {
    pub id: String,
    pub symbol: String,
    pub target_price: f64,
    pub direction: String,
    pub triggered: bool,
    pub note: Option<String>,
    pub created_at: i64,
    pub triggered_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StoredChartLayout {
    pub id: String,
    pub name: String,
    pub symbol: String,
    pub timeframe: String,
    pub chart_type: String,
    pub indicators_json: String,
    pub active_panel: Option<String>,
    pub is_favorite: bool,
    pub description: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CachedCandles {
    pub symbol: String,
    pub timeframe: String,
    pub bars: Vec<serde_json::Value>,
    pub source: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigratedLegacyDrawing {
    pub id: String,
    pub egui_tool: String,
    pub symbol: String,
    pub points_json: String,
    pub locked: bool,
    pub visible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StoredAiThread {
    pub account_scope: String,
    pub id: String,
    pub title: String,
    pub symbol_hint: Option<String>,
    pub timeframe_hint: Option<String>,
    pub archived_at_ms: Option<i64>,
    pub deleted_at_ms: Option<i64>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub server_seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StoredAiMessage {
    pub account_scope: String,
    pub id: String,
    pub thread_id: String,
    pub role: String,
    pub content: String,
    pub thought: Option<String>,
    pub calls_json: String,
    pub attachments_json: String,
    pub deleted_at_ms: Option<i64>,
    pub created_at_ms: i64,
    pub server_seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StoredAiAttachment {
    pub account_scope: String,
    pub media_id: String,
    pub message_id: Option<String>,
    pub mime_type: String,
    pub sha256: String,
    pub size_bytes: i64,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub file_name: Option<String>,
    pub chart_meta_json: Option<String>,
    pub local_path: Option<String>,
    pub upload_state: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StoredSyncKv {
    pub account_scope: String,
    pub key: String,
    pub value_json: String,
    pub updated_at_ms: i64,
    pub server_version: i64,
    pub server_seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SyncOutboxItem {
    pub seq: i64,
    pub account_scope: String,
    pub entity_type: String,
    pub entity_id: String,
    pub op: String,
    pub payload_json: String,
    pub attempts: i64,
    pub next_retry_at_ms: i64,
    pub last_error: Option<String>,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SyncMeta {
    pub account_scope: String,
    pub server_user_id: Option<String>,
    pub device_id: String,
    pub last_seq: i64,
    pub last_synced_at_ms: Option<i64>,
    pub vault_version: i64,
    pub sync_base_url: Option<String>,
}

/// Thread-safe handle to the local SQLite database.
pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    /// Opens the isolated development database (`pia-terminal-egui.db`), safely
    /// cloning a valid legacy `pia-terminal.db` on first run without modifying
    /// the legacy database file.
    pub fn open_isolated(paths: &AppPaths) -> Result<Self, String> {
        paths.ensure_dirs()?;

        let dev_path = paths.dev_db_path();
        let legacy_path = paths.legacy_db_path();

        if !dev_path.exists() && legacy_path.exists() {
            try_clone_valid_legacy(&legacy_path, &dev_path);
        }

        Self::open_at(&dev_path)
    }

    /// Directly takes over `pia-terminal.db` for production cutover, creating a one-time
    /// `.pre-egui.bak` backup of any valid legacy database before running schema migrations.
    pub fn takeover_legacy_with_backup(paths: &AppPaths) -> Result<Self, String> {
        paths.ensure_dirs()?;
        let legacy_path = paths.legacy_db_path();
        if legacy_path.is_file() {
            let backup_path = legacy_path.with_extension("db.pre-egui.bak");
            if !backup_path.exists() {
                try_clone_valid_legacy(&legacy_path, &backup_path);
            }
        }
        Self::open_at(&legacy_path)
    }

    /// Opens or creates a SQLite database at `path` with WAL mode and v1-v9 schema migrations.
    pub fn open_at(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    format!(
                        "failed to create database directory {}: {e}",
                        parent.display()
                    )
                })?;
            }
        }

        let mut conn = Connection::open(path)
            .map_err(|e| format!("failed to open SQLite database {}: {e}", path.display()))?;

        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )
        .map_err(|e| format!("failed to configure SQLite pragmas: {e}"))?;

        run_migrations(&mut conn)?;

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Returns the current schema version recorded in `schema_version`.
    pub fn schema_version(&self) -> Result<i64, String> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_version",
            [],
            |row| row.get(0),
        )
        .map_err(|e| format!("failed to query schema_version: {e}"))
    }

    /// Reads a JSON-encoded setting from `chart_settings` by key.
    pub fn get_setting(&self, key: &str) -> Result<Option<String>, String> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT value_json FROM chart_settings WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| format!("failed to read setting '{key}': {e}"))
    }

    /// Inserts or updates a JSON-encoded setting in `chart_settings`.
    pub fn set_setting(&self, key: &str, value_json: &str) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO chart_settings (key, value_json) VALUES (?1, ?2)",
            params![key, value_json],
        )
        .map_err(|e| format!("failed to write setting '{key}': {e}"))?;
        Ok(())
    }

    /// Lists all non-internal SQLite table names sorted alphabetically.
    pub fn list_tables(&self) -> Result<Vec<String>, String> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT name FROM sqlite_master
                 WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
                 ORDER BY name",
            )
            .map_err(|e| format!("failed to prepare list_tables query: {e}"))?;

        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| format!("failed to query sqlite_master: {e}"))?;

        let mut tables = Vec::new();
        for row in rows {
            tables.push(row.map_err(|e| format!("failed to read table name: {e}"))?);
        }
        Ok(tables)
    }

    pub fn save_egui_drawings_json(&self, symbol: &str, json: &str) -> Result<(), String> {
        let sym = symbol.trim().to_ascii_uppercase();
        if sym.is_empty() {
            return Err("symbol cannot be empty".to_string());
        }
        let id = format!("egui_doc::{sym}");
        let now_ms = chrono::Utc::now().timestamp_millis();
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO drawings (
                id, type, symbol, timeframe, points_json, style_json,
                lock, visible, created_at, updated_at
             ) VALUES (?1, 'egui_charts_doc', ?2, NULL, ?3, '{}', 0, 1, ?4, ?4)
             ON CONFLICT(id) DO UPDATE SET
                symbol = excluded.symbol,
                points_json = excluded.points_json,
                visible = 1,
                updated_at = excluded.updated_at",
            params![id, sym, json, now_ms],
        )
        .map_err(|e| format!("failed to save egui drawings for '{sym}': {e}"))?;
        Ok(())
    }

    pub fn load_egui_drawings_json(&self, symbol: &str) -> Result<Option<String>, String> {
        Ok(self.load_egui_drawings_with_updated_at(symbol)?.map(|(j, _)| j))
    }

    pub fn load_egui_drawings_with_updated_at(
        &self,
        symbol: &str,
    ) -> Result<Option<(String, i64)>, String> {
        let sym = symbol.trim().to_ascii_uppercase();
        if sym.is_empty() {
            return Ok(None);
        }
        let id = format!("egui_doc::{sym}");
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT points_json, COALESCE(updated_at, 0) FROM drawings
             WHERE id = ?1 AND type = 'egui_charts_doc' AND COALESCE(visible, 1) != 0",
            params![id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| format!("failed to load egui drawings for '{sym}': {e}"))
    }

    pub fn migrate_legacy_kline_drawings_for_symbol(
        &self,
        symbol: &str,
    ) -> Result<Vec<MigratedLegacyDrawing>, String> {
        let sym = symbol.trim().to_ascii_uppercase();
        if sym.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, type, symbol, points_json, COALESCE(lock, 0), COALESCE(visible, 1)
                 FROM drawings
                 WHERE UPPER(symbol) = ?1 AND type != 'egui_charts_doc'
                 ORDER BY created_at ASC",
            )
            .map_err(|e| format!("failed to prepare legacy drawings query: {e}"))?;

        let rows = stmt
            .query_map(params![sym], |row| {
                let raw_type: String = row.get(1)?;
                Ok((
                    row.get::<_, String>(0)?,
                    raw_type,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)? != 0,
                    row.get::<_, i64>(5)? != 0,
                ))
            })
            .map_err(|e| format!("failed to query legacy drawings: {e}"))?;

        let mut out = Vec::new();
        for row in rows {
            let (id, raw_type, row_sym, points_json, locked, visible) =
                row.map_err(|e| format!("failed to read legacy drawing row: {e}"))?;
            if let Some(egui_tool) = map_kline_drawing_tool(&raw_type) {
                out.push(MigratedLegacyDrawing {
                    id,
                    egui_tool: egui_tool.to_string(),
                    symbol: row_sym,
                    points_json,
                    locked,
                    visible,
                });
            }
        }
        Ok(out)
    }

    pub fn save_candle_cache(
        &self,
        symbol: &str,
        timeframe: &str,
        bars: &[serde_json::Value],
        source: &str,
    ) -> Result<(), String> {
        let sym = symbol.trim().to_ascii_uppercase();
        let tf = timeframe.trim();
        if sym.is_empty() || tf.is_empty() || bars.is_empty() {
            return Ok(());
        }
        let slice = &bars[bars.len().saturating_sub(300)..];
        let bars_json = serde_json::to_string(slice)
            .map_err(|e| format!("failed to serialize candle cache for '{sym}': {e}"))?;
        let src = if source.trim().is_empty() {
            "CACHE"
        } else {
            source.trim()
        };
        let now_ms = chrono::Utc::now().timestamp_millis();
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO candle_cache (symbol, timeframe, bars_json, source, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(symbol, timeframe) DO UPDATE SET
                bars_json = excluded.bars_json,
                source = excluded.source,
                updated_at = excluded.updated_at",
            params![sym, tf, bars_json, src, now_ms],
        )
        .map_err(|e| format!("failed to save candle cache for '{sym}' ({tf}): {e}"))?;
        conn.execute(
            "DELETE FROM candle_cache
             WHERE rowid NOT IN (
                 SELECT rowid FROM candle_cache ORDER BY updated_at DESC LIMIT 48
             )",
            [],
        )
        .map_err(|e| format!("failed to prune candle_cache: {e}"))?;
        Ok(())
    }

    pub fn load_candle_cache(
        &self,
        symbol: &str,
        timeframe: &str,
    ) -> Result<Option<CachedCandles>, String> {
        let sym = symbol.trim().to_ascii_uppercase();
        let tf = timeframe.trim();
        if sym.is_empty() || tf.is_empty() {
            return Ok(None);
        }
        let conn = self.lock_conn()?;
        let row: Option<(String, String, i64)> = conn
            .query_row(
                "SELECT bars_json, source, updated_at
                 FROM candle_cache
                 WHERE symbol = ?1 AND timeframe = ?2",
                params![sym, tf],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|e| format!("failed to load candle cache for '{sym}' ({tf}): {e}"))?;
        let Some((bars_json, source, updated_at)) = row else {
            return Ok(None);
        };
        let Ok(bars) = serde_json::from_str::<Vec<serde_json::Value>>(&bars_json) else {
            return Ok(None);
        };
        if bars.is_empty() {
            return Ok(None);
        }
        Ok(Some(CachedCandles {
            symbol: sym,
            timeframe: tf.to_string(),
            bars,
            source,
            updated_at,
        }))
    }

    pub fn load_symbol_indicators(&self, symbol: &str) -> Result<Vec<StoredIndicator>, String> {
        let sym = symbol.trim().to_ascii_uppercase();
        if sym.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, symbol, name, pane_id, calc_params_json, COALESCE(visible, 1), styles_json
                 FROM indicators
                 WHERE UPPER(symbol) = ?1
                 ORDER BY rowid ASC",
            )
            .map_err(|e| format!("failed to prepare load_symbol_indicators: {e}"))?;

        let rows = stmt
            .query_map(params![sym], |row| {
                Ok(StoredIndicator {
                    id: row.get(0)?,
                    symbol: row.get(1)?,
                    name: row.get(2)?,
                    pane_id: row.get(3)?,
                    calc_params_json: row.get(4)?,
                    visible: row.get::<_, i64>(5)? != 0,
                    styles_json: row.get(6)?,
                })
            })
            .map_err(|e| format!("failed to query indicators for '{sym}': {e}"))?;

        let mut items = Vec::new();
        for row in rows {
            items.push(row.map_err(|e| format!("failed to read indicator row: {e}"))?);
        }
        Ok(items)
    }

    pub fn save_symbol_indicators(
        &self,
        symbol: &str,
        items: &[StoredIndicator],
    ) -> Result<(), String> {
        let sym = symbol.trim().to_ascii_uppercase();
        if sym.is_empty() {
            return Err("symbol cannot be empty".to_string());
        }
        let mut conn = self.lock_conn()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("failed to start save_symbol_indicators tx: {e}"))?;
        tx.execute(
            "DELETE FROM indicators WHERE UPPER(symbol) = ?1",
            params![sym],
        )
        .map_err(|e| format!("failed to clear indicators for '{sym}': {e}"))?;
        for item in items {
            tx.execute(
                "INSERT INTO indicators (
                    id, symbol, name, pane_id, calc_params_json, visible, styles_json
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    item.id,
                    sym,
                    item.name,
                    item.pane_id,
                    item.calc_params_json,
                    if item.visible { 1i64 } else { 0i64 },
                    item.styles_json,
                ],
            )
            .map_err(|e| format!("failed to insert indicator '{}': {e}", item.id))?;
        }
        tx.commit()
            .map_err(|e| format!("failed to commit save_symbol_indicators: {e}"))
    }

    pub fn list_alerts(&self) -> Result<Vec<StoredAlert>, String> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, symbol, target_price, direction, COALESCE(triggered, 0),
                        note, created_at, triggered_at
                 FROM alerts
                 ORDER BY created_at DESC",
            )
            .map_err(|e| format!("failed to prepare list_alerts: {e}"))?;

        let rows = stmt
            .query_map([], |row| {
                Ok(StoredAlert {
                    id: row.get(0)?,
                    symbol: row.get(1)?,
                    target_price: row.get(2)?,
                    direction: row.get(3)?,
                    triggered: row.get::<_, i64>(4)? != 0,
                    note: row.get(5)?,
                    created_at: row.get(6)?,
                    triggered_at: row.get(7)?,
                })
            })
            .map_err(|e| format!("failed to query alerts: {e}"))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| format!("failed to read alert row: {e}"))?);
        }
        Ok(out)
    }

    pub fn upsert_alert(&self, alert: &StoredAlert) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO alerts (
                id, symbol, target_price, direction, triggered, note, created_at, triggered_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                alert.id,
                alert.symbol.trim().to_ascii_uppercase(),
                alert.target_price,
                alert.direction,
                if alert.triggered { 1i64 } else { 0i64 },
                alert.note,
                alert.created_at,
                alert.triggered_at,
            ],
        )
        .map_err(|e| format!("failed to upsert alert '{}': {e}", alert.id))?;
        Ok(())
    }

    pub fn delete_alert(&self, id: &str) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM alerts WHERE id = ?1", params![id])
            .map_err(|e| format!("failed to delete alert '{id}': {e}"))?;
        Ok(())
    }

    pub fn mark_alert_triggered(&self, id: &str, triggered_at_ms: i64) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE alerts SET triggered = 1, triggered_at = ?2 WHERE id = ?1",
            params![id, triggered_at_ms],
        )
        .map_err(|e| format!("failed to mark alert '{id}' triggered: {e}"))?;
        Ok(())
    }

    pub fn load_paper_account(&self, id: &str) -> Result<Option<String>, String> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT data_json FROM paper_accounts WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| format!("failed to load paper account '{id}': {e}"))
    }

    pub fn save_paper_account(&self, id: &str, data_json: &str) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO paper_accounts (id, data_json) VALUES (?1, ?2)",
            params![id, data_json],
        )
        .map_err(|e| format!("failed to save paper account '{id}': {e}"))?;
        Ok(())
    }

    pub fn list_chart_layouts(&self) -> Result<Vec<StoredChartLayout>, String> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, symbol, timeframe, chart_type, indicators_json, active_panel,
                        COALESCE(is_favorite, 0), description, created_at, updated_at
                 FROM chart_layouts
                 ORDER BY is_favorite DESC, updated_at DESC",
            )
            .map_err(|e| format!("failed to prepare list_chart_layouts: {e}"))?;

        let rows = stmt
            .query_map([], |row| {
                Ok(StoredChartLayout {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    symbol: row.get(2)?,
                    timeframe: row.get(3)?,
                    chart_type: row.get(4)?,
                    indicators_json: row.get(5)?,
                    active_panel: row.get(6)?,
                    is_favorite: row.get::<_, i64>(7)? != 0,
                    description: row.get(8)?,
                    created_at: row.get(9)?,
                    updated_at: row.get(10)?,
                })
            })
            .map_err(|e| format!("failed to query chart_layouts: {e}"))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| format!("failed to read chart_layout row: {e}"))?);
        }
        Ok(out)
    }

    pub fn upsert_chart_layout(&self, layout: &StoredChartLayout) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO chart_layouts (
                id, name, symbol, timeframe, chart_type, indicators_json,
                active_panel, is_favorite, description, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                layout.id,
                layout.name,
                layout.symbol.trim().to_ascii_uppercase(),
                layout.timeframe,
                layout.chart_type,
                layout.indicators_json,
                layout.active_panel,
                if layout.is_favorite { 1i64 } else { 0i64 },
                layout.description,
                layout.created_at,
                layout.updated_at,
            ],
        )
        .map_err(|e| format!("failed to upsert chart layout '{}': {e}", layout.id))?;
        Ok(())
    }

    pub fn delete_chart_layout(&self, id: &str) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM chart_layouts WHERE id = ?1", params![id])
            .map_err(|e| format!("failed to delete chart layout '{id}': {e}"))?;
        Ok(())
    }

    pub fn upsert_ai_thread(&self, thread: &StoredAiThread) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO ai_threads (
                account_scope, id, title, symbol_hint, timeframe_hint,
                archived_at_ms, deleted_at_ms, created_at_ms, updated_at_ms, server_seq
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(account_scope, id) DO UPDATE SET
                title = excluded.title,
                symbol_hint = excluded.symbol_hint,
                timeframe_hint = excluded.timeframe_hint,
                archived_at_ms = excluded.archived_at_ms,
                deleted_at_ms = excluded.deleted_at_ms,
                created_at_ms = excluded.created_at_ms,
                updated_at_ms = excluded.updated_at_ms,
                server_seq = excluded.server_seq
             WHERE excluded.updated_at_ms > ai_threads.updated_at_ms
                OR (excluded.updated_at_ms = ai_threads.updated_at_ms
                    AND excluded.server_seq >= ai_threads.server_seq)",
            params![
                thread.account_scope,
                thread.id,
                thread.title,
                thread.symbol_hint,
                thread.timeframe_hint,
                thread.archived_at_ms,
                thread.deleted_at_ms,
                thread.created_at_ms,
                thread.updated_at_ms,
                thread.server_seq,
            ],
        )
        .map_err(|e| format!("failed to upsert ai_thread '{}': {e}", thread.id))?;
        Ok(())
    }

    pub fn list_ai_threads(
        &self,
        account_scope: &str,
        include_deleted: bool,
    ) -> Result<Vec<StoredAiThread>, String> {
        let conn = self.lock_conn()?;
        let sql = if include_deleted {
            "SELECT account_scope, id, title, symbol_hint, timeframe_hint,
                    archived_at_ms, deleted_at_ms, created_at_ms, updated_at_ms, server_seq
             FROM ai_threads
             WHERE account_scope = ?1
             ORDER BY updated_at_ms DESC, id ASC"
        } else {
            "SELECT account_scope, id, title, symbol_hint, timeframe_hint,
                    archived_at_ms, deleted_at_ms, created_at_ms, updated_at_ms, server_seq
             FROM ai_threads
             WHERE account_scope = ?1 AND deleted_at_ms IS NULL
             ORDER BY updated_at_ms DESC, id ASC"
        };
        let mut stmt = conn
            .prepare(sql)
            .map_err(|e| format!("failed to prepare list_ai_threads: {e}"))?;
        let rows = stmt
            .query_map(params![account_scope], |row| {
                Ok(StoredAiThread {
                    account_scope: row.get(0)?,
                    id: row.get(1)?,
                    title: row.get(2)?,
                    symbol_hint: row.get(3)?,
                    timeframe_hint: row.get(4)?,
                    archived_at_ms: row.get(5)?,
                    deleted_at_ms: row.get(6)?,
                    created_at_ms: row.get(7)?,
                    updated_at_ms: row.get(8)?,
                    server_seq: row.get(9)?,
                })
            })
            .map_err(|e| format!("failed to query ai_threads: {e}"))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| format!("failed to read ai_thread row: {e}"))?);
        }
        Ok(out)
    }

    pub fn soft_delete_ai_thread(
        &self,
        account_scope: &str,
        thread_id: &str,
        deleted_at_ms: i64,
    ) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE ai_threads
             SET deleted_at_ms = COALESCE(deleted_at_ms, ?3),
                 updated_at_ms = MAX(updated_at_ms, ?3)
             WHERE account_scope = ?1 AND id = ?2",
            params![account_scope, thread_id, deleted_at_ms],
        )
        .map_err(|e| format!("failed to soft-delete ai_thread '{thread_id}': {e}"))?;
        Ok(())
    }

    pub fn upsert_ai_message(&self, msg: &StoredAiMessage) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO ai_messages (
                account_scope, id, thread_id, role, content, thought,
                calls_json, attachments_json, deleted_at_ms, created_at_ms, server_seq
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(account_scope, id) DO UPDATE SET
                thread_id = CASE
                    WHEN excluded.server_seq >= ai_messages.server_seq THEN excluded.thread_id
                    ELSE ai_messages.thread_id
                END,
                role = CASE
                    WHEN excluded.server_seq >= ai_messages.server_seq THEN excluded.role
                    ELSE ai_messages.role
                END,
                content = CASE
                    WHEN excluded.server_seq >= ai_messages.server_seq THEN excluded.content
                    ELSE ai_messages.content
                END,
                thought = CASE
                    WHEN excluded.server_seq >= ai_messages.server_seq THEN excluded.thought
                    ELSE ai_messages.thought
                END,
                calls_json = CASE
                    WHEN excluded.server_seq >= ai_messages.server_seq THEN excluded.calls_json
                    ELSE ai_messages.calls_json
                END,
                attachments_json = CASE
                    WHEN excluded.server_seq >= ai_messages.server_seq THEN excluded.attachments_json
                    ELSE ai_messages.attachments_json
                END,
                deleted_at_ms = COALESCE(ai_messages.deleted_at_ms, excluded.deleted_at_ms),
                created_at_ms = CASE
                    WHEN excluded.server_seq >= ai_messages.server_seq THEN excluded.created_at_ms
                    ELSE ai_messages.created_at_ms
                END,
                server_seq = MAX(ai_messages.server_seq, excluded.server_seq)",
            params![
                msg.account_scope,
                msg.id,
                msg.thread_id,
                msg.role,
                msg.content,
                msg.thought,
                msg.calls_json,
                msg.attachments_json,
                msg.deleted_at_ms,
                msg.created_at_ms,
                msg.server_seq,
            ],
        )
        .map_err(|e| format!("failed to upsert ai_message '{}': {e}", msg.id))?;
        Ok(())
    }

    pub fn list_ai_messages(
        &self,
        account_scope: &str,
        thread_id: &str,
    ) -> Result<Vec<StoredAiMessage>, String> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT account_scope, id, thread_id, role, content, thought,
                        calls_json, attachments_json, deleted_at_ms, created_at_ms, server_seq
                 FROM ai_messages
                 WHERE account_scope = ?1 AND thread_id = ?2 AND deleted_at_ms IS NULL
                 ORDER BY created_at_ms ASC, server_seq ASC, id ASC",
            )
            .map_err(|e| format!("failed to prepare list_ai_messages: {e}"))?;
        let rows = stmt
            .query_map(params![account_scope, thread_id], |row| {
                Ok(StoredAiMessage {
                    account_scope: row.get(0)?,
                    id: row.get(1)?,
                    thread_id: row.get(2)?,
                    role: row.get(3)?,
                    content: row.get(4)?,
                    thought: row.get(5)?,
                    calls_json: row.get(6)?,
                    attachments_json: row.get(7)?,
                    deleted_at_ms: row.get(8)?,
                    created_at_ms: row.get(9)?,
                    server_seq: row.get(10)?,
                })
            })
            .map_err(|e| format!("failed to query ai_messages: {e}"))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| format!("failed to read ai_message row: {e}"))?);
        }
        Ok(out)
    }

    pub fn soft_delete_ai_message(
        &self,
        account_scope: &str,
        message_id: &str,
        deleted_at_ms: i64,
    ) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE ai_messages
             SET deleted_at_ms = COALESCE(deleted_at_ms, ?3)
             WHERE account_scope = ?1 AND id = ?2",
            params![account_scope, message_id, deleted_at_ms],
        )
        .map_err(|e| format!("failed to soft-delete ai_message '{message_id}': {e}"))?;
        Ok(())
    }

    pub fn upsert_ai_attachment(&self, att: &StoredAiAttachment) -> Result<(), String> {
        validate_upload_state(&att.upload_state)?;
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO ai_attachments (
                account_scope, media_id, message_id, mime_type, sha256,
                size_bytes, width, height, file_name, chart_meta_json,
                local_path, upload_state, created_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(account_scope, media_id) DO UPDATE SET
                message_id = excluded.message_id,
                mime_type = excluded.mime_type,
                sha256 = excluded.sha256,
                size_bytes = excluded.size_bytes,
                width = excluded.width,
                height = excluded.height,
                file_name = excluded.file_name,
                chart_meta_json = excluded.chart_meta_json,
                local_path = excluded.local_path,
                upload_state = excluded.upload_state,
                created_at_ms = excluded.created_at_ms",
            params![
                att.account_scope,
                att.media_id,
                att.message_id,
                att.mime_type,
                att.sha256,
                att.size_bytes,
                att.width,
                att.height,
                att.file_name,
                att.chart_meta_json,
                att.local_path,
                att.upload_state,
                att.created_at_ms,
            ],
        )
        .map_err(|e| format!("failed to upsert ai_attachment '{}': {e}", att.media_id))?;
        Ok(())
    }

    pub fn list_ai_attachments_for_message(
        &self,
        account_scope: &str,
        message_id: &str,
    ) -> Result<Vec<StoredAiAttachment>, String> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT account_scope, media_id, message_id, mime_type, sha256,
                        size_bytes, width, height, file_name, chart_meta_json,
                        local_path, upload_state, created_at_ms
                 FROM ai_attachments
                 WHERE account_scope = ?1 AND message_id = ?2
                 ORDER BY created_at_ms ASC, media_id ASC",
            )
            .map_err(|e| format!("failed to prepare list_ai_attachments_for_message: {e}"))?;
        let rows = stmt
            .query_map(params![account_scope, message_id], |row| {
                Ok(StoredAiAttachment {
                    account_scope: row.get(0)?,
                    media_id: row.get(1)?,
                    message_id: row.get(2)?,
                    mime_type: row.get(3)?,
                    sha256: row.get(4)?,
                    size_bytes: row.get(5)?,
                    width: row.get(6)?,
                    height: row.get(7)?,
                    file_name: row.get(8)?,
                    chart_meta_json: row.get(9)?,
                    local_path: row.get(10)?,
                    upload_state: row.get(11)?,
                    created_at_ms: row.get(12)?,
                })
            })
            .map_err(|e| format!("failed to query ai_attachments: {e}"))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| format!("failed to read ai_attachment row: {e}"))?);
        }
        Ok(out)
    }

    pub fn ai_attachment_cache_path(
        &self,
        account_scope: &str,
        media_id: &str,
    ) -> Result<Option<std::path::PathBuf>, String> {
        let conn = self.lock_conn()?;
        let row = conn
            .query_row(
                "SELECT local_path FROM ai_attachments WHERE account_scope = ?1 AND media_id = ?2",
                params![account_scope, media_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(|e| format!("Failed to query cached attachment: {e}"))?;
        Ok(row.flatten().map(std::path::PathBuf::from))
    }

    pub fn update_ai_attachment_upload_state(
        &self,
        account_scope: &str,
        media_id: &str,
        upload_state: &str,
    ) -> Result<(), String> {
        validate_upload_state(upload_state)?;
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE ai_attachments
             SET upload_state = ?3
             WHERE account_scope = ?1 AND media_id = ?2",
            params![account_scope, media_id, upload_state],
        )
        .map_err(|e| format!("failed to update upload_state for '{media_id}': {e}"))?;
        Ok(())
    }

    pub fn get_sync_kv(
        &self,
        account_scope: &str,
        key: &str,
    ) -> Result<Option<StoredSyncKv>, String> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT account_scope, key, value_json, updated_at_ms, server_version, server_seq
             FROM sync_kv_state
             WHERE account_scope = ?1 AND key = ?2",
            params![account_scope, key],
            |row| {
                Ok(StoredSyncKv {
                    account_scope: row.get(0)?,
                    key: row.get(1)?,
                    value_json: row.get(2)?,
                    updated_at_ms: row.get(3)?,
                    server_version: row.get(4)?,
                    server_seq: row.get(5)?,
                })
            },
        )
        .optional()
        .map_err(|e| format!("failed to read sync_kv_state '{key}': {e}"))
    }

    pub fn list_sync_kv(&self, account_scope: &str) -> Result<Vec<StoredSyncKv>, String> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT account_scope, key, value_json, updated_at_ms, server_version, server_seq
                 FROM sync_kv_state
                 WHERE account_scope = ?1
                 ORDER BY key ASC",
            )
            .map_err(|e| format!("failed to prepare list_sync_kv: {e}"))?;
        let rows = stmt
            .query_map(params![account_scope], |row| {
                Ok(StoredSyncKv {
                    account_scope: row.get(0)?,
                    key: row.get(1)?,
                    value_json: row.get(2)?,
                    updated_at_ms: row.get(3)?,
                    server_version: row.get(4)?,
                    server_seq: row.get(5)?,
                })
            })
            .map_err(|e| format!("failed to query sync_kv_state: {e}"))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| format!("failed to read sync_kv_state row: {e}"))?);
        }
        Ok(out)
    }

    pub fn upsert_sync_kv(&self, entry: &StoredSyncKv) -> Result<(), String> {
        validate_sync_kv_entry(&entry.account_scope, &entry.key, &entry.value_json)?;
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO sync_kv_state (
                account_scope, key, value_json, updated_at_ms, server_version, server_seq
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(account_scope, key) DO UPDATE SET
                value_json = excluded.value_json,
                updated_at_ms = excluded.updated_at_ms,
                server_version = excluded.server_version,
                server_seq = excluded.server_seq
             WHERE excluded.updated_at_ms >= sync_kv_state.updated_at_ms",
            params![
                entry.account_scope,
                entry.key,
                entry.value_json,
                entry.updated_at_ms,
                entry.server_version,
                entry.server_seq,
            ],
        )
        .map_err(|e| format!("failed to upsert sync_kv_state '{}': {e}", entry.key))?;
        Ok(())
    }

    /// Projects `account_scope`'s allowlisted settings into `chart_settings`, deleting any
    /// allowlisted key absent in `account_scope` while leaving non-allowlisted local keys intact.
    pub fn apply_account_settings_projection(&self, account_scope: &str) -> Result<(), String> {
        let mut conn = self.lock_conn()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("failed to start projection tx: {e}"))?;

        let mut values = std::collections::HashMap::new();
        {
            let mut stmt = tx
                .prepare("SELECT key, value_json FROM sync_kv_state WHERE account_scope = ?1")
                .map_err(|e| format!("failed to prepare projection select: {e}"))?;
            let rows = stmt
                .query_map(params![account_scope], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(|e| format!("failed to query sync_kv_state for projection: {e}"))?;
            for row in rows {
                let (k, v) = row.map_err(|e| format!("failed to read projection row: {e}"))?;
                values.insert(k, v);
            }
        }

        for key in orca_sync_protocol::SETTINGS_ALLOWLIST {
            if let Some(value_json) = values.get(key) {
                tx.execute(
                    "INSERT OR REPLACE INTO chart_settings (key, value_json) VALUES (?1, ?2)",
                    params![key, value_json],
                )
                .map_err(|e| format!("failed to project setting '{key}': {e}"))?;
            } else {
                tx.execute("DELETE FROM chart_settings WHERE key = ?1", params![key])
                    .map_err(|e| format!("failed to clear absent setting '{key}': {e}"))?;
            }
        }

        tx.commit()
            .map_err(|e| format!("failed to commit projection tx: {e}"))
    }

    pub fn has_other_account_state(&self, account_scope: &str) -> Result<bool, String> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM sync_meta WHERE account_scope != 'local' AND account_scope != ?1
                UNION ALL
                SELECT 1 FROM sync_kv_state WHERE account_scope != 'local' AND account_scope != ?1
                UNION ALL
                SELECT 1 FROM sync_outbox WHERE account_scope != 'local' AND account_scope != ?1
                UNION ALL
                SELECT 1 FROM ai_threads WHERE account_scope != 'local' AND account_scope != ?1
            )",
            params![account_scope],
            |row| row.get(0),
        )
        .map_err(|e| format!("failed to check other account state: {e}"))
    }

    pub fn has_synced_account_state(&self, account_scope: &str) -> Result<bool, String> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM sync_kv_state WHERE account_scope = ?1 AND server_seq > 0
                UNION ALL
                SELECT 1 FROM ai_threads WHERE account_scope = ?1 AND server_seq > 0
                UNION ALL
                SELECT 1 FROM ai_messages WHERE account_scope = ?1 AND server_seq > 0
            )",
            params![account_scope],
            |row| row.get(0),
        )
        .map_err(|e| format!("failed to check synced account state: {e}"))
    }

    /// Projects `account_scope`'s allowlisted settings over `'local'` fallback values into
    /// `chart_settings`, leaving non-allowlisted local keys intact.
    pub fn apply_account_settings_projection_with_local_fallback(
        &self,
        account_scope: &str,
    ) -> Result<(), String> {
        let mut conn = self.lock_conn()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("failed to start projection tx: {e}"))?;

        let mut values = std::collections::HashMap::new();
        for scope in ["local", account_scope] {
            let mut stmt = tx
                .prepare("SELECT key, value_json FROM sync_kv_state WHERE account_scope = ?1")
                .map_err(|e| format!("failed to prepare projection select: {e}"))?;
            let rows = stmt
                .query_map(params![scope], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(|e| format!("failed to query sync_kv_state for projection: {e}"))?;
            for row in rows {
                let (k, v) = row.map_err(|e| format!("failed to read projection row: {e}"))?;
                values.insert(k, v);
            }
        }

        for key in orca_sync_protocol::SETTINGS_ALLOWLIST {
            if let Some(value_json) = values.get(key) {
                tx.execute(
                    "INSERT OR REPLACE INTO chart_settings (key, value_json) VALUES (?1, ?2)",
                    params![key, value_json],
                )
                .map_err(|e| format!("failed to project setting '{key}': {e}"))?;
            } else {
                tx.execute("DELETE FROM chart_settings WHERE key = ?1", params![key])
                    .map_err(|e| format!("failed to clear absent setting '{key}': {e}"))?;
            }
        }

        tx.commit()
            .map_err(|e| format!("failed to commit projection tx: {e}"))
    }

    pub fn enqueue_sync_outbox(
        &self,
        account_scope: &str,
        entity_type: &str,
        entity_id: &str,
        op: &str,
        payload_json: &str,
        created_at_ms: i64,
    ) -> Result<i64, String> {
        if !matches!(
            entity_type,
            "vault" | "setting" | "ai_thread" | "ai_message" | "media_upload"
        ) {
            return Err(format!("Invalid sync outbox entity_type '{entity_type}'"));
        }
        if !matches!(op, "upsert" | "delete") {
            return Err(format!("Invalid sync outbox op '{op}'"));
        }
        if entity_type == "setting" {
            if !orca_sync_protocol::settings::is_allowlisted_setting_key(entity_id) {
                return Err("Setting key is not allowlisted for sync".to_string());
            }
            if op == "upsert" {
                validate_setting_outbox_payload(entity_id, payload_json)?;
            }
        }

        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO sync_outbox (
                account_scope, entity_type, entity_id, op, payload_json,
                attempts, next_retry_at_ms, last_error, created_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, 0, 0, NULL, ?6)",
            params![
                account_scope,
                entity_type,
                entity_id,
                op,
                payload_json,
                created_at_ms
            ],
        )
        .map_err(|e| format!("failed to enqueue sync_outbox item: {e}"))?;
        Ok(conn.last_insert_rowid())
    }

    pub fn list_pending_outbox(
        &self,
        account_scope: &str,
        now_ms: i64,
        limit: usize,
    ) -> Result<Vec<SyncOutboxItem>, String> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let capped = i64::try_from(limit).unwrap_or(i64::MAX);
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT seq, account_scope, entity_type, entity_id, op, payload_json,
                        attempts, next_retry_at_ms, last_error, created_at_ms
                 FROM sync_outbox
                 WHERE account_scope = ?1 AND next_retry_at_ms <= ?2
                 ORDER BY seq ASC
                 LIMIT ?3",
            )
            .map_err(|e| format!("failed to prepare list_pending_outbox: {e}"))?;
        let rows = stmt
            .query_map(params![account_scope, now_ms, capped], |row| {
                Ok(SyncOutboxItem {
                    seq: row.get(0)?,
                    account_scope: row.get(1)?,
                    entity_type: row.get(2)?,
                    entity_id: row.get(3)?,
                    op: row.get(4)?,
                    payload_json: row.get(5)?,
                    attempts: row.get(6)?,
                    next_retry_at_ms: row.get(7)?,
                    last_error: row.get(8)?,
                    created_at_ms: row.get(9)?,
                })
            })
            .map_err(|e| format!("failed to query sync_outbox: {e}"))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| format!("failed to read sync_outbox row: {e}"))?);
        }
        Ok(out)
    }

    pub fn mark_outbox_done(&self, seq: i64) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM sync_outbox WHERE seq = ?1", params![seq])
            .map_err(|e| format!("failed to delete sync_outbox seq {seq}: {e}"))?;
        Ok(())
    }

    pub fn mark_outbox_retry(
        &self,
        seq: i64,
        next_retry_at_ms: i64,
        err: &str,
    ) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE sync_outbox
             SET attempts = attempts + 1,
                 next_retry_at_ms = ?2,
                 last_error = ?3
             WHERE seq = ?1",
            params![seq, next_retry_at_ms, err],
        )
        .map_err(|e| format!("failed to update sync_outbox retry seq {seq}: {e}"))?;
        Ok(())
    }

    pub fn count_pending_outbox(&self, account_scope: &str) -> Result<i64, String> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT COUNT(*) FROM sync_outbox WHERE account_scope = ?1",
            params![account_scope],
            |row| row.get(0),
        )
        .map_err(|e| format!("failed to count pending outbox items: {e}"))
    }

    pub fn get_or_create_sync_meta(&self, account_scope: &str) -> Result<SyncMeta, String> {
        let mut conn = self.lock_conn()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("failed to start sync_meta tx: {e}"))?;

        if let Some(existing) = tx
            .query_row(
                "SELECT account_scope, server_user_id, device_id, last_seq,
                        last_synced_at_ms, vault_version, sync_base_url
                 FROM sync_meta
                 WHERE account_scope = ?1",
                params![account_scope],
                |row| {
                    Ok(SyncMeta {
                        account_scope: row.get(0)?,
                        server_user_id: row.get(1)?,
                        device_id: row.get(2)?,
                        last_seq: row.get(3)?,
                        last_synced_at_ms: row.get(4)?,
                        vault_version: row.get(5)?,
                        sync_base_url: row.get(6)?,
                    })
                },
            )
            .optional()
            .map_err(|e| format!("failed to query sync_meta for '{account_scope}': {e}"))?
        {
            tx.commit()
                .map_err(|e| format!("failed to commit sync_meta read tx: {e}"))?;
            return Ok(existing);
        }

        // Reuse the installation's persisted device_id across accounts on the same desktop.
        let device_id = tx
            .query_row("SELECT device_id FROM sync_meta LIMIT 1", [], |row| {
                row.get::<_, String>(0)
            })
            .optional()
            .map_err(|e| format!("failed to read existing device_id: {e}"))?
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

        let meta = SyncMeta {
            account_scope: account_scope.to_string(),
            server_user_id: None,
            device_id,
            last_seq: 0,
            last_synced_at_ms: None,
            vault_version: 0,
            sync_base_url: None,
        };
        tx.execute(
            "INSERT INTO sync_meta (
                account_scope, server_user_id, device_id, last_seq,
                last_synced_at_ms, vault_version, sync_base_url
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                meta.account_scope,
                meta.server_user_id,
                meta.device_id,
                meta.last_seq,
                meta.last_synced_at_ms,
                meta.vault_version,
                meta.sync_base_url,
            ],
        )
        .map_err(|e| format!("failed to insert sync_meta for '{account_scope}': {e}"))?;
        tx.commit()
            .map_err(|e| format!("failed to commit sync_meta create tx: {e}"))?;
        Ok(meta)
    }

    pub fn update_sync_meta(&self, meta: &SyncMeta) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO sync_meta (
                account_scope, server_user_id, device_id, last_seq,
                last_synced_at_ms, vault_version, sync_base_url
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(account_scope) DO UPDATE SET
                server_user_id = excluded.server_user_id,
                device_id = excluded.device_id,
                last_seq = excluded.last_seq,
                last_synced_at_ms = excluded.last_synced_at_ms,
                vault_version = excluded.vault_version,
                sync_base_url = excluded.sync_base_url",
            params![
                meta.account_scope,
                meta.server_user_id,
                meta.device_id,
                meta.last_seq,
                meta.last_synced_at_ms,
                meta.vault_version,
                meta.sync_base_url,
            ],
        )
        .map_err(|e| {
            format!(
                "failed to update sync_meta for '{}': {e}",
                meta.account_scope
            )
        })?;
        Ok(())
    }

    pub fn set_sync_base_url_meta(
        &self,
        account_scope: &str,
        sync_base_url: Option<&str>,
    ) -> Result<(), String> {
        let _ = self.get_or_create_sync_meta(account_scope)?;
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE sync_meta SET sync_base_url = ?2 WHERE account_scope = ?1",
            params![account_scope, sync_base_url],
        )
        .map_err(|e| format!("failed to update sync_base_url for '{account_scope}': {e}"))?;
        Ok(())
    }

    pub fn reset_sync_cursor_for_base_url_change(&self, account_scope: &str) -> Result<(), String> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE sync_meta
             SET server_user_id = NULL,
                 last_seq = 0,
                 last_synced_at_ms = NULL
             WHERE account_scope = ?1",
            params![account_scope],
        )
        .map_err(|e| format!("failed to reset sync cursor for '{account_scope}': {e}"))?;
        Ok(())
    }

    pub fn set_sync_vault_version_meta(
        &self,
        account_scope: &str,
        vault_version: i64,
    ) -> Result<(), String> {
        let _ = self.get_or_create_sync_meta(account_scope)?;
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE sync_meta SET vault_version = ?2 WHERE account_scope = ?1",
            params![account_scope, vault_version],
        )
        .map_err(|e| format!("failed to update vault_version for '{account_scope}': {e}"))?;
        Ok(())
    }

    pub fn set_sync_cursor_meta(
        &self,
        account_scope: &str,
        last_seq: i64,
        last_synced_at_ms: i64,
    ) -> Result<(), String> {
        let _ = self.get_or_create_sync_meta(account_scope)?;
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE sync_meta
             SET last_seq = MAX(last_seq, ?2),
                 last_synced_at_ms = ?3
             WHERE account_scope = ?1",
            params![account_scope, last_seq, last_synced_at_ms],
        )
        .map_err(|e| format!("failed to update sync cursor for '{account_scope}': {e}"))?;
        Ok(())
    }

    pub fn set_sync_bootstrap_meta(
        &self,
        account_scope: &str,
        server_user_id: &str,
        last_seq: i64,
        last_synced_at_ms: i64,
        vault_version: i64,
    ) -> Result<(), String> {
        let _ = self.get_or_create_sync_meta(account_scope)?;
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE sync_meta
             SET server_user_id = ?2,
                 last_seq = MAX(last_seq, ?3),
                 last_synced_at_ms = ?4,
                 vault_version = ?5
             WHERE account_scope = ?1",
            params![
                account_scope,
                server_user_id,
                last_seq,
                last_synced_at_ms,
                vault_version
            ],
        )
        .map_err(|e| format!("failed to update bootstrap sync_meta for '{account_scope}': {e}"))?;
        Ok(())
    }

    pub(crate) fn with_conn<F, R>(&self, f: F) -> Result<R, String>
    where
        F: FnOnce(&mut Connection) -> Result<R, String>,
    {
        let mut conn = self.lock_conn()?;
        f(&mut conn)
    }

    fn lock_conn(&self) -> Result<MutexGuard<'_, Connection>, String> {
        self.conn
            .lock()
            .map_err(|_| "database connection mutex poisoned".to_string())
    }
}

/// Copies `legacy_path` to `dev_path` only if `legacy_path` starts with `SQLITE_MAGIC`
/// and the resulting copy passes `PRAGMA quick_check`. Never writes to `legacy_path`.
fn try_clone_valid_legacy(legacy_path: &Path, dev_path: &Path) {
    if !legacy_path.is_file() {
        return;
    }

    let Ok(mut file) = std::fs::File::open(legacy_path) else {
        return;
    };
    let mut header = [0u8; 16];
    if file.read_exact(&mut header).is_err() || &header != SQLITE_MAGIC {
        return;
    }
    drop(file);

    if std::fs::copy(legacy_path, dev_path).is_err() {
        let _ = std::fs::remove_file(dev_path);
        return;
    }

    if !validate_sqlite_copy(dev_path) {
        let _ = std::fs::remove_file(dev_path);
    }
}

fn validate_sqlite_copy(path: &Path) -> bool {
    let Ok(conn) = Connection::open(path) else {
        return false;
    };
    let Ok(mut stmt) = conn.prepare("PRAGMA quick_check;") else {
        return false;
    };
    let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) else {
        return false;
    };

    let mut saw_ok = false;
    for row in rows {
        match row {
            Ok(val) if val.eq_ignore_ascii_case("ok") => saw_ok = true,
            _ => return false,
        }
    }
    saw_ok
}

fn run_migrations(conn: &mut Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_version (
            version INTEGER PRIMARY KEY
         );",
    )
    .map_err(|e| format!("failed to create schema_version table: {e}"))?;

    let current_version: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_version",
            [],
            |row| row.get(0),
        )
        .map_err(|e| format!("failed to read current schema_version: {e}"))?;

    if current_version < 1 {
        migrate_v1(conn)?;
    }
    if current_version < 2 {
        migrate_v2(conn)?;
    }
    if current_version < 3 {
        migrate_v3(conn)?;
    }
    if current_version < 4 {
        migrate_v4(conn)?;
    }
    if current_version < 5 {
        migrate_v5(conn)?;
    }
    if current_version < 6 {
        migrate_v6(conn)?;
    }
    if current_version < 7 {
        migrate_v7(conn)?;
    }
    if current_version < 8 {
        migrate_v8(conn)?;
    }
    if current_version < 9 {
        migrate_v9(conn)?;
    }

    Ok(())
}

fn validate_upload_state(upload_state: &str) -> Result<(), String> {
    if matches!(
        upload_state,
        "local_only" | "uploading" | "uploaded" | "failed"
    ) {
        Ok(())
    } else {
        Err(format!("Invalid attachment upload_state '{upload_state}'"))
    }
}

fn scan_forbidden_secret_keys(value: &serde_json::Value) -> Result<(), String> {
    const FORBIDDEN: [&str; 7] = [
        "apikey",
        "secret",
        "token",
        "password",
        "credential",
        "privatekey",
        "authorization",
    ];
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                let normalized: String = k
                    .chars()
                    .filter(|c| *c != '_' && *c != '-')
                    .flat_map(|c| c.to_lowercase())
                    .collect();
                if let Some(matched) = FORBIDDEN.iter().find(|p| normalized.contains(**p)) {
                    return Err(format!(
                        "Setting payload contains forbidden secret field matching '{matched}'"
                    ));
                }
                scan_forbidden_secret_keys(v)?;
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                scan_forbidden_secret_keys(item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_sync_kv_entry(account_scope: &str, key: &str, value_json: &str) -> Result<(), String> {
    if !orca_sync_protocol::settings::is_allowlisted_setting_key(key) {
        return Err("Setting key is not allowlisted for sync".to_string());
    }
    if account_scope == "local" {
        if value_json.len() > orca_sync_protocol::MAX_SETTINGS_BYTES {
            return Err(format!(
                "Setting payload exceeds maximum size of {} bytes",
                orca_sync_protocol::MAX_SETTINGS_BYTES
            ));
        }
        let parsed: serde_json::Value = serde_json::from_str(value_json)
            .map_err(|_| "Setting payload must be valid JSON".to_string())?;
        // Local snapshots retain device-local provider fields (baseUrl/model/protocol/insecureHttpOrigin)
        // so sign-out restores full local AI config, while still blocking secret fields.
        scan_forbidden_secret_keys(&parsed)
    } else {
        orca_sync_protocol::settings::validate_setting_payload(key, value_json)
    }
}

fn validate_setting_outbox_payload(key: &str, payload_json: &str) -> Result<(), String> {
    const ALLOWED_WRAPPER_KEYS: [&str; 4] = ["valueJson", "updatedAtMs", "originDeviceId", "key"];

    if payload_json.len() > orca_sync_protocol::MAX_VAULT_ENVELOPE_BYTES {
        return Err(format!(
            "Setting outbox payload exceeds maximum size of {} bytes",
            orca_sync_protocol::MAX_VAULT_ENVELOPE_BYTES
        ));
    }

    if let Ok(ref parsed @ serde_json::Value::Object(ref map)) =
        serde_json::from_str::<serde_json::Value>(payload_json)
    {
        if map.contains_key("valueJson") {
            let value_json = map
                .get("valueJson")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| "Setting outbox wrapper valueJson must be a string".to_string())?;
            if map
                .keys()
                .any(|k| !ALLOWED_WRAPPER_KEYS.contains(&k.as_str()))
            {
                return Err("Setting outbox wrapper contains unexpected field".to_string());
            }
            if let Some(wrapper_key) = map.get("key") {
                if wrapper_key.as_str() != Some(key) {
                    return Err("Setting outbox wrapper key does not match entity_id".to_string());
                }
            }
            scan_forbidden_secret_keys(parsed)?;
            return orca_sync_protocol::settings::validate_setting_payload(key, value_json);
        }
    }
    orca_sync_protocol::settings::validate_setting_payload(key, payload_json)
}

fn map_kline_drawing_tool(raw_type: &str) -> Option<&'static str> {
    match raw_type.trim().to_ascii_lowercase().as_str() {
        "segment" | "straightline" | "trendline" => Some("TrendLine"),
        "rayline" | "ray" => Some("Ray"),
        "horizontalstraightline" | "horizontalsegment" | "priceline" | "horizontalline" => {
            Some("HorizontalLine")
        }
        "verticalstraightline" | "verticalline" => Some("VerticalLine"),
        "parallelstraightline" | "parallelchannel" => Some("ParallelChannel"),
        "fibonacciline" | "fibonacciretracement" => Some("FibonacciRetracement"),
        "rect" | "rectangle" => Some("Rect"),
        "simpleannotation" | "text" | "textlabel" => Some("TextLabel"),
        _ => None,
    }
}

fn normalize_legacy_indicator_name(raw: &str) -> String {
    match raw.trim().to_ascii_uppercase().as_str() {
        "BOLL" => "Bollinger Bands".to_string(),
        "VOL" => "Volume".to_string(),
        _ => raw.trim().to_string(),
    }
}

fn table_has_column(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    column: &str,
) -> Result<bool, String> {
    if !matches!(table, "user_profile" | "drawings" | "indicators") {
        return Err(format!("unsupported table '{table}' in column check"));
    }
    let sql = format!("PRAGMA table_info({table})");
    let mut stmt = tx
        .prepare(&sql)
        .map_err(|e| format!("failed to inspect {table} columns: {e}"))?;
    let mut rows = stmt
        .query([])
        .map_err(|e| format!("failed to read {table} table_info: {e}"))?;
    while let Some(row) = rows
        .next()
        .map_err(|e| format!("failed to step {table} table_info: {e}"))?
    {
        let name: String = row
            .get(1)
            .map_err(|e| format!("failed to read column name in {table}: {e}"))?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

fn set_schema_version(tx: &rusqlite::Transaction<'_>, version: i64) -> Result<(), String> {
    tx.execute("DELETE FROM schema_version", [])
        .map_err(|e| format!("failed to clear schema_version for v{version}: {e}"))?;
    tx.execute(
        "INSERT INTO schema_version (version) VALUES (?1)",
        params![version],
    )
    .map_err(|e| format!("failed to set schema_version to v{version}: {e}"))?;
    Ok(())
}

fn migrate_v1(conn: &mut Connection) -> Result<(), String> {
    let tx = conn
        .transaction()
        .map_err(|e| format!("failed to start v1 migration transaction: {e}"))?;

    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS drawings (
            id TEXT PRIMARY KEY,
            type TEXT NOT NULL,
            symbol TEXT NOT NULL,
            timeframe TEXT,
            points_json TEXT NOT NULL,
            style_json TEXT NOT NULL,
            lock INTEGER DEFAULT 0,
            visible INTEGER DEFAULT 1,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_drawings_symbol ON drawings (symbol);

        CREATE TABLE IF NOT EXISTS indicators (
            id TEXT PRIMARY KEY,
            symbol TEXT NOT NULL,
            name TEXT NOT NULL,
            pane_id TEXT NOT NULL,
            calc_params_json TEXT NOT NULL,
            visible INTEGER DEFAULT 1,
            styles_json TEXT
        );

        CREATE INDEX IF NOT EXISTS idx_indicators_symbol ON indicators (symbol);

        CREATE TABLE IF NOT EXISTS watchlists (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            symbols_json TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS chart_settings (
            key TEXT PRIMARY KEY,
            value_json TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS alerts (
            id TEXT PRIMARY KEY,
            symbol TEXT NOT NULL,
            target_price REAL NOT NULL,
            direction TEXT NOT NULL,
            triggered INTEGER DEFAULT 0,
            note TEXT,
            created_at INTEGER NOT NULL,
            triggered_at INTEGER
        );

        CREATE TABLE IF NOT EXISTS paper_accounts (
            id TEXT PRIMARY KEY,
            data_json TEXT NOT NULL
        );",
    )
    .map_err(|e| format!("failed to execute v1 schema migration: {e}"))?;

    let wl_count: i64 = tx
        .query_row("SELECT count(*) FROM watchlists", [], |row| row.get(0))
        .map_err(|e| format!("failed to count watchlists: {e}"))?;
    if wl_count == 0 {
        tx.execute(
            "INSERT INTO watchlists (id, name, symbols_json) VALUES (?1, ?2, ?3)",
            params!["default", "My Watchlist", "[]"],
        )
        .map_err(|e| format!("failed to seed default watchlist: {e}"))?;
    }

    set_schema_version(&tx, 1)?;
    tx.commit()
        .map_err(|e| format!("failed to commit v1 migration: {e}"))
}

fn migrate_v2(conn: &mut Connection) -> Result<(), String> {
    let tx = conn
        .transaction()
        .map_err(|e| format!("failed to start v2 migration transaction: {e}"))?;

    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS chart_layouts (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            symbol TEXT NOT NULL,
            timeframe TEXT NOT NULL,
            chart_type TEXT NOT NULL,
            indicators_json TEXT NOT NULL,
            active_panel TEXT,
            is_favorite INTEGER DEFAULT 0,
            description TEXT,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_chart_layouts_updated ON chart_layouts (updated_at DESC);",
    )
    .map_err(|e| format!("failed to execute v2 schema migration: {e}"))?;

    let layout_count: i64 = tx
        .query_row("SELECT count(*) FROM chart_layouts", [], |row| row.get(0))
        .map_err(|e| format!("failed to count chart_layouts: {e}"))?;
    if layout_count == 0 {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let default_indicators = serde_json::json!([
            {
                "id": "default_ema_20",
                "name": "EMA",
                "paneId": "candle_pane",
                "calcParams": [20],
                "visible": true
            },
            {
                "id": "default_rsi_14",
                "name": "RSI",
                "paneId": "pane_rsi",
                "calcParams": [14],
                "visible": true
            }
        ])
        .to_string();

        tx.execute(
            "INSERT INTO chart_layouts (
                id, name, symbol, timeframe, chart_type, indicators_json,
                active_panel, is_favorite, description, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                "layout_live_main",
                "Live Chart Setup",
                "",
                "1h",
                "candle_solid",
                default_indicators,
                "watchlist",
                1i64,
                "Live provider chart with EMA and RSI",
                now_ms,
                now_ms,
            ],
        )
        .map_err(|e| format!("failed to seed default chart_layout: {e}"))?;
    }

    set_schema_version(&tx, 2)?;
    tx.commit()
        .map_err(|e| format!("failed to commit v2 migration: {e}"))
}

fn migrate_v3(conn: &mut Connection) -> Result<(), String> {
    let tx = conn
        .transaction()
        .map_err(|e| format!("failed to start v3 migration transaction: {e}"))?;

    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS user_profile (
            id TEXT PRIMARY KEY,
            email TEXT,
            name TEXT,
            avatar_url TEXT,
            plan TEXT DEFAULT 'enterprise',
            updated_at INTEGER NOT NULL
        );",
    )
    .map_err(|e| format!("failed to execute v3 schema migration: {e}"))?;

    set_schema_version(&tx, 3)?;
    tx.commit()
        .map_err(|e| format!("failed to commit v3 migration: {e}"))
}

fn migrate_v4(conn: &mut Connection) -> Result<(), String> {
    let tx = conn
        .transaction()
        .map_err(|e| format!("failed to start v4 migration transaction: {e}"))?;

    let has_plan_column = {
        let mut stmt = tx
            .prepare("PRAGMA table_info(user_profile)")
            .map_err(|e| format!("failed to inspect user_profile columns: {e}"))?;
        let mut rows = stmt
            .query([])
            .map_err(|e| format!("failed to read user_profile table_info: {e}"))?;
        let mut found = false;
        while let Some(row) = rows
            .next()
            .map_err(|e| format!("failed to step user_profile table_info: {e}"))?
        {
            let name: String = row
                .get(1)
                .map_err(|e| format!("failed to read column name: {e}"))?;
            if name == "plan" {
                found = true;
                break;
            }
        }
        found
    };

    if !has_plan_column {
        tx.execute(
            "ALTER TABLE user_profile ADD COLUMN plan TEXT DEFAULT 'enterprise'",
            [],
        )
        .map_err(|e| format!("failed to add plan column to user_profile: {e}"))?;
    }

    set_schema_version(&tx, 4)?;
    tx.commit()
        .map_err(|e| format!("failed to commit v4 migration: {e}"))
}

fn migrate_v5(conn: &mut Connection) -> Result<(), String> {
    let tx = conn
        .transaction()
        .map_err(|e| format!("failed to start v5 migration transaction: {e}"))?;

    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS market_memory_episodes (
            id TEXT PRIMARY KEY,
            symbol TEXT NOT NULL,
            timeframe TEXT NOT NULL,
            source TEXT NOT NULL,
            side TEXT NOT NULL,
            entry_price REAL NOT NULL,
            exit_price REAL,
            stop_loss REAL,
            take_profit REAL,
            size REAL,
            realized_pnl REAL,
            realized_r REAL,
            outcome TEXT NOT NULL,
            feature_vector_json TEXT NOT NULL,
            metadata_json TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_market_memory_symbol ON market_memory_episodes (symbol, created_at DESC);",
    )
    .map_err(|e| format!("failed to execute v5 schema migration: {e}"))?;

    set_schema_version(&tx, 5)?;
    tx.commit()
        .map_err(|e| format!("failed to commit v5 migration: {e}"))
}

fn migrate_v6(conn: &mut Connection) -> Result<(), String> {
    let tx = conn
        .transaction()
        .map_err(|e| format!("failed to start v6 migration transaction: {e}"))?;

    if !table_has_column(&tx, "drawings", "legacy_payload_json")? {
        tx.execute(
            "ALTER TABLE drawings ADD COLUMN legacy_payload_json TEXT",
            [],
        )
        .map_err(|e| format!("failed to add legacy_payload_json to drawings: {e}"))?;
    }
    if !table_has_column(&tx, "indicators", "legacy_payload_json")? {
        tx.execute(
            "ALTER TABLE indicators ADD COLUMN legacy_payload_json TEXT",
            [],
        )
        .map_err(|e| format!("failed to add legacy_payload_json to indicators: {e}"))?;
    }

    {
        let mut stmt = tx
            .prepare(
                "SELECT id, type, symbol, timeframe, points_json, style_json,
                        COALESCE(lock, 0), COALESCE(visible, 1), created_at, updated_at
                 FROM drawings
                 WHERE type != 'egui_charts_doc' AND legacy_payload_json IS NULL",
            )
            .map_err(|e| format!("failed to query legacy drawings in v6 migration: {e}"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, i64>(8)?,
                    row.get::<_, i64>(9)?,
                ))
            })
            .map_err(|e| format!("failed to map legacy drawings in v6 migration: {e}"))?;

        let mut updates = Vec::new();
        for row in rows {
            let (id, typ, sym, tf, pts, style, lock, visible, created, updated) =
                row.map_err(|e| format!("failed to read drawing row in v6 migration: {e}"))?;
            let raw = serde_json::json!({
                "id": id,
                "type": typ,
                "symbol": sym,
                "timeframe": tf,
                "points_json": pts,
                "style_json": style,
                "lock": lock,
                "visible": visible,
                "created_at": created,
                "updated_at": updated,
            })
            .to_string();
            updates.push((raw, id));
        }
        drop(stmt);
        for (raw, id) in updates {
            tx.execute(
                "UPDATE drawings SET legacy_payload_json = ?1 WHERE id = ?2",
                params![raw, id],
            )
            .map_err(|e| format!("failed to archive legacy drawing '{id}': {e}"))?;
        }
    }

    {
        let mut stmt = tx
            .prepare(
                "SELECT id, symbol, name, pane_id, calc_params_json,
                        COALESCE(visible, 1), styles_json
                 FROM indicators
                 WHERE legacy_payload_json IS NULL",
            )
            .map_err(|e| format!("failed to query legacy indicators in v6 migration: {e}"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, Option<String>>(6)?,
                ))
            })
            .map_err(|e| format!("failed to map legacy indicators in v6 migration: {e}"))?;

        let mut updates = Vec::new();
        for row in rows {
            let (id, sym, name, pane_id, params_json, visible, styles_json) =
                row.map_err(|e| format!("failed to read indicator row in v6 migration: {e}"))?;
            let raw = serde_json::json!({
                "id": id,
                "symbol": sym,
                "name": name,
                "pane_id": pane_id,
                "calc_params_json": params_json,
                "visible": visible,
                "styles_json": styles_json,
            })
            .to_string();
            let normalized = normalize_legacy_indicator_name(&name);
            updates.push((raw, normalized, id));
        }
        drop(stmt);
        for (raw, normalized, id) in updates {
            tx.execute(
                "UPDATE indicators SET legacy_payload_json = ?1, name = ?2 WHERE id = ?3",
                params![raw, normalized, id],
            )
            .map_err(|e| format!("failed to archive legacy indicator '{id}': {e}"))?;
        }
    }

    set_schema_version(&tx, 6)?;
    tx.commit()
        .map_err(|e| format!("failed to commit v6 migration: {e}"))
}

fn migrate_v7(conn: &mut Connection) -> Result<(), String> {
    let tx = conn
        .transaction()
        .map_err(|e| format!("failed to start v7 migration transaction: {e}"))?;

    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS candle_cache (
            symbol TEXT NOT NULL,
            timeframe TEXT NOT NULL,
            bars_json TEXT NOT NULL,
            source TEXT NOT NULL DEFAULT 'CACHE',
            updated_at INTEGER NOT NULL,
            PRIMARY KEY (symbol, timeframe)
        );

        CREATE INDEX IF NOT EXISTS idx_candle_cache_updated
            ON candle_cache (updated_at DESC);",
    )
    .map_err(|e| format!("failed to execute v7 candle_cache migration: {e}"))?;

    set_schema_version(&tx, 7)?;
    tx.commit()
        .map_err(|e| format!("failed to commit v7 migration: {e}"))
}

fn migrate_v8(conn: &mut Connection) -> Result<(), String> {
    let tx = conn
        .transaction()
        .map_err(|e| format!("failed to start v8 migration transaction: {e}"))?;

    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS econ_datasets (
            account_scope TEXT NOT NULL DEFAULT 'public',
            dataset_id TEXT NOT NULL,
            provider_id TEXT NOT NULL,
            title TEXT NOT NULL,
            schema_version INTEGER NOT NULL DEFAULT 1,
            dataset_version INTEGER NOT NULL DEFAULT 0,
            latest_seq INTEGER NOT NULL DEFAULT 0,
            observation_count INTEGER NOT NULL DEFAULT 0,
            checksum_sha256 TEXT NOT NULL DEFAULT '',
            frequency TEXT NOT NULL,
            license_name TEXT NOT NULL,
            attribution_text TEXT NOT NULL,
            delay_disclosure TEXT NOT NULL,
            last_modified_at TEXT,
            size_bytes INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (account_scope, dataset_id)
        );

        CREATE TABLE IF NOT EXISTS econ_observations (
            account_scope TEXT NOT NULL DEFAULT 'public',
            obs_id TEXT NOT NULL,
            dataset_id TEXT NOT NULL,
            country_iso3 TEXT NOT NULL,
            region_code TEXT,
            indicator_code TEXT NOT NULL,
            observation_date TEXT NOT NULL,
            publication_date TEXT,
            revision_date TEXT,
            value REAL,
            currency TEXT,
            unit TEXT NOT NULL,
            frequency TEXT NOT NULL,
            seasonal_adjustment TEXT NOT NULL,
            quality TEXT NOT NULL,
            source_attribution TEXT NOT NULL,
            dataset_version INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (account_scope, obs_id)
        );
        CREATE INDEX IF NOT EXISTS idx_econ_obs_lookup
            ON econ_observations (account_scope, dataset_id, indicator_code, country_iso3, observation_date);
        CREATE INDEX IF NOT EXISTS idx_econ_obs_pubdate
            ON econ_observations (account_scope, publication_date);

        CREATE TABLE IF NOT EXISTS econ_revisions (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            account_scope TEXT NOT NULL DEFAULT 'public',
            obs_id TEXT NOT NULL,
            dataset_id TEXT NOT NULL,
            previous_value REAL,
            new_value REAL,
            revised_at TEXT NOT NULL,
            previous_version INTEGER NOT NULL,
            new_version INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS econ_sync_meta (
            account_scope TEXT NOT NULL DEFAULT 'public',
            dataset_id TEXT NOT NULL,
            local_version INTEGER NOT NULL DEFAULT 0,
            local_seq INTEGER NOT NULL DEFAULT 0,
            last_synced_at TEXT,
            pinned INTEGER NOT NULL DEFAULT 0,
            checksum_sha256 TEXT NOT NULL DEFAULT '',
            PRIMARY KEY (account_scope, dataset_id)
        );

        CREATE TABLE IF NOT EXISTS econ_blobs (
            account_scope TEXT NOT NULL DEFAULT 'public',
            blob_key TEXT NOT NULL,
            codec INTEGER NOT NULL DEFAULT 0,
            payload BLOB NOT NULL,
            checksum_sha256 TEXT NOT NULL,
            uncompressed_bytes INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (account_scope, blob_key)
        );",
    )
    .map_err(|e| format!("failed to execute v8 economic intelligence migration: {e}"))?;

    set_schema_version(&tx, 8)?;
    tx.commit()
        .map_err(|e| format!("failed to commit v8 migration: {e}"))
}

fn migrate_v9(conn: &mut Connection) -> Result<(), String> {
    let tx = conn
        .transaction()
        .map_err(|e| format!("failed to start v9 migration transaction: {e}"))?;

    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS ai_threads (
            account_scope TEXT NOT NULL,
            id TEXT NOT NULL,
            title TEXT NOT NULL,
            symbol_hint TEXT,
            timeframe_hint TEXT,
            archived_at_ms INTEGER,
            deleted_at_ms INTEGER,
            created_at_ms INTEGER NOT NULL,
            updated_at_ms INTEGER NOT NULL,
            server_seq INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (account_scope, id)
        );
        CREATE INDEX IF NOT EXISTS idx_local_ai_threads_updated
            ON ai_threads (account_scope, updated_at_ms DESC);

        CREATE TABLE IF NOT EXISTS ai_messages (
            account_scope TEXT NOT NULL,
            id TEXT NOT NULL,
            thread_id TEXT NOT NULL,
            role TEXT NOT NULL,
            content TEXT NOT NULL,
            thought TEXT,
            calls_json TEXT NOT NULL DEFAULT '[]',
            attachments_json TEXT NOT NULL DEFAULT '[]',
            deleted_at_ms INTEGER,
            created_at_ms INTEGER NOT NULL,
            server_seq INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (account_scope, id)
        );
        CREATE INDEX IF NOT EXISTS idx_local_ai_messages_thread
            ON ai_messages (account_scope, thread_id, created_at_ms ASC, server_seq ASC);

        CREATE TABLE IF NOT EXISTS ai_attachments (
            account_scope TEXT NOT NULL,
            media_id TEXT NOT NULL,
            message_id TEXT,
            mime_type TEXT NOT NULL,
            sha256 TEXT NOT NULL,
            size_bytes INTEGER NOT NULL,
            width INTEGER,
            height INTEGER,
            file_name TEXT,
            chart_meta_json TEXT,
            local_path TEXT,
            upload_state TEXT NOT NULL DEFAULT 'local_only',
            created_at_ms INTEGER NOT NULL,
            PRIMARY KEY (account_scope, media_id)
        );

        CREATE TABLE IF NOT EXISTS sync_kv_state (
            account_scope TEXT NOT NULL,
            key TEXT NOT NULL,
            value_json TEXT NOT NULL,
            updated_at_ms INTEGER NOT NULL,
            server_version INTEGER NOT NULL DEFAULT 0,
            server_seq INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (account_scope, key)
        );

        CREATE TABLE IF NOT EXISTS sync_outbox (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            account_scope TEXT NOT NULL,
            entity_type TEXT NOT NULL,
            entity_id TEXT NOT NULL,
            op TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            attempts INTEGER NOT NULL DEFAULT 0,
            next_retry_at_ms INTEGER NOT NULL DEFAULT 0,
            last_error TEXT,
            created_at_ms INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_sync_outbox_pending
            ON sync_outbox (account_scope, next_retry_at_ms ASC, seq ASC);

        CREATE TABLE IF NOT EXISTS sync_meta (
            account_scope TEXT PRIMARY KEY,
            server_user_id TEXT,
            device_id TEXT NOT NULL,
            last_seq INTEGER NOT NULL DEFAULT 0,
            last_synced_at_ms INTEGER,
            vault_version INTEGER NOT NULL DEFAULT 0,
            sync_base_url TEXT
        );",
    )
    .map_err(|e| format!("failed to execute v9 sync platform migration: {e}"))?;

    for key in orca_sync_protocol::SETTINGS_ALLOWLIST {
        let value = tx
            .query_row(
                "SELECT value_json FROM chart_settings WHERE key = ?1",
                [key],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| format!("failed to read pre-sync setting: {e}"))?;
        if let Some(value) =
            value.filter(|value| validate_sync_kv_entry("local", key, value).is_ok())
        {
            tx.execute(
                "INSERT OR IGNORE INTO sync_kv_state (account_scope, key, value_json, updated_at_ms)
                 VALUES ('local', ?1, ?2, 0)",
                params![key, value],
            ).map_err(|e| format!("failed to preserve pre-sync setting: {e}"))?;
        }
    }

    set_schema_version(&tx, 9)?;
    tx.commit()
        .map_err(|e| format!("failed to commit v9 migration: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let path = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }

        fn paths(&self) -> AppPaths {
            AppPaths::from_data_dir(self.path.clone())
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn fresh_db_creates_all_22_tables_and_reaches_schema_version_9() {
        let dir = TempDirGuard::new("orca-db-fresh");
        let paths = dir.paths();
        let db = Database::open_isolated(&paths).expect("open_isolated should succeed");

        assert_eq!(db.schema_version().expect("schema_version"), 9);

        let tables = db.list_tables().expect("list_tables");
        let expected_tables = [
            "ai_attachments",
            "ai_messages",
            "ai_threads",
            "alerts",
            "candle_cache",
            "chart_layouts",
            "chart_settings",
            "drawings",
            "econ_blobs",
            "econ_datasets",
            "econ_observations",
            "econ_revisions",
            "econ_sync_meta",
            "indicators",
            "market_memory_episodes",
            "paper_accounts",
            "schema_version",
            "sync_kv_state",
            "sync_meta",
            "sync_outbox",
            "user_profile",
            "watchlists",
        ];
        for table in expected_tables {
            assert!(
                tables.iter().any(|t| t == table),
                "missing table {table} in {tables:?}"
            );
        }
        assert_eq!(
            tables.len(),
            22,
            "expected exactly 22 tables, got {tables:?}"
        );

        let conn = db.conn.lock().expect("lock db");
        let (wl_name, wl_symbols): (String, String) = conn
            .query_row(
                "SELECT name, symbols_json FROM watchlists WHERE id = 'default'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("default watchlist row should exist");
        assert_eq!(wl_name, "My Watchlist");
        assert_eq!(wl_symbols, "[]");

        let (layout_name, timeframe, chart_type, active_panel, is_favorite): (
            String,
            String,
            String,
            Option<String>,
            i64,
        ) = conn
            .query_row(
                "SELECT name, timeframe, chart_type, active_panel, is_favorite FROM chart_layouts WHERE id = 'layout_live_main'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .expect("layout_live_main starter row should exist");
        assert_eq!(layout_name, "Live Chart Setup");
        assert_eq!(timeframe, "1h");
        assert_eq!(chart_type, "candle_solid");
        assert_eq!(active_panel.as_deref(), Some("watchlist"));
        assert_eq!(is_favorite, 1);
    }

    #[test]
    fn open_isolated_copies_valid_legacy_db_without_modifying_legacy() {
        let dir = TempDirGuard::new("orca-db-legacy-copy");
        let paths = dir.paths();

        {
            let legacy_conn =
                Connection::open(paths.legacy_db_path()).expect("create valid legacy db");
            legacy_conn
                .execute_batch(
                    "CREATE TABLE chart_settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL);",
                )
                .expect("create legacy chart_settings");
            legacy_conn
                .execute(
                    "INSERT INTO chart_settings (key, value_json) VALUES (?1, ?2)",
                    ("legacy_pref", "\"enabled\""),
                )
                .expect("insert legacy setting");
        }

        let legacy_bytes_before =
            std::fs::read(paths.legacy_db_path()).expect("read legacy db bytes before");

        let db = Database::open_isolated(&paths).expect("open_isolated should succeed");
        assert_eq!(db.schema_version().expect("schema_version"), 9);
        assert_eq!(
            db.get_setting("legacy_pref").expect("get legacy_pref"),
            Some("\"enabled\"".to_string())
        );

        db.set_setting("dev_only_key", "\"dev_value\"")
            .expect("set dev_only_key");
        assert_eq!(
            db.get_setting("dev_only_key").expect("get dev_only_key"),
            Some("\"dev_value\"".to_string())
        );

        let legacy_bytes_after =
            std::fs::read(paths.legacy_db_path()).expect("read legacy db bytes after");
        assert_eq!(
            legacy_bytes_before, legacy_bytes_after,
            "legacy db must remain byte-for-byte untouched"
        );

        let legacy_wal = PathBuf::from(format!("{}-wal", paths.legacy_db_path().display()));
        assert!(
            !legacy_wal.exists(),
            "legacy db must not have a -wal sidecar at {}",
            legacy_wal.display()
        );
        assert!(paths.dev_db_path().exists(), "dev db should exist");
    }

    #[test]
    fn open_isolated_handles_corrupted_legacy_db_safely() {
        // Case 1: Invalid header bytes
        let dir = TempDirGuard::new("orca-db-corrupt-header");
        let paths = dir.paths();
        let bad_bytes = b"NOT A SQLITE DB";
        std::fs::write(paths.legacy_db_path(), bad_bytes).expect("write corrupt legacy db");

        let db = Database::open_isolated(&paths)
            .expect("open_isolated should recover cleanly from corrupt legacy header");
        assert_eq!(db.schema_version().expect("schema_version"), 9);
        assert_eq!(
            std::fs::read(paths.legacy_db_path()).expect("read legacy db"),
            bad_bytes,
            "corrupt legacy db must not be overwritten"
        );
        drop(db);

        // Case 2: Valid SQLite magic header followed by corrupted payload (fails quick_check)
        let dir2 = TempDirGuard::new("orca-db-corrupt-body");
        let paths2 = dir2.paths();
        let mut fake_sqlite = Vec::from(*SQLITE_MAGIC);
        fake_sqlite.extend_from_slice(&[0xFFu8; 4096]);
        std::fs::write(paths2.legacy_db_path(), &fake_sqlite)
            .expect("write corrupt-body legacy db");

        let db2 = Database::open_isolated(&paths2)
            .expect("open_isolated should recover cleanly when quick_check fails");
        assert_eq!(db2.schema_version().expect("schema_version"), 9);
        assert_eq!(
            std::fs::read(paths2.legacy_db_path()).expect("read corrupt-body legacy db"),
            fake_sqlite,
            "corrupt-body legacy db must not be overwritten"
        );
    }

    #[test]
    fn settings_roundtrip_persists_across_reopen() {
        let dir = TempDirGuard::new("orca-db-roundtrip");
        let paths = dir.paths();

        {
            let db = Database::open_isolated(&paths).expect("initial open_isolated");
            assert_eq!(db.get_setting("orca_theme").expect("missing key"), None);
            db.set_setting("orca_theme", "\"midnight\"")
                .expect("set orca_theme");
            db.set_setting("orca_theme", "\"obsidian\"")
                .expect("update orca_theme");
        }

        let reopened = Database::open_isolated(&paths).expect("reopen_isolated");
        assert_eq!(
            reopened.get_setting("orca_theme").expect("get orca_theme"),
            Some("\"obsidian\"".to_string())
        );
    }

    #[test]
    fn migrate_v5_to_v6_archives_legacy_kline_drawings_and_maps_core_tools() {
        let dir = TempDirGuard::new("orca-db-v5-to-v6");
        let v5_path = dir.path.join("manual-v5.db");
        {
            let mut conn = Connection::open(&v5_path).expect("open manual v5");
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER PRIMARY KEY);")
                .unwrap();
            migrate_v1(&mut conn).unwrap();
            migrate_v2(&mut conn).unwrap();
            migrate_v3(&mut conn).unwrap();
            migrate_v4(&mut conn).unwrap();
            migrate_v5(&mut conn).unwrap();
            conn.execute(
                "INSERT INTO drawings (id, type, symbol, timeframe, points_json, style_json, lock, visible, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, 1, 100, 100)",
                params![
                    "kline-1",
                    "horizontalStraightLine",
                    "BTCUSDT_PERP",
                    "5m",
                    r#"[{"timestamp":1700000000000,"value":95000.0}]"#,
                    r##"{"line":{"color":"#ff9e32"}}"##,
                ],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO indicators (id, symbol, name, pane_id, calc_params_json, visible, styles_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, 1, NULL)",
                params!["ind-1", "BTCUSDT_PERP", "BOLL", "candle_pane", "[20,2]"],
            )
            .unwrap();
        }

        let db = Database::open_at(&v5_path).expect("upgrade v5 -> v9");
        assert_eq!(db.schema_version().expect("schema_version"), 9);
        let tables = db.list_tables().expect("tables");
        assert_eq!(tables.len(), 22);
        assert!(tables.iter().any(|t| t == "econ_blobs"));

        let migrated = db
            .migrate_legacy_kline_drawings_for_symbol("btcusdt_perp")
            .expect("migrate legacy drawings");
        assert_eq!(migrated.len(), 1);
        assert_eq!(migrated[0].egui_tool, "HorizontalLine");
        assert!(migrated[0].locked);

        let inds = db
            .load_symbol_indicators("BTCUSDT_PERP")
            .expect("load indicators");
        assert_eq!(inds.len(), 1);
        assert_eq!(inds[0].name, "Bollinger Bands");

        let conn = db.conn.lock().expect("lock db");
        let archived_drawing: Option<String> = conn
            .query_row(
                "SELECT legacy_payload_json FROM drawings WHERE id = 'kline-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(archived_drawing
            .as_deref()
            .is_some_and(|s| s.contains("horizontalStraightLine")));

        let archived_ind: Option<String> = conn
            .query_row(
                "SELECT legacy_payload_json FROM indicators WHERE id = 'ind-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(archived_ind.as_deref().is_some_and(|s| s.contains("BOLL")));
    }

    #[test]
    fn db_crud_roundtrips_drawings_indicators_alerts_paper_account_and_layouts() {
        let dir = TempDirGuard::new("orca-db-crud");
        let db = Database::open_isolated(&dir.paths()).expect("open isolated");
        assert_eq!(db.schema_version().expect("v9"), 9);

        db.save_egui_drawings_json("BTCUSDT_PERP", r#"{"drawings":[1]}"#)
            .expect("save drawings");
        assert_eq!(
            db.load_egui_drawings_json("btcusdt_perp")
                .expect("load drawings"),
            Some(r#"{"drawings":[1]}"#.to_string())
        );

        let indicators = vec![StoredIndicator {
            id: "s1".to_string(),
            symbol: "BTCUSDT_PERP".to_string(),
            name: "RSI".to_string(),
            pane_id: "pane_rsi".to_string(),
            calc_params_json: "[14]".to_string(),
            visible: true,
            styles_json: None,
        }];
        db.save_symbol_indicators("BTCUSDT_PERP", &indicators)
            .expect("save indicators");
        assert_eq!(
            db.load_symbol_indicators("BTCUSDT_PERP")
                .expect("load indicators"),
            indicators
        );

        let alert = StoredAlert {
            id: "a1".to_string(),
            symbol: "XAUUSD".to_string(),
            target_price: 2700.0,
            direction: "above".to_string(),
            triggered: false,
            note: Some("Breakout".to_string()),
            created_at: 1000,
            triggered_at: None,
        };
        db.upsert_alert(&alert).expect("upsert alert");
        assert_eq!(db.list_alerts().expect("list alerts").len(), 1);
        db.mark_alert_triggered("a1", 2000).expect("trigger alert");
        let after = db.list_alerts().expect("list triggered");
        assert!(after[0].triggered);
        assert_eq!(after[0].triggered_at, Some(2000));
        db.delete_alert("a1").expect("delete alert");
        assert!(db.list_alerts().expect("empty alerts").is_empty());

        db.save_paper_account("default", r#"{"balance":100000.0}"#)
            .expect("save paper");
        assert_eq!(
            db.load_paper_account("default").expect("load paper"),
            Some(r#"{"balance":100000.0}"#.to_string())
        );

        let layout = StoredChartLayout {
            id: "lay-1".to_string(),
            name: "Scalp 5M".to_string(),
            symbol: "BTCUSDT_PERP".to_string(),
            timeframe: "5".to_string(),
            chart_type: "Candles".to_string(),
            indicators_json: r#"["EMA","RSI"]"#.to_string(),
            active_panel: Some("piascript".to_string()),
            is_favorite: true,
            description: Some("Fast momentum".to_string()),
            created_at: 1000,
            updated_at: 1000,
        };
        db.upsert_chart_layout(&layout).expect("upsert layout");
        let layouts = db.list_chart_layouts().expect("list layouts");
        assert!(layouts.iter().any(|l| l.id == "lay-1" && l.is_favorite));
        db.delete_chart_layout("lay-1").expect("delete layout");
        assert!(!db
            .list_chart_layouts()
            .expect("list after delete")
            .iter()
            .any(|l| l.id == "lay-1"));
    }

    #[test]
    fn takeover_legacy_with_backup_creates_backup_once_and_preserves_data() {
        let dir = TempDirGuard::new("orca-db-takeover");
        let paths = dir.paths();
        paths.ensure_dirs().unwrap();
        let legacy_path = paths.legacy_db_path();

        {
            let legacy = Database::open_at(&legacy_path).expect("seed legacy db");
            legacy
                .set_setting("legacy_pref", r#"{"ok":true}"#)
                .expect("write setting");
        }

        let db = Database::takeover_legacy_with_backup(&paths).expect("takeover");
        let backup_path = legacy_path.with_extension("db.pre-egui.bak");
        assert!(
            backup_path.is_file(),
            "expected backup at {:?}",
            backup_path
        );
        assert_eq!(
            db.get_setting("legacy_pref").expect("read setting"),
            Some(r#"{"ok":true}"#.to_string())
        );

        db.set_setting("after_takeover", "1")
            .expect("write new setting");
        drop(db);

        let _db2 = Database::takeover_legacy_with_backup(&paths).expect("second takeover");
        let backup_db = Database::open_at(&backup_path).expect("open backup");
        assert_eq!(backup_db.get_setting("after_takeover").unwrap(), None);
    }

    #[test]
    fn candle_cache_roundtrips_caps_bars_and_evicts_oldest() {
        let dir = TempDirGuard::new("orca-db-candle-cache");
        let db = Database::open_isolated(&dir.paths()).expect("open isolated");

        let bars_350: Vec<serde_json::Value> = (0..350)
            .map(|i| {
                serde_json::json!({
                    "time": 1_700_000_000 + i * 900,
                    "open": 100.0 + i as f64,
                    "high": 102.0 + i as f64,
                    "low": 99.0 + i as f64,
                    "close": 101.0 + i as f64,
                    "volume": 10.0,
                })
            })
            .collect();
        db.save_candle_cache("xauusd", "15", &bars_350, "PIA")
            .expect("save candle cache");
        let loaded = db
            .load_candle_cache("XAUUSD", "15")
            .expect("load candle cache")
            .expect("cache hit");
        assert_eq!(loaded.bars.len(), 300);
        assert_eq!(loaded.source, "PIA");
        assert_eq!(
            loaded.bars[0]["time"],
            serde_json::json!(1_700_000_000 + 50 * 900)
        );

        // Insert 55 distinct pairs and confirm pruning caps table at 48 rows
        for idx in 0..55 {
            let sym = format!("SYM{idx}");
            let sample = vec![serde_json::json!({
                "time": 1_700_000_000 + idx,
                "open": 1.0,
                "high": 2.0,
                "low": 0.5,
                "close": 1.5,
                "volume": 5.0,
            })];
            db.save_candle_cache(&sym, "15", &sample, "PIA")
                .expect("save pair");
        }
        let conn = db.lock_conn().expect("lock db");
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM candle_cache", [], |r| r.get(0))
            .expect("count candle_cache");
        assert_eq!(count, 48);
    }

    #[test]
    fn test_migrate_v8_to_v9_preserves_existing_tables() {
        let dir = TempDirGuard::new("orca-db-v8-to-v9");
        let v8_path = dir.path.join("manual-v8.db");
        {
            let mut conn = Connection::open(&v8_path).expect("open manual v8");
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER PRIMARY KEY);")
                .unwrap();
            migrate_v1(&mut conn).unwrap();
            migrate_v2(&mut conn).unwrap();
            migrate_v3(&mut conn).unwrap();
            migrate_v4(&mut conn).unwrap();
            migrate_v5(&mut conn).unwrap();
            migrate_v6(&mut conn).unwrap();
            migrate_v7(&mut conn).unwrap();
            migrate_v8(&mut conn).unwrap();

            conn.execute(
                "INSERT INTO econ_datasets (
                    account_scope, dataset_id, provider_id, title, schema_version,
                    dataset_version, latest_seq, observation_count, checksum_sha256,
                    frequency, license_name, attribution_text, delay_disclosure,
                    last_modified_at, size_bytes, updated_at
                 ) VALUES (
                    'public', 'wb_macro', 'world_bank', 'Macro Core', 1,
                    3, 42, 100, 'abc123',
                    'annual', 'CC-BY-4.0', 'World Bank', 'delayed',
                    '2026-12-01T00:00:00Z', 4096, '2026-12-01T00:00:00Z'
                 )",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO chart_settings (key, value_json) VALUES (?1, ?2)",
                params!["orca_theme", "\"obsidian\""],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO chart_settings (key, value_json) VALUES (?1, ?2)",
                params!["device_local_only", "true"],
            )
            .unwrap();
        }

        let db = Database::open_at(&v8_path).expect("upgrade v8 -> v9");
        assert_eq!(db.schema_version().expect("schema_version"), 9);

        let tables = db.list_tables().expect("list_tables");
        for table in [
            "ai_attachments",
            "ai_messages",
            "ai_threads",
            "sync_kv_state",
            "sync_meta",
            "sync_outbox",
        ] {
            assert!(
                tables.iter().any(|t| t == table),
                "missing v9 table {table} in {tables:?}"
            );
        }
        assert_eq!(tables.len(), 22, "expected 22 tables, got {tables:?}");

        assert_eq!(
            db.get_setting("orca_theme").expect("read orca_theme"),
            Some("\"obsidian\"".to_string())
        );
        assert_eq!(
            db.get_setting("device_local_only")
                .expect("read device_local_only"),
            Some("true".to_string())
        );

        let conn = db.lock_conn().expect("lock db");
        let (title, version, count): (String, i64, i64) = conn
            .query_row(
                "SELECT title, dataset_version, observation_count
                 FROM econ_datasets
                 WHERE account_scope = 'public' AND dataset_id = 'wb_macro'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("existing econ_datasets row preserved");
        assert_eq!(title, "Macro Core");
        assert_eq!(version, 3);
        assert_eq!(count, 100);

        for index in [
            "idx_local_ai_threads_updated",
            "idx_local_ai_messages_thread",
            "idx_sync_outbox_pending",
        ] {
            let exists: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                    params![index],
                    |row| row.get(0),
                )
                .expect("check index");
            assert_eq!(exists, 1, "missing index {index}");
        }
    }

    #[test]
    fn test_account_switch_isolates_settings_and_vault_keyring() {
        let dir = TempDirGuard::new("orca-db-account-isolation");
        let db = Database::open_isolated(&dir.paths()).expect("open isolated");

        // Device-local non-allowlisted key must survive all account switches.
        db.set_setting("device_local_window_state", r#"{"maximized":true}"#)
            .expect("set non-allowlisted key");

        // Reject non-allowlisted keys and secret fields in sync_kv_state.
        assert!(db
            .upsert_sync_kv(&StoredSyncKv {
                account_scope: "acct:aaa".into(),
                key: "not_in_allowlist".into(),
                value_json: "true".into(),
                updated_at_ms: 100,
                server_version: 1,
                server_seq: 1,
            })
            .is_err());
        assert!(db
            .upsert_sync_kv(&StoredSyncKv {
                account_scope: "acct:aaa".into(),
                key: "orca_ai_agent_config_v1".into(),
                value_json: r#"{"temperature":0.2,"apiKey":"sk-leak"}"#.into(),
                updated_at_ms: 100,
                server_version: 1,
                server_seq: 1,
            })
            .is_err());
        assert!(db
            .upsert_sync_kv(&StoredSyncKv {
                account_scope: "acct:aaa".into(),
                key: "orca_ai_agent_config_v1".into(),
                value_json: r#"{"temperature":0.2,"baseUrl":"https://provider.example/v1"}"#.into(),
                updated_at_ms: 100,
                server_version: 1,
                server_seq: 1,
            })
            .is_err());

        let local_ai = r#"{"baseUrl":"http://192.168.1.5:8080/v1","model":"local-m","protocol":"chat","temperature":0.1,"insecureHttpOrigin":"http://192.168.1.5:8080","customSystemPrompt":"local prompt"}"#;
        let acct_a_ai = orca_sync_protocol::settings::sanitize_ai_config_for_sync(
            r#"{"baseUrl":"https://a.example/v1","temperature":0.4,"customSystemPrompt":"account A prompt","apiKey":"sk-dropped"}"#,
        )
        .expect("sanitize A ai config");
        let acct_b_ai = orca_sync_protocol::settings::sanitize_ai_config_for_sync(
            r#"{"temperature":0.8,"customSystemPrompt":"account B prompt"}"#,
        )
        .expect("sanitize B ai config");

        for entry in [
            StoredSyncKv {
                account_scope: "local".into(),
                key: "orca_watchlist_groups_v1".into(),
                value_json: r#"[{"name":"Local","symbols":["BTCUSDT"]}]"#.into(),
                updated_at_ms: 10,
                server_version: 0,
                server_seq: 0,
            },
            StoredSyncKv {
                account_scope: "local".into(),
                key: "orca_ai_agent_config_v1".into(),
                value_json: local_ai.into(),
                updated_at_ms: 10,
                server_version: 0,
                server_seq: 0,
            },
            StoredSyncKv {
                account_scope: "acct:aaa".into(),
                key: "orca_watchlist_groups_v1".into(),
                value_json: r#"[{"name":"Alpha A","symbols":["XAUUSD"]}]"#.into(),
                updated_at_ms: 20,
                server_version: 1,
                server_seq: 5,
            },
            StoredSyncKv {
                account_scope: "acct:aaa".into(),
                key: "orca_ai_agent_config_v1".into(),
                value_json: acct_a_ai.clone(),
                updated_at_ms: 20,
                server_version: 1,
                server_seq: 6,
            },
            StoredSyncKv {
                account_scope: "acct:aaa".into(),
                key: "orca_theme".into(),
                value_json: r#""midnight""#.into(),
                updated_at_ms: 20,
                server_version: 1,
                server_seq: 7,
            },
            StoredSyncKv {
                account_scope: "acct:bbb".into(),
                key: "orca_watchlist_groups_v1".into(),
                value_json: r#"[{"name":"Beta B","symbols":["ETHUSDT"]}]"#.into(),
                updated_at_ms: 30,
                server_version: 2,
                server_seq: 9,
            },
            StoredSyncKv {
                account_scope: "acct:bbb".into(),
                key: "orca_ai_agent_config_v1".into(),
                value_json: acct_b_ai.clone(),
                updated_at_ms: 30,
                server_version: 2,
                server_seq: 10,
            },
        ] {
            db.upsert_sync_kv(&entry).expect("upsert_sync_kv");
        }

        assert_eq!(db.list_sync_kv("acct:aaa").unwrap().len(), 3);
        assert_eq!(
            db.get_sync_kv("acct:aaa", "orca_theme")
                .unwrap()
                .unwrap()
                .value_json,
            r#""midnight""#
        );

        // Switch to Account A.
        db.apply_account_settings_projection("acct:aaa")
            .expect("project A");
        assert_eq!(
            db.get_setting("orca_watchlist_groups_v1")
                .unwrap()
                .as_deref(),
            Some(r#"[{"name":"Alpha A","symbols":["XAUUSD"]}]"#)
        );
        assert_eq!(
            db.get_setting("orca_ai_agent_config_v1")
                .unwrap()
                .as_deref(),
            Some(acct_a_ai.as_str())
        );
        assert_eq!(
            db.get_setting("orca_theme").unwrap().as_deref(),
            Some(r#""midnight""#)
        );
        assert_eq!(
            db.get_setting("device_local_window_state")
                .unwrap()
                .as_deref(),
            Some(r#"{"maximized":true}"#)
        );

        // Sign out -> restore "local" and delete allowlisted keys absent in "local".
        db.apply_account_settings_projection("local")
            .expect("project local");
        assert_eq!(
            db.get_setting("orca_watchlist_groups_v1")
                .unwrap()
                .as_deref(),
            Some(r#"[{"name":"Local","symbols":["BTCUSDT"]}]"#)
        );
        assert_eq!(
            db.get_setting("orca_ai_agent_config_v1")
                .unwrap()
                .as_deref(),
            Some(local_ai)
        );
        assert_eq!(db.get_setting("orca_theme").unwrap(), None);
        assert_eq!(
            db.get_setting("device_local_window_state")
                .unwrap()
                .as_deref(),
            Some(r#"{"maximized":true}"#)
        );

        // Switch to Account B -> zero A data.
        db.apply_account_settings_projection("acct:bbb")
            .expect("project B");
        assert_eq!(
            db.get_setting("orca_watchlist_groups_v1")
                .unwrap()
                .as_deref(),
            Some(r#"[{"name":"Beta B","symbols":["ETHUSDT"]}]"#)
        );
        assert_eq!(
            db.get_setting("orca_ai_agent_config_v1")
                .unwrap()
                .as_deref(),
            Some(acct_b_ai.as_str())
        );
        assert_eq!(db.get_setting("orca_theme").unwrap(), None);

        // AI threads & messages strictly isolate account_scope.
        let thread_a = StoredAiThread {
            account_scope: "acct:aaa".into(),
            id: "thr-1".into(),
            title: "Account A Thread".into(),
            symbol_hint: Some("XAUUSD".into()),
            timeframe_hint: Some("1h".into()),
            archived_at_ms: None,
            deleted_at_ms: None,
            created_at_ms: 1000,
            updated_at_ms: 2000,
            server_seq: 11,
        };
        let thread_b = StoredAiThread {
            account_scope: "acct:bbb".into(),
            id: "thr-1".into(),
            title: "Account B Thread".into(),
            symbol_hint: Some("ETHUSDT".into()),
            timeframe_hint: Some("15m".into()),
            archived_at_ms: None,
            deleted_at_ms: None,
            created_at_ms: 1000,
            updated_at_ms: 3000,
            server_seq: 12,
        };
        db.upsert_ai_thread(&thread_a).unwrap();
        db.upsert_ai_thread(&thread_b).unwrap();
        assert_eq!(
            db.list_ai_threads("acct:aaa", false).unwrap(),
            vec![thread_a.clone()]
        );
        assert_eq!(
            db.list_ai_threads("acct:bbb", false).unwrap(),
            vec![thread_b.clone()]
        );
        assert!(db.list_ai_threads("local", false).unwrap().is_empty());

        db.soft_delete_ai_thread("acct:aaa", "thr-1", 4000).unwrap();
        assert!(db.list_ai_threads("acct:aaa", false).unwrap().is_empty());
        assert_eq!(
            db.list_ai_threads("acct:aaa", true).unwrap()[0].deleted_at_ms,
            Some(4000)
        );
        assert_eq!(db.list_ai_threads("acct:bbb", false).unwrap().len(), 1);

        let msg_a1 = StoredAiMessage {
            account_scope: "acct:aaa".into(),
            id: "msg-1".into(),
            thread_id: "thr-1".into(),
            role: "user".into(),
            content: "secret A question".into(),
            thought: None,
            calls_json: "[]".into(),
            attachments_json: "[]".into(),
            deleted_at_ms: None,
            created_at_ms: 1001,
            server_seq: 20,
        };
        let msg_a2 = StoredAiMessage {
            account_scope: "acct:aaa".into(),
            id: "msg-2".into(),
            thread_id: "thr-1".into(),
            role: "assistant".into(),
            content: "secret A reply".into(),
            thought: Some("reasoning".into()),
            calls_json: "[]".into(),
            attachments_json: "[]".into(),
            deleted_at_ms: None,
            created_at_ms: 1001,
            server_seq: 21,
        };
        let msg_b = StoredAiMessage {
            account_scope: "acct:bbb".into(),
            id: "msg-1".into(),
            thread_id: "thr-1".into(),
            role: "user".into(),
            content: "B question".into(),
            thought: None,
            calls_json: "[]".into(),
            attachments_json: "[]".into(),
            deleted_at_ms: None,
            created_at_ms: 1002,
            server_seq: 22,
        };
        db.upsert_ai_message(&msg_a2).unwrap();
        db.upsert_ai_message(&msg_a1).unwrap();
        db.upsert_ai_message(&msg_b).unwrap();
        assert_eq!(
            db.list_ai_messages("acct:aaa", "thr-1").unwrap(),
            vec![msg_a1.clone(), msg_a2.clone()]
        );
        assert_eq!(
            db.list_ai_messages("acct:bbb", "thr-1").unwrap(),
            vec![msg_b.clone()]
        );
        db.soft_delete_ai_message("acct:aaa", "msg-1", 5000)
            .unwrap();
        assert_eq!(
            db.list_ai_messages("acct:aaa", "thr-1").unwrap(),
            vec![msg_a2]
        );
        assert_eq!(
            db.list_ai_messages("acct:bbb", "thr-1").unwrap(),
            vec![msg_b]
        );

        // Attachments isolated by account_scope.
        let att_a = StoredAiAttachment {
            account_scope: "acct:aaa".into(),
            media_id: "media-1".into(),
            message_id: Some("msg-1".into()),
            mime_type: "image/webp".into(),
            sha256: "deadbeef".into(),
            size_bytes: 1234,
            width: Some(1280),
            height: Some(720),
            file_name: Some("chart.webp".into()),
            chart_meta_json: None,
            local_path: Some("media-1.webp".into()),
            upload_state: "local_only".into(),
            created_at_ms: 1001,
        };
        db.upsert_ai_attachment(&att_a).unwrap();
        assert!(db
            .list_ai_attachments_for_message("acct:bbb", "msg-1")
            .unwrap()
            .is_empty());
        assert_eq!(
            db.list_ai_attachments_for_message("acct:aaa", "msg-1")
                .unwrap(),
            vec![att_a]
        );
        db.update_ai_attachment_upload_state("acct:aaa", "media-1", "uploaded")
            .unwrap();
        assert_eq!(
            db.list_ai_attachments_for_message("acct:aaa", "msg-1")
                .unwrap()[0]
                .upload_state,
            "uploaded"
        );
        assert!(db
            .update_ai_attachment_upload_state("acct:aaa", "media-1", "invalid_state")
            .is_err());

        // Outbox FIFO, retry, done, and account isolation.
        assert!(db
            .enqueue_sync_outbox("acct:aaa", "setting", "not_allowed", "upsert", "{}", 1000)
            .is_err());
        let seq1 = db
            .enqueue_sync_outbox(
                "acct:aaa",
                "media_upload",
                "media-1",
                "upsert",
                r#"{"mediaId":"media-1"}"#,
                1000,
            )
            .unwrap();
        let seq2 = db
            .enqueue_sync_outbox(
                "acct:aaa",
                "ai_message",
                "msg-1",
                "upsert",
                r#"{"id":"msg-1"}"#,
                1001,
            )
            .unwrap();
        assert_eq!(db.count_pending_outbox("acct:aaa").unwrap(), 2);
        assert_eq!(db.count_pending_outbox("acct:bbb").unwrap(), 0);
        let pending = db.list_pending_outbox("acct:aaa", 2000, 10).unwrap();
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[0].seq, seq1);
        assert_eq!(pending[1].seq, seq2);

        db.mark_outbox_retry(seq1, 5000, "offline").unwrap();
        let ready_now = db.list_pending_outbox("acct:aaa", 2000, 10).unwrap();
        assert_eq!(ready_now.len(), 1);
        assert_eq!(ready_now[0].seq, seq2);
        let ready_later = db.list_pending_outbox("acct:aaa", 5000, 10).unwrap();
        assert_eq!(ready_later.len(), 2);
        assert_eq!(ready_later[0].seq, seq1);
        assert_eq!(ready_later[0].attempts, 1);
        assert_eq!(ready_later[0].last_error.as_deref(), Some("offline"));

        db.mark_outbox_done(seq1).unwrap();
        assert_eq!(db.count_pending_outbox("acct:aaa").unwrap(), 1);

        // sync_meta shares device_id across accounts while isolating cursor state.
        let mut meta_a = db.get_or_create_sync_meta("acct:aaa").unwrap();
        let meta_b = db.get_or_create_sync_meta("acct:bbb").unwrap();
        assert_eq!(meta_a.device_id, meta_b.device_id);
        meta_a.server_user_id = Some("uid-aaa".into());
        meta_a.last_seq = 42;
        meta_a.last_synced_at_ms = Some(9999);
        meta_a.vault_version = 3;
        meta_a.sync_base_url = Some("https://sync.example".into());
        db.update_sync_meta(&meta_a).unwrap();

        let reloaded_a = db.get_or_create_sync_meta("acct:aaa").unwrap();
        let reloaded_b = db.get_or_create_sync_meta("acct:bbb").unwrap();
        assert_eq!(reloaded_a, meta_a);
        assert_eq!(reloaded_b.server_user_id, None);
        assert_eq!(reloaded_b.last_seq, 0);
        assert_eq!(reloaded_b.vault_version, 0);
    }

    #[test]
    fn test_setting_outbox_wrapper_rejects_extra_secret_and_oversized_fields() {
        let dir = TempDirGuard::new("orca-db-outbox-wrapper");
        let db = Database::open_isolated(&dir.paths()).expect("open isolated");

        // Valid wrapper passes.
        let valid_wrapper = serde_json::json!({
            "valueJson": r#"{"temperature":0.5}"#,
            "updatedAtMs": 1234,
            "originDeviceId": "dev-1",
            "key": "orca_ai_agent_config_v1"
        })
        .to_string();
        assert!(db
            .enqueue_sync_outbox(
                "acct:aaa",
                "setting",
                "orca_ai_agent_config_v1",
                "upsert",
                &valid_wrapper,
                1000,
            )
            .is_ok());

        // Wrapper containing sibling secret field must be rejected.
        let secret_sibling = r#"{"valueJson":"{\"temperature\":0.5}","apiKey":"sk-secret"}"#;
        assert!(db
            .enqueue_sync_outbox(
                "acct:aaa",
                "setting",
                "orca_ai_agent_config_v1",
                "upsert",
                secret_sibling,
                1001,
            )
            .is_err());

        // Wrapper containing unexpected non-secret sibling field must be rejected.
        let unknown_sibling = r#"{"valueJson":"{\"temperature\":0.5}","unexpected":"extra"}"#;
        assert!(db
            .enqueue_sync_outbox(
                "acct:aaa",
                "setting",
                "orca_ai_agent_config_v1",
                "upsert",
                unknown_sibling,
                1002,
            )
            .is_err());

        // Wrapper with oversized sibling field exceeding MAX_VAULT_ENVELOPE_BYTES must be rejected.
        let oversized_origin = "x".repeat(orca_sync_protocol::MAX_VAULT_ENVELOPE_BYTES);
        let oversized_wrapper = serde_json::json!({
            "valueJson": r#"{"temperature":0.5}"#,
            "updatedAtMs": 1234,
            "originDeviceId": oversized_origin,
        })
        .to_string();
        assert!(db
            .enqueue_sync_outbox(
                "acct:aaa",
                "setting",
                "orca_ai_agent_config_v1",
                "upsert",
                &oversized_wrapper,
                1003,
            )
            .is_err());

        // Non-string valueJson must be rejected.
        let non_string_value = r#"{"valueJson":{"temperature":0.5}}"#;
        assert!(db
            .enqueue_sync_outbox(
                "acct:aaa",
                "setting",
                "orca_ai_agent_config_v1",
                "upsert",
                non_string_value,
                1004,
            )
            .is_err());

        assert_eq!(db.count_pending_outbox("acct:aaa").unwrap(), 1);
    }

    #[test]
    fn test_upsert_ai_message_guards_against_stale_server_seq_and_keeps_tombstone() {
        let dir = TempDirGuard::new("orca-db-msg-staleness");
        let db = Database::open_isolated(&dir.paths()).expect("open isolated");

        let newer = StoredAiMessage {
            account_scope: "acct:aaa".into(),
            id: "msg-1".into(),
            thread_id: "thr-new".into(),
            role: "assistant".into(),
            content: "newest content".into(),
            thought: Some("latest thought".into()),
            calls_json: r#"[{"id":"c1"}]"#.into(),
            attachments_json: r#"[{"mediaId":"m1"}]"#.into(),
            deleted_at_ms: None,
            created_at_ms: 2000,
            server_seq: 50,
        };
        db.upsert_ai_message(&newer).unwrap();

        // Out-of-order replay with lower server_seq must not overwrite content or reparent thread_id.
        let stale = StoredAiMessage {
            account_scope: "acct:aaa".into(),
            id: "msg-1".into(),
            thread_id: "thr-old".into(),
            role: "user".into(),
            content: "stale content".into(),
            thought: None,
            calls_json: "[]".into(),
            attachments_json: "[]".into(),
            deleted_at_ms: None,
            created_at_ms: 1000,
            server_seq: 10,
        };
        db.upsert_ai_message(&stale).unwrap();
        assert_eq!(
            db.list_ai_messages("acct:aaa", "thr-new").unwrap(),
            vec![newer.clone()]
        );
        assert!(db
            .list_ai_messages("acct:aaa", "thr-old")
            .unwrap()
            .is_empty());

        // Tombstone set on existing message stays sticky even against a higher server_seq replay with deleted_at_ms = None.
        db.soft_delete_ai_message("acct:aaa", "msg-1", 6000)
            .unwrap();
        let resurrect_attempt = StoredAiMessage {
            server_seq: 60,
            content: "should stay deleted".into(),
            deleted_at_ms: None,
            ..newer
        };
        db.upsert_ai_message(&resurrect_attempt).unwrap();
        assert!(db
            .list_ai_messages("acct:aaa", "thr-new")
            .unwrap()
            .is_empty());

        let conn = db.lock_conn().unwrap();
        let (deleted_at, seq, content): (Option<i64>, i64, String) = conn
            .query_row(
                "SELECT deleted_at_ms, server_seq, content FROM ai_messages WHERE account_scope = 'acct:aaa' AND id = 'msg-1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(deleted_at, Some(6000));
        assert_eq!(seq, 60);
        assert_eq!(content, "should stay deleted");
    }

    #[test]
    fn test_targeted_sync_meta_updates_and_kv_lww_guard() {
        let dir = TempDirGuard::new("orca-db-targeted-meta");
        let db = Database::open_at(&dir.path.join("test.db")).expect("open db");
        let scope = "acct:meta";

        let _ = db.get_or_create_sync_meta(scope).unwrap();
        db.set_sync_base_url_meta(scope, Some("https://sync.example.com"))
            .unwrap();
        db.set_sync_bootstrap_meta(scope, "user-xyz", 10, 1_000, 2)
            .unwrap();
        db.set_sync_cursor_meta(scope, 15, 2_000).unwrap();
        // Lagging cursor update must never roll last_seq backwards.
        db.set_sync_cursor_meta(scope, 8, 2_500).unwrap();
        db.set_sync_vault_version_meta(scope, 4).unwrap();

        let meta = db.get_or_create_sync_meta(scope).unwrap();
        assert_eq!(
            meta.sync_base_url.as_deref(),
            Some("https://sync.example.com")
        );
        assert_eq!(meta.server_user_id.as_deref(), Some("user-xyz"));
        assert_eq!(meta.last_seq, 15);
        assert_eq!(meta.last_synced_at_ms, Some(2_500));
        assert_eq!(meta.vault_version, 4);

        // Older updated_at_ms must NOT overwrite newer local sync_kv_state entry.
        db.upsert_sync_kv(&StoredSyncKv {
            account_scope: scope.into(),
            key: "orca_theme".into(),
            value_json: r#""midnight""#.into(),
            updated_at_ms: 2_000,
            server_version: 1,
            server_seq: 5,
        })
        .unwrap();
        db.upsert_sync_kv(&StoredSyncKv {
            account_scope: scope.into(),
            key: "orca_theme".into(),
            value_json: r#""stale""#.into(),
            updated_at_ms: 1_000,
            server_version: 2,
            server_seq: 9,
        })
        .unwrap();
        let kept = db.get_sync_kv(scope, "orca_theme").unwrap().unwrap();
        assert_eq!(kept.value_json, r#""midnight""#);
        assert_eq!(kept.updated_at_ms, 2_000);
    }

    #[test]
    fn test_migrate_v9_preserves_local_settings_and_detects_other_accounts() {
        let dir = TempDirGuard::new("orca-db-v9-local-seed");
        let v8_path = dir.path.join("manual-v8-local.db");
        let local_wl = r#"[{"name":"Local Core","symbols":["BTCUSDT"]}]"#;
        let local_ai = r#"{"baseUrl":"http://127.0.0.1:11434/v1","model":"local-llm","protocol":"chat","temperature":0.2,"customSystemPrompt":"Local prompt"}"#;
        {
            let mut conn = Connection::open(&v8_path).expect("open manual v8");
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER PRIMARY KEY);")
                .unwrap();
            migrate_v1(&mut conn).unwrap();
            migrate_v2(&mut conn).unwrap();
            migrate_v3(&mut conn).unwrap();
            migrate_v4(&mut conn).unwrap();
            migrate_v5(&mut conn).unwrap();
            migrate_v6(&mut conn).unwrap();
            migrate_v7(&mut conn).unwrap();
            migrate_v8(&mut conn).unwrap();
            conn.execute(
                "INSERT INTO chart_settings (key, value_json) VALUES (?1, ?2)",
                params!["orca_watchlist_groups_v1", local_wl],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO chart_settings (key, value_json) VALUES (?1, ?2)",
                params!["orca_ai_agent_config_v1", local_ai],
            )
            .unwrap();
        }

        let db = Database::open_at(&v8_path).expect("upgrade v8 -> v9");
        assert_eq!(
            db.get_sync_kv("local", "orca_watchlist_groups_v1")
                .unwrap()
                .unwrap()
                .value_json,
            local_wl
        );
        assert_eq!(
            db.get_sync_kv("local", "orca_ai_agent_config_v1")
                .unwrap()
                .unwrap()
                .value_json,
            local_ai
        );

        assert!(!db.has_other_account_state("acct:aaa").unwrap());
        let _ = db.get_or_create_sync_meta("acct:aaa").unwrap();
        assert!(!db.has_other_account_state("acct:aaa").unwrap());
        assert!(db.has_other_account_state("acct:bbb").unwrap());

        let acct_wl = r#"[{"name":"Account A","symbols":["XAUUSD"]}]"#;
        db.upsert_sync_kv(&StoredSyncKv {
            account_scope: "acct:aaa".into(),
            key: "orca_watchlist_groups_v1".into(),
            value_json: acct_wl.into(),
            updated_at_ms: 500,
            server_version: 0,
            server_seq: 0,
        })
        .unwrap();
        db.apply_account_settings_projection_with_local_fallback("acct:aaa")
            .unwrap();
        assert_eq!(
            db.get_setting("orca_watchlist_groups_v1")
                .unwrap()
                .as_deref(),
            Some(acct_wl)
        );
        assert_eq!(
            db.get_setting("orca_ai_agent_config_v1")
                .unwrap()
                .as_deref(),
            Some(local_ai)
        );
    }
}
