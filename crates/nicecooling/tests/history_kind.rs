//! Which rows a chart draws: the 1 s Samples while the store holds them, else the Minute rows.

use nicecooling::history::query::{Resolution, data_kind, load_series, window_kind};
use nicecooling::history::{HistoryDb, MinuteRow, SampleRow};

const NOW: i64 = 1_800_000_000;
const HOUR: i64 = 3600;
const DAY: i64 = 86_400;

/// One Sample per 10 minutes from `samples_from`, and one Minute row per 10 minutes from
/// `minutes_from`, to the present.
fn record(db: &mut HistoryDb, sensor: &str, samples_from: Option<i64>, minutes_from: Option<i64>) {
    let times = |from: Option<i64>| {
        from.map_or(NOW..NOW, |from| from..NOW + 1)
            .step_by(600)
            .collect::<Vec<i64>>()
    };
    let samples: Vec<_> = times(samples_from)
        .into_iter()
        .map(|t| SampleRow {
            sensor: sensor.into(),
            unit: "degC".into(),
            t,
            value: Some(1.0),
        })
        .collect();
    let minutes: Vec<_> = times(minutes_from)
        .into_iter()
        .map(|t| MinuteRow {
            sensor: sensor.into(),
            unit: "degC".into(),
            t,
            mean: Some(1.0),
            min: Some(1.0),
            max: Some(1.0),
            n: 60,
        })
        .collect();
    db.write_batch(&samples, &minutes).unwrap();
}

fn store(samples_from: i64, minutes_from: i64) -> HistoryDb {
    let mut db = HistoryDb::open_in_memory().unwrap();
    record(&mut db, "a", Some(samples_from), Some(minutes_from));
    db
}

fn ids(sensors: &[&str]) -> Vec<String> {
    sensors.iter().map(|id| (*id).to_owned()).collect()
}

#[test]
fn window_of_24h_inside_a_7d_period_uses_samples() {
    let db = store(NOW - 7 * DAY, NOW - 10 * DAY);
    let (from, to) = (NOW - 4 * DAY, NOW - 3 * DAY);
    let kind = window_kind(&db, &ids(&["a"]), from, to).unwrap();
    assert_eq!(kind, Resolution::Samples);
    let series = load_series(&db, "a", from, to, kind).unwrap();
    assert_eq!(series.resolution, Resolution::Samples);
    assert_eq!(series.points().next().unwrap().t, from);
}

#[test]
fn window_of_7d_uses_minute_rows() {
    let db = store(NOW - 7 * DAY, NOW - 10 * DAY);
    let kind = |span| window_kind(&db, &ids(&["a"]), NOW - span, NOW).unwrap();
    assert_eq!(kind(7 * DAY), Resolution::Minutes);
    assert_eq!(kind(48 * HOUR + 1), Resolution::Minutes);
    assert_eq!(kind(48 * HOUR), Resolution::Samples);
}

#[test]
fn window_after_a_longer_period_uses_minute_rows() {
    // The period changed from 48 hours to 7 days one day ago: the Samples start 3 days ago.
    let db = store(NOW - 3 * DAY, NOW - 10 * DAY);
    let kind = |from, to| window_kind(&db, &ids(&["a"]), from, to).unwrap();
    assert_eq!(kind(NOW - 5 * DAY, NOW - 4 * DAY), Resolution::Minutes);
    // The Samples start in the middle of the window.
    assert_eq!(
        kind(NOW - 3 * DAY - 12 * HOUR, NOW - 2 * DAY - 12 * HOUR),
        Resolution::Minutes
    );
    assert_eq!(kind(NOW - DAY, NOW), Resolution::Samples);
}

#[test]
fn first_30_minutes_use_samples() {
    let db = store(NOW - 30 * 60, NOW - 30 * 60);
    assert_eq!(
        window_kind(&db, &ids(&["a"]), NOW - HOUR, NOW).unwrap(),
        Resolution::Samples
    );
}

#[test]
fn series_with_minute_rows_and_no_sample_gives_minute_rows() {
    let mut db = store(NOW - DAY, NOW - DAY);
    record(&mut db, "b", None, Some(NOW - DAY));
    let kind = |sensors: &[&str]| data_kind(&db, &ids(sensors), NOW - DAY, NOW).unwrap();
    assert_eq!(kind(&["a"]), Resolution::Samples);
    assert_eq!(kind(&["b"]), Resolution::Minutes);
    assert_eq!(kind(&["a", "b"]), Resolution::Minutes);
    // A sensor with no row in the range decides nothing.
    assert_eq!(kind(&["a", "unknown"]), Resolution::Samples);
}

#[test]
fn all_series_of_a_window_have_one_kind() {
    let mut db = store(NOW - DAY, NOW - DAY);
    record(&mut db, "late", Some(NOW - 6 * HOUR), Some(NOW - DAY));
    let sensors = ids(&["a", "late"]);
    let kind = window_kind(&db, &sensors, NOW - DAY, NOW).unwrap();
    let kinds: Vec<_> = sensors
        .iter()
        .map(|id| {
            load_series(&db, id, NOW - DAY, NOW, kind)
                .unwrap()
                .resolution
        })
        .collect();
    assert_eq!(kinds, [Resolution::Minutes, Resolution::Minutes]);
}

#[test]
fn data_kind_has_no_48h_limit() {
    let db = store(NOW - 7 * DAY, NOW - 7 * DAY);
    let sensors = ids(&["a"]);
    assert_eq!(
        data_kind(&db, &sensors, NOW - 7 * DAY, NOW).unwrap(),
        Resolution::Samples
    );
    assert_eq!(
        window_kind(&db, &sensors, NOW - 7 * DAY, NOW).unwrap(),
        Resolution::Minutes
    );
}
