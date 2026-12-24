mod support;

use nicecooling::dashboards::grid::FaultKind::{
    Covers, Field, NoSensor, OutsideGrid, TooManyCharts, TooManyDashboards, TooManyTiles,
    UnderMinimumSize,
};
use nicecooling::dashboards::grid::{
    Arrow, Fault, FaultKind, can_place, change_kind, check, drag_cells, edit_rows, first_free,
    free_cells, key_move, neighbor, resize, scroll_offset, sort_reading_order, tile_bounds,
};
use nicecooling::dashboards::{
    COLUMNS, Dashboard, Direction, Kind, MAX_CHART_TILES, MAX_DASHBOARDS, MAX_NAME_CHARS,
    MAX_ROW_SPAN, MAX_SPAN_MIN, MAX_TEXT_CHARS, MAX_TILES, ROWS, TextKind, Tile, TileLimit,
    TomlError, from_toml, to_toml,
};

/// A Tile at a place, valid but for its place.
fn tile(kind: Kind, col: usize, row: usize) -> Tile {
    let mut tile = Tile::new(kind);
    (tile.col, tile.row) = (col, row);
    if kind == Kind::Text {
        tile.text = "Radiators".to_owned();
    } else {
        tile.sensor = "nct6798_temp1".to_owned();
    }
    tile
}

fn board(tiles: Vec<Tile>) -> Dashboard {
    Dashboard {
        name: "Main loop".to_owned(),
        tiles,
    }
}

/// The one Tile of a file with `body` as its fields.
fn one_tile(body: &str) -> Result<Tile, TomlError> {
    let text =
        format!("schema_version = 1\n[[dashboards]]\nname = \"A\"\n[[dashboards.tiles]]\n{body}\n");
    from_toml(&text).map(|mut boards| boards.remove(0).tiles.remove(0))
}

fn is_parse_error<T: std::fmt::Debug>(result: Result<T, TomlError>, part: &str) {
    match result {
        Err(TomlError::Parse(text)) => assert!(text.contains(part), "{part} is not in: {text}"),
        other => panic!("no parse error: {other:?}"),
    }
}

const PLACE: &str = "col = 0\nrow = 0\ncol_span = 3\nrow_span = 3";

#[test]
fn limits_are_16_48_12_and_64() {
    assert_eq!(
        (MAX_DASHBOARDS, MAX_TILES, MAX_CHART_TILES, ROWS),
        (16, 48, 12, 64)
    );
    assert_eq!((COLUMNS, MAX_ROW_SPAN), (12, 8));
    assert_eq!(
        (MAX_NAME_CHARS, MAX_TEXT_CHARS, MAX_SPAN_MIN),
        (40, 200, 1440)
    );
}

#[test]
fn kind_size_table() {
    for (kind, min, default) in [
        (Kind::Value, (2, 1), (3, 1)),
        (Kind::Gauge, (2, 2), (3, 3)),
        (Kind::Bar, (2, 1), (4, 1)),
        (Kind::Chart, (3, 2), (6, 3)),
        (Kind::Text, (1, 1), (4, 1)),
    ] {
        assert_eq!(kind.min_size(), min, "{kind:?}");
        assert_eq!(kind.default_size(), default, "{kind:?}");
    }
}

#[test]
fn toml_roundtrip_one_tile_of_each_kind() {
    let mut value = tile(Kind::Value, 0, 0);
    value.title = "Radiator \"out\"".to_owned();
    value.decimals = 2;
    let mut gauge = tile(Kind::Gauge, 3, 0);
    (gauge.min, gauge.max) = (-20.5, 450.0);
    gauge.warning = Some(TileLimit {
        direction: Direction::Below,
        value: 260.25,
    });
    gauge.alarm = Some(TileLimit {
        direction: Direction::Above,
        value: 400.0,
    });
    let bar = tile(Kind::Bar, 6, 0);
    let mut chart = tile(Kind::Chart, 0, 3);
    chart.span_min = 1440;
    let mut text = tile(Kind::Text, 0, 6);
    text.style = TextKind::Heading;
    text.text = "Two\nlines".to_owned();
    let boards = vec![
        board(vec![value, gauge, bar, chart, text]),
        Dashboard::default(),
    ];
    let toml = to_toml(&boards).expect("text");
    assert_eq!(from_toml(&toml), Ok(boards), "{toml}");
    let none = to_toml(&[]).expect("text");
    assert_eq!(from_toml(&none), Ok(vec![]), "{none}");
}

#[test]
fn fields_left_out_take_their_defaults() {
    let chart = one_tile(&format!("kind = \"chart\"\n{PLACE}\nsensor = \"a\"")).expect("chart");
    assert_eq!((chart.title.as_str(), chart.decimals), ("", 0));
    assert_eq!(
        (chart.span_min, chart.warning, chart.alarm),
        (60, None, None)
    );
    let text = one_tile(&format!("kind = \"text\"\n{PLACE}\ntext = \"a\"")).expect("text");
    assert_eq!(text.style, TextKind::Note);
    // The valid check names a missing sensor and a missing text.
    let text = one_tile(&format!("kind = \"text\"\n{PLACE}")).expect("text");
    assert_eq!(text.text, "");
    let value = one_tile(&format!("kind = \"value\"\n{PLACE}")).expect("value");
    assert_eq!(value.sensor, "");
}

#[test]
fn gauge_without_min_and_max_has_0_to_100() {
    let gauge = one_tile(&format!("kind = \"gauge\"\n{PLACE}\nsensor = \"a\"")).expect("gauge");
    assert_eq!((gauge.min, gauge.max), (0.0, 100.0));
}

#[test]
fn unused_fields_are_not_written() {
    let toml = to_toml(&[board(vec![tile(Kind::Chart, 0, 0)])]).expect("text");
    for field in ["min =", "max =", "text", "style"] {
        assert!(!toml.contains(&format!("\n{field}")), "{field} in {toml}");
    }
    assert!(toml.contains("span_min = 60"), "{toml}");
}

#[test]
fn used_field_with_its_default_is_written() {
    let toml = to_toml(&[board(vec![tile(Kind::Gauge, 0, 0)])]).expect("text");
    for line in ["title = \"\"", "decimals = 0", "min = 0.0", "max = 100.0"] {
        assert!(toml.lines().any(|l| l == line), "{line} not in {toml}");
    }
}

#[test]
fn limit_that_is_off_is_not_written() {
    let mut gauge = tile(Kind::Gauge, 0, 0);
    gauge.alarm = Some(TileLimit {
        direction: Direction::Below,
        value: 250.0,
    });
    let toml = to_toml(&[board(vec![gauge])]).expect("text");
    assert!(!toml.contains("warning"), "{toml}");
    assert!(toml.contains("alarm"), "{toml}");
}

#[test]
fn text_tile_has_no_sensor_field() {
    let toml = to_toml(&[board(vec![tile(Kind::Text, 0, 0)])]).expect("text");
    for field in ["sensor", "title", "decimals", "warning", "alarm"] {
        assert!(!toml.contains(field), "{field} in {toml}");
    }
}

#[test]
fn unknown_key_is_ignored() {
    let known = format!("kind = \"value\"\n{PLACE}\nsensor = \"a\"");
    let tile = one_tile(&known);
    assert!(tile.is_ok());
    // A key of no version, and a field of another kind.
    assert_eq!(one_tile(&format!("{known}\ncolor = \"red\"")), tile);
    assert_eq!(one_tile(&format!("{known}\nspan_min = 5\nmax = 7")), tile);
}

#[test]
fn negative_minimum_is_valid() {
    let gauge = one_tile(&format!(
        "kind = \"gauge\"\n{PLACE}\nsensor = \"a\"\nmin = -20\nmax = 60\n\
         warning = {{ direction = \"below\", value = -5 }}"
    ))
    .expect("gauge");
    assert_eq!((gauge.min, gauge.max), (-20.0, 60.0));
    assert_eq!(gauge.warning.map(|limit| limit.value), Some(-5.0));
}

#[test]
fn text_that_is_not_toml_is_a_parse_error() {
    is_parse_error(from_toml("this is no TOML"), "");
    is_parse_error(from_toml("schema_version = 1\n[[dashboards"), "");
}

#[test]
fn missing_schema_version_is_a_parse_error() {
    is_parse_error(from_toml(""), "schema_version");
    is_parse_error(from_toml("schema_version = 0"), "schema_version");
    is_parse_error(from_toml("schema_version = -1"), "schema_version");
    is_parse_error(from_toml("schema_version = \"1\""), "schema_version");
}

#[test]
fn unknown_kind_is_a_parse_error() {
    is_parse_error(
        one_tile(&format!("kind = \"image\"\n{PLACE}\nsensor = \"a\"")),
        "image",
    );
    is_parse_error(
        one_tile(&format!("kind = \"text\"\n{PLACE}\nstyle = \"big\"")),
        "big",
    );
    is_parse_error(
        one_tile(&format!(
            "kind = \"bar\"\n{PLACE}\nalarm = {{ direction = \"at\", value = 1 }}"
        )),
        "at",
    );
}

#[test]
fn tile_without_col_is_a_parse_error() {
    is_parse_error(
        one_tile("kind = \"value\"\nrow = 0\ncol_span = 3\nrow_span = 1"),
        "col",
    );
    is_parse_error(one_tile(PLACE), "kind");
    is_parse_error(
        one_tile("kind = \"value\"\ncol = -1\nrow = 0\ncol_span = 3\nrow_span = 1"),
        "",
    );
    is_parse_error(
        one_tile("kind = \"value\"\ncol = \"0\"\nrow = 0\ncol_span = 3\nrow_span = 1"),
        "",
    );
}

#[test]
fn tiles_keep_the_order_of_the_file() {
    let boards = vec![board(vec![
        tile(Kind::Value, 0, 4),
        tile(Kind::Value, 0, 0),
        tile(Kind::Value, 0, 2),
    ])];
    let read = from_toml(&to_toml(&boards).expect("text")).expect("boards");
    let rows: Vec<usize> = read[0].tiles.iter().map(|tile| tile.row).collect();
    assert_eq!(rows, [4, 0, 2]);
}

#[test]
fn schema_version_2_with_an_unknown_kind_is_newer() {
    let text = format!(
        "schema_version = 2\n[[dashboards]]\n[[dashboards.tiles]]\nkind = \"image\"\n{PLACE}"
    );
    assert_eq!(from_toml(&text), Err(TomlError::Newer));
}

fn sized(kind: Kind, place: (usize, usize), size: (usize, usize)) -> Tile {
    let mut tile = tile(kind, place.0, place.1);
    (tile.col_span, tile.row_span) = size;
    tile
}

/// A Tile of 3x1.
fn value(col: usize, row: usize) -> Tile {
    tile(Kind::Value, col, row)
}

fn check_tiles(tiles: Vec<Tile>) -> Result<(), Fault> {
    check(&[board(tiles)])
}

fn fault(dashboard: usize, tile: Option<usize>, kind: FaultKind) -> Result<(), Fault> {
    Err(Fault {
        dashboard,
        tile,
        kind,
    })
}

/// `count` value Tiles of 3x1 from row 0, four in a row.
fn values(count: usize) -> Vec<Tile> {
    (0..count).map(|n| value(n % 4 * 3, n / 4)).collect()
}

/// `count` chart Tiles of 3x2 from row 0, four in a row.
fn charts(count: usize) -> Vec<Tile> {
    (0..count)
        .map(|n| sized(Kind::Chart, (n % 4 * 3, n / 4 * 2), (3, 2)))
        .collect()
}

/// Tiles of 12x8 that fill every row.
fn full_grid() -> Vec<Tile> {
    (0..8)
        .map(|n| sized(Kind::Value, (0, n * 8), (12, 8)))
        .collect()
}

#[test]
fn tile_past_column_12_is_a_fault() {
    let outside = |tile| assert_eq!(check_tiles(vec![tile]), fault(1, Some(1), OutsideGrid));
    outside(value(10, 0));
    outside(value(12, 0));
    outside(value(0, 64));
    outside(sized(Kind::Value, (0, 60), (3, 5)));
    assert_eq!(check_tiles(vec![value(9, 63)]), Ok(()));
}

#[test]
fn two_tiles_on_one_cell_is_a_fault() {
    assert_eq!(
        check_tiles(vec![value(0, 0), value(2, 0)]),
        fault(1, Some(2), Covers(1))
    );
    assert_eq!(check_tiles(vec![value(0, 0), value(3, 0)]), Ok(()));
}

#[test]
fn tile_under_its_minimum_size_is_a_fault() {
    for kind in Kind::ALL {
        let (columns, rows) = kind.min_size();
        assert_eq!(
            check_tiles(vec![sized(kind, (0, 0), (columns, rows))]),
            Ok(())
        );
        for (columns, rows) in [(columns - 1, rows), (columns, rows - 1)] {
            if columns > 0 && rows > 0 {
                assert_eq!(
                    check_tiles(vec![sized(kind, (0, 0), (columns, rows))]),
                    fault(1, Some(1), UnderMinimumSize),
                    "{kind:?}"
                );
            }
        }
    }
}

#[test]
fn seventeen_dashboards_is_a_fault() {
    assert_eq!(check(&vec![board(vec![]); 16]), Ok(()));
    assert_eq!(
        check(&vec![board(vec![]); 17]),
        fault(0, None, TooManyDashboards)
    );
}

#[test]
fn forty_nine_tiles_is_a_fault() {
    assert_eq!(check_tiles(values(48)), Ok(()));
    assert_eq!(check_tiles(values(49)), fault(1, None, TooManyTiles));
}

#[test]
fn thirteen_chart_tiles_is_a_fault() {
    assert_eq!(check_tiles(charts(12)), Ok(()));
    assert_eq!(check_tiles(charts(13)), fault(1, None, TooManyCharts));
}

#[test]
fn tile_without_a_sensor_is_a_fault() {
    let mut tile = value(0, 0);
    tile.sensor.clear();
    assert_eq!(check_tiles(vec![tile]), fault(1, Some(1), NoSensor));
}

#[test]
fn maximum_not_above_the_minimum_is_a_fault() {
    for (min, max) in [
        (30.0, 20.0),
        (5.0, 5.0),
        (0.0, f64::NAN),
        (f64::NEG_INFINITY, 1.0),
    ] {
        let mut gauge = tile(Kind::Gauge, 0, 0);
        (gauge.min, gauge.max) = (min, max);
        assert_eq!(check_tiles(vec![gauge]), fault(1, Some(1), Field("max")));
    }
}

#[test]
fn name_of_41_characters_is_a_fault() {
    let named = |name: String| {
        check(&[Dashboard {
            name,
            tiles: vec![],
        }])
    };
    // 40 characters of two bytes each.
    assert_eq!(named("è".repeat(40)), Ok(()));
    assert_eq!(named("a".repeat(41)), fault(1, None, Field("name")));
    assert_eq!(named(String::new()), fault(1, None, Field("name")));
}

#[test]
fn every_field_out_of_its_range_is_a_fault() {
    let limit = Some(TileLimit {
        direction: Direction::Above,
        value: f64::INFINITY,
    });
    let faulty = |name: &'static str, change: &dyn Fn(&mut Tile)| {
        let mut tile = tile(Kind::Chart, 0, 0);
        change(&mut tile);
        assert_eq!(
            check_tiles(vec![tile]),
            fault(1, Some(1), Field(name)),
            "{name}"
        );
    };
    faulty("col_span", &|tile| tile.col_span = 13);
    faulty("row_span", &|tile| tile.row_span = 9);
    faulty("row_span", &|tile| tile.row_span = 0);
    faulty("title", &|tile| tile.title = "a".repeat(41));
    faulty("decimals", &|tile| tile.decimals = 4);
    faulty("span_min", &|tile| tile.span_min = 0);
    faulty("span_min", &|tile| tile.span_min = 1441);
    faulty("warning", &|tile| tile.warning = limit);
    faulty("alarm", &|tile| tile.alarm = limit);
    for (text, valid) in [(0, false), (1, true), (200, true), (201, false)] {
        let mut note = tile(Kind::Text, 0, 0);
        note.text = "a".repeat(text);
        assert_eq!(check_tiles(vec![note]).is_ok(), valid, "{text} characters");
    }
}

#[test]
fn count_of_dashboards_is_checked_before_a_tile() {
    let bad = board(vec![value(11, 0)]);
    assert_eq!(check(&vec![bad; 17]), fault(0, None, TooManyDashboards));
}

#[test]
fn fault_numbers_follow_the_order_of_the_list() {
    // The Tile at row 0 is the third one of the list and the first one in reading order.
    let tiles = vec![value(0, 2), value(0, 1), value(11, 0)];
    assert_eq!(
        check(&[board(vec![]), board(tiles)]),
        fault(2, Some(3), OutsideGrid)
    );
}

#[test]
fn first_free_place_next_to_a_gauge() {
    let tiles = [tile(Kind::Gauge, 0, 0)];
    assert_eq!(first_free(&tiles, 3, 1), Some((3, 0)));
}

#[test]
fn first_free_place_skips_a_full_row() {
    let tiles = [value(0, 0), value(3, 0), value(6, 0)];
    assert_eq!(first_free(&tiles, 6, 3), Some((0, 1)));
    assert_eq!(first_free(&tiles, 3, 1), Some((9, 0)));
}

#[test]
fn no_free_place_in_64_rows() {
    let mut tiles = full_grid();
    assert_eq!(first_free(&tiles, 1, 1), None);
    tiles[7].row_span = 7;
    assert_eq!(first_free(&tiles, 12, 1), Some((0, 63)));
    assert_eq!(first_free(&tiles, 1, 2), None);
}

#[test]
fn move_by_one_cell() {
    let tiles = [value(0, 0)];
    assert!(can_place(&tiles, Some(0), (1, 0), 3, 1));
    assert!(!can_place(&tiles, None, (1, 0), 3, 1));
}

#[test]
fn move_onto_a_tile_is_not_made() {
    let tiles = [value(0, 0), value(6, 0)];
    assert!(!can_place(&tiles, Some(1), (2, 0), 3, 1));
    assert!(!can_place(&tiles, Some(1), (10, 0), 3, 1));
    assert!(can_place(&tiles, Some(1), (3, 0), 3, 1));
}

#[test]
fn key_move_takes_the_next_cell_when_it_is_free() {
    let tiles = [value(4, 3)];
    assert_eq!(key_move(&tiles, 0, Arrow::Right), Some((5, 3)));
    assert_eq!(key_move(&tiles, 0, Arrow::Left), Some((3, 3)));
    assert_eq!(key_move(&tiles, 0, Arrow::Up), Some((4, 2)));
    assert_eq!(key_move(&tiles, 0, Arrow::Down), Some((4, 4)));
}

#[test]
fn key_move_goes_over_a_neighbor() {
    let tiles = [value(0, 0), value(3, 0)];
    assert_eq!(key_move(&tiles, 0, Arrow::Right), Some((6, 0)));
}

#[test]
fn key_move_with_no_free_place_changes_nothing() {
    let tiles = [value(0, 0), value(3, 0), value(6, 0), value(9, 0)];
    assert_eq!(key_move(&tiles, 0, Arrow::Right), None);
    assert_eq!(key_move(&tiles, 0, Arrow::Left), None);
    assert_eq!(key_move(&tiles, 0, Arrow::Up), None);
}

#[test]
fn key_move_goes_below_a_wide_tile() {
    let tiles = [value(0, 0), sized(Kind::Value, (0, 1), (12, 1))];
    assert_eq!(key_move(&tiles, 0, Arrow::Down), Some((0, 2)));
}

#[test]
fn resize_stops_at_a_neighbor() {
    let tiles = [value(0, 0), value(4, 0)];
    assert_eq!(resize(&tiles, 0, 7, 1), (4, 1));
    // The neighbor stops the columns only.
    assert_eq!(resize(&tiles, 0, 7, 3), (4, 3));
}

#[test]
fn resize_stops_at_the_minimum_size() {
    let tiles = [tile(Kind::Gauge, 0, 0)];
    assert_eq!(resize(&tiles, 0, 1, 0), (2, 2));
}

#[test]
fn resize_stops_at_8_rows() {
    let tiles = [tile(Kind::Chart, 0, 0)];
    assert_eq!(resize(&tiles, 0, 6, 15), (6, 8));
}

#[test]
fn resize_stops_at_the_right_edge() {
    let tiles = [sized(Kind::Value, (10, 0), (2, 1))];
    assert_eq!(resize(&tiles, 0, 3, 1), (2, 1));
}

#[test]
fn resize_stops_at_the_last_row() {
    let tiles = [value(0, 62)];
    assert_eq!(resize(&tiles, 0, 3, 8), (3, 2));
}

#[test]
fn kind_change_grows_to_the_minimum() {
    let tiles = [sized(Kind::Value, (0, 0), (2, 1)), value(3, 0)];
    let chart = change_kind(&tiles, 0, Kind::Chart).expect("a place");
    assert_eq!(chart.kind, Kind::Chart);
    assert_eq!((chart.col, chart.row), (0, 0));
    assert_eq!((chart.col_span, chart.row_span), (3, 2));
    assert_eq!(chart.sensor, "nct6798_temp1");
}

#[test]
fn kind_change_with_no_room_moves_the_tile() {
    let tiles = [sized(Kind::Value, (0, 0), (2, 1)), value(0, 1)];
    let chart = change_kind(&tiles, 0, Kind::Chart).expect("a place");
    assert_eq!((chart.col, chart.row), (3, 0));
    assert_eq!((chart.col_span, chart.row_span), (3, 2));
}

#[test]
fn kind_change_with_no_free_place_is_refused() {
    let mut tiles = full_grid();
    tiles[7].row_span = 7;
    tiles.push(sized(Kind::Value, (0, 63), (2, 1)));
    assert_eq!(change_kind(&tiles, 8, Kind::Chart), None);
    assert!(change_kind(&tiles, 8, Kind::Bar).is_some());
}

#[test]
fn reading_order_is_row_then_column() {
    let mut tiles = vec![value(6, 0), value(0, 1), value(0, 0)];
    sort_reading_order(&mut tiles);
    let places: Vec<_> = tiles.iter().map(|tile| (tile.col, tile.row)).collect();
    assert_eq!(places, [(0, 0), (6, 0), (0, 1)]);
}

#[test]
fn right_at_the_last_tile_changes_nothing() {
    let tiles = [value(0, 0), value(3, 0), value(0, 1)];
    assert_eq!(neighbor(&tiles, Some(1), Arrow::Right), Some(2));
    assert_eq!(neighbor(&tiles, Some(2), Arrow::Right), Some(2));
    assert_eq!(neighbor(&tiles, Some(0), Arrow::Left), Some(0));
    assert_eq!(neighbor(&tiles, Some(1), Arrow::Down), Some(1));
    assert_eq!(neighbor(&tiles, Some(1), Arrow::Up), Some(1));
}

#[test]
fn arrow_with_no_selection_gives_the_first_tile() {
    let tiles = [value(0, 0), value(3, 0)];
    for arrow in [Arrow::Left, Arrow::Right, Arrow::Up, Arrow::Down] {
        assert_eq!(neighbor(&tiles, None, arrow), Some(0));
        assert_eq!(neighbor(&[], None, arrow), None);
    }
}

#[test]
fn down_takes_the_tile_that_shares_a_column() {
    let tiles = [
        value(3, 0),
        value(0, 1),
        sized(Kind::Value, (4, 1), (6, 1)),
        value(3, 4),
    ];
    assert_eq!(neighbor(&tiles, Some(0), Arrow::Down), Some(2));
    assert_eq!(neighbor(&tiles, Some(2), Arrow::Up), Some(0));
    assert_eq!(neighbor(&tiles, Some(3), Arrow::Up), Some(2));
}

#[test]
fn down_with_two_tiles_takes_the_lowest_column() {
    let tiles = [sized(Kind::Value, (0, 0), (6, 1)), value(0, 1), value(3, 1)];
    assert_eq!(neighbor(&tiles, Some(0), Arrow::Down), Some(1));
}

fn near(actual: (f32, f32, f32, f32), expected: (f32, f32, f32, f32)) {
    let pairs = [
        (actual.0, expected.0),
        (actual.1, expected.1),
        (actual.2, expected.2),
        (actual.3, expected.3),
    ];
    assert!(
        pairs.iter().all(|(a, b)| (a - b).abs() < 0.05),
        "{actual:?} is not {expected:?}"
    );
}

#[test]
fn geometry_at_1100_px() {
    near(
        tile_bounds(&tile(Kind::Gauge, 0, 0), 832.0),
        (0.0, 0.0, 199.0, 204.0),
    );
    near(
        tile_bounds(&sized(Kind::Text, (1, 2), (1, 1)), 832.0),
        (70.333, 144.0, 58.333, 60.0),
    );
    near(
        tile_bounds(&tile(Kind::Chart, 6, 0), 832.0),
        (422.0, 0.0, 410.0, 204.0),
    );
}

#[test]
fn geometry_at_1920_px() {
    near(
        tile_bounds(&tile(Kind::Gauge, 3, 1), 1652.0),
        (416.0, 72.0, 404.0, 204.0),
    );
    near(
        tile_bounds(&sized(Kind::Text, (0, 0), (1, 1)), 1652.0),
        (0.0, 0.0, 126.667, 60.0),
    );
}

#[test]
fn drag_of_150_px_is_2_columns() {
    assert_eq!(drag_cells(150.0, 0.0, 832.0), (2, 0));
    assert_eq!(drag_cells(-150.0, 0.0, 832.0), (-2, 0));
    assert_eq!(drag_cells(30.0, 30.0, 832.0), (0, 0));
}

#[test]
fn drag_of_80_px_down_is_1_row() {
    assert_eq!(drag_cells(0.0, 80.0, 832.0), (0, 1));
    assert_eq!(drag_cells(0.0, -80.0, 1652.0), (0, -1));
}

#[test]
fn offset_shows_a_tile_below_the_view() {
    assert_eq!(scroll_offset(864.0, 924.0, 0.0, 576.0), 348.0);
    // A Tile above the view, and a Tile that is higher than the view.
    assert_eq!(scroll_offset(72.0, 132.0, 348.0, 576.0), 72.0);
    assert_eq!(scroll_offset(144.0, 708.0, 0.0, 500.0), 144.0);
}

#[test]
fn offset_stays_for_a_tile_in_the_view() {
    assert_eq!(scroll_offset(360.0, 420.0, 200.0, 576.0), 200.0);
    assert_eq!(scroll_offset(0.0, 60.0, 0.0, 576.0), 0.0);
}

#[test]
fn edit_mode_shows_8_rows_below_the_last_tile() {
    assert_eq!(edit_rows(&[tile(Kind::Gauge, 0, 0), value(3, 0)]), 11);
    assert_eq!(edit_rows(&[]), 8);
}

#[test]
fn free_cells_are_the_cells_that_no_tile_covers() {
    let tiles = [tile(Kind::Gauge, 0, 0), value(11 - 2, 1), value(0, 60)];
    let cells = free_cells(&tiles, 11);
    let expected: Vec<_> = (0..11)
        .flat_map(|row| (0..12).map(move |col| (col, row)))
        .filter(|place| can_place(&tiles, None, *place, 1, 1))
        .collect();
    assert_eq!(cells, expected);
    assert_eq!(cells.len(), 11 * 12 - 9 - 3);
    assert_eq!(free_cells(&[], 8).len(), 96);
}

#[test]
fn edit_rows_stop_at_row_63() {
    assert_eq!(edit_rows(&[value(0, 60)]), 64);
}
