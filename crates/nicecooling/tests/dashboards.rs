mod support;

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
    let text = format!(
        "schema_version = 1\n[[dashboards]]\nname = \"A\"\n[[dashboards.tiles]]\n{body}\n"
    );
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
    assert_eq!((chart.span_min, chart.warning, chart.alarm), (60, None, None));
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
