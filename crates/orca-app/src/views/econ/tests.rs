use egui::Context;

use super::{
    render_econ_intelligence_view, EconAnalyticsTab, EconDeskState, EconTab, SeriesTransform,
};
use crate::theme::{OrcaTheme, ThemePreference};

#[test]
fn econ_refresh_is_not_repeated_on_every_frame() {
    let mut desk = EconDeskState::default();
    let now = std::time::Instant::now();
    assert!(desk.feeds_due(now));
    desk.last_feed_refresh = Some(now);
    assert!(!desk.feeds_due(now));
    let later = now + std::time::Duration::from_secs(901);
    assert!(desk.feeds_due(later));
    desk.offline_mode = true;
    assert!(!desk.feeds_due(later));
}

#[test]
fn econ_failed_refresh_does_not_clear_cached_regions() {
    use orca_core::econ::feeds::{Feed, FeedData, FeedUpdate, RegionalLight};
    let mut desk = EconDeskState::default();
    desk.apply_feed(FeedUpdate {
        feed: Feed::Lights,
        request: 1,
        cached: true,
        at: Some(chrono::Utc::now()),
        error: None,
        data: Some(FeedData::Lights {
            cells: vec![],
            regions: vec![RegionalLight {
                country_iso3: "IDN".into(),
                adm2: "IDN001".into(),
                name: "Bandung".into(),
                period: "2025".into(),
                frequency: "annual".into(),
                mean_radiance: None,
            }],
        }),
    });
    desk.apply_feed(FeedUpdate {
        feed: Feed::Lights,
        request: 1,
        cached: false,
        at: None,
        error: Some("HTTP 503".into()),
        data: None,
    });
    assert_eq!(desk.regions.len(), 1);
    assert!(desk.feed_note(Feed::Lights).contains("503"));
    assert!(desk.nightlights.is_empty());
}

fn inventory(id: &str, week: u64, value: f64) -> super::EnergyRecord {
    super::EnergyRecord {
        record_id: format!("{id}-{week}"),
        series_id: id.into(),
        region: "US".into(),
        category: "inventory".into(),
        unit: "kbbl".into(),
        frequency: super::Frequency::Weekly,
        observation_date: chrono::NaiveDate::from_ymd_opt(2025, 1, 3).unwrap()
            + chrono::Days::new(week * 7),
        value: Some(value),
        source_attribution: "Test fixture".into(),
    }
}

fn snapshot(rows: Vec<super::EnergyRecord>) -> EconDeskState {
    use orca_core::econ::feeds::{Feed, FeedData, FeedUpdate};
    let mut state = EconDeskState::default();
    state.apply_feed(FeedUpdate {
        feed: Feed::Inventory,
        request: 1,
        at: Some(chrono::Utc::now()),
        cached: false,
        error: None,
        data: Some(FeedData::Energy(rows)),
    });
    state
}

fn frame_h(
    ctx: &Context,
    state: &mut EconDeskState,
    theme: &OrcaTheme,
    width: f32,
    height: f32,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, height),
        )),
        events,
        ..Default::default()
    };
    let out = ctx.run_ui(raw, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            let _ = render_econ_intelligence_view(ui, theme, state);
        });
    });
    let labels = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect())),
            _ => None,
        })
        .collect();
    out.drop_without_applying_deltas();
    labels
}

fn frame(
    ctx: &Context,
    state: &mut EconDeskState,
    theme: &OrcaTheme,
    width: f32,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    frame_h(ctx, state, theme, width, 900.0, events)
}

fn click_pos(
    ctx: &Context,
    state: &mut EconDeskState,
    theme: &OrcaTheme,
    width: f32,
    pos: egui::Pos2,
) -> String {
    for pressed in [true, false] {
        frame(
            ctx,
            state,
            theme,
            width,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    frame(ctx, state, theme, width, vec![])
        .into_iter()
        .map(|(s, _)| s)
        .collect::<Vec<_>>()
        .join(" ")
}

fn click(
    ctx: &Context,
    state: &mut EconDeskState,
    theme: &OrcaTheme,
    width: f32,
    label: &str,
) -> String {
    let labels = frame(ctx, state, theme, width, vec![]);
    let pos = labels
        .iter()
        .find(|(s, _)| s == label)
        .unwrap_or_else(|| panic!("Missing {label}: {labels:?}"))
        .1
        .center();
    click_pos(ctx, state, theme, width, pos)
}

#[test]
fn econ_overview_includes_later_series_and_latest_week_in_bounds() {
    let mut rows: Vec<_> = (0..14)
        .rev()
        .map(|i| inventory("WCESTUS1", i, 400000. + i as f64 * 1000.))
        .collect();
    rows.push(inventory("WCSSTUS1", 13, 100000.));
    let mut state = snapshot(rows);
    state.seed_test_observations();

    for width in [1280., 960., 820., 390.] {
        let ctx = Context::default();
        let theme = OrcaTheme::default();

        // Macro tab (default)
        state.active_tab = EconTab::Macro;
        let macro_labels = frame_h(&ctx, &mut state, &theme, width, 1200., vec![]);
        for (label, rect) in &macro_labels {
            if label.is_empty() {
                continue;
            }
            assert!(
                rect.left() >= -1. && rect.right() <= width + 1.,
                "Macro {width}: {label} {rect:?}"
            );
        }
        let macro_text = macro_labels
            .iter()
            .map(|(s, _)| s.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        for expected in ["GDP (current US$)", "IDN", "USA"] {
            assert!(
                macro_text.contains(expected),
                "Macro {width}: missing {expected}: {macro_text}"
            );
        }
        if width == 1280. {
            for (label, rect) in &macro_labels {
                if label.starts_with("CAGR ") || label.starts_with("Max DD ") {
                    assert!(
                        rect.height() < 24.0,
                        "Macro 1280: vertical char wrapping on {label:?}: {rect:?}"
                    );
                }
            }
            let raw_top = macro_labels
                .iter()
                .find(|(s, _)| s == "Raw latest")
                .expect("missing Raw latest label")
                .1
                .top();
            let cagr_top = macro_labels
                .iter()
                .find(|(s, _)| s.starts_with("CAGR "))
                .expect("missing CAGR label")
                .1
                .top();
            assert!(
                cagr_top > raw_top,
                "Macro 1280: expected CAGR ({cagr_top}) below Raw latest ({raw_top})"
            );
            let countries_top = macro_labels
                .iter()
                .find(|(s, _)| s == "Countries")
                .expect("missing Countries label")
                .1
                .top();
            for ind_name in [
                "GDP (current US$)",
                "GDP growth (annual %)",
                "GDP per capita (current US$)",
                "Inflation, consumer prices (annual %)",
            ] {
                let ind_rect = macro_labels
                    .iter()
                    .find(|(s, _)| s == ind_name)
                    .unwrap_or_else(|| panic!("Macro 1280: missing indicator {ind_name:?}"))
                    .1;
                if ind_name == "Inflation, consumer prices (annual %)" {
                    assert!(
                        ind_rect.bottom() < countries_top,
                        "Macro 1280: expected {ind_name:?} ({ind_rect:?}) above Countries ({countries_top})"
                    );
                }
            }
        }

        // Energy tab
        state.active_tab = EconTab::Energy;
        let energy_labels = frame_h(&ctx, &mut state, &theme, width, 1400., vec![]);
        for (label, rect) in &energy_labels {
            if label.is_empty() {
                continue;
            }
            assert!(
                rect.left() >= -1. && rect.right() <= width + 1.,
                "Energy {width}: {label} {rect:?}"
            );
        }
        let energy_text = energy_labels
            .iter()
            .map(|(s, _)| s.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        for expected in ["WCSSTUS1", "413.000", "+1.000", "401.000", "407.000"] {
            assert!(
                energy_text.contains(expected),
                "Energy {width}: missing {expected}: {energy_text}"
            );
        }
        if width >= 960. {
            let x = |label: &str| {
                energy_labels
                    .iter()
                    .find(|(s, _)| s == label)
                    .unwrap()
                    .1
                    .left()
            };
            assert!(
                x("Average") > x("WCSSTUS1") + 300.,
                "Energy {width}: expected detail pane to right of watchlist"
            );
            if width == 1280. {
                let hdr_rect = energy_labels
                    .iter()
                    .find(|(s, _)| s == "Average")
                    .unwrap()
                    .1;
                let val_rect = energy_labels
                    .iter()
                    .find(|(s, _)| s == "407.000")
                    .unwrap()
                    .1;
                assert!(
                    val_rect.top() > hdr_rect.top(),
                    "Energy 1280: expected 407.000 ({val_rect:?}) below Average ({hdr_rect:?})"
                );
                assert!(
                    val_rect.height() < 24.0,
                    "Energy 1280: unexpected tall wrap on 407.000 ({val_rect:?})"
                );
            }
        } else {
            let y = |label: &str| {
                energy_labels
                    .iter()
                    .find(|(s, _)| s == label)
                    .unwrap()
                    .1
                    .top()
            };
            assert!(
                y("Average") > y("WCSSTUS1"),
                "Energy {width}: expected detail pane stacked below watchlist"
            );
        }
    }
}

#[test]
fn econ_monitor_clicks_switch_history_and_scope_without_losing_selection() {
    use crate::theme::DarkSurface;
    for (pref, surface, width) in [
        (ThemePreference::Dark, DarkSurface::Obsidian, 1280.),
        (ThemePreference::Light, DarkSurface::Obsidian, 960.),
        (ThemePreference::Dark, DarkSurface::PitchBlack, 390.),
    ] {
        let mut theme = OrcaTheme::default();
        theme.set_dark_surface(surface);
        theme.set_preference(pref);
        let ctx = Context::default();
        let mut state = snapshot(vec![
            inventory("WCESTUS1", 0, 400000.),
            inventory("WCESTUS1", 1, 410000.),
            inventory("WCRSTUS1", 1, 500000.),
            inventory("WCSSTUS1", 1, 90000.),
        ]);
        state.seed_test_observations();

        // Macro tab interactions: isolate IDN via snapshot row (second "IDN" label)
        let macro_labels = frame_h(&ctx, &mut state, &theme, width, 1200., vec![]);
        let snap_idn = macro_labels
            .iter()
            .filter(|(s, _)| s == "IDN")
            .nth(1)
            .unwrap_or_else(|| panic!("Missing snapshot IDN at {width}"))
            .1
            .center();
        click_pos(&ctx, &mut state, &theme, width, snap_idn);
        assert!(state.hidden_countries.contains("USA"));
        assert!(!state.hidden_countries.contains("IDN"));

        click(&ctx, &mut state, &theme, width, "SMA(3)");
        assert_eq!(state.transform, SeriesTransform::Sma3);

        // Switch to Energy tab
        click(&ctx, &mut state, &theme, width, "Energy");
        assert_eq!(state.active_tab, EconTab::Energy);

        let mut tap = |label| click(&ctx, &mut state, &theme, width, label);
        assert!(tap("Table").contains("2025-01-03"));
        assert!(tap("Chart").contains("DELTA 1W"));
        tap("Avg");
        assert!(tap("SPR 18.0%").contains("US Strategic Petroleum Reserve"));
        assert!(tap("Non-SPR 82.0%").contains("US Crude Oil (ex-SPR)"));
        assert!(tap("WCRSTUS1").contains("US Crude Oil (Total)"));
    }
}

#[test]
fn econ_history_does_not_invent_missing_weeks_or_zero_base_percentages() {
    let mut state = snapshot(vec![
        inventory("WCESTUS1", 0, 0.),
        inventory("WCESTUS1", 1, 3000.),
        inventory("WCESTUS1", 3, 9000.),
        inventory("WCSSTUS1", 2, 1000.),
        inventory("WCRSTUS1", 3, 10000.),
    ]);
    state.active_tab = EconTab::Energy;
    let text = click(
        &Context::default(),
        &mut state,
        &OrcaTheme::default(),
        1280.,
        "Table",
    );
    assert!(text.contains("+3.000"));
    assert!(!text.contains("+6.000") && !text.contains("inf%") && !text.contains("SPR 10.0%"));
}

#[test]
fn econ_tabs_navigate_all_workspaces_within_bounds() {
    let mut state = snapshot(
        (0..13)
            .map(|week| inventory("WCESTUS1", week, 400000. + week as f64))
            .collect(),
    );
    state.regions = (0..15)
        .map(|i| orca_core::econ::feeds::RegionalLight {
            country_iso3: "IDN".into(),
            adm2: format!("REGION{i}"),
            name: format!("District {i}"),
            period: "2025".into(),
            frequency: "annual".into(),
            mean_radiance: Some(i as f64),
        })
        .collect();
    state.seed_test_observations();

    let views: Vec<(EconTab, Option<EconAnalyticsTab>, &[&str])> = vec![
        (
            EconTab::Macro,
            None,
            &["SMA(3)", "GDP (current US$)", "Country Summary"],
        ),
        (EconTab::Energy, None, &["WCESTUS1", "US Crude Oil (ex-SPR)"]),
        (
            EconTab::Commodities,
            None,
            &["Strategic Minerals", "Indonesia Market Prices"],
        ),
        (
            EconTab::Analytics,
            Some(EconAnalyticsTab::Anomalies),
            &["Statistical Anomalies", "Point-in-Time Explorer"],
        ),
        (
            EconTab::Analytics,
            Some(EconAnalyticsTab::Simulator),
            &["Scenario Controls", "Simulated Transmission Cascade"],
        ),
        (
            EconTab::Analytics,
            Some(EconAnalyticsTab::Regional),
            &["REGION14", "World Bank PPI"],
        ),
        (
            EconTab::Analytics,
            Some(EconAnalyticsTab::Corporate),
            &["Legal Entities", "Parent-Child Relationships"],
        ),
        (
            EconTab::Sources,
            None,
            &["Data Sources & Coverage", "Providers, Licenses & Delays"],
        ),
    ];

    for width in [1280., 820., 390.] {
        let ctx = Context::default();
        let theme = OrcaTheme::default();
        for (tab, sub, expected_items) in &views {
            state.active_tab = *tab;
            if let Some(a) = sub {
                state.analytics_tab = *a;
            }
            let labels = frame_h(&ctx, &mut state, &theme, width, 2400., vec![]);
            let mut text = String::new();
            for (label, rect) in &labels {
                if label.is_empty() {
                    continue;
                }
                assert!(
                    rect.left() >= -1. && rect.right() <= width + 1.,
                    "Tab {tab:?}/{sub:?} {width}: {label} {rect:?}"
                );
                text.push_str(label);
                text.push(' ');
            }
            for item in *expected_items {
                assert!(
                    text.contains(item),
                    "Tab {tab:?}/{sub:?} {width}: missing {item}"
                );
            }
        }

        // Verify Raw Log inside Energy tab exposes last observation 400012 (tall viewport avoids 390px fold clipping)
        state.active_tab = EconTab::Energy;
        let pre_labels = frame_h(&ctx, &mut state, &theme, width, 2400., vec![]);
        let raw_btn_pos = pre_labels
            .iter()
            .find(|(s, _)| s == "Raw Log")
            .unwrap_or_else(|| panic!("Energy {width}: missing Raw Log button"))
            .1
            .center();
        for pressed in [true, false] {
            frame_h(
                &ctx,
                &mut state,
                &theme,
                width,
                2400.,
                vec![
                    egui::Event::PointerMoved(raw_btn_pos),
                    egui::Event::PointerButton {
                        pos: raw_btn_pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        let raw_text = frame_h(&ctx, &mut state, &theme, width, 2400., vec![])
            .into_iter()
            .map(|(s, _)| s)
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            raw_text.contains("400012"),
            "Energy Raw Log {width}: missing 400012"
        );
        click(&ctx, &mut state, &theme, width, "Chart");
    }
}

#[test]
fn econ_wheel_over_native_chart_reaches_last_observation_on_page() {
    let mut state = snapshot(
        (0..13)
            .map(|week| inventory("WCESTUS1", week, 400000. + week as f64))
            .collect(),
    );
    state.active_tab = EconTab::Energy;
    state.seed_test_observations();
    let theme = OrcaTheme::default();
    let ctx = Context::default();
    theme.apply_to_egui(&ctx);
    let viewport_h = 560.0;
    let pos = egui::pos2(860., 350.);
    let mut labels = frame_h(
        &ctx,
        &mut state,
        &theme,
        1280.,
        viewport_h,
        vec![egui::Event::PointerMoved(pos)],
    );
    let bottom_visible = |labels: &[(String, egui::Rect)]| {
        labels
            .iter()
            .any(|(s, r)| s.contains("Test fixture") && r.bottom() < viewport_h && r.top() > 0.)
    };
    assert!(
        !bottom_visible(&labels),
        "expected attribution to start below fold"
    );
    for _ in 0..12 {
        labels = frame_h(
            &ctx,
            &mut state,
            &theme,
            1280.,
            viewport_h,
            vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0., -240.),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        if bottom_visible(&labels) {
            break;
        }
    }
    assert!(
        bottom_visible(&labels),
        "bottom Energy chart attribution unreachable via wheel over LevelChart"
    );
    assert!(labels.iter().any(|(s, r)| s == "Sync" && r.top() > 0.));
}

#[test]
fn econ_raw_stats_use_elapsed_years_for_sparse_history_and_label_the_basis() {
    let mut state = EconDeskState::default();
    state.seed_test_observations();
    let mut start = state.observations[0].clone();
    start.value = Some(100.);
    let mut end = state.observations[2].clone();
    end.value = Some(121.);
    state.observations = std::sync::Arc::new(vec![start, end]);
    state.transform = SeriesTransform::Rebase100;
    let ctx = Context::default();
    let out = ctx.run_ui(egui::RawInput::default(), |ui| {
        super::series_chart::render(ui, &OrcaTheme::default(), &mut state, &mut vec![]);
    });
    let labels = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.text()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    out.drop_without_applying_deltas();
    assert!(labels.contains("CAGR +10.0%"), "{labels}");
    assert!(labels.contains("Raw"));
    assert!(labels.contains("Raw latest"));
}

#[test]
fn econ_dashboard_renders_cleanly_dark_and_light() {
    for pref in [ThemePreference::Dark, ThemePreference::Light] {
        let mut theme = OrcaTheme::default();
        theme.set_preference(pref);
        for (w, h) in [(1440.0_f32, 900.0_f32), (960.0_f32, 680.0_f32)] {
            let mut state = EconDeskState::default();
            state.seed_test_observations();
            for offline in [true, false] {
                state.offline_mode = offline;
                for tab in [
                    EconTab::Macro,
                    EconTab::Energy,
                    EconTab::Commodities,
                    EconTab::Analytics,
                    EconTab::Sources,
                ] {
                    state.active_tab = tab;
                    let ctx = Context::default();
                    let raw = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(w, h),
                        )),
                        ..Default::default()
                    };
                    let out = ctx.run_ui(raw, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            let _ = render_econ_intelligence_view(ui, &theme, &mut state);
                        });
                    });
                    let mut textures = out.textures_delta;
                    textures.clear();
                    assert!(
                        !out.shapes.is_empty(),
                        "empty frame for {pref:?}, offline={offline}, tab={tab:?}"
                    );
                }
            }
        }
    }
}
