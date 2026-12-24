mod support;

use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;

use nicecooling::app_settings::{AppSettings, SettingsStore};
use nicecooling::dashboards::grid::{Fault, FaultKind};
use nicecooling::dashboards::store::{CanAdd, DashboardStore, FileFault, FileState};
use nicecooling::dashboards::{Dashboard, Direction, Kind, Tile, TileLimit, from_toml, to_toml};
use support::graphs::Dir;

fn file(dir: &Dir) -> PathBuf {
    dir.path().join("dashboards.toml")
}

fn read(dir: &Dir) -> String {
    std::fs::read_to_string(file(dir)).expect("dashboards.toml")
}

fn names(dir: &Dir) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir.path())
        .expect("directory")
        .map(|entry| {
            let name = entry.expect("entry").file_name();
            name.to_string_lossy().into_owned()
        })
        .collect();
    names.sort();
    names
}

fn value(col: usize, row: usize) -> Tile {
    let mut tile = Tile::new(Kind::Value);
    (tile.col, tile.row) = (col, row);
    tile.sensor = "nct6798_temp1".to_owned();
    tile
}

fn board(name: &str, tiles: Vec<Tile>) -> Dashboard {
    Dashboard {
        name: name.to_owned(),
        tiles,
    }
}

fn boards(count: usize) -> Vec<Dashboard> {
    (0..count).map(|n| board(&format!("{n}"), vec![])).collect()
}

/// A store on a file with this content.
fn store_with(dir: &Dir, content: &str) -> DashboardStore {
    std::fs::write(file(dir), content).expect("file");
    DashboardStore::at(file(dir))
}

/// The fault of a file that is not valid.
fn fault(store: &DashboardStore) -> &FileFault {
    match store.state() {
        FileState::NotValid { fault, .. } => fault,
        other => panic!("the file is valid: {other:?}"),
    }
}

/// Make the directory read-only for the time of `f`.
fn read_only(dir: &Dir, f: impl FnOnce()) {
    let mode = |mode| {
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(mode)).expect("mode");
    };
    mode(0o555);
    f();
    mode(0o755);
}

#[test]
fn missing_file_gives_no_dashboard_and_writes_nothing() {
    let dir = Dir::new("db-missing");
    let mut store = DashboardStore::at(file(&dir));
    assert_eq!(store.state(), &FileState::NoFile);
    assert!(store.dashboards().is_empty() && store.shown().is_none());
    assert!(!store.write_if_marked());
    assert!(names(&dir).is_empty());
}

#[test]
fn first_change_creates_the_file() {
    let dir = Dir::new("db-first");
    let mut store = DashboardStore::at(file(&dir));
    assert_eq!(store.set(vec![board("Dashboard 1", vec![])]), Ok(true));
    assert!(names(&dir).is_empty(), "the write waits for the tick");
    assert!(store.write_if_marked());
    assert_eq!(names(&dir), ["dashboards.toml"]);
    assert!(read(&dir).contains("name = \"Dashboard 1\""));
    assert_eq!((store.state(), store.writes()), (&FileState::Loaded, 1));
}

#[test]
fn first_write_creates_the_directory() {
    let dir = Dir::new("db-directory");
    let path = dir.path().join("config/nicecooling/dashboards.toml");
    let mut store = DashboardStore::at(path.clone());
    assert_eq!(store.set(boards(1)), Ok(true));
    assert!(store.write_if_marked());
    assert!(path.exists());
}

/// A dotfile manager links `dashboards.toml` to a file in its own directory.
#[test]
fn symlinked_file_stays_a_link_and_its_target_gets_the_write() {
    let dir = Dir::new("db-symlink");
    let target = dir.path().join("dotfiles/dashboards.toml");
    std::fs::create_dir(dir.path().join("dotfiles")).expect("directory");
    std::fs::write(&target, to_toml(&boards(1)).expect("text")).expect("file");
    std::os::unix::fs::symlink(&target, file(&dir)).expect("link");
    let mut store = DashboardStore::at(file(&dir));
    assert_eq!(store.dashboards(), boards(1));
    assert_eq!(store.set(boards(3)), Ok(true));
    assert!(store.write_if_marked());
    assert_eq!(store.error(), None);
    assert!(file(&dir).is_symlink());
    assert!(!target.is_symlink());
    let text = std::fs::read_to_string(&target).expect("target");
    assert_eq!(from_toml(&text), Ok(boards(3)));
    assert_eq!(DashboardStore::at(file(&dir)).dashboards(), boards(3));
}

#[test]
fn dashboards_survive_a_restart() {
    let dir = Dir::new("db-restart");
    let mut tiles = vec![
        value(0, 0),
        value(3, 0),
        value(6, 0),
        value(0, 1),
        value(3, 1),
    ];
    tiles[1].decimals = 2;
    tiles[2].title = "Radiator".to_owned();
    tiles[3].alarm = Some(TileLimit {
        direction: Direction::Below,
        value: 250.0,
    });
    let boards = vec![board("Main loop", tiles), board("GPU", vec![])];
    let mut store = DashboardStore::at(file(&dir));
    assert_eq!(store.set(boards.clone()), Ok(true));
    assert!(store.write_if_marked());
    let next = DashboardStore::at(file(&dir));
    assert_eq!(next.dashboards(), boards);
    assert_eq!((next.state(), next.selected()), (&FileState::Loaded, 0));
}

#[test]
fn tiles_out_of_order_load_in_reading_order() {
    let dir = Dir::new("db-order");
    let toml = to_toml(&[board("A", vec![value(0, 1), value(3, 0), value(0, 0)])]).expect("text");
    let store = store_with(&dir, &toml);
    assert_eq!(store.state(), &FileState::Loaded);
    let places: Vec<_> = store.dashboards()[0]
        .tiles
        .iter()
        .map(|tile| (tile.col, tile.row))
        .collect();
    assert_eq!(places, [(0, 0), (3, 0), (0, 1)]);
}

#[test]
fn parse_error_is_not_shown_and_not_written() {
    let dir = Dir::new("db-parse");
    let mut store = store_with(&dir, "this is no TOML");
    assert!(matches!(fault(&store), FileFault::Unreadable(text) if !text.is_empty()));
    assert!(store.dashboards().is_empty());
    assert_eq!(store.set(boards(1)), Ok(false));
    assert!(!store.write_if_marked());
    assert!(store.dashboards().is_empty());
    assert_eq!(read(&dir), "this is no TOML");
    assert_eq!(store.can_add(), CanAdd::NotValid);

    // A file that the system does not give is not an empty file.
    let dir = Dir::new("db-unreadable");
    std::fs::create_dir(file(&dir)).expect("a directory in place of the file");
    let store = DashboardStore::at(file(&dir));
    assert!(matches!(fault(&store), FileFault::Unreadable(text) if !text.is_empty()));
}

/// The second Tile covers a cell of the first one.
fn overlap() -> String {
    to_toml(&[board("Main loop", vec![value(0, 0), value(2, 0)])]).expect("text")
}

#[test]
fn fault_names_dashboard_1_tile_2() {
    let dir = Dir::new("db-fault");
    let store = store_with(&dir, &overlap());
    let expected = Fault {
        dashboard: 1,
        tile: Some(2),
        kind: FaultKind::Covers(1),
    };
    assert_eq!(fault(&store), &FileFault::Rule(expected));
    let FileState::NotValid { path, .. } = store.state() else {
        unreachable!()
    };
    assert_eq!(path, &file(&dir));
}

#[test]
fn fault_numbers_are_the_numbers_of_the_file() {
    let dir = Dir::new("db-numbers");
    // In reading order the Tile without a sensor is the first one.
    let mut tiles = vec![value(0, 5), value(0, 3), value(0, 0)];
    tiles[2].sensor.clear();
    let store = store_with(&dir, &to_toml(&[board("A", tiles)]).expect("text"));
    let expected = Fault {
        dashboard: 1,
        tile: Some(3),
        kind: FaultKind::NoSensor,
    };
    assert_eq!(fault(&store), &FileFault::Rule(expected));
}

#[test]
fn seventeenth_dashboard_in_the_file_is_a_fault() {
    let dir = Dir::new("db-seventeen");
    let store = store_with(&dir, &to_toml(&boards(17)).expect("text"));
    let expected = Fault {
        dashboard: 0,
        tile: None,
        kind: FaultKind::TooManyDashboards,
    };
    assert_eq!(fault(&store), &FileFault::Rule(expected));
}

#[test]
fn invalid_file_keeps_its_bytes() {
    let dir = Dir::new("db-bytes");
    let mut store = store_with(&dir, &overlap());
    for _ in 0..3 {
        assert_eq!(store.set(boards(1)), Ok(false));
        store.try_again();
        assert!(!store.write_if_marked());
    }
    assert_eq!(read(&dir), overlap());
    assert_eq!(names(&dir), ["dashboards.toml"]);
}

#[test]
fn try_again_loads_a_repaired_file() {
    let dir = Dir::new("db-repair");
    let mut store = store_with(&dir, &overlap());
    std::fs::write(file(&dir), overlap().replace("col = 2", "col = 3")).expect("repair");
    store.try_again();
    assert_eq!(store.state(), &FileState::Loaded);
    assert_eq!(store.dashboards()[0].tiles.len(), 2);
    assert!(!store.write_if_marked(), "a load is no change");
}

#[test]
fn start_with_no_dashboard_renames_the_file_to_bad() {
    let dir = Dir::new("db-bad");
    let mut store = store_with(&dir, "not valid");
    store.start_empty();
    assert_eq!(store.state(), &FileState::NoFile);
    assert!(store.dashboards().is_empty());
    assert_eq!(names(&dir), ["dashboards.toml.bad"]);
    let bad = dir.path().join("dashboards.toml.bad");
    assert_eq!(std::fs::read_to_string(&bad).expect("bad"), "not valid");
    assert_eq!(store.set(boards(1)), Ok(true));
    assert!(store.write_if_marked());
    // A store with a valid file has nothing to put aside.
    store.start_empty();
    assert_eq!(store.dashboards().len(), 1);
    assert_eq!(std::fs::read_to_string(&bad).expect("bad"), "not valid");
}

#[test]
fn second_start_with_no_dashboard_replaces_the_bad_file() {
    let dir = Dir::new("db-bad-again");
    store_with(&dir, "first").start_empty();
    store_with(&dir, "second").start_empty();
    assert_eq!(names(&dir), ["dashboards.toml.bad"]);
    let bad = dir.path().join("dashboards.toml.bad");
    assert_eq!(std::fs::read_to_string(bad).expect("bad"), "second");
}

const NEWER: &str = "schema_version = 2\n[[dashboards]]\nname = \"A\"\n\
                     [[dashboards.tiles]]\nkind = \"image\"\n";

#[test]
fn schema_version_2_is_not_shown_and_not_written() {
    let dir = Dir::new("db-newer");
    let mut store = store_with(&dir, "schema_version = 2\n");
    assert_eq!(store.state(), &FileState::Newer { path: file(&dir) });
    assert_eq!(store.set(boards(1)), Ok(false));
    store.try_again();
    assert!(!store.write_if_marked());
    assert_eq!(read(&dir), "schema_version = 2\n");
    assert_eq!(store.can_add(), CanAdd::Newer);
}

#[test]
fn schema_version_is_read_before_the_tile_kinds() {
    let dir = Dir::new("db-newer-kind");
    let store = store_with(&dir, NEWER);
    assert_eq!(store.state(), &FileState::Newer { path: file(&dir) });
}

#[test]
fn newer_file_has_no_start_empty() {
    let dir = Dir::new("db-newer-start");
    let mut store = store_with(&dir, NEWER);
    store.start_empty();
    assert_eq!(store.state(), &FileState::Newer { path: file(&dir) });
    assert_eq!(names(&dir), ["dashboards.toml"]);
    assert_eq!(read(&dir), NEWER);
}

#[test]
fn store_refuses_a_state_that_is_not_valid() {
    let mut store = DashboardStore::default();
    assert_eq!(store.set(boards(2)), Ok(true));
    let refused = store.set(vec![board("A", vec![value(0, 0), value(1, 0)])]);
    assert_eq!(refused.expect_err("a fault").kind, FaultKind::Covers(1));
    assert_eq!(store.dashboards(), boards(2));
}

#[test]
fn unmarked_store_writes_nothing() {
    let dir = Dir::new("db-unmarked");
    let mut store = store_with(&dir, &to_toml(&boards(2)).expect("text"));
    store.select(1);
    assert!(!store.write_if_marked());
    assert_eq!(store.writes(), 0);
}

#[test]
fn two_changes_before_a_write_give_one_write() {
    let dir = Dir::new("db-two");
    let mut store = DashboardStore::at(file(&dir));
    assert_eq!(store.set(boards(1)), Ok(true));
    assert_eq!(store.set(boards(2)), Ok(true));
    assert!(store.write_if_marked());
    assert!(!store.write_if_marked());
    assert_eq!(store.writes(), 1);
    assert_eq!(DashboardStore::at(file(&dir)).dashboards(), boards(2));
}

#[test]
fn failed_write_keeps_the_change_and_shows_the_error() {
    let dir = Dir::new("db-failed");
    let mut store = store_with(&dir, &to_toml(&boards(1)).expect("text"));
    read_only(&dir, || {
        assert_eq!(store.set(boards(2)), Ok(true));
        assert!(store.write_if_marked());
        assert!(!store.write_if_marked(), "no write at each tick");
    });
    assert!(store.error().is_some_and(|text| !text.is_empty()));
    assert_eq!(store.dashboards(), boards(2));
    assert_eq!(DashboardStore::at(file(&dir)).dashboards(), boards(1));
}

#[test]
fn next_change_writes_again_and_clears_the_error() {
    let dir = Dir::new("db-next");
    let mut store = DashboardStore::at(file(&dir));
    read_only(&dir, || {
        assert_eq!(store.set(boards(1)), Ok(true));
        store.write_if_marked();
    });
    assert!(store.error().is_some());
    assert_eq!(store.set(boards(3)), Ok(true));
    assert!(store.write_if_marked());
    assert_eq!(store.error(), None);
    assert_eq!(DashboardStore::at(file(&dir)).dashboards(), boards(3));
}

#[test]
fn quit_writes_a_change_whose_write_failed() {
    let dir = Dir::new("db-quit");
    let mut store = DashboardStore::at(file(&dir));
    read_only(&dir, || {
        assert_eq!(store.set(boards(1)), Ok(true));
        store.write_if_marked();
        // The disk still fails at Quit: the caller gets the error.
        assert!(store.write_at_quit().is_some_and(|text| !text.is_empty()));
    });
    assert!(names(&dir).is_empty());
    assert_eq!(store.write_at_quit(), None);
    assert_eq!(DashboardStore::at(file(&dir)).dashboards(), boards(1));
}

#[test]
fn quit_with_nothing_to_store_writes_nothing() {
    let dir = Dir::new("db-quit-idle");
    let mut store = DashboardStore::at(file(&dir));
    assert_eq!(store.write_at_quit(), None);
    assert!(names(&dir).is_empty());
    assert_eq!(store.set(boards(1)), Ok(true));
    assert!(store.write_if_marked());
    assert_eq!(store.write_at_quit(), None);
    assert_eq!(store.writes(), 1);
    // A file that is not valid stays as it is.
    let mut store = store_with(&dir, "not valid");
    assert_eq!(store.write_at_quit(), None);
    assert_eq!(read(&dir), "not valid");
}

#[test]
fn try_again_writes_after_a_failed_write() {
    let dir = Dir::new("db-again");
    let mut store = DashboardStore::at(file(&dir));
    read_only(&dir, || {
        assert_eq!(store.set(boards(1)), Ok(true));
        store.write_if_marked();
    });
    store.try_again();
    assert!(store.write_if_marked());
    assert_eq!(store.error(), None);
    assert_eq!(DashboardStore::at(file(&dir)).dashboards(), boards(1));
    store.try_again();
    assert!(!store.write_if_marked(), "nothing to write again");
}

#[test]
fn selected_index_stays_inside_the_list() {
    let mut store = DashboardStore::default();
    assert_eq!(store.set(boards(3)), Ok(true));
    store.select(2);
    assert_eq!(store.set(boards(2)), Ok(true));
    assert_eq!(store.selected(), 1);
    store.select(9);
    assert_eq!(store.selected(), 1);
    assert_eq!(store.set(vec![]), Ok(true));
    assert_eq!(store.selected(), 0);
}

#[test]
fn can_add_is_at_limit_at_16_dashboards() {
    let mut store = DashboardStore::default();
    assert_eq!(store.set(boards(15)), Ok(true));
    assert_eq!(store.can_add(), CanAdd::Yes);
    assert_eq!(store.set(boards(16)), Ok(true));
    assert_eq!(store.can_add(), CanAdd::AtLimit);
}

#[test]
fn store_without_a_path_keeps_the_dashboards_in_memory() {
    let mut store = DashboardStore::default();
    assert_eq!(store.set(boards(2)), Ok(true));
    assert!(!store.write_if_marked());
    assert_eq!((store.dashboards().len(), store.writes()), (2, 0));
}

/// The two stores of one settings directory, each with its file.
fn both_stores(dir: &Dir) -> (SettingsStore, DashboardStore) {
    let mut settings = SettingsStore::new(
        AppSettings::default(),
        Some(dir.path().join("settings.toml")),
        None,
    );
    settings.update(|values| values.dismiss_hint("one"));
    let mut dashboards = DashboardStore::at(file(dir));
    assert_eq!(dashboards.set(boards(1)), Ok(true));
    assert!(dashboards.write_if_marked());
    (settings, dashboards)
}

#[test]
fn settings_file_keeps_its_bytes() {
    let dir = Dir::new("db-settings");
    let (_settings, mut dashboards) = both_stores(&dir);
    let settings = || std::fs::read(dir.path().join("settings.toml")).expect("settings");
    let before = settings();
    assert_eq!(dashboards.set(boards(4)), Ok(true));
    assert!(dashboards.write_if_marked());
    assert_eq!(settings(), before);
}

#[test]
fn dashboards_file_keeps_its_bytes_on_a_settings_change() {
    let dir = Dir::new("db-settings-change");
    let (mut settings, _dashboards) = both_stores(&dir);
    let before = read(&dir);
    settings.update(|values| values.dismiss_hint("two"));
    let text = std::fs::read_to_string(dir.path().join("settings.toml")).expect("settings");
    assert!(text.contains("two"), "{text}");
    assert_eq!(read(&dir), before);
}

#[test]
fn settings_toml_gets_no_dashboard_key() {
    let dir = Dir::new("db-settings-key");
    let _stores = both_stores(&dir);
    let text = std::fs::read_to_string(dir.path().join("settings.toml")).expect("settings");
    assert!(!text.contains("dashboard"), "{text}");
}
