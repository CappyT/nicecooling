mod support;

use nicecooling::dashboards::{Direction, Kind, TextKind, Tile, TileLimit};
use nicecooling::i18n::{DE, EN, FR, IT, Locale};
use nicecooling::model::{AppState, FLAG_NO_VALUE, Link};
use nicecooling::screens::dashboards::{
    LimitState, NumberStyle, TileColor, TileIcon, TileView, default_decimals, default_range,
    fit_factor, fit_number, free_width, last_values_line, ring_diameter,
};
use nicecooling::screens::format::clock;
use nicecooling::screens::{Feedback, ScreenInput};
use nicecooling::widgets::ring_gauge::arc_points;
use support::fixtures::{LEAKSHIELD, NOW_US, full, sensor};

const WATER: &str = "nct6798_temp1";
const FAN: &str = "nct6798_fan6";

fn tile(kind: Kind, sensor: &str) -> Tile {
    Tile {
        sensor: sensor.to_owned(),
        ..Tile::new(kind)
    }
}

fn sized(kind: Kind, sensor: &str, col_span: usize, row_span: usize) -> Tile {
    Tile {
        col_span,
        row_span,
        ..tile(kind, sensor)
    }
}

fn with_input<T>(state: &AppState, locale: Locale, f: impl FnOnce(&ScreenInput<'_>) -> T) -> T {
    f(&ScreenInput {
        state,
        now_us: NOW_US + 1_000_000,
        locale,
        down_since_us: None,
        feedback: &Feedback::default(),
    })
}

fn view_in(state: &AppState, tile: &Tile, locale: Locale) -> TileView {
    with_input(state, locale, |input| TileView::build(tile, input, None))
}

fn view(state: &AppState, tile: &Tile) -> TileView {
    view_in(state, tile, EN)
}

/// Set the live value of a sensor.
fn set_value(state: &mut AppState, id: &str, value: f64) {
    for sample in [&mut state.sensors, &mut state.last_sensors] {
        let sample = sample.as_mut().expect("values");
        sample.sensors.retain(|row| row.0 != id);
        sample.sensors.push((id.to_owned(), value, 0));
    }
}

/// The live state with one more sensor.
fn with_sensor(id: &str, unit: &str, origin: &str, value: f64) -> AppState {
    let mut state = full();
    let info = sensor(id, id, "other", unit, origin, "");
    state.snapshot.sensors.insert(id.to_owned(), info);
    set_value(&mut state, id, value);
    state
}

#[test]
fn title_follows_the_sensor_name() {
    let mut state = full();
    let tile = tile(Kind::Value, WATER);
    assert_eq!(
        view(&state, &tile).title.as_deref(),
        Some("Water temperature")
    );
    state.snapshot.sensors.get_mut(WATER).expect("sensor").name = "Loop water".into();
    assert_eq!(view(&state, &tile).title.as_deref(), Some("Loop water"));
}

#[test]
fn own_title_wins_over_the_sensor_name() {
    let mut tile = tile(Kind::Value, WATER);
    tile.title = "Radiator out".into();
    assert_eq!(view(&full(), &tile).title.as_deref(), Some("Radiator out"));
}

#[test]
fn value_with_1_and_2_decimals() {
    let mut tile = tile(Kind::Value, WATER);
    tile.decimals = 1;
    assert_eq!(view(&full(), &tile).number, "31.4");
    tile.decimals = 2;
    assert_eq!(view(&full(), &tile).number, "31.40");
}

#[test]
fn thousands_are_grouped() {
    assert_eq!(view(&full(), &tile(Kind::Value, FAN)).number, "2\u{a0}840");
}

#[test]
fn italian_has_a_decimal_comma() {
    let mut tile = tile(Kind::Value, WATER);
    tile.decimals = 1;
    let view = view_in(&full(), &tile, IT);
    assert_eq!((view.number.as_str(), view.unit.as_str()), ("31,4", "°C"));
}

#[test]
fn number_and_unit_are_two_texts() {
    let view = view(&full(), &tile(Kind::Value, FAN));
    assert_eq!(
        (view.number.as_str(), view.unit.as_str()),
        ("2\u{a0}840", "rpm")
    );
    assert_eq!(view.value, Some(2840.0));
}

#[test]
fn default_decimals_by_unit() {
    for unit in ["degC", "V", "A", "W", "mbar/min"] {
        assert_eq!(default_decimals(unit), 1, "{unit}");
    }
    for unit in ["rpm", "l/h", "mbar", "%", "", "bar"] {
        assert_eq!(default_decimals(unit), 0, "{unit}");
    }
}

#[test]
fn default_range_by_unit() {
    for (unit, max) in [
        ("%", 100.0),
        ("degC", 100.0),
        ("rpm", 3000.0),
        ("l/h", 300.0),
        ("mbar", 450.0),
        ("V", 100.0),
    ] {
        assert_eq!(default_range(unit), (0.0, max), "{unit}");
    }
}

fn pressure() -> String {
    format!("{LEAKSHIELD}_pressure")
}

#[test]
fn fraction_of_298_in_0_to_450_is_66_percent() {
    let mut gauge = tile(Kind::Gauge, &pressure());
    gauge.max = 450.0;
    let fraction = view(&full(), &gauge).fraction.expect("a fraction");
    assert!((fraction - 0.662).abs() < 0.001, "{fraction}");
    assert_eq!(
        view(&full(), &tile(Kind::Value, &pressure())).fraction,
        None
    );
}

#[test]
fn fraction_stays_between_0_and_1() {
    let mut state = full();
    let mut gauge = tile(Kind::Gauge, &pressure());
    gauge.max = 450.0;
    set_value(&mut state, &pressure(), 500.0);
    let over = view(&state, &gauge);
    assert_eq!((over.fraction, over.number.as_str()), (Some(1.0), "500"));
    let mut bar = tile(Kind::Bar, WATER);
    (bar.min, bar.max, bar.decimals) = (20.0, 60.0, 1);
    set_value(&mut state, WATER, 18.5);
    let under = view(&state, &bar);
    assert_eq!((under.fraction, under.number.as_str()), (Some(0.0), "18.5"));
}

#[test]
fn value_tile_of_2_rows_has_the_numeral_style() {
    let style = |rows| view(&full(), &sized(Kind::Value, FAN, 3, rows)).style;
    assert_eq!(style(1), NumberStyle::Value);
    assert_eq!(style(2), NumberStyle::Numeral);
}

/// DESIGN.md, "Typography": `tile-value` and `numeral`.
#[test]
fn small_and_large_numbers_have_one_weight() {
    let extra_bold = gpui::FontWeight(800.);
    assert_eq!(NumberStyle::Value.text(), (16., 22., extra_bold));
    assert_eq!(NumberStyle::Numeral.text(), (28., 32., extra_bold));
}

#[test]
fn gauge_under_3x3_has_the_value_style() {
    let style = |columns, rows| view(&full(), &sized(Kind::Gauge, FAN, columns, rows)).style;
    assert_eq!(style(2, 2), NumberStyle::Value);
    assert_eq!(style(3, 2), NumberStyle::Value);
    assert_eq!(style(2, 3), NumberStyle::Value);
    assert_eq!(style(3, 3), NumberStyle::Numeral);
}

#[test]
fn derived_sensor_shows_its_value() {
    let state = with_sensor("derived_1", "degC", "derived", 14.0);
    assert_eq!(view(&state, &tile(Kind::Value, "derived_1")).number, "14");
}

#[test]
fn sensor_of_an_unknown_origin_shows_its_value() {
    let state = with_sensor("new_1", "lx", "a-later-origin", 7.0);
    let view = view(&state, &tile(Kind::Value, "new_1"));
    assert_eq!((view.number.as_str(), view.unit.as_str()), ("7", "lx"));
}

#[test]
fn calibrated_flow_shows_115_l_h() {
    let view = view(&full(), &tile(Kind::Value, "loop_1_flow"));
    assert_eq!((view.number.as_str(), view.unit.as_str()), ("115", "L/h"));
}

#[test]
fn free_width_of_each_kind() {
    assert_eq!(free_width(Kind::Value, 104.7, 0.0), 104.7);
    assert_eq!(free_width(Kind::Bar, 104.7, 0.0), 104.7);
    assert_eq!(free_width(Kind::Chart, 175.0, 0.0), 150.0);
    // The inside of a gauge of 2x2 and of 3x3 at the minimum window.
    let (small, large) = (ring_diameter(104.7, 116.0), ring_diameter(175.0, 188.0));
    assert_eq!((small, large), (96.0, 168.0));
    assert_eq!(free_width(Kind::Gauge, 104.7, small), 72.0);
    assert_eq!(free_width(Kind::Gauge, 175.0, large), 136.0);
    assert_eq!(ring_diameter(500.0, 500.0), 240.0);
}

/// The widths of the design table for a number text with its unit, by its count of decimals.
fn table(widths: [f32; 4]) -> impl Fn(&str) -> f32 {
    move |text: &str| {
        let decimals = text
            .split_once(['.', ','])
            .map_or(0, |(_, after)| after.len());
        widths[decimals]
    }
}

#[test]
fn speed_2840_with_3_decimals_shows_2_decimals_in_2x1() {
    let widths = table([72.2, 86.8, 97.1, 107.5]);
    let (text, factor) = fit_number(EN, 2840.0, 3, 104.7, widths);
    assert_eq!((text.as_str(), factor), ("2\u{a0}840.00", 1.0));
}

#[test]
fn pressure_change_with_3_decimals_shows_1_decimal_in_2x1() {
    let widths = [88.6, 103.3, 113.6, 123.9];
    let (text, factor) = fit_number(EN, -12.345, 3, 104.7, table(widths));
    assert_eq!((text.as_str(), factor), ("-12.3", 1.0));
    assert_eq!(fit_number(DE, -12.345, 3, 104.7, table(widths)).0, "-12,3");
}

#[test]
fn number_that_fits_keeps_its_decimals() {
    let widths = table([72.2, 86.8, 97.1, 107.5]);
    let (text, factor) = fit_number(EN, 2840.0, 3, 224.7, widths);
    assert_eq!((text.as_str(), factor), ("2\u{a0}840.000", 1.0));
}

#[test]
fn eight_digits_keep_every_digit_and_get_a_factor_below_1() {
    let widths = table([117.8, 132.4, 142.8, 153.1]);
    let (text, factor) = fit_number(EN, 12_345_678.0, 3, 104.7, widths);
    assert_eq!(text, "12\u{a0}345\u{a0}678");
    assert!((factor - 0.888).abs() < 0.001, "{factor}");
}

fn limit(direction: Direction, value: f64) -> Option<TileLimit> {
    Some(TileLimit { direction, value })
}

/// A Tile on the water temperature with the limits above 35 and above 40.
fn limited(kind: Kind, col_span: usize, row_span: usize) -> Tile {
    Tile {
        decimals: 1,
        warning: limit(Direction::Above, 35.0),
        alarm: limit(Direction::Above, 40.0),
        ..sized(kind, WATER, col_span, row_span)
    }
}

fn at(value: f64) -> AppState {
    let mut state = full();
    set_value(&mut state, WATER, value);
    state
}

#[test]
fn value_36_2_is_over_the_warning_limit_above_35() {
    let view = view(&at(36.2), &limited(Kind::Value, 3, 1));
    assert_eq!(view.limit, LimitState::Warning);
    assert_eq!(view.icon, Some(TileIcon::Warning));
}

#[test]
fn alarm_limit_wins_over_the_warning_limit() {
    let view = view(&at(41.0), &limited(Kind::Value, 3, 1));
    assert_eq!(view.limit, LimitState::Alarm);
    assert_eq!(view.icon, Some(TileIcon::Alarm));
}

#[test]
fn value_equal_to_the_limit_is_not_over_it() {
    let view = view(&at(35.0), &limited(Kind::Value, 3, 1));
    assert_eq!((view.limit, view.icon), (LimitState::None, None));
}

#[test]
fn value_142_is_under_the_alarm_limit_below_250() {
    let mut state = full();
    set_value(&mut state, &pressure(), 142.0);
    let mut tile = tile(Kind::Gauge, &pressure());
    tile.alarm = limit(Direction::Below, 250.0);
    assert_eq!(view(&state, &tile).limit, LimitState::Alarm);
    set_value(&mut state, &pressure(), 250.0);
    assert_eq!(view(&state, &tile).limit, LimitState::None);
}

#[test]
fn tile_without_a_limit_has_no_state() {
    let view = view(&at(95.0), &tile(Kind::Value, WATER));
    assert_eq!(
        (view.limit, view.colors.ground),
        (LimitState::None, TileColor::Card)
    );
}

#[test]
fn caption_shows_from_2_rows_up() {
    let caption = |rows| view(&at(36.2), &limited(Kind::Value, 3, rows)).caption;
    assert_eq!(caption(1), None);
    assert_eq!(caption(2).as_deref(), Some("above 35.0 °C"));
    let alarm = view(&at(41.0), &limited(Kind::Value, 3, 2)).caption;
    assert_eq!(alarm.as_deref(), Some("above 40.0 °C"));
    assert_eq!(view(&full(), &limited(Kind::Value, 3, 2)).caption, None);
}

fn has(view: &TileView, line: &str) {
    assert!(
        view.tooltip.iter().any(|text| text == line),
        "{line} is not in {:?}",
        view.tooltip
    );
}

#[test]
fn tooltip_and_accessible_text_hold_the_limit() {
    let mut tile = limited(Kind::Value, 3, 1);
    tile.alarm = None;
    let over = view(&at(36.2), &tile);
    has(&over, "Warning limit: above 35.0 °C");
    assert_eq!(
        over.accessible,
        "Water temperature 36.2 °C. Warning limit: above 35.0 °C."
    );
    // Without a limit state the tooltip still has each limit, and the live value has its age.
    let live = view(&full(), &limited(Kind::Value, 3, 1));
    assert_eq!(
        live.tooltip,
        [
            "Water temperature",
            "31.4 °C",
            "Warning limit: above 35.0 °C",
            "Alarm limit: above 40.0 °C",
            "1 s ago",
        ]
    );
    assert_eq!(live.accessible, "Water temperature 31.4 °C.");
    let italian = view_in(&at(36.2), &tile, IT);
    has(&italian, "Limite di avviso: sopra 35,0 °C");
}

#[test]
fn tooltip_and_accessible_text_hold_the_number_with_all_decimals() {
    let state = with_sensor("Pressure change", "mbar/min", "leakshield", -12.345);
    let mut tile = tile(Kind::Value, "Pressure change");
    tile.decimals = 3;
    let view = view(&state, &tile);
    has(&view, "-12.345 mbar/min");
    assert_eq!(view.accessible, "Pressure change -12.345 mbar/min.");
}

#[test]
fn tooltip_of_a_gauge_and_a_bar_has_the_range() {
    for kind in [Kind::Gauge, Kind::Bar] {
        let mut tile = tile(kind, &pressure());
        tile.max = 450.0;
        has(&view(&full(), &tile), "Range: 0 to 450 mbar");
        has(&view_in(&full(), &tile, IT), "Intervallo: da 0 a 450 mbar");
    }
    let value = view(&full(), &tile(Kind::Value, WATER));
    assert!(value.tooltip.iter().all(|line| !line.starts_with("Range")));
}

/// The tooltip of a chart Tile with this time span.
fn span_view(span_min: usize) -> TileView {
    let tile = Tile {
        span_min,
        ..tile(Kind::Chart, WATER)
    };
    view(&full(), &tile)
}

#[test]
fn tooltip_of_a_chart_has_the_time_span() {
    has(&span_view(5), "Time span: 5 min");
    has(&span_view(15), "Time span: 15 min");
    has(&span_view(60), "Time span: 1 h");
    has(&span_view(360), "Time span: 6 h");
    has(&span_view(1440), "Time span: 24 h");
}

#[test]
fn time_span_of_90_minutes_shows_in_minutes() {
    has(&span_view(90), "Time span: 90 min");
}

#[test]
fn limit_state_comes_from_the_value_and_not_from_the_rounded_number() {
    let state = with_sensor("change", "mbar/min", "leakshield", -12.345);
    let mut tile = tile(Kind::Value, "change");
    tile.decimals = 0;
    tile.warning = limit(Direction::Below, -12.3);
    let view = view(&state, &tile);
    assert_eq!(
        (view.number.as_str(), view.limit),
        ("-12", LimitState::Warning)
    );
}

#[test]
fn warning_state_has_the_tint_and_the_warning_number() {
    let warning = view(&at(36.2), &limited(Kind::Value, 3, 1)).colors;
    assert_eq!(
        (warning.ground, warning.number),
        (TileColor::WarningTint, TileColor::Warning)
    );
    let alarm = view(&at(41.0), &limited(Kind::Value, 3, 1)).colors;
    assert_eq!(
        (alarm.ground, alarm.number),
        (TileColor::AlarmTint, TileColor::Alarm)
    );
}

#[test]
fn unit_and_caption_are_fg_in_a_limit_state() {
    let text = |value| view(&at(value), &limited(Kind::Value, 3, 2)).colors.text;
    assert_eq!(text(31.0), TileColor::FgDim);
    assert_eq!(text(36.2), TileColor::Fg);
    assert_eq!(text(41.0), TileColor::Fg);
}

#[test]
fn filled_part_has_the_text_token_of_the_state() {
    for kind in [Kind::Gauge, Kind::Bar] {
        let colors = |value| view(&at(value), &limited(kind, 4, 3)).colors;
        assert_eq!(colors(31.0).filled, TileColor::S1);
        assert_eq!(colors(36.2).filled, TileColor::Warning);
        assert_eq!(colors(41.0).filled, TileColor::Alarm);
        assert_eq!(colors(41.0).track, TileColor::Track);
    }
}

#[test]
fn chart_has_a_line_for_each_limit() {
    let lines = view(&full(), &limited(Kind::Chart, 6, 3)).limit_lines;
    let parts: Vec<_> = lines
        .iter()
        .map(|line| (line.value, line.color, line.label.as_str()))
        .collect();
    assert_eq!(
        parts,
        [
            (35.0, TileColor::Warning, "35.0"),
            (40.0, TileColor::Alarm, "40.0"),
        ]
    );
    assert!(
        view(&full(), &limited(Kind::Value, 6, 3))
            .limit_lines
            .is_empty()
    );
}

#[test]
fn chart_state_comes_from_the_live_value() {
    // The history plays no part: the view takes the newest live value only.
    let live = view(&at(33.0), &limited(Kind::Chart, 6, 3));
    assert_eq!(live.limit, LimitState::None);
    let over = view(&at(36.0), &limited(Kind::Chart, 6, 3));
    assert_eq!(
        (over.limit, over.colors.line),
        (LimitState::Warning, TileColor::S1)
    );
}

#[test]
fn text_tile_has_no_limit() {
    let mut tile = Tile {
        text: "Radiators".into(),
        style: TextKind::Heading,
        ..Tile::new(Kind::Text)
    };
    let heading = view(&at(95.0), &tile);
    assert_eq!((heading.limit, heading.icon), (LimitState::None, None));
    assert_eq!(heading.colors.ground, TileColor::Transparent);
    assert_eq!((heading.title, heading.tooltip.len()), (None, 0));
    assert_eq!(heading.accessible, "Radiators");
    tile.style = TextKind::Note;
    assert_eq!(view(&full(), &tile).colors.ground, TileColor::Card);
}

/// The live state in which a sensor lost its value.
fn without_value(id: &str) -> AppState {
    let mut state = full();
    let sample = state.sensors.as_mut().expect("values");
    for row in &mut sample.sensors {
        if row.0 == id {
            row.2 = FLAG_NO_VALUE;
        }
    }
    state
}

/// The state after the daemon went away.
fn away(mut state: AppState, link: Link) -> AppState {
    state.link = link;
    state.sensors = None;
    state
}

#[test]
fn sensor_without_a_value_shows_dashes_and_the_others_stay_live() {
    let state = without_value(WATER);
    let lost = view(&state, &tile(Kind::Value, WATER));
    assert_eq!((lost.number.as_str(), lost.unit.as_str()), ("--", ""));
    assert_eq!((lost.icon, lost.value), (Some(TileIcon::Missing), None));
    assert_eq!(lost.not_found, None);
    assert_eq!(lost.tooltip, ["Water temperature", "--"]);
    let live = view(&state, &tile(Kind::Value, FAN));
    assert_eq!((live.number.as_str(), live.icon), ("2\u{a0}840", None));
}

#[test]
fn gauge_without_a_value_has_its_track_only() {
    let view = view(&without_value(WATER), &tile(Kind::Gauge, WATER));
    assert_eq!((view.fraction, view.number.as_str()), (None, "--"));
}

#[test]
fn no_limit_state_without_a_value() {
    let mut tile = tile(Kind::Value, &pressure());
    tile.alarm = limit(Direction::Below, 250.0);
    let view = view(&without_value(&pressure()), &tile);
    assert_eq!(
        (view.limit, view.icon),
        (LimitState::None, Some(TileIcon::Missing))
    );
}

#[test]
fn sensor_out_of_the_list_shows_not_found_and_its_id() {
    let mut tile = tile(Kind::Chart, "derived_2");
    tile.warning = limit(Direction::Above, 35.0);
    let mut state = full();
    // A value of a sensor that is not in the list does not show.
    set_value(&mut state, "derived_2", 14.0);
    let view = view(&state, &tile);
    let expected = ("Sensor not found".to_owned(), "derived_2".to_owned());
    assert_eq!(view.not_found, Some(expected));
    assert_eq!((view.title, view.value, view.icon), (None, None, None));
    assert_eq!((view.fraction, view.limit_lines.len()), (None, 0));
    assert_eq!(view.accessible, "derived_2 Sensor not found.");
}

#[test]
fn not_found_tile_keeps_its_own_title() {
    let mut tile = tile(Kind::Value, "derived_2");
    tile.title = "Delta T".into();
    let view = view(&full(), &tile);
    assert_eq!(view.title.as_deref(), Some("Delta T"));
    assert!(view.not_found.is_some());
}

#[test]
fn sensor_that_returns_shows_its_value() {
    let tile = tile(Kind::Value, "derived_2");
    assert!(view(&full(), &tile).not_found.is_some());
    let state = with_sensor("derived_2", "degC", "derived", 14.0);
    let view = view(&state, &tile);
    assert_eq!((view.not_found, view.number.as_str()), (None, "14"));
}

#[test]
fn offline_shows_the_last_value_dim() {
    for link in [Link::Offline, Link::Down] {
        let state = away(full(), link);
        let mut tile = tile(Kind::Gauge, WATER);
        tile.decimals = 1;
        let view = view(&state, &tile);
        assert_eq!((view.number.as_str(), view.unit.as_str()), ("31.4", "°C"));
        assert_eq!(view.colors.number, TileColor::FgDim);
        assert_eq!((view.icon, view.fraction), (None, Some(0.314)));
        assert!(view.tooltip.iter().all(|line| !line.ends_with("ago")));
    }
}

#[test]
fn offline_tile_has_no_limit_state() {
    let view = view(&away(at(41.0), Link::Offline), &limited(Kind::Value, 3, 2));
    assert_eq!((view.limit, view.icon), (LimitState::None, None));
    assert_eq!((view.colors.ground, view.caption), (TileColor::Card, None));
}

#[test]
fn offline_line_has_the_time_of_the_last_values() {
    let line = |state: &AppState| with_input(state, EN, last_values_line);
    assert_eq!(line(&full()), None);
    let expected = format!("Last values {}", clock(NOW_US));
    assert_eq!(line(&away(full(), Link::Offline)), Some(expected));
    assert_eq!(line(&AppState::default()), None);
}

#[test]
fn never_online_shows_dashes_and_no_not_found() {
    let state = away(AppState::default(), Link::Offline);
    let view = view(&state, &tile(Kind::Value, WATER));
    assert_eq!((view.number.as_str(), view.not_found), ("--", None));
    assert_eq!(view.icon, Some(TileIcon::Missing));
}

fn angle((x, y): (f32, f32)) -> f32 {
    y.atan2(x).to_degrees().rem_euclid(360.0)
}

#[test]
fn full_arc_covers_270_degrees() {
    let points = arc_points(1.0, 50.0);
    assert!((angle(points[0]) - 135.0).abs() < 0.01);
    assert!((angle(points[points.len() - 1]) - 45.0).abs() < 0.01);
    // The arc goes clockwise over the top.
    let top = points[points.len() / 2];
    assert!(top.0.abs() < 0.01 && (top.1 + 50.0).abs() < 0.01, "{top:?}");
}

#[test]
fn fraction_0_has_no_arc() {
    assert!(arc_points(0.0, 50.0).is_empty());
}

#[test]
fn arc_of_66_percent_ends_at_its_angle() {
    let points = arc_points(0.66, 50.0);
    // 135 + 270 * 0.66 = 313.2 degrees.
    let end = angle(points[points.len() - 1]);
    assert!((end - 313.2).abs() < 0.01, "{end}");
}

#[test]
fn full_arc_has_48_segments_or_more() {
    assert!(arc_points(1.0, 50.0).len() > 48);
}

#[test]
fn opening_is_at_the_bottom() {
    for point in arc_points(1.0, 50.0) {
        let angle = angle(point);
        assert!(!(46.0..134.0).contains(&angle), "{angle}");
    }
}

#[test]
fn text_with_no_room_gets_smaller() {
    // The widths of Inter at 12 px, in a Tile of 2 columns at 1100 px.
    assert_eq!(fit_factor(95.0, 104.7), 1.0, "above 400 mbar");
    assert_eq!(fit_factor(104.7, 104.7), 1.0);
    let factor = fit_factor(113.0, 104.7);
    assert!(
        (factor - 0.927).abs() < 0.001,
        "< -12,345 mbar/min: {factor}"
    );
    assert!(fit_factor(137.0, 104.7) < 1.0, "au-dessus de 400 mbar");
}

#[test]
fn sign_of_the_caption_follows_the_direction() {
    let sign = |value| view(&at(value), &limited(Kind::Value, 3, 2)).caption_sign;
    assert_eq!(sign(31.0), None);
    assert_eq!(sign(36.2).as_deref(), Some("> 35.0 °C"));
    assert_eq!(sign(41.0).as_deref(), Some("> 40.0 °C"));
    let mut tile = limited(Kind::Value, 3, 2);
    tile.warning = limit(Direction::Below, 20.0);
    let below = view_in(&at(18.0), &tile, IT);
    assert_eq!(below.caption_sign.as_deref(), Some("< 20,0 °C"));
}

#[test]
fn missing_sensor_text_fits_in_a_tile_of_2_columns() {
    // "Sensor not found" is 99 px wide at 12 px, and a Tile of 2 columns has 104.7 px inside.
    let longest = EN.tr("dashboards.sensor_not_found").chars().count();
    for locale in [IT, DE, FR] {
        let text = locale.tr("dashboards.sensor_not_found");
        assert!(text.chars().count() <= longest, "{text}");
    }
}
