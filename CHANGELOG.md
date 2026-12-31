# Changelog

Changes to ORCA Enterprise Terminal are recorded here. Version numbers follow
semantic versioning. An unreleased entry does not indicate a published installer
or an available automatic update.

## [3.12.0] - 2026-12-31

### Added

- Upgraded PiaVM to v0.5.0 with universal `orca.draw(...)` and ergonomic `draw.*` host APIs exposing all 70+ native `egui-charts` drawing tools (Fibonacci retracement/extension, channels, pitchforks, long/short positions, anchored VWAP, volume profiles, callouts, price labels, on-chart tables, patterns, and zones) to both PiaScript and Pine Script.
- Added built-in clean-room `SMC Suite` preset button in F2 Alpha `PIAVM STUDIO` (BOS/CHoCH, Order Blocks, Fair Value Gaps, Premium/Equilibrium/Discount zones, auto Fibonacci, Anchored VWAP, Strong/Weak High/Low rays, and live bias table) plus `Drawings` telemetry count.

### Fixed

- Fixed translucent Pine/PiaVM zone fills rendering invisible on dark themes due to double-premultiplied RGBA conversion (`parse_rgba_unmultiplied`).
- Fixed borderless boxes being rejected by `egui-charts` validation (`stroke_width > 0.0`), wired `extend.left`/`extend.right` on boxes and lines, wired label backgrounds and box text colors, and prevented native PiaScript (`:=`, `color.new`) from being misrouted to the Pine parser.

## [3.11.0] - 2026-12-31

### Added

- Upgraded PiaVM to v0.4.0 with full Pine Script v5 compatibility: user-defined types (`type` + fields + methods), reference-semantic typed `array<T>` operations, `switch`, `for [idx, item] in`, persistent `var`/`varip` locals, `plotcandle`/`barcolor`, `str.format`, `color.new`, and causal higher-timeframe `request.security`.
- Added native `egui-charts` rendering for Pine Script `line.new`, `box.new`, and `label.new` drawings in F2 Alpha charts under an isolated `orca_piavm` group that preserves user-drawn annotations, plus live `Lines / Boxes / Labels` telemetry in `PIAVM STUDIO`.

## [3.10.0] - 2026-12-30

### Added

- Integrated PiaVM v0.3.0 runtime supporting PiaScript, Pine Script v5/v6 subset (with sub-pane and `hline` levels), and sandboxed Wasmtime ABI v1 `.wasm` guest plugins in F2 Alpha `PIAVM STUDIO`.
- Pinned `egui-charts` (`rev = 5ae0b607`) unified with `piavm-egui-charts` and added `PiaResultStudy` multi-plot overlay/sub-pane integration.

### Removed

- Removed `tradingview-rs` dependency and `treasury.rs`, routing all market data exclusively through PIA Engine.

## [3.9.0] - 2026-12-30

### Changed

- Enhanced ORCA Enterprise desktop UI (F1-F9) across Obsidian, PitchBlack, and Light themes, and removed the bottom status bar for more vertical workspace.
- Redesigned F7 Macro & Correlation Desk (Regime KPI strip, Correlation Matrix, Relative Performance chart, and Economic Calendar).
- Rebuilt F8 Economic Monitor into a focused 5-tab workbench (`Macro`, `Energy`, `Commodities`, `Analytics`, `Sources`) with right-side Y-axis charts, non-negative GDP axis flooring, fixed-height indicator catalog, clean vertically stacked summary tiles, and overflow-proof responsive layouts down to 390px.

### Added

- Added F2 Alpha scrollable Symbol Details (`Performance`, `Seasonals`, `Technicals`, `Community`) integrated beneath the right watchlist.
- Added F3 Market Heatmap Zipf power-law treemap sizing with a `Live Only` toggle and area-prioritized daily change hydration.

## [3.8.1] - 2026-12-29

### Fixed

- Matched TradingView-standard circular logo framing with 128px decode resolution, 4-case surface classification (eliminating white side slivers on full-bleed square icons and flags), and subtle heatmap tile rim.

## [3.8.0] - 2026-12-29

### Added

- Hydrated backend-owned symbol metadata catalog and versioned VPS icon cache (`#16`).

### Changed

- Updated workspace package version to `3.8.0` (`#17`).

## [3.7.0] - 2026-12-29

### Added

- Adopted the `OBC1` compact binary REST candle history protocol via `pia-sdk` v0.3.0 (`get_candles_typed`) for active charts, detached chart windows, and watchlist daily-change sparklines, with automatic JSON fallback.
- Added a theme-matched loading spinner overlay when switching chart symbols or timeframes (main and split panes) instead of flashing `No data available`.
- Enabled live WebSocket orderbook subscriptions for Indonesian stocks (IDX 4-letter tickers and `.JK` aliases) and active REST orderbook polling on F2 Alpha DOM.

### Performance

- Eliminated JSON re-serialization on the live desktop realtime hot path by carrying typed `MarketTick` batches and `OrderBookSnapshot` structs end-to-end from `orca-core` into `orca-app` without intermediate `serde_json::Value` allocations.

### Maintenance

- Cleaned up retired JSON parser/helper compiler warnings across `orca-app` while preserving unit test coverage.

## [3.6.0] - 2026-12-28

### Added

- Adopted the `OWB1` compact binary WebSocket protocol via `pia-sdk` v0.2.0 (`next_typed_event()`) for hot-path market ticks, initial snapshots, and L2 orderbook updates while keeping JSON fallback for cold-path events (news, social, alerts, and control messages).

### Performance

- Eliminated intermediate `serde_json::Value` DOM parsing for live binary ticks and snapshot ingestion in `orca-core`, reducing bandwidth and CPU overhead per update.

## [3.5.1] - 2026-12-28

### Fixed

- Removed the intrusive top `NOTICE: PIA realtime feed disconnected — reconnecting in background` banner from the desktop shell while retaining connection state in the bottom status bar, Watchlist `LIVE`/`OFFLINE` indicator, and `F6` System Log (`#11`).

### Changed

- Updated `Release ORCA Enterprise` workflow and `scripts/release-bump.mjs` (`--bump manifest`) for protected `main` branches so ordinary PR merges skip cleanly without pushing commits to `main`, while PRs that bump `Cargo.toml` automatically tag and publish releases.

## [3.5.0] - 2026-12-28

### Added

- Added desktop Sync Platform integration (`orca-core` `SyncService`, SQLite v9 sync schema, delta/outbox engine, WebSocket live sync listener, E2EE vault lifecycle, and isolated per-account vault keyring slots).
- Added Community workspace, multimodal AI vision image normalization (EXIF orientation + JPEG/GIF/WebP), and desktop Settings & AI thread sync integration.

### Changed

- Pinned `orca-sync-protocol` to the public `orpia-labs/orca-sync-protocol` repository and aligned workspace release version to `3.5.0`.

### Fixed

- Guarded vault/session epochs, targeted `sync_meta` updates, outbox backoff/LWW handling, and degraded OS keyring deletion gracefully on headless Linux environments.
- Hardened `Release ORCA Enterprise` workflow so protected `main` branches tag cleanly without failing on bot pushes when `Cargo.toml` and `Cargo.lock` already match the release version.

## [3.4.9] - 2026-12-26

### Changed

- add proprietary LICENSE, CODEOWNERS, Dependabot, license badge (`01fea09`)

## [3.4.8] - 2026-12-26

### Changed

- point README links and badges to orpia-labs (`47171b3`)

## [3.4.7] - 2026-12-23

### Added

- **econ:** add desktop Economic Monitor on F8 and move Settings to F9 (v3.4.7) (`ad89282`)

### Changed

- Merge pull request #1 from wignn/feat/desktop-econ-sync (`b73300c`)

## [3.4.5] - 2026-12-22

### Fixed

- Isolated F2 Alpha right-sidebar body inside `ui.new_child` with strict width clamping and added text wrapping across AI chat cards, reasoning traces, and status lines so long AI replies no longer cause `Panel::right` to collapse off-screen.
- Switched F1 Monitor read-only drawing protection from per-drawing `d.locked` mutation to chart-level non-persisted `dm.set_locked`, auto-healed previously persisted locked `orca_ai` and bulk-locked SQLite drawings on load, and made `Clear overlays` always remove `orca_ai` drawings.
- Virtualized the F2 Alpha Watchlist sidebar with `ScrollArea::show_rows`, canonicalized `_PERP`/`_SPOT`/base cache keys inside `OrcaSymbolLogoLoader`, and increased `MAX_SYNC_LOCAL_PER_PASS` (`24`) and `LOADER_MAX_CACHE` (`640`) to stop icon cache thrashing and reload flicker.

## [3.4.4] - 2026-12-21

### Added

- Added pure-Rust in-memory PCM WAV audio synthesizer (`orca_core::audio`) with a single persistent Windows worker thread (`PlaySoundA`) and per-category rate limiting.
- Wired `CommandClick`, `TickUp`/`TickDown`, `OrderFill`, and `AlertChime` across Settings Card `01` (with `TEST` button and toggle previews), command/view/symbol changes, live active-symbol ticks, DOM/paper order execution, auto-close mark-to-market trades, and Sentinel/price alerts.

### Fixed

- Tightened F1 Monitor Watchlist right-column spacing and badge sizing so `PERP`/`SPOT` badges no longer clip on favorited rows.
- Replaced `egui::Image` spinner fallback in F2 Alpha Watchlist with `try_load_texture` static monogram badges to stop loading flicker, and added dark circular backdrops for light-on-transparent icons (`XRP`, `HYPE`).
- Set `CloseOnClickOutside` on `IND`, split layout, and `FLOW` popups so clicking `"Search indicators…"` or toggling checkboxes no longer closes the menu.

## [3.4.3] - 2026-12-21

### Changed

- **live_tv:** validate dynamic preset list and unique IDs (`3cfdf41`)

## [3.4.2] - 2026-12-21

### Changed

- Refactor code structure for improved readability and maintainability (`e15e45e`)

## [3.4.1] - 2026-12-21

### Changed

- Redesigned all 5 F2 Alpha right-sidebar panels (`WL`, `AI`, `NEWS`, `ALRT`, `DOM`) and upgraded the shared sidebar tab header to `28px` with a `2px` active bottom accent underline.
- Extracted Watchlist and News sidebars out of `app/alpha_view.rs` into focused modules (`views/alpha/sidebar_watchlist.rs`, `views/alpha/sidebar_news.rs`).
- Aligned the DOM ladder into a 3-column `BID | PRICE | ASK` SuperDOM with a full-width order ticket and compact `K`/`M` CVD formatting.
- Structured the Alerts composer with segmented condition controls, quick-fill chips, trigger mode toggles, and a full-height alert list.
- Upgraded the AI sidebar with compact bordered control pills, styled turn cards, and single `LayoutJob` inline markdown rendering.

### Fixed

- Fixed vertical stacking of Alpha Watchlist group pills and added real `16x16` instrument logos to rows.
- Replaced broken Unicode glyphs (`★`, `☆`, `↺`, `↻`, `▲`, `▼`) and color-emoji news buttons (`↗`) with crisp vector stars and clean monospace actions across Alpha and F1 Monitor.
- Fixed double-space inline code artifacts in AI chat responses and widened DOM `SL%`/`TP%` inputs so values do not clip.

## [3.4.0] - 2026-12-21

### Added

- `F7 MACRO` (Macro & Correlation Desk) modular workspace (`views/macro_desk/{analytics,regime,correlation,calendar,mod,tests}.rs`) wired to SQLite `candle_cache`, live PIA candles, and `MarketTick` updates.
- Cross-Asset Correlation Matrix (`1H`/`4H`/`1D` log returns across `GlobalMacro`, `CryptoRisk`, `FxMajors`, and `Commodities` baskets) and Normalized Relative Performance (`%`) multi-line chart with stale-window exclusion, dedicated axis gutters, and `LOAD 2x2 IN ALPHA` quad launcher.
- Uniform 4-card Macro Regime Strip (`US Net Liquidity`, `US 10Y Treasury`, `Fear & Greed`, and 24h UTC `Sessions & Killzones` timeline) and full-height Economic Calendar Desk with next High-Impact countdown spotlight, filters, and right-aligned numeric columns.

### Changed

- Assigned `F7` / `Ctrl+7` to `MACRO` (`MACRO`, `CORR`, `CORRELATION`, `CAL`, `CALENDAR`) and moved `SETTINGS` to `F8` / `Ctrl+8` (retaining `Ctrl+,`), updating navigation bar, Command Palette, help modal, and shortcut tooltips.

## [3.3.1] - 2026-12-20

### Changed

- Update README.md (`17e8766`)

## [3.3.0] - 2026-12-20

### Added

- SQLite `candle_cache` table (schema v7) caching up to 300 real candles per symbol/timeframe (48-pair LRU) for instant startup hydration across primary and all split chart panes.
- Multi-chart AI Agent context (`1x1`, `2x1`, `1x2`, `2x2`) supporting `allPanes` analysis, quotes, and overlay clearing, per-pane `slot` drawing and indicator routing (`#1`..`#4`), and a visible-chart context strip in the AI sidebar.
- Real instrument and pair logos in chart legends and the `Search symbols` dialog via local fast-path and async CDN-cached texture loading.
- Per-pane split layout persistence (studies, pane stretches, zoom/time scale, volume height, price scale mode, drawings) and draggable split grid ratios.

### Changed

- Expanded custom titlebar world clock labels to full city names (`NEW YORK`, `LONDON`, `TOKYO`, `JAKARTA`).
- Refactored monolithic `app.rs`, `ai_agent.rs`, and `charts/mod.rs` into focused component submodules.

### Fixed

- Synchronized drawing tools, magnet mode, completion auto-disarm, and `Escape` cancellation across all visible split charts (`#1`..`#4`).
- Triggered startup live candle fetches and WebSocket subscriptions for all visible secondary split charts on sign-in, showing cached bars or clean `LOADING…` states instead of sample sine waves.
- Removed the sticky bright white focus border around split and focused charts.

## [3.2.0] - 2026-12-18

### Added

- Alert Engine Pro with native desktop toast notifications, pure-Rust WAV chime audio, Discord webhook and Telegram Bot delivery, `%` move alerts, recurring cooldown rules, in-app toast stack, and Settings Card `08 ALERT DELIVERY & WEBHOOKS`.
- Custom Watchlist Groups & Favorites (`All`, `Favorites`, and SQLite-persisted custom groups shared across F1 Monitor and F2 Alpha) alongside the Universal Command Palette (`Ctrl+Shift+P` / TopBar `CMD`) and expanded multi-word commands.
- Trading Journal & Performance Analytics (`BottomTab::Journal`) with win rate, profit factor, max drawdown, R-multiple, equity curve, entry/exit chart PNG snapshots, CSV/Markdown export, and AI Trade Review handoff.
- Multi-Chart Split Layout in F2 Alpha supporting `1x1`, `2x1`, `1x2`, and `2x2` grids with optional symbol, crosshair, and visible time-range synchronization.
- Interactive DOM Ladder (`SidebarTab::Dom`) and Order Flow overlays (`FLOW` menu: Session Volume Profile `POC`/`VAH`/`VAL` and Cumulative Volume Delta `CVD` sub-pane) with auto-bracket paper execution.

## [3.1.0] - 2026-12-18

### Added

- TradingView-style startup auto-update splash screen over the login backdrop with automatic download, progress indicator, signature verification, and 4-second fallback timeout.

### Changed

- Removed the "Continue offline" bypass from the desktop sign-in screen.
- Enabled `v*` tag-triggered release builds in the GitHub Actions release pipeline.

### Fixed

- Fixed News Reader modal dimming caused by backdrop z-ordering (`Order::Middle` beneath `Order::Foreground` modal).
- Fixed intermittent market tick stalls via FIFO active-symbol tick streaming in `TickHub`, 16ms realtime coalescing, idle stream watchdog with bounded reconnect backoff, O(1) Monitor watchlist indexing, and fresher WebSocket quote preservation over REST snapshots.

## [3.0.4] - 2026-12-18

### Fixed

- **release:** install NSIS (makensis) on windows-latest runner (`9587839`)

## [3.0.3] - 2026-12-18

### Fixed

- **release:** decode UTF-8 byte[] checksum responses and fix bundle-media LASTEXITCODE guard (`6e12ac0`)

## [3.0.2] - 2026-12-18

### Changed

- **updater:** compare app version with package metadata (`59ba7cc`)

## [3.0.1] - 2026-12-10

### Changed

- Maintenance release v3.0.1.

## [3.0.0] - 2026-12-06

### Added

- Signed Tauri v2 in-app auto-updater checking public GitHub Releases (`wignn/orca-enterprise-releases`), with non-intrusive update notification banner, TopBar badge, and Settings diagnostic controls.
- Automated CI verification and continuous release pipeline with semantic version bumps, annotated Git tags, Keep-a-Changelog updates, bundled Kronos CPU runtime packaging, and signed NSIS installers.
- Native Discord Rich Presence integration (`Playing Orca`) showing active view, selected market, live price and 24h change, and small asset icon with automatic app-icon sync and privacy controls.
- Native News Reader localization and translation drawer alongside expanded Maritime F8 vessel map coverage.

### Fixed

- Realtime market quote coalescing via standalone `RealtimeBroker` stream and generation counters, plus non-gated Fear & Greed sentiment fallback endpoints.
- Watchlist `PERP` / `SPOT` badge alignment, contrast, and spacing.

## [2.0.1] - Unreleased

### Fixed

- Routed retired oil symbols to `XTIUSD`/`XBRUSD` and natural gas to `NAT.GAS`,
  excluding retired instruments from the visible catalog and cross-asset rows.
- Added explicit TradingView reference history when mapped instruments have no
  usable PIA history, with source labels and guards against mixed-source candles.
- Preserved reference provenance across cached history and pagination.

### Scope

- Resource and performance optimizations discussed after these fixes are not
  included in this version bump. No installer or automatic update is published.

## [2.0.0] - Unreleased

### Added

- Linked Monitor, Alpha and News instrument context through LINK A, preserving
  exact provider symbols rather than substituting spot, perpetual or broker aliases.
- Instrument Overview with loaded market observations, related headlines and
  device-local alert controls.
- Cross-Asset Monitor grouped by loaded catalog categories.
- Economic Events with independent country and impact filters, UTC scheduling,
  actual/forecast/previous values and explicit release phases.
- Market Movers with category filtering, top gainers and decliners, last prices
  and comparable provider 24-hour changes from the loaded universe.
- Market Breadth sharing the Movers category and valid sample, with advancing,
  declining and unchanged counts, distribution and coverage.
- Private, opt-in Research with bounded symbol sets, common-period comparisons
  and account/context result isolation. It remains off by default and descriptive;
  it does not create orders.

### Changed

- Reorganized the lower Monitor dashboard into balanced, responsive panel rows
  with consistent headers, spacing and numerical alignment.
- Replaced Watchlist Scan and Chart Correlation in Monitor with Market Movers and
  Market Breadth. The private analytics implementation is retained but is no
  longer requested by opening Monitor.
- Widened Economic Events, allowed event names to wrap without clipping and
  removed redundant identical country/currency labels.
- Simplified calendar metadata and grouped the US10Y yield observation under
  Bonds, retaining compact delayed/stale indicators without verbose provider text.
- Migrated the existing `TVC:US10Y` TradingView path from the Python worker to a
  native Rust feed using pinned `tradingview-rs`. Other Python services remain.
- Synchronized application metadata, Cargo lockfiles and visible version labels
  to `2.0.0`.

### Fixed

- Selected the process-wide Rustls crypto provider at application startup, before
  network clients can encounter ambiguous `ring`/`aws-lc-rs` defaults. Certificate
  verification remains enabled.
- Prevented partial Alpha catalog refreshes from replacing the selected exact
  instrument or propagating an unwanted replacement into Monitor.
- Registered realtime listeners before stream startup, replayed transport status
  on reattachment and reported clean stream closure as disconnected.
- Preserved Treasury price receipt times across cached requests and partial
  updates, with bounded startup waits, reconnect handling and shutdown.
- Excluded invalid, approximate, unknown-period and old/unverified receipt data
  from Movers/Breadth instead of counting missing observations as unchanged.

### Scope and validation

- Movers/Breadth use existing loaded snapshots without additional acquisition.
  They are not full-exchange breadth or synchronized live rankings. Eligibility
  requires an explicit provider 24-hour change and a receipt within five minutes;
  receipt age does not establish source freshness.
- Frontend validation: 80 tests and 445 assertions passed; production build passed
  with existing dependency annotation, mixed-import and bundle-size warnings.
- Native validation: `cargo check --lib --locked` passed; 26 unit tests passed and
  two external live-endpoint tests were ignored, including a passing isolated
  child-process TLS startup regression test.
- Browser component tests with mocked native transport passed six widths from
  390px to 1920px, shared filtering, exact-symbol navigation and coverage checks.
  This is not full native/live acceptance. Desktop restart validation, real alert
  triggers/restart persistence and genuine-history Research acceptance remain open.
- The version bump itself was checked for metadata/label consistency; no installer
  was built or published. Rebuild and restart the native app to apply Rust and
  native version changes. Frontend hot reload alone is insufficient.
- No account enforcement, quotas, server-side historical storage, cTrader
  subscriptions or production configuration changes are part of this release note.
