//! The commands of Edit mode, the Tile settings and the commands on a Dashboard.

mod support;

use gpui::TestAppContext;
use nicecooling::dashboards::grid::{check, first_free};
use nicecooling::dashboards::store::DashboardStore;
use nicecooling::dashboards::{
    Dashboard, Direction, Kind, MAX_DASHBOARDS, TextKind, Tile, TileLimit, from_toml,
};
use nicecooling::i18n::{EN, IT};
use nicecooling::model::AppState;
use nicecooling::screens::dashboards::{
    DashboardsUi, Menu, SPANS, SaveOff, TileDraft, add_reason, add_tile_reason, delete_question,
    kind_name, kind_reason, span_text,
};
use nicecooling::shell::Page;
use support::dashboards::{Desk, FAN, WATER, board, empty_boards, live, open, text, tile, values};
use support::fixtures::LEAKSHIELD;
use support::graphs::Dir;

fn store(dashboards: Vec<Dashboard>) -> DashboardStore {
    let mut store = DashboardStore::default();
    assert_eq!(store.set(dashboards), Ok(true));
    store
}

/// Edit mode on a store with one Dashboard.
fn edit(tiles: Vec<Tile>) -> (DashboardsUi, DashboardStore) {
    let store = store(vec![board("Main loop", tiles)]);
    let mut ui = DashboardsUi::default();
    ui.start_edit(&store);
    (ui, store)
}

fn places(store: &DashboardStore) -> Vec<(usize, usize)> {
    let tiles = &store.shown().expect("a Dashboard").tiles;
    tiles.iter().map(|tile| (tile.col, tile.row)).collect()
}

fn names(store: &DashboardStore) -> Vec<&str> {
    let boards = store.dashboards().iter();
    boards.map(|board| board.name.as_str()).collect()
}

fn boards(names: &[&str]) -> Vec<Dashboard> {
    names.iter().map(|name| board(name, vec![])).collect()
}

#[test]
fn edit_turns_on_and_selects_the_first_tile() {
    let (ui, _) = edit(values(&[(0, 0), (3, 0)]));
    assert_eq!((ui.edit, ui.selected), (true, Some(0)));
    let (ui, _) = edit(vec![]);
    assert_eq!((ui.edit, ui.selected), (true, None));
}

#[test]
fn each_command_marks_the_store_and_the_tick_writes_it() {
    let dir = Dir::new("edit-writes");
    let path = dir.path().join("dashboards.toml");
    let mut store = DashboardStore::at(path.clone());
    let mut ui = DashboardsUi::default();
    let mut count = 0;
    let mut wrote = |store: &mut DashboardStore| {
        count += 1;
        assert!(store.write_if_marked(), "command {count} marks no change");
        let text = std::fs::read_to_string(&path).expect("file");
        assert_eq!(from_toml(&text).as_deref(), Ok(store.dashboards()));
    };
    assert!(ui.new_empty(&mut store));
    wrote(&mut store);
    assert!(ui.add_tile(&mut store, values(&[(0, 0)]).remove(0)));
    wrote(&mut store);
    assert!(ui.move_tile(&mut store, 0, (4, 2)));
    wrote(&mut store);
    assert!(ui.resize_tile(&mut store, 0, 5, 2));
    wrote(&mut store);
    ui.open_settings(&store, 0);
    ui.settings.as_mut().expect("draft").set_decimals(3);
    assert!(ui.save_settings(&mut store));
    wrote(&mut store);
    assert!(ui.rename_dashboard(&mut store, "GPU"));
    wrote(&mut store);
    ui.undo(&mut store);
    wrote(&mut store);
    ui.redo(&mut store);
    wrote(&mut store);
    assert!(ui.remove_tile(&mut store, 0));
    wrote(&mut store);
    assert!(ui.delete_dashboard(&mut store));
    wrote(&mut store);
}

/// A list that the store refuses stops the test: the commands stop there in a debug build.
#[cfg(debug_assertions)]
#[test]
fn every_command_keeps_the_file_valid() {
    let mut store = store(vec![board("Main loop", values(&[(0, 0), (3, 0), (0, 1)]))]);
    let snapshot = live().snapshot;
    let mut ui = DashboardsUi::default();
    ui.start_edit(&store);
    // A sequence of commands that also asks for places and sizes that the grid refuses.
    for step in 0..400_usize {
        let index = step * 7 % 5;
        match step % 11 {
            0 | 1 => {
                let kind = Kind::ALL[step % 5];
                ui.open_new(kind);
                let draft = ui.settings.as_mut().expect("draft");
                draft.pick_sensor(WATER, "degC");
                draft.tile.text = "x".into();
                ui.save_settings(&mut store);
                ui.close_dialog();
            }
            2 | 3 => drop(ui.move_tile(&mut store, index, (step * 5 % 14, step * 3 % 70))),
            4 | 5 => drop(ui.resize_tile(&mut store, index, step % 15, step % 10)),
            6 => {
                ui.open_settings(&store, index);
                if let Some(draft) = ui.settings.as_mut() {
                    draft.tile.kind = Kind::ALL[step % 4];
                    draft.pick_sensor(FAN, "rpm");
                }
                ui.save_settings(&mut store);
                ui.close_dialog();
            }
            7 => drop(ui.remove_tile(&mut store, index)),
            8 => drop(ui.rename_dashboard(&mut store, &"name ".repeat(step % 20))),
            9 => drop(ui.move_tab(&mut store, step % 2 == 0)),
            _ if step % 3 == 0 => drop(ui.delete_dashboard(&mut store)),
            _ if step % 3 == 1 => drop(ui.new_empty(&mut store)),
            _ => drop(ui.new_from_loop(&mut store, &snapshot.loops[0], &snapshot)),
        }
        assert_eq!(check(store.dashboards()), Ok(()), "step {step}");
        if step % 13 == 0 {
            ui.undo(&mut store);
            assert_eq!(check(store.dashboards()), Ok(()), "undo at {step}");
        }
    }
    // More Dashboards than the limit.
    for _ in 0..20 {
        ui.new_empty(&mut store);
    }
    assert_eq!(store.dashboards().len(), MAX_DASHBOARDS);
}

#[test]
fn commands_stop_at_the_count_limits() {
    let places: Vec<_> = (0..48).map(|n| (n % 4 * 3, n / 4)).collect();
    for (tiles, kind) in [
        (values(&places), Kind::Value),
        (twelve_charts(), Kind::Chart),
    ] {
        let (mut ui, mut store) = edit(tiles.clone());
        ui.open_new(kind);
        let draft = ui.settings.as_mut().expect("draft");
        draft.pick_sensor(WATER, "degC");
        assert!(!ui.save_settings(&mut store), "{kind:?}");
        assert!(ui.settings.is_some(), "the input stays");
        assert_eq!(store.dashboards()[0].tiles, tiles);
    }
    // The value Tile next to 12 charts cannot become a chart.
    let (mut ui, mut store) = edit(twelve_charts());
    ui.open_settings(&store, 12);
    ui.settings.as_mut().expect("draft").tile.kind = Kind::Chart;
    assert!(!ui.save_settings(&mut store));
}

#[test]
fn undo_brings_a_removed_tile_back() {
    let mut gauge = tile(Kind::Gauge, WATER, (0, 0), (3, 3));
    (gauge.min, gauge.max, gauge.decimals) = (10., 60., 2);
    let (mut ui, mut store) = edit(vec![gauge.clone()]);
    assert!(ui.remove_tile(&mut store, 0));
    assert!(places(&store).is_empty());
    ui.undo(&mut store);
    assert_eq!(store.dashboards()[0].tiles, [gauge]);
}

#[test]
fn redo_removes_it_again() {
    let (mut ui, mut store) = edit(values(&[(0, 0)]));
    ui.remove_tile(&mut store, 0);
    ui.undo(&mut store);
    assert!(ui.can_redo());
    ui.redo(&mut store);
    assert!(places(&store).is_empty());
    assert!(!ui.can_redo());
    // A new change after an undo drops the redo.
    ui.undo(&mut store);
    ui.move_tile(&mut store, 0, (5, 5));
    assert!(!ui.can_redo());
}

#[test]
fn undo_and_redo_show_the_dashboard_that_they_change() {
    let mut store = store(vec![
        board("Main loop", values(&[(0, 0)])),
        board("GPU", values(&[(3, 0)])),
        board("Fans", vec![]),
    ]);
    let mut ui = DashboardsUi::default();
    ui.start_edit(&store);
    ui.move_tile(&mut store, 0, (6, 0));
    // The user looks at another Dashboard before each command.
    for _ in 0..3 {
        ui.select_tab(&mut store, 1);
        ui.undo(&mut store);
        assert_eq!(store.selected(), 0, "undo");
        assert_eq!(places(&store), [(0, 0)]);
        ui.select_tab(&mut store, 2);
        ui.redo(&mut store);
        assert_eq!(store.selected(), 0, "redo");
        assert_eq!(places(&store), [(6, 0)]);
    }
}

#[test]
fn redo_of_a_tab_move_and_of_a_delete_selects_as_the_command_did() {
    let mut store = store(boards(&["Main loop", "GPU", "Fans"]));
    let mut ui = DashboardsUi::default();
    ui.start_edit(&store);
    ui.move_tab(&mut store, true);
    ui.undo(&mut store);
    ui.select_tab(&mut store, 2);
    ui.redo(&mut store);
    assert_eq!(names(&store), ["GPU", "Main loop", "Fans"]);
    assert_eq!(store.selected(), 1, "the moved Dashboard");
    ui.delete_dashboard(&mut store);
    ui.undo(&mut store);
    ui.select_tab(&mut store, 0);
    ui.redo(&mut store);
    assert_eq!((names(&store), store.selected()), (vec!["GPU", "Fans"], 1));
}

#[test]
fn undo_list_holds_50_changes() {
    let (mut ui, mut store) = edit(values(&[(0, 0)]));
    for row in 1..=51 {
        assert!(ui.move_tile(&mut store, 0, (0, row)));
    }
    for _ in 0..51 {
        ui.undo(&mut store);
    }
    assert_eq!(places(&store), [(0, 1)], "the first change stays");
    assert!(!ui.can_undo());
}

#[test]
fn undo_of_a_deleted_dashboard_selects_it() {
    let mut store = store(boards(&["Main loop", "GPU", "Fans"]));
    let mut ui = DashboardsUi::default();
    ui.start_edit(&store);
    ui.select_tab(&mut store, 1);
    assert!(ui.delete_dashboard(&mut store));
    ui.select_tab(&mut store, 0);
    ui.undo(&mut store);
    assert_eq!(names(&store), ["Main loop", "GPU", "Fans"]);
    assert_eq!(store.selected(), 1);
}

#[test]
fn undo_takes_a_rename_back() {
    let (mut ui, mut store) = edit(vec![]);
    assert!(ui.rename_dashboard(&mut store, "GPU"));
    ui.undo(&mut store);
    assert_eq!(names(&store), ["Main loop"]);
}

#[test]
fn undo_takes_a_tab_move_back() {
    let mut store = store(boards(&["Main loop", "GPU"]));
    let mut ui = DashboardsUi::default();
    ui.start_edit(&store);
    assert!(ui.move_tab(&mut store, true));
    ui.undo(&mut store);
    assert_eq!(names(&store), ["Main loop", "GPU"]);
    assert_eq!(store.selected(), 0);
}

#[test]
fn new_dashboard_clears_the_undo_list() {
    let (mut ui, mut store) = edit(values(&[(0, 0)]));
    ui.move_tile(&mut store, 0, (3, 0));
    assert!(ui.can_undo());
    assert!(ui.new_empty(&mut store));
    assert!(!ui.can_undo() && !ui.can_redo());
}

#[test]
fn done_clears_the_undo_list() {
    let (mut ui, mut store) = edit(values(&[(0, 0)]));
    ui.move_tile(&mut store, 0, (3, 0));
    ui.end_edit();
    assert!(!ui.edit);
    ui.start_edit(&store);
    assert!(!ui.can_undo());
    assert_eq!(places(&store), [(3, 0)]);
}

/// The window in Edit mode on one Dashboard.
fn window(cx: &mut TestAppContext, tiles: Vec<Tile>) -> Desk {
    let mut desk = open(cx, &live(), vec![board("Main loop", tiles)]);
    desk.click("dashboard-edit");
    desk
}

#[gpui::test]
fn leaving_the_screen_ends_edit_mode(cx: &mut TestAppContext) {
    let mut desk = window(cx, values(&[(0, 0)]));
    desk.keys("alt-right");
    assert!(desk.ui().can_undo());
    desk.app(|app| app.page = Page::Overview);
    assert!(!desk.ui().edit && !desk.ui().can_undo());
    desk.app(|app| app.page = Page::Dashboards);
    assert_eq!(desk.find("edit-toolbar"), None);
    assert_eq!(desk.places(), [(1, 0)]);
}

#[test]
fn another_tab_keeps_edit_mode() {
    let mut store = store(vec![
        board("Main loop", values(&[(0, 0)])),
        board("GPU", values(&[(3, 0), (6, 0)])),
    ]);
    let mut ui = DashboardsUi::default();
    ui.start_edit(&store);
    ui.move_tile(&mut store, 0, (1, 0));
    ui.select_tab(&mut store, 1);
    assert_eq!((ui.edit, ui.selected), (true, Some(0)));
    // An undo shows the Dashboard that it changes.
    ui.undo(&mut store);
    assert_eq!(store.selected(), 0);
    assert_eq!(places(&store), [(0, 0)]);
}

#[test]
fn remove_selects_the_next_tile() {
    let (mut ui, mut store) = edit(values(&[(0, 0), (3, 0), (6, 0)]));
    ui.remove_tile(&mut store, 1);
    assert_eq!(places(&store), [(0, 0), (6, 0)]);
    assert_eq!(ui.selected, Some(1));
}

#[test]
fn remove_of_the_last_tile_selects_the_previous_tile() {
    let (mut ui, mut store) = edit(values(&[(0, 0), (3, 0)]));
    ui.remove_tile(&mut store, 1);
    assert_eq!(ui.selected, Some(0));
    ui.remove_tile(&mut store, 0);
    assert_eq!(ui.selected, None);
}

#[test]
fn remove_moves_no_other_tile() {
    let (mut ui, mut store) = edit(values(&[(0, 0), (3, 0), (0, 1), (6, 1)]));
    ui.remove_tile(&mut store, 0);
    ui.remove_tile(&mut store, 0);
    assert_eq!(places(&store), [(0, 1), (6, 1)]);
}

#[gpui::test]
fn quit_without_done_keeps_three_moves(cx: &mut TestAppContext) {
    use nicecooling::app::{self, Backend, StartMode};
    use nicecooling::command::Command;
    use tokio::sync::{broadcast, mpsc};
    let dir = Dir::new("edit-quit");
    let path = dir.path().join("dashboards.toml");
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    let (inbox, inbox_rx) = mpsc::unbounded_channel();
    let (_events, events_rx) = broadcast::channel(4);
    let backend = Backend {
        events: events_rx,
        commands: inbox.clone(),
        inbox: inbox_rx,
        client: None,
        graphs: None,
        runtime: runtime.handle().clone(),
        language: Default::default(),
        settings: Default::default(),
        dashboards: DashboardStore::at(path.clone()),
        history: None,
    };
    let model = cx.update(|cx| app::init(cx, StartMode::Background, backend));
    cx.run_until_parked();
    model.update(cx, |app, _| {
        let store = &mut app.dashboards;
        let tiles = values(&[(0, 0), (3, 0), (6, 0)]);
        assert_eq!(store.set(vec![board("Main loop", tiles)]), Ok(true));
        let mut ui = DashboardsUi::default();
        ui.start_edit(store);
        for (index, place) in [(2, (6, 5)), (1, (3, 4)), (0, (0, 6))] {
            assert!(ui.move_tile(store, index, place));
        }
    });
    inbox.send(Command::Quit).expect("the app");
    cx.run_until_parked();
    assert_eq!(places(&DashboardStore::at(path)), [(3, 4), (6, 5), (0, 6)]);
}

// "Add Tile" and the Tile settings.

fn draft(desk: &mut Desk) -> TileDraft {
    desk.ui().settings.expect("the Tile settings")
}

/// Open the settings of a new Tile of this kind, in Edit mode.
fn add(desk: &mut Desk, kind: Kind) {
    let index = Kind::ALL.iter().position(|k| *k == kind).expect("a kind");
    desk.click("tile-add");
    desk.click(&format!("add-{index}"));
}

/// Pick a sensor in the picker of the Tile settings.
fn pick(desk: &mut Desk, sensor: &str) {
    let name = desk.app(|app| app.state.snapshot.sensors[sensor].name.clone());
    desk.click("tile-sensor");
    // Down and Enter in the picker need the row of the sensor: the rows are in id order.
    let index = desk.app(|app| {
        let sensors = app.state.snapshot.sensors.keys();
        sensors.into_iter().position(|id| id == sensor)
    });
    let index = index.expect("the sensor");
    let search = desk.at("picker-tile-sensor");
    assert!(search.size.width > gpui::px(300.), "{name}");
    desk.pick_row(index);
}

/// Type into the field of the Tile settings with this name.
fn type_in(desk: &mut Desk, field: &str, typed: &str) {
    let row = desk.at(&format!("tile-field-{field}"));
    // The input is at the right of the label, and the text of the unit at its right end.
    let place = gpui::point(row.left() + gpui::px(170.), row.center().y);
    desk.visual.simulate_click(place, gpui::Modifiers::none());
    desk.draw();
    desk.keys("ctrl-a");
    desk.visual.simulate_input(typed);
    desk.draw();
}

fn reason(desk: &mut Desk) -> Option<SaveOff> {
    let tiles = desk.boards()[0].tiles.clone();
    let off = draft(desk).result(&tiles).err();
    // The dialog shows the reason, and "Save" does nothing while there is one.
    assert_eq!(desk.find("tile-save-reason").is_some(), off.is_some());
    if off.is_some() {
        desk.click("tile-save");
        assert!(desk.ui().settings.is_some(), "Save is off");
        assert_eq!(desk.boards()[0].tiles, tiles);
    }
    off
}

#[gpui::test]
fn add_tile_menu_has_five_kinds(cx: &mut TestAppContext) {
    let mut desk = window(cx, vec![]);
    desk.click("tile-add");
    assert_eq!(desk.ui().menu, Some(Menu::AddTile));
    assert!((0..5).all(|n| desk.find(&format!("add-{n}")).is_some()));
    let names = Kind::ALL.map(|kind| kind_name(kind, EN));
    assert_eq!(names, ["Value", "Gauge", "Bar", "Chart", "Text"]);
}

#[gpui::test]
fn add_tile_of_an_empty_dashboard_turns_edit_mode_on(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), vec![board("Main loop", vec![])]);
    desk.click("tile-add-empty");
    let ui = desk.ui();
    assert_eq!((ui.edit, ui.menu), (true, Some(Menu::AddTile)));
    assert!(desk.find("add-0").is_some());
}

#[gpui::test]
fn add_tile_works_while_the_daemon_is_offline(cx: &mut TestAppContext) {
    let mut desk = window(cx, vec![]);
    desk.go_offline();
    add(&mut desk, Kind::Value);
    pick(&mut desk, WATER);
    desk.click("tile-save");
    assert_eq!(desk.boards()[0].tiles[0].sensor, WATER);
}

#[gpui::test]
fn save_puts_the_new_tile_at_the_first_free_place(cx: &mut TestAppContext) {
    let mut desk = window(cx, vec![tile(Kind::Gauge, WATER, (0, 0), (3, 3))]);
    add(&mut desk, Kind::Value);
    pick(&mut desk, FAN);
    desk.click("tile-save");
    let added = desk.boards()[0].tiles[1].clone();
    assert_eq!((added.col, added.row), (3, 0));
    assert_eq!((added.col_span, added.row_span), (3, 1));
    assert_eq!((added.kind, added.sensor.as_str()), (Kind::Value, FAN));
}

#[test]
fn saved_new_tile_is_the_selected_one() {
    let (mut ui, mut store) = edit(values(&[(0, 0), (6, 0), (0, 1)]));
    ui.open_new(Kind::Value);
    let draft = ui.settings.as_mut().expect("draft");
    draft.pick_sensor(WATER, "degC");
    assert!(ui.save_settings(&mut store));
    assert_eq!(places(&store), [(0, 0), (3, 0), (6, 0), (0, 1)]);
    assert_eq!((ui.selected, ui.settings), (Some(1), None));
}

#[gpui::test]
fn cancel_adds_no_tile(cx: &mut TestAppContext) {
    let mut desk = window(cx, vec![]);
    add(&mut desk, Kind::Gauge);
    pick(&mut desk, WATER);
    desk.click("tile-cancel");
    assert_eq!(desk.ui().settings, None);
    assert!(desk.boards()[0].tiles.is_empty());
}

#[gpui::test]
fn double_click_opens_the_tile_settings(cx: &mut TestAppContext) {
    let mut desk = window(cx, values(&[(0, 0), (3, 0)]));
    let center = desk.at("tile-3-0").center();
    for click_count in [1, 2] {
        desk.visual.simulate_event(gpui::MouseDownEvent {
            position: center,
            button: gpui::MouseButton::Left,
            click_count,
            ..Default::default()
        });
        desk.visual.simulate_event(gpui::MouseUpEvent {
            position: center,
            button: gpui::MouseButton::Left,
            click_count,
            ..Default::default()
        });
        desk.draw();
    }
    assert_eq!(draft(&mut desk).index, Some(1));
    assert!(desk.find("tile-remove").is_some());
}

/// The fields that the Tile settings of a new Tile show.
fn fields(desk: &mut Desk, kind: Kind) -> Vec<&'static str> {
    add(desk, kind);
    let fields = [
        "kind", "sensor", "title", "decimals", "minimum", "maximum", "span", "warning", "alarm",
        "text", "style",
    ]
    .into_iter()
    .filter(|name| desk.find(&format!("tile-field-{name}")).is_some())
    .collect();
    desk.click("tile-cancel");
    fields
}

#[gpui::test]
fn gauge_dialog_has_minimum_and_maximum_and_no_time_span(cx: &mut TestAppContext) {
    let mut desk = window(cx, vec![]);
    let gauge = [
        "kind", "sensor", "title", "decimals", "minimum", "maximum", "warning", "alarm",
    ];
    assert_eq!(fields(&mut desk, Kind::Gauge), gauge);
    assert_eq!(fields(&mut desk, Kind::Bar), gauge);
    assert_eq!(
        fields(&mut desk, Kind::Chart),
        [
            "kind", "sensor", "title", "decimals", "span", "warning", "alarm"
        ]
    );
}

#[gpui::test]
fn text_dialog_has_text_and_style(cx: &mut TestAppContext) {
    let mut desk = window(cx, vec![]);
    assert_eq!(fields(&mut desk, Kind::Text), ["kind", "text", "style"]);
}

#[gpui::test]
fn save_is_off_without_a_sensor(cx: &mut TestAppContext) {
    let mut desk = window(cx, vec![]);
    add(&mut desk, Kind::Value);
    let off = reason(&mut desk).expect("a reason");
    assert_eq!(off.text(EN), "Choose a sensor.");
    pick(&mut desk, WATER);
    assert_eq!(reason(&mut desk), None);
}

#[gpui::test]
fn save_is_off_without_a_text(cx: &mut TestAppContext) {
    let mut desk = window(cx, vec![]);
    add(&mut desk, Kind::Text);
    let off = reason(&mut desk).expect("a reason");
    assert_eq!(off.text(EN), "Enter a text.");
    type_in(&mut desk, "text", "Radiators");
    assert_eq!(reason(&mut desk), None);
    desk.click("tile-save");
    let saved = desk.boards()[0].tiles[0].clone();
    assert_eq!(
        (saved.text.as_str(), saved.style),
        ("Radiators", TextKind::Note)
    );
}

#[gpui::test]
fn maximum_under_the_minimum_turns_save_off(cx: &mut TestAppContext) {
    let mut desk = window(cx, vec![tile(Kind::Gauge, WATER, (0, 0), (3, 3))]);
    desk.keys("enter");
    type_in(&mut desk, "minimum", "30");
    type_in(&mut desk, "maximum", "20");
    let off = reason(&mut desk).expect("a reason");
    assert_eq!(off.text(EN), "The maximum must be above the minimum.");
}

#[gpui::test]
fn number_that_does_not_parse_turns_save_off(cx: &mut TestAppContext) {
    let mut desk = window(cx, vec![tile(Kind::Gauge, WATER, (0, 0), (3, 3))]);
    desk.keys("enter");
    type_in(&mut desk, "maximum", "abc");
    assert_eq!(draft(&mut desk).max, "abc");
    let off = reason(&mut desk).expect("a reason");
    assert_eq!(off.text(EN), "Enter a number.");
    // A comma is a decimal point. "inf" is no number of a range.
    type_in(&mut desk, "maximum", "60,5");
    assert_eq!(reason(&mut desk), None);
    type_in(&mut desk, "maximum", "inf");
    assert_eq!(reason(&mut desk), Some(SaveOff::NoNumber));
}

#[gpui::test]
fn title_input_keeps_40_characters(cx: &mut TestAppContext) {
    let mut desk = window(cx, values(&[(0, 0)]));
    desk.keys("enter");
    type_in(&mut desk, "title", &"è".repeat(45));
    assert_eq!(draft(&mut desk).tile.title, "è".repeat(40));
    desk.click("tile-save");
    assert_eq!(desk.boards()[0].tiles[0].title, "è".repeat(40));
}

#[test]
fn new_gauge_on_a_speed_has_0_to_3000() {
    let mut draft = TileDraft::new(Kind::Gauge);
    draft.pick_sensor(FAN, "rpm");
    let tile = draft.result(&[]).expect("a Tile");
    assert_eq!((tile.min, tile.max, tile.decimals), (0., 3000., 0));
}

#[test]
fn second_pick_in_a_new_tile_sets_the_range_again() {
    let mut draft = TileDraft::new(Kind::Gauge);
    draft.pick_sensor(FAN, "rpm");
    draft.pick_sensor(WATER, "degC");
    let tile = draft.result(&[]).expect("a Tile");
    assert_eq!((tile.max, tile.decimals), (100., 1));
}

#[test]
fn edited_range_stays_at_a_pick() {
    let mut draft = TileDraft::new(Kind::Gauge);
    draft.set_max("80".into());
    draft.set_decimals(2);
    draft.pick_sensor(FAN, "rpm");
    let tile = draft.result(&[]).expect("a Tile");
    assert_eq!((tile.min, tile.max, tile.decimals), (0., 80., 2));
}

#[test]
fn sensor_change_keeps_the_range() {
    let mut gauge = tile(Kind::Gauge, WATER, (0, 0), (3, 3));
    (gauge.min, gauge.max, gauge.decimals) = (20., 60., 1);
    let mut draft = TileDraft::of(&gauge, 0);
    draft.pick_sensor(FAN, "rpm");
    let tile = draft.result(&[gauge]).expect("a Tile");
    assert_eq!(tile.sensor, FAN);
    assert_eq!((tile.min, tile.max, tile.decimals), (20., 60., 1));
}

#[gpui::test]
fn time_span_has_five_choices(cx: &mut TestAppContext) {
    let spans = SPANS.map(|span| span_text(EN, span));
    assert_eq!(spans, ["5 min", "15 min", "1 h", "6 h", "24 h"]);
    let mut desk = window(cx, vec![tile(Kind::Chart, WATER, (0, 0), (6, 3))]);
    desk.keys("enter");
    desk.choose("tile-span", 4);
    assert_eq!(desk.find("select-list-tile-span"), None);
    desk.click("tile-save");
    assert_eq!(desk.boards()[0].tiles[0].span_min, 1440);
}

#[gpui::test]
fn limit_switch_off_gives_no_limit(cx: &mut TestAppContext) {
    let mut water = tile(Kind::Value, WATER, (0, 0), (3, 1));
    water.warning = Some(TileLimit {
        direction: Direction::Below,
        value: 20.,
    });
    let mut desk = window(cx, vec![water]);
    desk.keys("enter");
    assert!(draft(&mut desk).warning.on);
    desk.click("tile-warning-switch");
    assert!(!draft(&mut desk).warning.on);
    // The direction is off: a click opens no list.
    desk.click("select-tile-warning-direction");
    assert_eq!(desk.find("select-list-tile-warning-direction"), None);
    desk.click("tile-save");
    assert_eq!(desk.boards()[0].tiles[0].warning, None);
}

#[gpui::test]
fn limit_input_has_the_unit_of_the_sensor(cx: &mut TestAppContext) {
    let mut desk = window(cx, values(&[(0, 0)]));
    desk.keys("enter");
    desk.click("tile-alarm-switch");
    assert_eq!(reason(&mut desk), Some(SaveOff::NoNumber));
    type_in_limit(&mut desk, "alarm", "40");
    desk.click("tile-save");
    assert_eq!(
        desk.boards()[0].tiles[0].alarm,
        Some(TileLimit {
            direction: Direction::Above,
            value: 40.,
        })
    );
    // The input takes its unit from the sensor, as the texts of the Tile do.
    let tooltip = desk.tiles()[0].tooltip.clone();
    assert!(
        tooltip.contains(&"Alarm limit: above 40 °C".to_owned()),
        "{tooltip:?}"
    );
}

/// Type into the number input of a limit.
fn type_in_limit(desk: &mut Desk, name: &str, typed: &str) {
    let input = desk.at(&format!("tile-{name}-value"));
    let place = gpui::point(input.left() + gpui::px(20.), input.center().y);
    desk.visual.simulate_click(place, gpui::Modifiers::none());
    desk.draw();
    desk.visual.simulate_input(typed);
    desk.draw();
}

#[gpui::test]
fn dialog_holds_the_limit_note(cx: &mut TestAppContext) {
    let mut desk = window(cx, values(&[(0, 0)]));
    desk.keys("enter");
    assert!(desk.is_inside("tile-limit-note", "tile-settings", 0.));
    assert_eq!(
        EN.tr("dashboards.settings.limit_note"),
        "A limit colors this Tile only. It raises no Alarm and runs no alarm response."
    );
}

#[gpui::test]
fn escape_keeps_the_old_decimals(cx: &mut TestAppContext) {
    let mut water = tile(Kind::Value, WATER, (0, 0), (3, 1));
    water.decimals = 1;
    let mut desk = window(cx, vec![water]);
    desk.keys("enter");
    desk.choose("tile-decimals", 3);
    assert_eq!(draft(&mut desk).tile.decimals, 3);
    desk.keys("escape");
    assert_eq!((desk.ui().settings, desk.ui().edit), (None, true));
    assert_eq!(desk.boards()[0].tiles[0].decimals, 1);
}

/// 12 chart Tiles of 3x2, and a value Tile at row 6.
fn twelve_charts() -> Vec<Tile> {
    let mut tiles: Vec<Tile> = (0..12)
        .map(|n| tile(Kind::Chart, WATER, (n % 4 * 3, n / 4 * 2), (3, 2)))
        .collect();
    tiles.push(tile(Kind::Value, WATER, (0, 6), (3, 1)));
    tiles
}

const CHART_LIMIT: &str = "A Dashboard can have 12 chart Tiles.";

#[gpui::test]
fn chart_row_is_off_at_12_chart_tiles(cx: &mut TestAppContext) {
    let tiles = twelve_charts();
    let off = kind_reason(&tiles, None, Kind::Chart, EN);
    assert_eq!(off.as_deref(), Some(CHART_LIMIT));
    assert_eq!(kind_reason(&tiles, None, Kind::Bar, EN), None);
    assert_eq!(kind_reason(&tiles[1..], None, Kind::Chart, EN), None);
    let mut desk = window(cx, tiles);
    desk.click("tile-add");
    desk.click("add-3");
    assert_eq!(desk.ui().settings, None, "the row is off");
    assert_eq!(desk.ui().menu, Some(Menu::AddTile));
}

#[gpui::test]
fn chart_kind_is_off_at_12_chart_tiles_for_a_value_tile(cx: &mut TestAppContext) {
    let tiles = twelve_charts();
    let off = kind_reason(&tiles, Some(Kind::Value), Kind::Chart, EN);
    assert_eq!(off.as_deref(), Some(CHART_LIMIT));
    let mut desk = window(cx, tiles);
    desk.view(|view, _| view.dashboards_ui().selected = Some(12));
    desk.keys("enter");
    // "Chart" is off: a click and Enter keep the list open.
    desk.choose("tile-kind", 3);
    assert_eq!(draft(&mut desk).tile.kind, Kind::Value);
    assert!(desk.find("select-list-tile-kind").is_some());
    desk.keys("escape tab");
    assert_eq!(desk.find("select-list-tile-kind"), None);
    desk.keys("down down down down enter");
    assert_eq!(draft(&mut desk).tile.kind, Kind::Value);
    assert!(desk.find("select-list-tile-kind").is_some());
    desk.keys("up enter");
    assert_eq!(draft(&mut desk).tile.kind, Kind::Bar);
}

#[test]
fn chart_tile_keeps_its_kind_at_12_chart_tiles() {
    let (mut ui, mut store) = edit(twelve_charts());
    let tiles = store.dashboards()[0].tiles.clone();
    assert_eq!(
        kind_reason(&tiles, Some(Kind::Chart), Kind::Chart, EN),
        None
    );
    ui.open_settings(&store, 3);
    ui.settings.as_mut().expect("draft").set_decimals(2);
    assert!(ui.save_settings(&mut store));
    assert_eq!(store.dashboards()[0].tiles[3].decimals, 2);
}

/// Value Tiles that cover every cell but a part of the last row.
fn full_but_one_row() -> Vec<Tile> {
    let mut tiles: Vec<Tile> = (0..8)
        .map(|n| tile(Kind::Value, WATER, (0, n * 8), (12, 8)))
        .collect();
    tiles[7].row_span = 7;
    tiles
}

#[test]
fn kind_change_with_no_free_place_turns_save_off() {
    let mut tiles = full_but_one_row();
    tiles.push(tile(Kind::Value, WATER, (0, 63), (2, 1)));
    let mut draft = TileDraft::of(&tiles[8], 8);
    draft.tile.kind = Kind::Chart;
    let off = draft.result(&tiles).expect_err("no place");
    assert_eq!(
        off.text(EN),
        "This Dashboard has no free place for this Tile."
    );
    draft.tile.kind = Kind::Bar;
    assert!(draft.result(&tiles).is_ok());
}

#[gpui::test]
fn add_tile_is_off_at_48_tiles(cx: &mut TestAppContext) {
    let tiles: Vec<_> = (0..48).map(|n| (n % 4 * 3, n / 4)).collect();
    let tiles = values(&tiles);
    let off = add_tile_reason(&tiles, EN);
    assert_eq!(off.as_deref(), Some("A Dashboard can have 48 Tiles."));
    assert_eq!(add_tile_reason(&tiles[1..], EN), None);
    let mut desk = window(cx, tiles);
    desk.click("tile-add");
    assert_eq!(desk.ui().menu, None);
    // Insert opens no menu either.
    desk.keys("insert");
    assert_eq!((desk.ui().menu, desk.find("add-0")), (None, None));
    // The next Escape ends Edit mode: no hidden menu takes it.
    desk.keys("escape");
    assert!(!desk.ui().edit);
}

#[gpui::test]
fn no_free_place_turns_save_off(cx: &mut TestAppContext) {
    let tiles = full_but_one_row();
    assert_eq!(first_free(&tiles, 6, 3), None);
    let mut desk = window(cx, tiles);
    add(&mut desk, Kind::Chart);
    pick(&mut desk, WATER);
    assert_eq!(reason(&mut desk), Some(SaveOff::NoPlace));
}

#[gpui::test]
fn not_found_tile_takes_a_new_sensor(cx: &mut TestAppContext) {
    let mut desk = window(cx, vec![tile(Kind::Value, "derived_2", (0, 0), (3, 1))]);
    assert!(desk.tiles()[0].not_found.is_some());
    desk.keys("enter");
    pick(&mut desk, WATER);
    desk.click("tile-save");
    assert_eq!(desk.tiles()[0].not_found, None);
    assert_eq!(desk.boards()[0].tiles[0].sensor, WATER);
}

#[gpui::test]
fn picker_lists_the_last_sensors_while_offline(cx: &mut TestAppContext) {
    let mut desk = window(cx, vec![]);
    desk.go_offline();
    add(&mut desk, Kind::Value);
    desk.click("tile-sensor");
    desk.keys("down up enter");
    // The keys do not go to a picker that the mouse opened: pick with the mouse.
    if draft(&mut desk).tile.sensor.is_empty() {
        desk.pick_row(0);
    }
    assert!(!draft(&mut desk).tile.sensor.is_empty());
}

#[gpui::test]
fn picker_is_empty_with_no_sensor_list_and_a_text_tile_saves(cx: &mut TestAppContext) {
    let mut desk = open(cx, &AppState::default(), vec![board("Main loop", vec![])]);
    desk.app(|app| app.state.link = nicecooling::model::Link::Offline);
    desk.click("dashboard-edit");
    add(&mut desk, Kind::Value);
    desk.click("tile-sensor");
    // The search input and its padding only: no row.
    let height = desk.at("picker-tile-sensor").size.height;
    assert!(height < gpui::px(60.), "{height}");
    desk.keys("escape");
    desk.click("tile-cancel");
    add(&mut desk, Kind::Text);
    type_in(&mut desk, "text", "PC 2");
    desk.click("tile-save");
    assert_eq!(desk.boards()[0].tiles[0].text, "PC 2");
}

#[gpui::test]
fn remove_in_the_dialog_removes_the_tile(cx: &mut TestAppContext) {
    let mut desk = window(cx, values(&[(0, 0), (3, 0)]));
    desk.keys("enter");
    desk.click("tile-remove");
    assert_eq!(desk.places(), [(3, 0)]);
    assert_eq!((desk.ui().settings, desk.selected()), (None, Some(0)));
    // A new Tile has nothing to remove.
    add(&mut desk, Kind::Value);
    assert_eq!(desk.find("tile-remove"), None);
}

// The commands on a Dashboard.

#[gpui::test]
fn new_dashboard_menu_has_one_row_per_loop(cx: &mut TestAppContext) {
    let mut state = live();
    let mut second = state.snapshot.loops[0].clone();
    (second.id, second.name) = ("loop_2".into(), "GPU loop".into());
    state.snapshot.loops.push(second);
    let mut desk = open(cx, &state, vec![]);
    desk.click("dashboard-new");
    for name in ["new-empty", "new-loop-0", "new-loop-1"] {
        assert!(desk.find(name).is_some(), "{name}");
    }
    assert_eq!(desk.find("new-loop-2"), None);
    let row = EN.fmt("dashboards.new_menu.from_loop", &[("name", "GPU loop")]);
    assert_eq!(row, "From Loop 'GPU loop'");
}

#[gpui::test]
fn empty_dashboard_is_dashboard_1_in_edit_mode(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), vec![]);
    desk.click("dashboard-new");
    desk.click("new-empty");
    assert_eq!(desk.boards(), [board("Dashboard 1", vec![])]);
    assert!(desk.ui().edit);
    assert!(desk.find("edit-toolbar").is_some());
    desk.click("dashboard-new");
    desk.click("new-empty");
    assert_eq!(desk.app(|app| app.dashboards.selected()), 1);
    assert_eq!(desk.boards()[1].name, "Dashboard 2");
}

#[gpui::test]
fn from_loop_row_adds_the_dashboard_of_the_loop(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), boards(&["Fans"]));
    desk.click("dashboard-new");
    desk.click("new-loop-0");
    let boards = desk.boards();
    assert_eq!(
        (boards[1].name.as_str(), boards[1].tiles.len()),
        ("Main loop", 5)
    );
    assert_eq!(desk.app(|app| app.dashboards.selected()), 1);
    assert!(desk.is_inside("tab-selected", "tab-1", 0.));
}

#[gpui::test]
fn from_loop_row_keeps_edit_mode_as_it_is(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), boards(&["Fans"]));
    desk.click("dashboard-new");
    desk.click("new-loop-0");
    assert!(!desk.ui().edit);
    desk.click("dashboard-edit");
    desk.click("dashboard-new");
    desk.click("new-loop-0");
    let ui = desk.ui();
    assert_eq!(
        (ui.edit, ui.selected, ui.can_undo()),
        (true, Some(0), false)
    );
    assert_eq!(desk.boards()[2].name, "Main loop 2");
}

/// Open the rename popover of the shown Dashboard.
fn rename(desk: &mut Desk) {
    desk.click("dashboard-menu");
    desk.click("menu-rename");
    assert!(desk.find("rename-input").is_some());
}

#[gpui::test]
fn rename_keeps_40_characters(cx: &mut TestAppContext) {
    let mut desk = window(cx, vec![]);
    rename(&mut desk);
    desk.keys("ctrl-a");
    desk.visual.simulate_input(&"a".repeat(45));
    desk.draw();
    assert_eq!(desk.ui().rename, Some("a".repeat(40)));
    desk.keys("enter");
    assert_eq!(desk.boards()[0].name, "a".repeat(40));
    assert_eq!(desk.ui().rename, None);
}

#[gpui::test]
fn empty_rename_keeps_the_name(cx: &mut TestAppContext) {
    let mut desk = window(cx, vec![]);
    rename(&mut desk);
    desk.keys("ctrl-a backspace enter");
    assert_eq!(desk.boards()[0].name, "Main loop");
    assert!(!desk.ui().can_undo());
}

#[gpui::test]
fn escape_in_the_rename_keeps_the_name(cx: &mut TestAppContext) {
    let mut desk = window(cx, vec![]);
    rename(&mut desk);
    desk.visual.simulate_input("GPU");
    desk.draw();
    desk.keys("escape");
    assert_eq!(desk.boards()[0].name, "Main loop");
    assert_eq!((desk.ui().rename, desk.ui().edit), (None, true));
    // The next popover starts with the name again.
    rename(&mut desk);
    assert_eq!(desk.ui().rename.as_deref(), Some("Main loop"));
}

#[test]
fn move_right_changes_the_tab_order() {
    let mut store = store(boards(&["Main loop", "GPU", "Fans"]));
    assert!(DashboardsUi::default().move_tab(&mut store, true));
    assert_eq!(names(&store), ["GPU", "Main loop", "Fans"]);
}

#[test]
fn move_right_keeps_the_moved_dashboard_selected() {
    let mut store = store(boards(&["Main loop", "GPU", "Fans"]));
    let mut ui = DashboardsUi::default();
    ui.move_tab(&mut store, true);
    assert_eq!(store.selected(), 1);
    ui.move_tab(&mut store, false);
    assert_eq!((names(&store)[0], store.selected()), ("Main loop", 0));
}

#[test]
fn tab_moves_past_an_identical_neighbor() {
    let mut store = store(boards(&["Fans", "Fans", "GPU"]));
    let mut ui = DashboardsUi::default();
    ui.start_edit(&store);
    assert!(ui.move_tab(&mut store, true));
    assert_eq!((names(&store)[1], store.selected()), ("Fans", 1));
    assert!(ui.move_tab(&mut store, true));
    assert_eq!(names(&store), ["Fans", "GPU", "Fans"]);
    assert_eq!(store.selected(), 2);
    ui.undo(&mut store);
    ui.undo(&mut store);
    assert_eq!((names(&store)[2], store.selected()), ("GPU", 0));
}

#[gpui::test]
fn move_left_is_off_for_the_first_tab(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), boards(&["Main loop", "GPU"]));
    desk.click("dashboard-edit");
    desk.click("dashboard-menu");
    desk.click("menu-left");
    assert_eq!(desk.boards(), boards(&["Main loop", "GPU"]));
    assert_eq!(desk.ui().menu, Some(Menu::Dashboard), "the row is off");
    desk.click("menu-right");
    assert_eq!(desk.boards(), boards(&["GPU", "Main loop"]));
}

#[gpui::test]
fn move_right_is_off_for_the_last_tab(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), boards(&["Main loop", "GPU"]));
    desk.click("tab-1");
    desk.click("dashboard-edit");
    desk.click("dashboard-menu");
    desk.click("menu-right");
    assert_eq!(desk.boards(), boards(&["Main loop", "GPU"]));
    assert_eq!(desk.ui().menu, Some(Menu::Dashboard), "the row is off");
    desk.click("menu-left");
    assert_eq!(desk.boards(), boards(&["GPU", "Main loop"]));
}

#[test]
fn delete_asks_with_the_count_of_9_tiles() {
    assert_eq!(
        delete_question(EN, "Main loop", 9),
        "Delete the Dashboard 'Main loop'? Its 9 Tiles are removed."
    );
    assert_eq!(
        delete_question(EN, "Main loop", 1),
        "Delete the Dashboard 'Main loop'? Its 1 Tile is removed."
    );
    assert_eq!(
        delete_question(IT, "Main loop", 9),
        "Eliminare la Dashboard 'Main loop'? I suoi 9 riquadri vengono rimossi."
    );
}

#[gpui::test]
fn cancel_keeps_the_dashboard(cx: &mut TestAppContext) {
    let mut desk = window(cx, values(&[(0, 0)]));
    for close in ["cancel", "escape"] {
        desk.click("dashboard-menu");
        desk.click("menu-delete");
        assert!(desk.find("modal-dialog").is_some());
        if close == "cancel" {
            desk.click("dashboard-delete-cancel");
        } else {
            desk.keys("escape");
        }
        assert_eq!(desk.find("modal-dialog"), None);
        assert_eq!((desk.boards().len(), desk.ui().edit), (1, true));
    }
}

#[gpui::test]
fn delete_of_the_last_tab_selects_the_second(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), boards(&["Main loop", "GPU", "Fans"]));
    desk.click("tab-2");
    desk.click("dashboard-edit");
    desk.click("dashboard-menu");
    desk.click("menu-delete");
    desk.click("dashboard-delete");
    assert_eq!(desk.boards(), boards(&["Main loop", "GPU"]));
    assert_eq!(desk.app(|app| app.dashboards.selected()), 1);
    assert_eq!(desk.find("modal-dialog"), None);
}

#[gpui::test]
fn new_dashboard_is_off_at_16_dashboards(cx: &mut TestAppContext) {
    let full = store(empty_boards(16));
    let off = add_reason(full.can_add(), EN);
    assert_eq!(off.as_deref(), Some("A user can have 16 Dashboards."));
    let mut desk = open(cx, &live(), empty_boards(16));
    desk.click("dashboard-new");
    assert_eq!(desk.ui().menu, None);
    assert_eq!(desk.find("new-menu"), None);
}

#[test]
fn dashboards_screen_file_labels_are_in_en_yml() {
    // The quoted texts that hold a name, a number or a time of an example.
    let examples = [
        "From Loop 'Main loop'",
        "Delete the Dashboard 'Main loop'? Its 9 Tiles are removed.",
        "Last values 21:40:12",
        "Dashboard 1, Tile 2: it covers a cell of Tile 1",
        "above 35.0 °C",
        "above 40.0 °C",
        "> 35.0 °C",
        "> 40.0 °C",
        "Warning limit: above 35.0 °C",
        "Alarm limit: above 40.0 °C",
        "--",
    ];
    let missing = support::labels::missing_labels("dashboards.md", &examples);
    assert!(missing.is_empty(), "{missing:?}");
}

// The generator command of the Loops screen.

/// Open the Loops screen and pick "Create a Dashboard from this Loop".
fn create(desk: &mut Desk) {
    desk.app(|app| app.page = Page::Loops);
    desk.click("loop-menu");
    desk.click("loop-dashboard");
}

#[gpui::test]
fn create_from_a_loop_opens_the_new_dashboard(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), boards(&["Fans"]));
    desk.click("dashboard-edit");
    desk.go_offline();
    create(&mut desk);
    assert_eq!(desk.page(), Page::Dashboards);
    assert_eq!(desk.app(|app| app.dashboards.selected()), 1);
    let created = desk.boards().remove(1);
    assert_eq!(
        (created.name.as_str(), created.tiles.len()),
        ("Main loop", 5)
    );
    assert_eq!(created.tiles[0].sensor, format!("{LEAKSHIELD}_pressure"));
    assert!(!desk.ui().edit);
    create(&mut desk);
    assert_eq!(desk.boards()[2].name, "Main loop 2");
}

#[gpui::test]
fn loop_rename_keeps_the_generated_dashboard(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), vec![]);
    create(&mut desk);
    let before = desk.boards();
    desk.app(|app| {
        app.state.snapshot.loops[0].name = "Other".into();
        app.state.snapshot.loops[0].flow = None;
    });
    assert_eq!(desk.boards(), before);
}

#[gpui::test]
fn dashboard_commands_send_no_command(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), vec![]);
    desk.click("dashboard-new");
    desk.click("new-empty");
    create(&mut desk);
    desk.click("dashboard-edit");
    add(&mut desk, Kind::Value);
    pick(&mut desk, WATER);
    desk.click("tile-save");
    desk.keys("alt-down shift-right enter");
    desk.choose("tile-decimals", 3);
    desk.click("tile-save");
    let changed = desk.boards()[1].tiles.iter().any(|tile| tile.decimals == 3);
    assert!(changed);
    desk.keys("delete");
    desk.click("dashboard-menu");
    desk.click("menu-delete");
    desk.click("dashboard-delete");
    assert_eq!(desk.boards().len(), 1);
    assert!(desk.sent_nothing());
}

#[gpui::test]
fn text_of_a_file_keeps_its_line_break(cx: &mut TestAppContext) {
    let note = text(TextKind::Note, "Two\nlines", (0, 0), (3, 1));
    let mut desk = window(cx, vec![note]);
    desk.keys("enter");
    desk.choose("tile-style", 0);
    desk.click("tile-save");
    let saved = desk.boards()[0].tiles[0].clone();
    assert_eq!(
        (saved.text.as_str(), saved.style),
        ("Two\nlines", TextKind::Heading)
    );
}
