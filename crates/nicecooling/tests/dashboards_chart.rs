mod support;

use nicecooling::dashboards::chart::{
    ChartEntry, ChartKey, Runs, bucket_width_s, domain, interval_s, is_due, read,
};
use nicecooling::dashboards::{Kind, Tile};
use nicecooling::history::{MinuteRow, SampleRow};
use nicecooling::history::db::HistoryDb;
use nicecooling::history::query::{ChartPoint, Resolution, SeriesData, time_buckets};
use nicecooling::i18n::EN;
use nicecooling::screens::dashboards::{Plot, TileView};
use nicecooling::screens::leakshield::charts::{axis_place, grid_values, row_center, value_axis};
use nicecooling::screens::{Feedback, ScreenInput};
use support::fixtures::{NOW_US, full};
use support::graphs::Dir;

/// A time that is a multiple of every bucket width of these tests: 2023-11-14.
const T0: i64 = 1_699_920_000;
const SENSOR: &str = "nct6798_temp1";

fn chart(sensor: &str, span_min: usize) -> Tile {
    let mut tile = Tile::new(Kind::Chart);
    tile.sensor = sensor.to_owned();
    tile.span_min = span_min;
    tile
}

fn point(t: i64, value: f64) -> ChartPoint {
    ChartPoint {
        t,
        mean: value,
        min: value,
        max: value,
    }
}

/// A series with these segments, each one as its times.
fn series(resolution: Resolution, segments: Vec<Vec<i64>>) -> SeriesData {
    SeriesData {
        sensor: SENSOR.to_owned(),
        unit: "degC".to_owned(),
        resolution,
        segments: segments
            .into_iter()
            .map(|times| times.into_iter().map(|t| point(t, 30.0)).collect())
            .collect(),
    }
}

fn sample(t: i64, value: Option<f64>) -> SampleRow {
    SampleRow {
        sensor: SENSOR.to_owned(),
        unit: "degC".to_owned(),
        t,
        value,
    }
}

/// The line of one chart from a store with these rows.
fn line(name: &str, rows: &[SampleRow], span_min: usize, now: i64) -> Runs {
    let dir = Dir::new(name);
    let path = dir.path().join("history.db");
    HistoryDb::open(&path)
        .expect("store")
        .write_batch(rows, &[])
        .expect("rows");
    let key = ChartKey::of(&chart(SENSOR, span_min));
    read(&path, &[key], now).expect("a read").remove(0)
}

fn points(runs: &Runs) -> usize {
    runs.iter().map(Vec::len).sum()
}

#[test]
fn interval_is_10_s_15_s_and_60_s() {
    assert_eq!(interval_s(1), 10);
    assert_eq!(interval_s(5), 10);
    assert_eq!(interval_s(60), 15);
    assert_eq!(interval_s(1440), 60);
}

#[test]
fn interval_of_50_minutes_is_12_s() {
    assert_eq!(interval_s(50), 12);
}

#[test]
fn bucket_is_1_s_6_s_and_144_s() {
    assert_eq!(bucket_width_s(1), 1);
    assert_eq!(bucket_width_s(5), 1);
    assert_eq!(bucket_width_s(60), 6);
    assert_eq!(bucket_width_s(61), 7);
    assert_eq!(bucket_width_s(1440), 144);
}

#[test]
fn two_equal_chart_tiles_share_one_key() {
    let mut second = chart(SENSOR, 60);
    second.title = "Radiator".to_owned();
    (second.col, second.decimals) = (6, 3);
    assert_eq!(ChartKey::of(&chart(SENSOR, 60)), ChartKey::of(&second));
    assert_ne!(ChartKey::of(&chart(SENSOR, 5)), ChartKey::of(&second));
}

#[test]
fn entry_is_due_after_its_interval() {
    assert!(is_due(None, 60, T0));
    let entry = ChartEntry {
        read_at: T0,
        ..Default::default()
    };
    assert!(!is_due(Some(&entry), 60, T0 + 14));
    assert!(is_due(Some(&entry), 60, T0 + 15));
}

#[test]
fn entry_is_due_after_the_clock_went_back() {
    let entry = ChartEntry {
        read_at: T0,
        ..Default::default()
    };
    for back in [1, 60, 3600, 86_400] {
        assert!(is_due(Some(&entry), 60, T0 - back), "{back} s back");
    }
}

#[test]
fn domain_is_the_last_60_minutes() {
    assert_eq!(domain(60, T0), (T0 - 3600, T0));
}

#[test]
fn line_covers_the_10_stored_minutes() {
    let rows: Vec<_> = (0..=600).map(|s| sample(T0 - s, Some(31.0))).collect();
    let runs = line("db-chart-short", &rows, 60, T0);
    assert_eq!(runs.len(), 1);
    let (first, last) = (runs[0][0], runs[0][runs[0].len() - 1]);
    assert_eq!((first.0, last.0), (T0 - 600, T0));
    assert_eq!(first.1, 31.0);
}

#[test]
fn gap_of_5_minutes_is_a_break() {
    // 21:00 to 22:00 with no row from 21:10 to 21:15.
    let rows: Vec<_> = (0..=3600)
        .filter(|s| !(601..900).contains(s))
        .map(|s| sample(T0 - 3600 + s, Some(31.0)))
        .collect();
    let runs = line("db-chart-gap", &rows, 60, T0);
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].last().map(|p| p.0), Some(T0 - 3600 + 600));
    assert_eq!(runs[1][0].0, T0 - 3600 + 900);
}

#[test]
fn _86400_samples_give_601_points_or_fewer() {
    // The worst case: `now` is in the middle of a bucket.
    for offset in [0, 1, 143] {
        let now = T0 + offset;
        let times = (0..=86_400).map(|s| now - 86_400 + s).collect();
        let runs = time_buckets(&series(Resolution::Samples, vec![times]), 144);
        assert_eq!(runs.len(), 1);
        assert!(runs[0].len() <= 601, "{} points", runs[0].len());
    }
}

/// 24 hours with no value for 5 s of each minute.
fn dropouts() -> SeriesData {
    let segments = (0..1440)
        .map(|minute| {
            let start = T0 + minute * 60;
            (start..start + 55).collect()
        })
        .collect();
    series(Resolution::Samples, segments)
}

#[test]
fn dropout_each_minute_gives_601_points_or_fewer() {
    let runs = time_buckets(&dropouts(), 144);
    let count: usize = runs.iter().map(Vec::len).sum();
    assert!(count <= 601, "{count} points");
}

#[test]
fn dropout_of_5_s_breaks_a_5_minute_line() {
    let rows: Vec<_> = (0..=300)
        .map(|s| sample(T0 - 300 + s, (!(100..105).contains(&s)).then_some(31.0)))
        .collect();
    let runs = line("db-chart-dropout", &rows, 5, T0);
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].last().map(|p| p.0), Some(T0 - 201));
    assert_eq!(runs[1][0].0, T0 - 195);
}

#[test]
fn dropout_of_5_s_does_not_break_a_24_hour_line() {
    assert_eq!(time_buckets(&dropouts(), 144).len(), 1);
}

#[test]
fn minute_rows_of_one_segment_are_one_run() {
    let times = (0..360).map(|minute| T0 + minute * 60 + 30).collect();
    let rows = series(Resolution::Minutes, vec![times]);
    let runs = time_buckets(&rows, bucket_width_s(360));
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].len(), 360);
    // Two segments that are further apart than a bucket stay two runs.
    let rows = series(Resolution::Minutes, vec![vec![T0], vec![T0 + 180]]);
    assert_eq!(time_buckets(&rows, 36).len(), 2);
}

#[test]
fn sample_of_21_00_07_is_in_the_bucket_of_21_00_06() {
    let mut rows = series(Resolution::Samples, vec![vec![T0 + 7, T0 + 11]]);
    rows.segments[0][1] = ChartPoint {
        t: T0 + 11,
        mean: 40.0,
        min: 20.0,
        max: 50.0,
    };
    let runs = time_buckets(&rows, 6);
    let merged = ChartPoint {
        t: T0 + 6,
        mean: 35.0,
        min: 20.0,
        max: 50.0,
    };
    assert_eq!(runs, [[merged]]);
}

#[test]
fn bucket_keeps_its_point_when_the_window_moves() {
    let rows = |from: i64| {
        let mut rows = series(Resolution::Samples, vec![(from..from + 300).collect()]);
        for point in &mut rows.segments[0] {
            point.mean = (point.t % 97) as f64;
        }
        time_buckets(&rows, 6).remove(0)
    };
    let (first, second) = (rows(T0), rows(T0 + 14));
    // Without the first bucket, which the window cuts.
    for point in &second[1..] {
        if point.t < T0 + 300 - 6 {
            assert!(first.contains(point), "{point:?}");
        }
    }
}

#[test]
fn data_is_there_after_one_read_of_the_store() {
    let dir = Dir::new("db-chart-once");
    let path = dir.path().join("history.db");
    let rows: Vec<_> = (0..=3600).map(|s| sample(T0 - s, Some(31.0))).collect();
    HistoryDb::open(&path)
        .expect("store")
        .write_batch(&rows, &[])
        .expect("rows");
    let keys = [
        ChartKey::of(&chart(SENSOR, 60)),
        ChartKey::of(&chart("not_there", 60)),
        ChartKey::of(&chart(SENSOR, 5)),
    ];
    let mut lines = read(&path, &keys, T0).expect("a read");
    assert_eq!(lines.len(), 3);
    assert_eq!((points(&lines[0]), lines[0].len()), (601, 1));
    assert!(lines[1].is_empty());
    assert_eq!(points(&lines[2]), 301);
    let mut entry = ChartEntry::default();
    entry.take(Some(lines.remove(0)), T0);
    assert!(entry.has_read && !entry.failed);
    assert_eq!(entry.read_at, T0);
    // A read that fails keeps the line.
    entry.take(None, T0 + 15);
    assert!(entry.has_read && entry.failed);
    assert_eq!(points(&entry.runs), 601);
}

#[test]
fn store_under_a_file_gives_an_error() {
    let dir = Dir::new("db-chart-error");
    let file = dir.path().join("file");
    std::fs::write(&file, "x").expect("file");
    let key = ChartKey::of(&chart(SENSOR, 60));
    let error = read(&file.join("history.db"), &[key], T0).expect_err("an error");
    assert!(!error.is_empty());
}

#[test]
fn missing_store_gives_an_empty_line_for_each_key() {
    let dir = Dir::new("chart-no-store");
    let path = dir.path().join("history.db");
    let keys = [60, 5].map(|span| ChartKey::of(&chart(SENSOR, span)));
    let lines = read(&path, &keys, T0).expect("no error");
    assert_eq!(lines, [Runs::new(), Runs::new()]);
    assert!(!path.exists(), "a read creates no file");
}

#[test]
fn sensor_with_no_samples_does_not_change_the_other_charts() {
    let dir = Dir::new("chart-kind");
    let path = dir.path().join("history.db");
    let samples: Vec<_> = (0..=300).map(|s| sample(T0 - s, Some(31.0))).collect();
    let minutes: Vec<_> = (1..=5)
        .map(|m| MinuteRow {
            sensor: "old".into(),
            unit: "degC".into(),
            t: T0 - m * 60,
            mean: Some(40.0),
            min: Some(40.0),
            max: Some(40.0),
            n: 60,
        })
        .collect();
    HistoryDb::open(&path)
        .expect("store")
        .write_batch(&samples, &minutes)
        .expect("rows");
    let keys = [SENSOR, "old"].map(|sensor| ChartKey::of(&chart(sensor, 5)));
    let lines = read(&path, &keys, T0).expect("a read");
    assert_eq!(points(&lines[0]), 301, "the 1 s samples");
    assert_eq!(points(&lines[1]), 5, "the 1 minute rows");
}

/// The plot of a chart Tile of this size.
fn plot(entry: Option<&ChartEntry>, col_span: usize, row_span: usize) -> Plot {
    let mut tile = chart(SENSOR, 60);
    (tile.col_span, tile.row_span) = (col_span, row_span);
    let input = ScreenInput {
        state: &full(),
        now_us: NOW_US,
        locale: EN,
        down_since_us: None,
        feedback: &Feedback::default(),
    };
    TileView::build(&tile, &input, entry).plot.expect("a plot")
}

#[test]
fn no_sample_gives_the_empty_text() {
    assert_eq!(plot(None, 6, 3).empty, None, "before the first read");
    let mut entry = ChartEntry::default();
    entry.take(Some(vec![]), T0);
    let text = plot(Some(&entry), 6, 3).empty;
    assert_eq!(text.as_deref(), Some("No data in this time span."));
}

#[test]
fn failed_first_read_gives_the_error_text() {
    let mut entry = ChartEntry::default();
    entry.take(None, T0);
    let text = plot(Some(&entry), 6, 3).empty;
    assert_eq!(text.as_deref(), Some("The history cannot be read."));
}

#[test]
fn failed_read_keeps_the_last_line() {
    let mut entry = ChartEntry::default();
    entry.take(Some(vec![vec![(T0, 31.0), (T0 + 6, 31.5)]]), T0);
    entry.take(None, T0 + 15);
    let plot = plot(Some(&entry), 6, 3);
    assert_eq!(plot.runs, entry.runs);
    assert_eq!((points(&plot.runs), plot.empty), (2, None));
}

#[test]
fn chart_of_3x2_has_no_axis_label() {
    assert!(!plot(None, 3, 2).y_labels);
    assert!(!plot(None, 3, 3).y_labels);
    assert!(!plot(None, 6, 2).y_labels);
    assert!(plot(None, 4, 3).y_labels);
}

/// The axis has a few steps, and every number of it is finite.
fn check_axis(low: f64, high: f64) {
    let (first, step, count) = value_axis(low, high);
    let last = first + step * count as f64;
    let text = format!("{low:e} to {high:e}: {first:e} + {count} x {step:e}");
    assert!((1..=8).contains(&count), "{text}");
    assert!(first.is_finite() && step.is_finite(), "{text}");
    assert!((last - first).is_finite() && last > first, "{text}");
    for value in [low, high, -f64::MAX, f64::MAX] {
        let place = axis_place(value, (first, step, count));
        assert!(
            (0.0..=1.0).contains(&place),
            "{value:e} is at {place} in {text}"
        );
    }
}

#[test]
fn axis_of_extreme_values_has_a_few_steps() {
    let sizes = [
        1e9,
        1e15,
        9_007_199_254_740_993.0,
        1e17,
        3_333_333_333_333_333_333_333.0,
        1e100,
        1e300,
        f64::MAX,
    ];
    for size in sizes {
        for value in [size, -size] {
            check_axis(value, value);
            check_axis(value.min(31.4), value.max(31.4));
            check_axis(value, f64::from_bits(value.to_bits() + 1).max(value));
            check_axis(
                value.min(value * 1.000_000_1),
                value.max(value * 1.000_000_1),
            );
        }
        check_axis(-size, size);
    }
    // Every whole number of 9 between 17 and 40 digits, and its neighbors.
    for power in 17..40 {
        let value = 10f64.powi(power) / 3.0;
        check_axis(value, value);
        check_axis(31.4, value);
    }
}

#[test]
fn axis_of_a_very_small_span_has_a_few_steps() {
    for base in [0.0, 31.4, -31.4, 450.0, 2840.0] {
        for span in [
            0.0,
            f64::MIN_POSITIVE,
            1e-300,
            1e-12,
            9e-10,
            1.1e-9,
            1e-8,
            1e-3,
        ] {
            check_axis(base, base + span);
            check_axis(base - span, base);
        }
    }
}

#[test]
fn place_on_the_axis() {
    let axis = value_axis(212.0, 350.0);
    assert_eq!(axis_place(200.0, axis), 0.0);
    assert_eq!(axis_place(275.0, axis), 0.5);
    assert_eq!(axis_place(350.0, axis), 1.0);
}

#[test]
fn chart_line_is_on_the_center_of_a_device_pixel_row() {
    assert_eq!(row_center(100.9, 1.0), 100.5);
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 3.0] {
        for step in 0..400 {
            let y = 120.0 + step as f32 * 0.37;
            let center = row_center(y, scale);
            let row = (center * scale).fract();
            assert!((row - 0.5).abs() < 0.001, "{y} at {scale}: {center}");
            // The line stays in the row of its value.
            assert!(
                (center - y).abs() * scale <= 0.501,
                "{y} at {scale}: {center}"
            );
        }
    }
}

#[test]
fn grid_line_gives_way_to_a_limit_line_at_its_height() {
    let axis = value_axis(31.0, 40.0);
    // A plot of 100 px for 30 to 40.
    let row = |value: f64| row_center(100.0 - axis_place(value, axis) * 100.0, 1.0);
    assert_eq!(grid_values(axis, &[], row), [30.0, 35.0, 40.0]);
    assert_eq!(grid_values(axis, &[35.0, 40.0], row), [30.0]);
    // A limit on the same row of pixels counts too, and one between two lines does not.
    assert_eq!(grid_values(axis, &[34.99, 37.0], row), [30.0, 40.0]);
}

#[test]
fn axis_of_normal_values_does_not_change() {
    assert_eq!(value_axis(212.0, 350.0), (200.0, 50.0, 3));
    assert_eq!(value_axis(300.0, 300.0), (299.0, 1.0, 2));
    assert_eq!(value_axis(0.0, 0.0), (-1.0, 1.0, 2));
    assert_eq!(value_axis(2840.0, 2840.0), (2839.0, 1.0, 2));
    assert_eq!(value_axis(31.0, 40.0), (30.0, 5.0, 2));
    assert_eq!(value_axis(-20.0, 12_000.0), (-5000.0, 5000.0, 4));
}

/// A pointed corner draws a peak that the sensor never had.
#[test]
fn line_of_a_sharp_peak_stays_at_its_value() {
    use nicecooling::widgets::paint::trace_path;
    // One bucket up and one down, as a sensor of whole degrees gives them.
    let points = [(0., 100.), (1., 50.), (2., 100.), (3., 50.), (4., 100.)]
        .map(|(x, y)| gpui::point(gpui::px(x), gpui::px(y)));
    for dash in [None, Some((6., 4.))] {
        let path = trace_path(&points, 2., dash).expect("a path");
        for vertex in &path.vertices {
            let y = f32::from(vertex.xy_position.y);
            // Half of the line width is over the value, and no more.
            assert!((48.9..=101.1).contains(&y), "{y}, dash {dash:?}");
        }
    }
    assert!(trace_path(&points[..1], 2., None).is_none());
}

/// A chart of 3x2 at 1100 px has 175 px inside, and the longest text needs more at 12 px.
#[gpui::test]
fn text_of_an_empty_chart_fits_in_the_smallest_tile(cx: &mut gpui::TestAppContext) {
    use nicecooling::i18n::{DE, FR, IT};
    use nicecooling::screens::leakshield::charts::shape_fitting;
    let window = cx.add_empty_window();
    window.update(|window, _| {
        for locale in [EN, IT, DE, FR] {
            for key in ["no_data", "unreadable"] {
                let text = locale.tr(&format!("dashboards.chart.{key}"));
                let width = |room| {
                    let line = shape_fitting(window, &text, Default::default(), room);
                    f32::from(line.width)
                };
                let full = width(f32::MAX);
                assert!(full > 175., "{text}: the test font is wide");
                assert!(width(175.) <= 175.5, "{text}: {}", width(175.));
                assert_eq!(width(full + 1.), full, "{text} keeps its size");
            }
        }
    });
}
