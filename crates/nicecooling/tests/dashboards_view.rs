//! The Dashboards screen in a window: the tabs, the grid, the Tiles, the keys and the drags.

mod support;

use std::time::Duration;

use gpui::TestAppContext;
use nicecooling::app::now_us;
use nicecooling::dashboards::chart::ChartKey;
use nicecooling::dashboards::store::{DashboardStore, FileState};
use nicecooling::dashboards::{
    Dashboard, Direction, Kind, TextKind, Tile, TileLimit, from_toml, to_toml,
};
use nicecooling::history::SampleRow;
use nicecooling::history::db::HistoryDb;
use nicecooling::i18n::{EN, Language};
use nicecooling::model::{AppState, DaemonEvent, Link, Response};
use nicecooling::notify::{NotifyPrefs, Plan, plan};
use nicecooling::screens::dashboards::{LimitState, Menu, TileColor, fault_text};
use nicecooling::screens::ui::fitting_tabs;
use nicecooling::shell::Page;
use nicecooling::tray::{TrayIcon, TrayView};
use support::dashboards::{
    Desk, FAN, WATER, board, empty_boards, live, open, open_store, set_value, text, tile, values,
};
use support::fixtures::{LEAKSHIELD, alarm};
use support::graphs::Dir;

const CONTENT: f32 = 1100. - 220.;

fn names(names: &[&str]) -> Vec<Dashboard> {
    names.iter().map(|name| board(name, vec![])).collect()
}

fn one(tiles: Vec<Tile>) -> Vec<Dashboard> {
    vec![board("Main loop", tiles)]
}

fn over(value: f64) -> Option<TileLimit> {
    Some(TileLimit {
        direction: Direction::Above,
        value,
    })
}

fn pressure() -> String {
    format!("{LEAKSHIELD}_pressure")
}

/// The app with the file of a store.
fn open_file(cx: &mut TestAppContext, dir: &Dir, content: &str) -> Desk {
    let path = dir.path().join("dashboards.toml");
    std::fs::write(&path, content).expect("file");
    open_store(cx, &live(), DashboardStore::at(path), Language::English)
}

#[gpui::test]
fn tabs_show_in_the_stored_order(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), names(&["Main loop", "GPU", "Fans"]));
    let lefts: Vec<_> = (0..3)
        .map(|n| desk.at(&format!("tab-{n}")).left())
        .collect();
    assert!(lefts[0] < lefts[1] && lefts[1] < lefts[2], "{lefts:?}");
    assert!(desk.is_inside("tab-selected", "tab-0", 0.));
    assert_eq!(desk.find("tab-more"), None);
}

#[gpui::test]
fn sixteen_tabs_overflow_into_more_at_1100_px(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), empty_boards(16));
    let shown = (0..16)
        .filter(|n| desk.find(&format!("tab-{n}")).is_some())
        .count();
    assert!((1..16).contains(&shown), "{shown} tabs");
    let (more, new) = (desk.at("tab-more"), desk.at("dashboard-new"));
    assert!(more.right() <= new.left(), "{more:?} {new:?}");
    desk.click("tab-more");
    for n in shown..16 {
        assert!(desk.find(&format!("more-{n}")).is_some(), "row {n}");
    }
    assert_eq!(desk.find(&format!("more-{}", shown - 1)), None);
    desk.click("more-15");
    assert_eq!(desk.app(|app| app.dashboards.selected()), 15);
    assert_eq!(desk.ui().menu, None);
}

#[gpui::test]
fn selected_tab_in_the_menu_marks_more(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), empty_boards(16));
    assert!(desk.is_inside("tab-selected", "tab-0", 0.));
    desk.app(|app| app.dashboards.select(15));
    assert!(desk.is_inside("tab-selected", "tab-more", 0.));
}

#[test]
fn count_of_tabs_that_fit() {
    // Three tabs and two gaps of 3 px: 306 px.
    let widths = [100., 100., 100.];
    assert_eq!(fitting_tabs(&widths, 306., 60.), 3);
    // Two tabs and "More": 100 + 3 + 100 + 3 + 60.
    assert_eq!(fitting_tabs(&widths, 305., 60.), 2);
    assert_eq!(fitting_tabs(&widths, 266., 60.), 2);
    assert_eq!(fitting_tabs(&widths, 265., 60.), 1);
    assert_eq!(fitting_tabs(&widths, 50., 60.), 0);
    assert_eq!(fitting_tabs(&[], 50., 60.), 0);
}

#[gpui::test]
fn selected_dashboard_stays_across_screens(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), names(&["Main loop", "GPU"]));
    desk.click("tab-1");
    desk.click("nav-Sensors");
    assert_eq!(desk.page(), Page::Sensors);
    desk.click("nav-Dashboards");
    assert!(desk.is_inside("tab-selected", "tab-1", 0.));
}

#[gpui::test]
fn selected_dashboard_stays_when_the_window_closes(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), names(&["Main loop", "GPU"]));
    desk.click("tab-1");
    desk.reopen(cx);
    assert!(desk.is_inside("tab-selected", "tab-1", 0.));
}

#[gpui::test]
fn no_dashboard_shows_the_empty_card(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), vec![]);
    assert!(desk.is_inside("dashboard-new", "dashboards-empty", 0.));
    for name in ["tab-strip", "dashboard-edit", "dashboard-grid"] {
        assert_eq!(desk.find(name), None, "{name}");
    }
}

#[gpui::test]
fn dashboard_without_a_tile_shows_no_tile_yet(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(vec![]));
    assert!(desk.is_inside("tile-add-empty", "dashboard-no-tile", 0.));
    assert_eq!(desk.find("dashboard-grid"), None);
}

#[gpui::test]
fn tile_bounds_at_1100_px_and_1920_px(cx: &mut TestAppContext) {
    let gauge = tile(Kind::Gauge, WATER, (0, 0), (3, 3));
    let mut desk = open(cx, &live(), one(vec![gauge]));
    for (width, grid, column) in [(1100., 832., 199.), (1920., 1652., 404.)] {
        desk.resize(width, 700.);
        let (bounds, area) = (desk.at("tile-0-0"), desk.at("dashboard-grid"));
        assert!((f32::from(area.size.width) - grid).abs() < 0.1, "{area:?}");
        assert!((f32::from(bounds.size.width) - column).abs() < 0.1);
        assert!((f32::from(bounds.size.height) - 204.).abs() < 0.1);
        assert_eq!(bounds.origin, area.origin);
    }
}

/// How many of the first rows of the grid show in the scroll area.
fn rows_in_view(desk: &mut Desk) -> usize {
    let (grid, view) = (desk.at("dashboard-grid"), desk.at("screen-scroll"));
    let room = f32::from(view.bottom() - grid.top());
    ((room + 12.) / 72.) as usize
}

#[gpui::test]
fn eight_rows_show_at_1100x700(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(values(&[(0, 0), (0, 7)])));
    assert_eq!(rows_in_view(&mut desk), 8);
    assert!(desk.is_inside("tile-0-7", "screen-scroll", 0.));
}

/// One Tile of each kind, with a heading and a note.
fn every_kind() -> Vec<Tile> {
    let mut gauge = tile(Kind::Gauge, &pressure(), (0, 0), (3, 3));
    gauge.max = 450.;
    vec![
        gauge,
        tile(Kind::Value, FAN, (3, 0), (3, 1)),
        tile(Kind::Bar, WATER, (6, 0), (3, 1)),
        tile(Kind::Bar, WATER, (9, 0), (3, 2)),
        tile(Kind::Chart, WATER, (3, 2), (6, 3)),
        tile(Kind::Value, "derived_2", (0, 3), (3, 1)),
        text(TextKind::Heading, "Radiators", (0, 5), (12, 1)),
        text(TextKind::Note, "Cleaned in November.", (9, 2), (3, 1)),
        tile(Kind::Value, FAN, (9, 3), (3, 2)),
    ]
}

#[gpui::test]
fn every_kind_draws_in_light_and_dark(cx: &mut TestAppContext) {
    let tiles = every_kind();
    let mut desk = open(cx, &live(), one(tiles.clone()));
    for mode in [
        gpui_component::ThemeMode::Light,
        gpui_component::ThemeMode::Dark,
    ] {
        desk.visual.update(|window, cx| {
            gpui_component::Theme::change(mode, Some(window), cx);
        });
        for link in [Link::Online, Link::Offline] {
            desk.app(|app| app.state.link = link);
            for tile in &tiles {
                let name = format!("tile-{}-{}", tile.col, tile.row);
                assert!(desk.find(&name).is_some(), "{name}");
            }
            assert!(desk.is_inside("tile-0-0-value", "tile-0-0", 0.));
            assert!(desk.is_inside("tile-0-3-not-found", "tile-0-3", 0.));
        }
        desk.app(|app| app.state.link = Link::Online);
    }
}

fn limited(place: (usize, usize), warning: f64, alarm: f64) -> Tile {
    Tile {
        decimals: 1,
        warning: over(warning),
        alarm: over(alarm),
        ..tile(Kind::Value, WATER, place, (3, 2))
    }
}

#[gpui::test]
fn warning_and_alarm_states_draw_with_their_icon(cx: &mut TestAppContext) {
    // The water has 31.4 degrees.
    let tiles = vec![
        limited((0, 0), 30., 40.),
        limited((3, 0), 25., 30.),
        limited((6, 0), 35., 40.),
    ];
    let mut desk = open(cx, &live(), one(tiles));
    assert!(desk.is_inside("tile-0-0-warning", "tile-0-0", 0.));
    assert!(desk.is_inside("tile-0-0-caption", "tile-0-0", 0.));
    assert!(desk.is_inside("tile-3-0-alarm", "tile-3-0", 0.));
    for name in ["tile-0-0-alarm", "tile-3-0-warning", "tile-6-0-warning"] {
        assert_eq!(desk.find(name), None, "{name}");
    }
    assert_eq!(desk.find("tile-6-0-caption"), None);
}

/// The tray icon and the notifications of an event, as their threads make them.
fn outside(state: &AppState, event: &DaemonEvent) -> (TrayIcon, bool, Vec<Plan>) {
    let tray = TrayView::build(state, now_us(), EN);
    let prefs = NotifyPrefs {
        warnings: true,
        external_change: true,
        profile_switched_by_rule: true,
    };
    let plans = plan(event, state, now_us(), EN, prefs);
    (tray.icon, tray.needs_attention, plans)
}

#[gpui::test]
fn limit_state_keeps_the_status_bar_and_sends_no_command(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(vec![limited((0, 0), 35., 40.)]));
    assert_eq!(desk.tiles()[0].limit, LimitState::None);
    // The daemon sends a value over the alarm limit.
    let mut hot = live();
    set_value(&mut hot, WATER, "degC", 45.);
    let event = DaemonEvent::Sensors(hot.sensors.expect("values"));
    desk.events.send(event.clone()).expect("the app");
    desk.draw();
    assert_eq!(desk.tiles()[0].limit, LimitState::Alarm);
    let (state, status, page) =
        desk.app(|app| (app.state.clone(), app.shell().status, app.page.clone()));
    assert_eq!(status.alarms, "No active Alarms");
    assert_eq!((status.alarm_severity, page), (None, Page::Dashboards));
    assert!(state.snapshot.alarms.is_empty());
    assert_eq!(outside(&state, &event), (TrayIcon::Normal, false, vec![]));
    assert!(desk.sent_nothing());

    // An Alarm of the daemon changes both, so the check above can fail.
    let leak = alarm(
        "a1",
        "leakshield.leak-alarm",
        LEAKSHIELD,
        Response::Notify,
        0,
    );
    let event = DaemonEvent::AlarmRaised(leak);
    let mut state = state;
    state.apply(&event);
    let (icon, attention, plans) = outside(&state, &event);
    assert_eq!((icon, attention, plans.len()), (TrayIcon::Alarm, true, 1));
}

#[gpui::test]
fn minimum_sizes_keep_the_value_in_en_it_de_fr(cx: &mut TestAppContext) {
    let mut state = live();
    set_value(&mut state, &pressure(), "mbar", 450.);
    let mut gauge = tile(Kind::Gauge, &pressure(), (0, 1), (2, 2));
    gauge.max = 450.;
    let mut bar = tile(Kind::Bar, WATER, (2, 0), (2, 1));
    bar.decimals = 1;
    let mut chart = tile(Kind::Chart, WATER, (4, 0), (3, 2));
    chart.decimals = 1;
    let tiles = vec![
        tile(Kind::Value, FAN, (0, 0), (2, 1)),
        gauge,
        bar,
        chart,
        text(TextKind::Note, "PC 2", (7, 0), (1, 1)),
        tile(Kind::Value, "derived_2", (8, 0), (2, 1)),
    ];
    // The Tiles of 2 rows or more that show their limit.
    let limit = over(400.);
    let mut over_value = tile(Kind::Value, &pressure(), (2, 3), (2, 2));
    over_value.alarm = limit;
    let mut over_gauge = tile(Kind::Gauge, &pressure(), (4, 3), (2, 2));
    (over_gauge.max, over_gauge.warning) = (450., limit);
    let mut over_bar = tile(Kind::Bar, &pressure(), (6, 3), (2, 2));
    (over_bar.max, over_bar.alarm) = (450., limit);
    let mut over_chart = tile(Kind::Chart, &pressure(), (8, 3), (3, 2));
    over_chart.alarm = limit;
    let mut tiles = tiles;
    tiles.extend([over_value, over_gauge, over_bar, over_chart]);
    for language in [
        Language::English,
        Language::Italian,
        Language::German,
        Language::French,
    ] {
        let mut store = DashboardStore::default();
        assert_eq!(store.set(one(tiles.clone())), Ok(true));
        let mut desk = open_store(cx, &state, store, language);
        for name in ["tile-0-0", "tile-0-1", "tile-2-0", "tile-4-0"] {
            let value = format!("{name}-value");
            assert!(desk.is_inside(&value, name, 0.), "{language:?} {name}");
        }
        assert!(desk.is_inside("tile-7-0-text", "tile-7-0", 0.));
        // Each of these texts has the width of its characters. Inside the padding of 12 px, no
        // part of it is cut.
        for (name, part) in [
            ("tile-2-3", "caption"),
            ("tile-4-3", "caption"),
            ("tile-6-3", "caption"),
            ("tile-8-3", "caption"),
            ("tile-8-0", "not-found"),
        ] {
            let (caption, tile) = (desk.at(&format!("{name}-{part}")), desk.at(name));
            // GPUI moves the edges to whole device pixels.
            let room = gpui::px(11.4);
            assert!(
                caption.left() >= tile.left() + room && caption.right() <= tile.right() - room,
                "{language:?} {name}: {caption:?} in {tile:?}"
            );
            assert!(caption.bottom() <= tile.bottom(), "{language:?} {name}");
        }
    }
}

/// Tiles at their minimum sizes, with 3 decimals, on a sensor.
fn wide(sensor: &str) -> Vec<Tile> {
    let wide = |kind, place, span| {
        let mut tile = tile(kind, sensor, place, span);
        tile.decimals = 3;
        tile
    };
    vec![
        wide(Kind::Value, (0, 0), (2, 1)),
        wide(Kind::Value, (2, 0), (2, 2)),
        wide(Kind::Bar, (4, 0), (2, 1)),
        wide(Kind::Gauge, (6, 0), (2, 2)),
        wide(Kind::Chart, (8, 0), (3, 2)),
    ]
}

#[gpui::test]
fn wide_numbers_stay_inside_their_tile_at_1100_px(cx: &mut TestAppContext) {
    for (unit, value) in [("rpm", 2840.), ("mbar/min", -12.345), ("rpm", 12_345_678.)] {
        let mut state = live();
        set_value(&mut state, "wide", unit, value);
        let mut desk = open(cx, &state, one(wide("wide")));
        for col in [0, 2, 4, 6, 8] {
            let name = format!("tile-{col}-0");
            assert!(
                desk.is_inside(&format!("{name}-value"), &name, 0.),
                "{value} {unit} in {name}"
            );
        }
    }
}

#[gpui::test]
fn wide_number_gets_its_decimals_back_at_1920_px(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(wide(FAN)));
    let narrow = desk.at("tile-0-0-value").size.width;
    desk.resize(1920., 1080.);
    let wide = desk.at("tile-0-0-value").size.width;
    assert!(wide > narrow, "{wide} is not above {narrow}");
}

#[gpui::test]
fn long_title_truncates_and_the_value_stays(cx: &mut TestAppContext) {
    let mut long = tile(Kind::Value, FAN, (0, 0), (2, 1));
    let short = tile(Kind::Value, FAN, (2, 0), (2, 1));
    long.title = "Temperatura acqua del radiatore superiore"
        .chars()
        .take(40)
        .collect();
    let mut desk = open(cx, &live(), one(vec![long, short]));
    assert!(desk.is_inside("tile-0-0-title", "tile-0-0", 0.));
    assert_eq!(
        desk.at("tile-0-0-value").size,
        desk.at("tile-2-0-value").size
    );
}

#[gpui::test]
fn heading_is_one_bold_line_with_no_card_ground(cx: &mut TestAppContext) {
    let long = "Radiators\nand fans of the upper chamber and of the lower chamber";
    let tiles = vec![
        text(TextKind::Heading, long, (0, 0), (2, 2)),
        text(TextKind::Note, "x", (2, 0), (1, 1)),
    ];
    let mut desk = open(cx, &live(), one(tiles));
    let (heading, line) = (desk.at("tile-0-0-text"), desk.at("tile-2-0-text"));
    assert_eq!(heading.size.height, line.size.height, "one line");
    assert!(desk.is_inside("tile-0-0-text", "tile-0-0", 0.));
    let grounds: Vec<_> = desk.tiles().iter().map(|t| t.colors.ground).collect();
    assert_eq!(grounds, [TileColor::Transparent, TileColor::Card]);
}

#[gpui::test]
fn note_wraps_and_ends_with_an_ellipsis(cx: &mut TestAppContext) {
    let long = "a long note about the radiators ".repeat(6);
    let tiles = vec![
        text(TextKind::Note, &long, (0, 0), (3, 2)),
        text(TextKind::Note, "x", (3, 0), (3, 1)),
    ];
    let mut desk = open(cx, &live(), one(tiles));
    let line = desk.at("tile-3-0-text").size.height;
    let note = desk.at("tile-0-0-text").size.height;
    assert!(note >= line * 4., "{note} has fewer than 4 lines of {line}");
    assert!(desk.is_inside("tile-0-0-text", "tile-0-0", 0.));
}

/// The second Tile covers the first one.
fn overlap() -> String {
    to_toml(&one(values(&[(0, 0), (2, 0)]))).expect("text")
}

#[gpui::test]
fn invalid_file_screen_has_no_tab_and_no_new_dashboard(cx: &mut TestAppContext) {
    let dir = Dir::new("view-invalid");
    let mut desk = open_file(cx, &dir, &overlap());
    assert!(desk.is_inside("dashboards-try-again", "dashboards-file", 0.));
    assert!(desk.is_inside("dashboards-start-empty", "dashboards-file", 0.));
    for name in ["tab-strip", "dashboard-new", "dashboard-edit", "tile-0-0"] {
        assert_eq!(desk.find(name), None, "{name}");
    }
}

#[gpui::test]
fn invalid_file_screen_names_dashboard_1_tile_2(cx: &mut TestAppContext) {
    let dir = Dir::new("view-fault");
    let mut desk = open_file(cx, &dir, &overlap());
    assert!(desk.is_inside("dashboards-fault", "dashboards-file", 0.));
    let state = desk.app(|app| app.dashboards.state().clone());
    let FileState::NotValid {
        fault: nicecooling::dashboards::store::FileFault::Rule(fault),
        ..
    } = state
    else {
        panic!("{state:?}");
    };
    assert_eq!(
        fault_text(EN, &fault),
        "Dashboard 1, Tile 2: it covers a cell of Tile 1"
    );
}

#[gpui::test]
fn try_again_and_start_with_no_dashboard_call_the_store(cx: &mut TestAppContext) {
    let dir = Dir::new("view-again");
    let path = dir.path().join("dashboards.toml");
    let mut desk = open_file(cx, &dir, &overlap());
    desk.click("dashboards-try-again");
    assert!(
        desk.find("dashboards-file").is_some(),
        "the file did not change"
    );
    desk.click("dashboards-start-empty");
    assert!(desk.find("dashboards-empty").is_some());
    assert!(!path.exists());
    assert!(dir.path().join("dashboards.toml.bad").exists());

    let dir = Dir::new("view-repaired");
    let mut desk = open_file(cx, &dir, "no TOML");
    let good = overlap().replace("col = 2", "col = 3");
    std::fs::write(dir.path().join("dashboards.toml"), good).expect("repair");
    desk.click("dashboards-try-again");
    assert!(desk.find("tile-3-0").is_some());
}

#[gpui::test]
fn newer_file_screen_has_no_command(cx: &mut TestAppContext) {
    let dir = Dir::new("view-newer");
    let mut desk = open_file(cx, &dir, "schema_version = 2\n");
    assert!(desk.find("dashboards-file").is_some());
    for name in [
        "dashboards-try-again",
        "dashboards-start-empty",
        "dashboard-new",
        "tab-strip",
    ] {
        assert_eq!(desk.find(name), None, "{name}");
    }
}

#[gpui::test]
fn failed_write_shows_the_error_line_and_try_again(cx: &mut TestAppContext) {
    let dir = Dir::new("view-write");
    // A file in the place of the directory of the settings.
    let blocked = dir.path().join("config");
    let path = blocked.join("dashboards.toml");
    let mut desk = open_store(
        cx,
        &live(),
        DashboardStore::at(path.clone()),
        Language::English,
    );
    std::fs::write(&blocked, "x").expect("file");
    desk.app(|app| {
        assert_eq!(app.dashboards.set(one(values(&[(0, 0)]))), Ok(true));
        app.dashboards.write_if_marked();
    });
    assert!(desk.is_inside("dashboards-write-again", "dashboards-write-error", 0.));
    assert!(desk.find("tile-0-0").is_some(), "the change stays");
    std::fs::remove_file(&blocked).expect("remove");
    desk.click("dashboards-write-again");
    desk.app(|app| app.dashboards.write_if_marked());
    assert_eq!(desk.find("dashboards-write-error"), None);
    assert!(path.exists());
}

#[gpui::test]
fn connecting_shows_the_shell_text_and_no_tile(cx: &mut TestAppContext) {
    let mut desk = open(cx, &AppState::default(), one(values(&[(0, 0)])));
    assert!(desk.app(|app| app.shell().connecting));
    assert_eq!(desk.find("tile-0-0"), None);
    desk.app(|app| app.state.link = Link::Offline);
    assert!(desk.find("tile-0-0").is_some());
}

// The chart Tiles and their reads.

/// A history store with one sample per second of the last 10 minutes.
fn store_history(desk: &mut Desk, dir: &Dir) {
    let path = dir.path().join("history.db");
    let now = (now_us() / 1_000_000) as i64;
    let rows: Vec<_> = (0..600)
        .map(|s| SampleRow {
            sensor: WATER.to_owned(),
            unit: "degC".to_owned(),
            t: now - s,
            value: Some(31.0),
        })
        .collect();
    HistoryDb::open(&path)
        .expect("store")
        .write_batch(&rows, &[])
        .expect("rows");
    let model = desk.model.clone();
    // No draw here: the test looks at the first frame.
    desk.visual.update(|_, cx| {
        model.update(cx, |app, cx| {
            app.history_path = Some(path);
            cx.notify();
        });
    });
}

fn chart(place: (usize, usize)) -> Tile {
    tile(Kind::Chart, WATER, place, (6, 3))
}

/// `(a good read exists, the read failed, points)` of the chart on the water.
fn entry(desk: &mut Desk) -> Option<(bool, bool, usize)> {
    let key = ChartKey::of(&chart((0, 0)));
    desk.view(move |view, _| {
        view.charts().get(&key).map(|entry| {
            let points = entry.runs.iter().map(Vec::len).sum();
            (entry.has_read, entry.failed, points)
        })
    })
}

fn reads(desk: &mut Desk) -> usize {
    desk.view(|view, _| view.chart_reads())
}

#[gpui::test]
fn chart_tile_has_its_line_after_the_first_read(cx: &mut TestAppContext) {
    let dir = Dir::new("view-chart");
    let mut desk = open(cx, &live(), one(vec![chart((0, 0))]));
    assert_eq!((entry(&mut desk), reads(&mut desk)), (None, 0), "no store");
    store_history(&mut desk, &dir);
    desk.draw();
    let (has_read, failed, points) = entry(&mut desk).expect("a read");
    assert!(has_read && !failed && points >= 100, "{points} points");
    let plot = desk.tiles()[0].plot.clone().expect("a plot");
    assert_eq!((plot.runs.len(), plot.empty), (1, None));
}

#[gpui::test]
fn chart_with_an_extreme_limit_draws(cx: &mut TestAppContext) {
    let dir = Dir::new("view-extreme");
    for limit in [3_333_333_333_333_333_333_333., -1e17, f64::MAX, f64::MIN] {
        // With the value labels of the axis, and without them.
        let mut tiles = vec![chart((0, 0)), chart((0, 3))];
        tiles[1].row_span = 2;
        for tile in &mut tiles {
            tile.warning = over(limit);
        }
        let mut desk = open(cx, &live(), one(tiles));
        assert!(desk.find("tile-0-3").is_some(), "{limit:e} with no line");
        store_history(&mut desk, &dir);
        desk.draw();
        assert!(entry(&mut desk).expect("a read").2 >= 100, "{limit:e}");
    }
}

#[gpui::test]
fn chart_read_does_not_run_in_the_frame(cx: &mut TestAppContext) {
    let dir = Dir::new("view-frame");
    let mut desk = open(cx, &live(), one(vec![chart((0, 0))]));
    store_history(&mut desk, &dir);
    desk.visual.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!((reads(&mut desk), entry(&mut desk)), (1, None));
    desk.visual.run_until_parked();
    assert!(entry(&mut desk).is_some());
}

#[gpui::test]
fn two_chart_tiles_make_one_read(cx: &mut TestAppContext) {
    let dir = Dir::new("view-two");
    // The title, the size and the limit of a Tile change nothing of what it reads.
    let mut other = chart((0, 3));
    (other.title, other.col_span) = ("Radiator".into(), 4);
    other.warning = over(35.);
    let mut desk = open(cx, &live(), one(vec![chart((0, 0)), other]));
    store_history(&mut desk, &dir);
    desk.draw();
    assert_eq!(reads(&mut desk), 1);
    let tiles = desk.tiles();
    let runs = |index: usize| tiles[index].plot.clone().expect("a plot").runs;
    assert!(!runs(0).is_empty());
    assert_eq!(runs(0), runs(1), "both Tiles have the line of the one read");
}

#[gpui::test]
fn two_time_spans_make_two_reads(cx: &mut TestAppContext) {
    let dir = Dir::new("view-spans");
    let mut other = chart((0, 3));
    other.span_min = 5;
    let mut desk = open(cx, &live(), one(vec![chart((0, 0)), other]));
    store_history(&mut desk, &dir);
    desk.draw();
    assert_eq!(reads(&mut desk), 2);
}

#[gpui::test]
fn one_read_task_runs_at_a_time(cx: &mut TestAppContext) {
    let dir = Dir::new("view-pending");
    let mut desk = open(cx, &live(), one(vec![chart((0, 0))]));
    store_history(&mut desk, &dir);
    for _ in 0..3 {
        desk.visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    assert_eq!(reads(&mut desk), 1);
}

#[gpui::test]
fn dashboard_behind_another_tab_reads_nothing(cx: &mut TestAppContext) {
    let dir = Dir::new("view-behind");
    let boards = vec![
        board("Fans", vec![]),
        board("Main loop", vec![chart((0, 0))]),
    ];
    let mut desk = open(cx, &live(), boards);
    store_history(&mut desk, &dir);
    desk.draw();
    assert_eq!(reads(&mut desk), 0);
    desk.click("tab-1");
    assert_eq!(reads(&mut desk), 1);
}

#[gpui::test]
fn chart_with_a_store_error_shows_the_error_text(cx: &mut TestAppContext) {
    let dir = Dir::new("view-error");
    let file = dir.path().join("file");
    std::fs::write(&file, "x").expect("file");
    let mut desk = open(cx, &live(), one(vec![chart((0, 0))]));
    desk.app(|app| app.history_path = Some(file.join("history.db")));
    let plot = desk.tiles()[0].plot.clone().expect("a plot");
    assert_eq!(plot.empty.as_deref(), Some("The history cannot be read."));
}

#[gpui::test]
fn failed_read_keeps_the_line_on_the_screen(cx: &mut TestAppContext) {
    let dir = Dir::new("view-keep");
    let mut desk = open(cx, &live(), one(vec![chart((0, 0))]));
    store_history(&mut desk, &dir);
    desk.draw();
    let points = entry(&mut desk).expect("a read").2;
    let file = dir.path().join("file");
    std::fs::write(&file, "x").expect("file");
    // The entry is due at once.
    desk.view(|view, _| {
        for entry in view.charts().values_mut() {
            entry.read_at = 0;
        }
    });
    desk.app(|app| app.history_path = Some(file.join("history.db")));
    assert_eq!(entry(&mut desk), Some((true, true, points)));
    assert_eq!(desk.tiles()[0].plot.clone().expect("a plot").empty, None);
}

#[gpui::test]
fn chart_draws_while_the_daemon_is_offline(cx: &mut TestAppContext) {
    let dir = Dir::new("view-offline");
    let mut desk = open(cx, &live(), one(vec![chart((0, 0))]));
    desk.go_offline();
    store_history(&mut desk, &dir);
    desk.draw();
    assert!(entry(&mut desk).expect("a read").2 >= 100);
    assert!(desk.find("dashboards-last-values").is_some());
}

// The selection and the keys outside Edit mode.

/// The sensors that History shows, after a click or a key opened it.
fn history(desk: &mut Desk) -> Vec<String> {
    assert_eq!(desk.page(), Page::History);
    desk.view(|view, _| view.history_sensors().to_vec())
}

#[gpui::test]
fn click_on_a_tile_opens_history_with_its_sensor(cx: &mut TestAppContext) {
    let gauge = tile(Kind::Gauge, &pressure(), (0, 0), (3, 3));
    let mut desk = open(cx, &live(), one(vec![gauge]));
    desk.click("tile-0-0");
    assert_eq!(history(&mut desk), [pressure()]);
}

#[gpui::test]
fn text_tile_takes_no_click(cx: &mut TestAppContext) {
    let note = text(TextKind::Note, "x", (0, 0), (3, 1));
    let mut desk = open(cx, &live(), one(vec![note]));
    desk.click("tile-0-0");
    assert_eq!(desk.page(), Page::Dashboards);
    desk.focus_grid();
    desk.keys("right enter");
    assert_eq!(desk.page(), Page::Dashboards);
}

#[gpui::test]
fn right_selects_the_next_tile_in_reading_order(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(values(&[(0, 0), (3, 0), (0, 1)])));
    desk.focus_grid();
    desk.keys("right");
    assert_eq!(desk.selected(), Some(0));
    desk.keys("right right right");
    assert_eq!(desk.selected(), Some(2));
    assert!(desk.is_inside("nc-focus-ring", "tile-0-1", 4.5));
    desk.keys("left");
    assert_eq!(desk.selected(), Some(1));
}

#[gpui::test]
fn down_selects_the_tile_that_shares_a_column(cx: &mut TestAppContext) {
    let mut tiles = values(&[(3, 0), (0, 1)]);
    tiles.push(tile(Kind::Value, WATER, (4, 1), (6, 1)));
    let mut desk = open(cx, &live(), one(tiles));
    desk.focus_grid();
    desk.keys("right down");
    assert_eq!(desk.selected(), Some(2));
    desk.keys("up");
    assert_eq!(desk.selected(), Some(0));
}

#[gpui::test]
fn arrow_with_no_selection_selects_the_first_tile(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(values(&[(0, 0), (3, 0)])));
    desk.focus_grid();
    assert_eq!(desk.selected(), None);
    desk.keys("down");
    assert_eq!(desk.selected(), Some(0));
}

#[gpui::test]
fn enter_opens_history(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(values(&[(0, 0)])));
    desk.focus_grid();
    desk.keys("enter");
    assert_eq!(desk.page(), Page::Dashboards, "no Tile is selected");
    desk.keys("right enter");
    assert_eq!(history(&mut desk), [WATER]);
}

#[gpui::test]
fn tab_leaves_the_grid(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(values(&[(0, 0), (3, 0)])));
    desk.focus_grid();
    desk.keys("right tab right");
    assert_eq!(desk.selected(), Some(0), "the grid gets no key");
}

fn tall() -> Vec<Tile> {
    values(&(0..7).map(|n| (0, n * 2)).collect::<Vec<_>>())
}

#[gpui::test]
fn selected_tile_at_row_12_scrolls_into_view(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(tall()));
    assert!(!desk.is_inside("tile-0-12", "screen-scroll", 0.));
    desk.focus_grid();
    desk.keys("right down down down down down down");
    assert_eq!(desk.selected(), Some(6));
    assert!(desk.is_inside("tile-0-12", "screen-scroll", 0.5));
    desk.keys("up up up up up up");
    assert!(desk.is_inside("tile-0-0", "screen-scroll", 0.5));
}

/// Scroll the screen down by 120 px, and return the top of its content.
fn scroll(desk: &mut Desk) -> gpui::Pixels {
    let position = desk.at("screen-scroll").center();
    desk.visual.simulate_event(gpui::ScrollEvent {
        position,
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-120.))),
        ..Default::default()
    });
    desk.draw();
    desk.at("screen-page").top()
}

#[gpui::test]
fn other_screens_keep_their_scroll_position(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(tall()));
    let dashboards = scroll(&mut desk);
    let top = desk.at("screen-scroll").top();
    assert!(dashboards < top);
    // Another screen does not take the position of the Dashboards, and scrolls by itself.
    desk.app(|app| app.page = Page::Settings);
    let top = desk.at("screen-scroll").top();
    assert_eq!(desk.at("screen-page").top(), top);
    assert_eq!(scroll(&mut desk), top - gpui::px(120.));
    desk.app(|app| app.page = Page::Dashboards);
    assert_eq!(desk.at("screen-page").top(), dashboards);
}

#[gpui::test]
fn tooltip_has_the_name_the_value_the_limit_and_the_age(cx: &mut TestAppContext) {
    let mut water = tile(Kind::Value, WATER, (0, 0), (3, 1));
    (water.decimals, water.warning) = (1, over(35.));
    let mut desk = open(cx, &live(), one(vec![water]));
    let center = desk.at("tile-0-0").center();
    // The test uses the real clock: the age can pass a second between two steps.
    let texts: Vec<String> = (1..=3)
        .map(|seconds| {
            format!("tip:Water temperature\n31.4 °C\nWarning limit: above 35.0 °C\n{seconds} s ago")
        })
        .collect();
    desk.app(|app| {
        app.state.sensors.as_mut().expect("values").time_us = now_us() - 1_100_000;
    });
    assert!(
        texts.iter().all(|text| desk.find(text).is_none()),
        "no hover"
    );
    desk.visual
        .simulate_mouse_move(center, None, gpui::Modifiers::none());
    desk.visual
        .executor()
        .advance_clock(Duration::from_millis(800));
    desk.draw();
    assert!(
        texts.iter().any(|text| desk.find(text).is_some()),
        "the tooltip has another text than {:?}",
        desk.tiles()[0].tooltip
    );
    assert_eq!(desk.page(), Page::Dashboards);
}

#[gpui::test]
fn tooltip_shows_the_decimals_that_the_tile_dropped(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(wide(FAN)));
    for tile in desk.tiles() {
        assert!(
            tile.tooltip.iter().any(|line| line == "2\u{a0}840.000 rpm"),
            "{:?}",
            tile.tooltip
        );
    }
}

#[gpui::test]
fn drag_outside_edit_mode_moves_no_tile(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(values(&[(0, 0)])));
    let from = desk.at("tile-0-0");
    desk.drag("tile-0-0", 200., 0.);
    desk.release(from, 200., 0.);
    assert_eq!(desk.places(), [(0, 0)]);
    assert_eq!(desk.at("tile-0-0"), from);
    assert_eq!(desk.page(), Page::Dashboards);
}

/// The daemon raises an Alarm.
fn raise(desk: &mut Desk) {
    let leak = alarm("a1", "leakshield.leak-alarm", LEAKSHIELD, Response::None, 0);
    desk.events
        .send(DaemonEvent::AlarmRaised(leak))
        .expect("the app");
    desk.draw();
}

#[gpui::test]
fn alarm_opens_the_overview_from_a_dashboard(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(values(&[(0, 0)])));
    raise(&mut desk);
    assert_eq!(desk.page(), Page::Overview);
    assert_eq!(desk.find("tile-0-0"), None);
}

#[gpui::test]
fn poweroff_banner_shows_above_the_tab_strip(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(values(&[(0, 0)])));
    let mut leak = alarm(
        "a1",
        "leakshield.leak-alarm",
        LEAKSHIELD,
        Response::Poweroff,
        30,
    );
    leak.raised_us = now_us();
    leak.poweroff_at_us = leak.raised_us + 30_000_000;
    desk.app(|app| {
        app.state.snapshot.alarms = vec![leak];
        app.now_us = now_us();
    });
    let (banner, strip) = (desk.at("banner-cancel"), desk.at("tab-strip"));
    assert!(banner.bottom() <= strip.top(), "{banner:?} {strip:?}");
}

// Edit mode: the toolbar and the drags.

/// Edit mode on a Dashboard with these Tiles. The first one is selected.
fn edit(cx: &mut TestAppContext, tiles: Vec<Tile>) -> Desk {
    let mut desk = open(cx, &live(), one(tiles));
    desk.click("dashboard-edit");
    assert!(desk.ui().edit);
    desk
}

/// Drag an element by this distance and let it go.
fn drag(desk: &mut Desk, name: &str, dx: f32, dy: f32) {
    let from = desk.at(name);
    desk.drag(name, dx, dy);
    desk.release(from, dx, dy);
}

/// The size of the first Tile.
fn size(desk: &mut Desk) -> (usize, usize) {
    let tile = &desk.boards()[0].tiles[0];
    (tile.col_span, tile.row_span)
}

#[gpui::test]
fn seven_rows_show_in_edit_mode_at_1100x700(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    assert_eq!(f32::from(desk.at("edit-toolbar").size.width), CONTENT);
    assert_eq!(rows_in_view(&mut desk), 7);
}

#[gpui::test]
fn cells_show_8_rows_below_the_last_tile(cx: &mut TestAppContext) {
    let mut desk = edit(cx, vec![tile(Kind::Gauge, WATER, (0, 0), (3, 3))]);
    // 11 rows of 60 px and their gaps: the rows 0 to 10.
    let height = |desk: &mut Desk| f32::from(desk.at("dashboard-grid").size.height);
    assert_eq!(height(&mut desk), 11. * 72. - 12.);
    let mut desk = edit(cx, vec![]);
    assert_eq!(height(&mut desk), 8. * 72. - 12.);
}

#[gpui::test]
fn drag_of_150_px_moves_the_tile_2_columns(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    drag(&mut desk, "tile-0-0", 150., 0.);
    assert_eq!(desk.places(), [(2, 0)]);
    drag(&mut desk, "tile-2-0", 0., 80.);
    assert_eq!(desk.places(), [(2, 1)]);
    assert_eq!(desk.selected(), Some(0));
}

#[gpui::test]
fn drop_on_a_tile_puts_the_tile_back(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0), (6, 0)]));
    let from = desk.at("tile-0-0");
    drag(&mut desk, "tile-0-0", 300., 0.);
    assert_eq!(desk.places(), [(0, 0), (6, 0)]);
    assert_eq!(desk.at("tile-0-0"), from);
    assert!(!desk.ui().can_undo(), "no change");
    // A place outside the grid is not possible either.
    drag(&mut desk, "tile-0-0", -200., 0.);
    assert_eq!(desk.at("tile-0-0"), from);
}

#[gpui::test]
fn escape_in_a_drag_puts_the_tile_back(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    let from = desk.at("tile-0-0");
    desk.drag("tile-0-0", 150., 0.);
    assert_ne!(desk.at("tile-0-0"), from);
    desk.keys("escape");
    assert_eq!(desk.at("tile-0-0"), from);
    desk.release(from, 150., 0.);
    assert_eq!(desk.places(), [(0, 0)]);
    assert!(desk.ui().edit);
}

#[gpui::test]
fn target_outline_is_dashed_over_a_tile(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0), (6, 0)]));
    let from = desk.at("tile-0-0");
    desk.drag("tile-0-0", 300., 0.);
    assert!(desk.find("drag-target-dashed").is_some());
    assert_eq!(desk.find("drag-target"), None);
    desk.release(from, 300., 0.);
    assert_eq!(desk.find("drag-target-dashed"), None);
    desk.drag("tile-0-0", 0., 80.);
    let target = desk.at("drag-target");
    assert_eq!(target.origin.x, from.origin.x);
    assert!((f32::from(target.origin.y - from.origin.y) - 72.).abs() < 0.1);
}

#[gpui::test]
fn handle_drag_of_140_px_adds_2_columns(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    drag(&mut desk, "tile-handle", 140., 0.);
    assert_eq!(size(&mut desk), (5, 1));
    assert_eq!(desk.places(), [(0, 0)]);
}

#[gpui::test]
fn handle_drag_stops_at_the_neighbor(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0), (4, 0)]));
    drag(&mut desk, "tile-handle", 300., 0.);
    assert_eq!(size(&mut desk), (4, 1));
}

#[gpui::test]
fn handle_drag_of_900_px_gives_8_rows(cx: &mut TestAppContext) {
    let mut desk = edit(cx, vec![chart((0, 0))]);
    drag(&mut desk, "tile-handle", 0., 900.);
    assert_eq!(size(&mut desk), (6, 8));
}

#[gpui::test]
fn handle_works_while_the_daemon_is_offline(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    desk.go_offline();
    drag(&mut desk, "tile-handle", 140., 0.);
    assert_eq!(size(&mut desk), (5, 1));
    drag(&mut desk, "tile-0-0", 0., 80.);
    assert_eq!(desk.places(), [(0, 1)]);
}

#[test]
fn add_tile_is_aggiungi_riquadro_and_kachel_hinzufuegen() {
    use nicecooling::i18n::{DE, IT};
    assert_eq!(IT.tr("dashboards.add_tile"), "Aggiungi riquadro");
    assert_eq!(DE.tr("dashboards.add_tile"), "Kachel hinzufügen");
}

#[gpui::test]
fn alarm_in_edit_mode_keeps_the_moved_tile(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    drag(&mut desk, "tile-0-0", 150., 0.);
    raise(&mut desk);
    assert_eq!(desk.page(), Page::Overview);
    assert_eq!(desk.places(), [(2, 0)]);
    assert!(!desk.ui().edit);
}

// The keys of Edit mode.

#[gpui::test]
fn alt_right_moves_the_tile_one_cell(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(4, 3)]));
    desk.keys("alt-right");
    assert_eq!(desk.places(), [(5, 3)]);
}

#[gpui::test]
fn alt_right_goes_over_a_neighbor(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0), (3, 0)]));
    desk.keys("alt-right");
    assert_eq!(desk.places(), [(3, 0), (6, 0)]);
    assert_eq!(desk.selected(), Some(1), "the moved Tile stays selected");
}

#[gpui::test]
fn alt_right_with_no_free_place_changes_nothing(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0), (3, 0), (6, 0), (9, 0)]));
    desk.keys("alt-right");
    assert_eq!(desk.places(), [(0, 0), (3, 0), (6, 0), (9, 0)]);
    assert!(!desk.ui().can_undo());
}

#[gpui::test]
fn alt_down_goes_below_a_wide_tile(cx: &mut TestAppContext) {
    let mut tiles = values(&[(0, 0)]);
    tiles.push(tile(Kind::Value, WATER, (0, 1), (12, 1)));
    let mut desk = edit(cx, tiles);
    desk.keys("alt-down");
    assert_eq!(desk.places(), [(0, 1), (0, 2)]);
}

#[gpui::test]
fn moved_tile_scrolls_into_view(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    for _ in 0..12 {
        desk.keys("alt-down");
    }
    assert_eq!(desk.places(), [(0, 12)]);
    assert!(desk.is_inside("tile-0-12", "screen-scroll", 0.5));
}

#[gpui::test]
fn shift_down_adds_one_row(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    desk.keys("shift-down");
    assert_eq!(size(&mut desk), (3, 2));
    desk.keys("shift-right shift-up");
    assert_eq!(size(&mut desk), (4, 1));
}

#[gpui::test]
fn shift_left_stops_at_the_minimum_size(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    desk.keys("shift-left shift-left shift-left shift-up");
    assert_eq!(size(&mut desk), (2, 1));
}

#[gpui::test]
fn delete_removes_the_selected_tile(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0), (3, 0)]));
    desk.keys("delete");
    assert_eq!(desk.places(), [(3, 0)]);
}

#[gpui::test]
fn ctrl_z_and_ctrl_shift_z_undo_and_redo(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    desk.keys("alt-right ctrl-z");
    assert_eq!(desk.places(), [(0, 0)]);
    desk.keys("ctrl-shift-z");
    assert_eq!(desk.places(), [(1, 0)]);
    desk.click("dashboard-undo");
    assert_eq!(desk.places(), [(0, 0)]);
    desk.click("dashboard-redo");
    assert_eq!(desk.places(), [(1, 0)]);
}

#[gpui::test]
fn escape_ends_edit_mode_with_no_dialog_open(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    desk.click("dashboard-menu");
    assert_eq!(desk.ui().menu, Some(Menu::Dashboard));
    desk.keys("escape");
    assert_eq!((desk.ui().menu, desk.ui().edit), (None, true));
    desk.keys("escape");
    assert!(!desk.ui().edit);
    assert_eq!(desk.find("edit-toolbar"), None);
}

// The Tile settings in the window.

#[gpui::test]
fn insert_opens_add_tile(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    desk.keys("insert");
    assert_eq!(desk.ui().menu, Some(Menu::AddTile));
    // The menu has the focus: Down goes to "Gauge" and Enter picks it.
    desk.keys("down");
    desk.press("enter");
    let draft = desk.ui().settings.expect("the Tile settings");
    assert_eq!((draft.tile.kind, draft.index), (Kind::Gauge, None));
}

#[gpui::test]
fn escape_closes_the_dialog_and_keeps_edit_mode(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    desk.keys("enter");
    assert!(desk.find("tile-settings").is_some());
    desk.keys("escape");
    assert_eq!(desk.find("tile-settings"), None);
    assert!(desk.ui().edit);
    // The grid has the focus again.
    desk.keys("alt-right");
    assert_eq!(desk.places(), [(1, 0)]);
}

#[gpui::test]
fn alarm_closes_the_tile_settings_and_keeps_the_stored_tile(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    let before = desk.boards();
    desk.keys("enter");
    desk.view(|view, _| {
        let draft = view.dashboards_ui().settings.as_mut();
        draft.expect("the Tile settings").set_decimals(3);
    });
    raise(&mut desk);
    assert_eq!((desk.page(), desk.ui().settings), (Page::Overview, None));
    assert_eq!(desk.boards(), before);
}

/// Press Tab until the element has the focus ring.
fn tab_to(desk: &mut Desk, name: &str) {
    for _ in 0..80 {
        desk.keys("tab");
        if desk.find("nc-focus-ring").is_some() && desk.is_inside(name, "nc-focus-ring", 0.) {
            return;
        }
    }
    panic!("Tab does not reach {name}");
}

/// The presses of Tab that take the focus from the start of the window to the grid.
fn tabs_to_the_grid(desk: &mut Desk) -> usize {
    for count in 1..60 {
        desk.keys("tab");
        let grid = desk.at("dashboard-grid").size.width;
        if let Some(ring) = desk.find("nc-focus-ring")
            && ring.size.width > grid
        {
            return count;
        }
    }
    panic!("Tab does not reach the grid");
}

#[gpui::test]
fn every_command_works_with_the_keyboard_only(cx: &mut TestAppContext) {
    let boards = || one(values(&[(0, 0), (3, 0)]));
    let count = tabs_to_the_grid(&mut open(cx, &live(), boards()));
    let mut desk = open(cx, &live(), boards());
    // "Edit" is the last stop before the grid.
    for _ in 1..count {
        desk.keys("tab");
    }
    desk.press("enter");
    assert!(desk.ui().edit, "Enter on Edit");
    // Add a value Tile on the first sensor of the picker.
    desk.keys("insert");
    desk.press("enter");
    assert!(desk.ui().settings.is_some());
    tab_to(&mut desk, "tile-sensor");
    desk.keys("down");
    assert!(desk.find("picker-tile-sensor").is_some());
    desk.keys("enter");
    let draft = desk.ui().settings.expect("the Tile settings");
    assert!(
        !draft.tile.sensor.is_empty(),
        "Enter picks the first sensor"
    );
    // The select has the focus again. Shift+Tab goes to "Kind", then round to "Save".
    desk.keys("shift-tab shift-tab");
    desk.press("enter");
    assert_eq!(desk.ui().settings, None);
    assert_eq!(desk.places(), [(0, 0), (3, 0), (6, 0)]);
    assert_eq!(desk.selected(), Some(2));
    // Move, resize, undo and redo.
    desk.keys("alt-down shift-right ctrl-z ctrl-z ctrl-shift-z");
    assert_eq!(desk.places(), [(0, 0), (3, 0), (6, 1)]);
    // Open the settings of the stored Tile and change its decimals.
    let before = desk.boards()[0].tiles[2].decimals;
    desk.keys("enter");
    let draft = desk.ui().settings.expect("the Tile settings");
    assert_eq!(draft.index, Some(2));
    tab_to(&mut desk, "select-tile-decimals");
    desk.keys("down down enter");
    // Back over "Title", "Sensor" and "Kind", then round to "Save".
    desk.keys("shift-tab shift-tab shift-tab shift-tab");
    desk.press("enter");
    assert_eq!(desk.ui().settings, None);
    assert_eq!(desk.boards()[0].tiles[2].decimals, before + 1);
    // Remove, and end the mode.
    desk.keys("delete");
    assert_eq!(desk.places(), [(0, 0), (3, 0)]);
    desk.keys("escape");
    assert!(!desk.ui().edit);
}

// The focus after its element is gone: a key must still work.

/// `count` Dashboards with one value Tile each.
fn many(count: usize) -> Vec<Dashboard> {
    (0..count)
        .map(|n| board(&format!("Dashboard {n:02}"), values(&[(0, 0)])))
        .collect()
}

/// The grid gets the keys: an arrow selects the first Tile.
fn grid_has_the_keys(desk: &mut Desk, after: &str) {
    desk.view(|view, _| view.dashboards_ui().selected = None);
    desk.keys("right");
    assert_eq!(desk.selected(), Some(0), "after {after}");
}

#[gpui::test]
fn keys_work_after_a_pick_in_more(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), many(15));
    desk.click("tab-more");
    desk.press("enter");
    assert!(desk.app(|app| app.dashboards.selected()) > 0);
    assert_eq!(desk.ui().menu, None);
    grid_has_the_keys(&mut desk, "a pick in More");
}

#[gpui::test]
fn keys_work_after_a_second_click_on_a_menu_button(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), many(15));
    for name in ["tab-more", "dashboard-new", "tile-add", "dashboard-menu"] {
        if name == "tile-add" {
            desk.click("dashboard-edit");
        }
        desk.click(name);
        assert!(desk.ui().menu.is_some(), "{name}");
        desk.click(name);
        assert_eq!(desk.ui().menu, None, "{name}");
        grid_has_the_keys(&mut desk, name);
    }
}

#[gpui::test]
fn keys_work_after_a_press_outside_a_menu(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), many(3));
    desk.click("dashboard-new");
    assert!(desk.ui().menu.is_some());
    let view = desk.at("screen-scroll");
    let place = gpui::point(view.center().x, view.bottom() - gpui::px(20.));
    desk.visual.simulate_click(place, gpui::Modifiers::none());
    desk.draw();
    assert_eq!(desk.ui().menu, None);
    grid_has_the_keys(&mut desk, "a press outside");
}

#[gpui::test]
fn keys_work_after_escape_in_a_rename_with_text(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    desk.click("dashboard-menu");
    desk.click("menu-rename");
    desk.visual.simulate_input("GPU");
    desk.draw();
    desk.keys("escape");
    assert_eq!((desk.ui().rename, desk.ui().edit), (None, true));
    assert_eq!(desk.boards()[0].name, "Main loop");
    desk.keys("alt-right");
    assert_eq!(desk.places(), [(1, 0)]);
}

#[gpui::test]
fn keys_work_after_enter_on_a_tile(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(values(&[(0, 0)])));
    desk.focus_grid();
    desk.keys("right enter");
    assert_eq!(desk.page(), Page::History);
    desk.keys("alt-3");
    assert_eq!(desk.page(), Page::Loops);
    desk.keys("alt-2");
    assert_eq!(desk.page(), Page::Dashboards);
    desk.focus_grid();
    grid_has_the_keys(&mut desk, "the way back");
}

#[gpui::test]
fn keys_work_after_a_page_change_from_the_grid(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(values(&[(0, 0)])));
    desk.focus_grid();
    desk.keys("alt-3");
    assert_eq!(desk.page(), Page::Loops);
    desk.keys("alt-4");
    assert_eq!(desk.page(), Page::Channels);
}

// A drag and what happens during it.

#[gpui::test]
fn key_during_a_drag_changes_nothing(cx: &mut TestAppContext) {
    let tiles = values(&[(0, 0), (3, 0), (6, 0)]);
    let mut desk = edit(cx, tiles);
    desk.keys("alt-down");
    let before = desk.boards();
    let from = desk.at("tile-3-0");
    desk.drag("tile-3-0", 0., 144.);
    let selected = desk.selected();
    desk.keys("delete alt-right shift-down ctrl-z ctrl-shift-z right insert enter");
    assert_eq!(desk.boards(), before);
    assert_eq!(desk.selected(), selected);
    assert_eq!((desk.ui().menu, desk.ui().settings), (None, None));
    // The release moves the Tile that the user holds.
    desk.release(from, 0., 144.);
    assert_eq!(desk.places(), [(6, 0), (0, 1), (3, 2)]);
    desk.keys("delete");
    assert_eq!(desk.places(), [(6, 0), (0, 1)]);
}

#[gpui::test]
fn direction_select_has_room_for_its_words(cx: &mut TestAppContext) {
    for (language, words) in [
        (Language::English, "above"),
        (Language::Italian, "sopra"),
        (Language::German, "unter"),
        (Language::French, "en dessous de"),
    ] {
        let mut store = DashboardStore::default();
        assert_eq!(store.set(one(values(&[(0, 0)]))), Ok(true));
        let mut desk = open_store(cx, &live(), store, language);
        desk.click("dashboard-edit");
        desk.keys("enter");
        // A character is 8.4 px wide in the text system of the tests.
        let text = words.chars().count() as f32 * 8.4;
        for name in ["warning", "alarm"] {
            let select = desk.at(&format!("select-tile-{name}-direction"));
            let width = f32::from(select.size.width);
            assert!(width >= text + 42., "{language:?}: {width}");
            let value = format!("tile-{name}-value");
            assert!(desk.is_inside(&value, "tile-settings", 0.), "{language:?}");
            assert!(f32::from(desk.at(&value).size.width) >= 90., "{language:?}");
        }
    }
}

#[gpui::test]
fn grid_text_is_the_text_of_the_selected_tile(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(values(&[(0, 0), (3, 0)])));
    let text =
        |desk: &mut Desk| desk.view(|view, cx| view.grid_text(&view.dashboard_tiles(cx), cx));
    assert_eq!(text(&mut desk), "Main loop");
    desk.focus_grid();
    desk.keys("right");
    assert_eq!(text(&mut desk), "Water temperature 31 °C.");
}

#[gpui::test]
fn release_outside_the_window_puts_the_tile_back(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(3, 0)]));
    let from = desk.at("tile-3-0");
    // The window gets the release, with a place left of it.
    desk.drag("tile-3-0", 0., 72.);
    desk.release(from, -2000., 0.);
    assert_eq!((desk.places(), desk.at("tile-3-0")), (vec![(3, 0)], from));
    // The window gets no release: the pointer comes back with no button down.
    desk.drag("tile-3-0", 0., 72.);
    assert!(desk.find("drag-target").is_some());
    let place = from.center() + gpui::point(gpui::px(0.), gpui::px(144.));
    desk.visual
        .simulate_mouse_move(place, None, gpui::Modifiers::none());
    desk.draw();
    assert_eq!(desk.find("drag-target"), None);
    assert_eq!((desk.places(), desk.at("tile-3-0")), (vec![(3, 0)], from));
    assert!(!desk.ui().can_undo());
}

#[gpui::test]
fn window_resize_during_a_drag_moves_the_tile_to_its_outline(cx: &mut TestAppContext) {
    for handle in [false, true] {
        let mut desk = edit(cx, values(&[(0, 0)]));
        let name = if handle { "tile-handle" } else { "tile-0-0" };
        let from = desk.at(name);
        desk.drag(name, 300., 72.);
        desk.resize(1920., 1080.);
        let target = desk.at("drag-target");
        desk.release(from, 300., 72.);
        assert_eq!(desk.find("drag-target"), None);
        let tile = desk.boards()[0].tiles[0].clone();
        let bounds = desk.at(&format!("tile-{}-{}", tile.col, tile.row));
        assert_eq!(bounds, target, "handle: {handle}");
        // 300 px are 2 columns of the wide window, and 4 of the narrow one.
        let expected = if handle { (0, 0, 5, 2) } else { (2, 1, 3, 1) };
        assert_eq!((tile.col, tile.row, tile.col_span, tile.row_span), expected);
    }
}

#[gpui::test]
fn sensor_that_disappears_keeps_its_open_settings(cx: &mut TestAppContext) {
    let mut desk = edit(cx, values(&[(0, 0)]));
    desk.keys("enter");
    desk.app(|app| {
        app.state.snapshot.sensors.remove(WATER);
    });
    let draft = desk.ui().settings.expect("the Tile settings");
    assert_eq!(draft.tile.sensor, WATER);
    assert!(desk.is_inside("tile-sensor", "tile-settings", 0.));
    desk.choose("tile-decimals", 2);
    desk.click("tile-save");
    let stored = desk.boards()[0].tiles[0].clone();
    assert_eq!((stored.sensor.as_str(), stored.decimals), (WATER, 2));
    assert!(desk.tiles()[0].not_found.is_some());
}

// The focus ring outside Edit mode: only the keyboard shows it.

fn has_ring(desk: &mut Desk) -> bool {
    desk.find("nc-focus-ring").is_some()
}

#[gpui::test]
fn mouse_actions_leave_no_ring_on_the_grid(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(values(&[(0, 0), (0, 4)])));
    desk.click("dashboard-edit");
    assert!(desk.is_inside("nc-focus-ring", "tile-0-0", 4.5), "selected");
    desk.click("dashboard-done");
    assert!(!has_ring(&mut desk), "after Done");
    // A menu that closes gives the focus to the grid.
    desk.click("dashboard-new");
    desk.click("dashboard-new");
    assert!(!has_ring(&mut desk), "after a menu");
    // A press on the free part of the grid gives it the focus.
    let place = desk.at("dashboard-grid").center();
    desk.visual.simulate_click(place, gpui::Modifiers::none());
    desk.draw();
    assert_eq!(desk.page(), Page::Dashboards);
    assert!(!has_ring(&mut desk), "after a press");
    // The keys work all the same, and the first arrow shows the ring of its Tile.
    desk.keys("right");
    assert!(desk.is_inside("nc-focus-ring", "tile-0-0", 4.5));
}

#[gpui::test]
fn keyboard_shows_the_ring_of_the_grid(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(values(&[(0, 0), (3, 0)])));
    desk.focus_grid();
    assert!(desk.is_inside("dashboard-grid", "nc-focus-ring", 0.));
    // A mouse action takes it away, also when the focus was on the grid before it.
    desk.click("dashboard-edit");
    desk.click("dashboard-done");
    assert!(!has_ring(&mut desk));
    // Escape is a key: the focus that it gives back shows.
    desk.click("dashboard-edit");
    desk.keys("escape");
    assert!(desk.is_inside("dashboard-grid", "nc-focus-ring", 0.));
}

#[gpui::test]
fn ring_of_a_selected_tile_follows_the_focus_outside_edit_mode(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), one(values(&[(0, 0), (0, 4)])));
    desk.focus_grid();
    desk.keys("right");
    assert!(desk.is_inside("nc-focus-ring", "tile-0-0", 4.5));
    // The focus leaves the grid: the ring is on another control.
    desk.keys("shift-tab");
    assert!(!has_ring(&mut desk) || !desk.is_inside("nc-focus-ring", "tile-0-0", 4.5));
    // The mouse gives the focus back: no ring, and the selection stays.
    let place = desk.at("dashboard-grid").center();
    desk.visual.simulate_click(place, gpui::Modifiers::none());
    desk.draw();
    assert!(!has_ring(&mut desk));
    assert_eq!(desk.selected(), Some(0));
    desk.keys("down");
    assert!(desk.is_inside("nc-focus-ring", "tile-0-4", 4.5));
}

#[test]
fn tile_file_of_the_tests_is_valid() {
    let boards = one(every_kind());
    assert_eq!(from_toml(&to_toml(&boards).expect("text")), Ok(boards));
}
