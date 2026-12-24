//! The CSV export of the history: the text of the file, the plan of the dialog and the writer.

use nicecooling::history::csv::{self, Column};

fn column(sensor: &str, name: &str, unit: &str) -> Column {
    Column {
        sensor: sensor.into(),
        name: name.into(),
        unit: unit.into(),
    }
}

/// Europe/Rome around the clock change of 2026-10-25 01:00 UTC.
fn rome(t: i64) -> i32 {
    if t < 1_792_890_000 { 7200 } else { 3600 }
}

#[test]
fn field_with_a_comma_is_quoted() {
    assert_eq!(csv::field("Radiator, top"), "\"Radiator, top\"");
    assert_eq!(csv::field("two\nlines"), "\"two\nlines\"");
    assert_eq!(csv::field("Radiator top"), "Radiator top");
    assert_eq!(
        csv::header(&[column("a", "Radiator, top", "°C")], false),
        "time,\"Radiator, top (°C)\""
    );
}

#[test]
fn field_with_a_quote_doubles_it() {
    assert_eq!(csv::field("the \"big\" fan"), "\"the \"\"big\"\" fan\"");
}

#[test]
fn header_of_two_series() {
    let columns = [
        column("a", "Water temperature", "°C"),
        column("b", "Waterpump", "%"),
    ];
    assert_eq!(
        csv::header(&columns, false),
        "time,Water temperature (°C),Waterpump (%)"
    );
}

#[test]
fn header_without_a_unit_has_the_name_only() {
    assert_eq!(
        csv::header(&[column("a", "State", "")], false),
        "time,State"
    );
}

#[test]
fn same_name_twice_gets_the_ids() {
    let columns = [
        column("nct6798_temp1", "Temperature", "°C"),
        column("nct6798_temp2", "Temperature", "°C"),
        // The same name with another unit is another header.
        column("x", "Temperature", "%"),
    ];
    assert_eq!(
        csv::header(&columns, false),
        "time,Temperature [nct6798_temp1] (°C),Temperature [nct6798_temp2] (°C),Temperature (%)"
    );
}

#[test]
fn min_max_header_has_three_columns() {
    assert_eq!(
        csv::header(&[column("a", "Water temperature", "°C")], true),
        "time,Water temperature (°C),Water temperature min (°C),Water temperature max (°C)"
    );
}

#[test]
fn number_has_3_decimals_at_most() {
    assert_eq!(csv::number(31.416666), "31.417");
    assert_eq!(csv::number(31.4), "31.4");
    assert_eq!(csv::number(-1.25), "-1.25");
    assert_eq!(csv::number(0.1 + 0.2), "0.3");
}

#[test]
fn whole_number_has_no_point() {
    assert_eq!(csv::number(2840.0), "2840");
    assert_eq!(csv::number(100.0), "100");
    assert_eq!(csv::number(0.0), "0");
    assert_eq!(csv::number(1e15), "1000000000000000");
}

#[test]
fn negative_zero_is_0() {
    assert_eq!(csv::number(-0.0), "0");
    assert_eq!(csv::number(-0.0001), "0");
}

#[test]
fn same_name_twice_with_min_max_columns() {
    let columns = [
        column("nct6798_temp1", "Temperature", "°C"),
        column("nct6798_temp2", "Temperature", "°C"),
    ];
    let header = csv::header(&columns, true);
    let fields: Vec<&str> = header.split(',').collect();
    assert_eq!(fields.len(), 7);
    assert_eq!(fields[1], "Temperature [nct6798_temp1] (°C)");
    assert_eq!(fields[2], "Temperature [nct6798_temp1] min (°C)");
    assert_eq!(fields[6], "Temperature [nct6798_temp2] max (°C)");
}

#[test]
fn time_in_rome_in_winter() {
    assert_eq!(csv::time(1_795_623_185, &rome), "2026-11-25T17:13:05+01:00");
}

#[test]
fn negative_offset_has_a_minus_sign() {
    assert_eq!(
        csv::time(1_795_623_185, &|_| -(3 * 3600 + 1800)),
        "2026-11-25T12:43:05-03:30"
    );
}

#[test]
fn repeated_hour_has_two_offsets() {
    assert_eq!(csv::time(1_792_888_200, &rome), "2026-10-25T02:30:00+02:00");
    assert_eq!(csv::time(1_792_891_800, &rome), "2026-10-25T02:30:00+01:00");
}

#[test]
fn minute_row_time_is_the_minute_start() {
    // The row of the store has the start of its minute as its time.
    let start = 1_795_623_185 - 1_795_623_185 % 60;
    assert!(csv::time(start, &rome).ends_with("T17:13:00+01:00"));
}
