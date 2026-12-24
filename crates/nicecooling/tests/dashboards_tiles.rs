mod support;

use nicecooling::dashboards::{Kind, Tile};
use nicecooling::i18n::{DE, EN, IT, Locale};
use nicecooling::model::AppState;
use nicecooling::screens::dashboards::{
    NumberStyle, TileView, default_decimals, default_range, fit_number, free_width, ring_diameter,
};
use nicecooling::screens::{Feedback, ScreenInput};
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
    with_input(state, locale, |input| TileView::build(tile, input))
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
    let widths = table([72.3, 86.9, 97.2, 107.6]);
    let (text, factor) = fit_number(EN, 2840.0, 3, 104.7, widths);
    assert_eq!((text.as_str(), factor), ("2\u{a0}840.00", 1.0));
}

#[test]
fn pressure_change_with_3_decimals_shows_1_decimal_in_2x1() {
    let widths = [88.7, 103.3, 113.7, 124.0];
    let (text, factor) = fit_number(EN, -12.345, 3, 104.7, table(widths));
    assert_eq!((text.as_str(), factor), ("-12.3", 1.0));
    assert_eq!(fit_number(DE, -12.345, 3, 104.7, table(widths)).0, "-12,3");
}

#[test]
fn number_that_fits_keeps_its_decimals() {
    let widths = table([72.3, 86.9, 97.2, 107.6]);
    let (text, factor) = fit_number(EN, 2840.0, 3, 224.7, widths);
    assert_eq!((text.as_str(), factor), ("2\u{a0}840.000", 1.0));
}

#[test]
fn eight_digits_keep_every_digit_and_get_a_factor_below_1() {
    let widths = table([117.9, 132.5, 142.9, 153.2]);
    let (text, factor) = fit_number(EN, 12_345_678.0, 3, 104.7, widths);
    assert_eq!(text, "12\u{a0}345\u{a0}678");
    assert!((factor - 0.888).abs() < 0.001, "{factor}");
}
