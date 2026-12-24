//! The geometry of a chart of the History screen.

mod support;

use nicecooling::history::notes::Note;
use nicecooling::history::query::{ChartPoint, Resolution, SeriesData};
use nicecooling::history::views::SeriesColor;
use nicecooling::i18n::EN;
use nicecooling::model::{AlarmRecord, AppState, Outcome, Response, Severity};
use nicecooling::screens::history::{ChartData, HistoryModel, HistoryUi, SeriesSetup, nice_range};
use nicecooling::screens::history_layout::{
    ChartLayout, Ink, Point, Shape, gap_label_place, layout, tick_texts,
};
use nicecooling::screens::{Feedback, ScreenInput};
use support::fixtures::full;

const T0: i64 = 1_800_000_000;
/// The plot of the tests: 1 px for each second of the hour, and 100 px high.
const SIZE: (f32, f32) = (3600.0, 100.0);

/// A run of points: the second of the hour, the minimum, the mean and the maximum.
type Run = Vec<(i64, f64, f64, f64)>;

/// A run of equal minimum, mean and maximum.
fn line(points: &[(i64, f64)]) -> Run {
    points.iter().map(|(t, v)| (*t, *v, *v, *v)).collect()
}

/// The setup of a chart of the hour that ends at `T0`.
struct Chart {
    ui: HistoryUi,
    state: AppState,
    runs: Vec<Vec<Run>>,
    resolution: Resolution,
}

impl Chart {
    /// A temperature with the fixed limits 20 to 45.
    fn new(runs: Vec<Run>) -> Self {
        let mut chart = Self {
            ui: HistoryUi::default(),
            state: full(),
            runs: Vec::new(),
            resolution: Resolution::Samples,
        };
        chart.add("nct6798_temp1", runs);
        chart.ui.limits.insert("degC".into(), (20.0, 45.0));
        chart
    }

    fn add(&mut self, sensor: &str, runs: Vec<Run>) {
        self.ui.toggle_sensor(sensor);
        self.runs.push(runs);
    }

    fn setup(&mut self, sensor: &str) -> &mut SeriesSetup {
        self.ui.setups.entry(sensor.to_owned()).or_default()
    }

    fn layout(&self) -> ChartLayout {
        let data = self
            .ui
            .selected
            .iter()
            .zip(&self.runs)
            .map(|(sensor, runs)| SeriesData {
                sensor: sensor.clone(),
                unit: "degC".into(),
                resolution: self.resolution,
                segments: runs
                    .iter()
                    .map(|run| {
                        run.iter()
                            .map(|(t, min, mean, max)| ChartPoint {
                                t: T0 - 3600 + t,
                                mean: *mean,
                                min: *min,
                                max: *max,
                            })
                            .collect()
                    })
                    .collect(),
            })
            .collect();
        let feedback = Feedback::default();
        let input = ScreenInput {
            state: &self.state,
            now_us: T0 as u64 * 1_000_000,
            locale: EN,
            down_since_us: None,
            feedback: &feedback,
        };
        let model = HistoryModel::build(&input, &self.ui, &ChartData::Loaded(data), T0, 4000);
        layout(&model, &model.charts[0], SIZE)
    }
}

/// The lines of the Series, without the grid, the axis and the markers.
fn series_lines(layout: &ChartLayout) -> Vec<(Vec<Point>, f32, SeriesColor, bool)> {
    layout
        .shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Line {
                points,
                width,
                ink: Ink::Series(color),
                dash,
            } => Some((points.clone(), *width, *color, dash.is_some())),
            _ => None,
        })
        .collect()
}

fn areas(layout: &ChartLayout) -> Vec<(Vec<Point>, f32)> {
    let shapes = layout.shapes.iter();
    shapes
        .filter_map(|shape| match shape {
            Shape::Area {
                points, opacity, ..
            } => Some((points.clone(), *opacity)),
            _ => None,
        })
        .collect()
}

#[test]
fn layout_scales_time_and_value_to_the_plot() {
    let layout = Chart::new(vec![line(&[(0, 45.0), (1800, 20.0), (3600, 45.0)])]).layout();
    assert_eq!(
        series_lines(&layout)[0].0,
        [(0.0, 0.0), (1800.0, 100.0), (3600.0, 0.0)]
    );
    let axis = &layout.labels.axes[0];
    assert_eq!((axis.unit.as_str(), axis.digits), ("\u{b0}C", 2));
    assert_eq!(
        axis.ticks,
        [
            (0.0, 45.0),
            (25.0, 38.75),
            (50.0, 32.5),
            (75.0, 26.25),
            (100.0, 20.0)
        ]
    );
    assert_eq!(layout.labels.times[0], (0.0, T0 - 3600));
    assert_eq!(layout.labels.times[4], (3600.0, T0));
}

#[test]
fn layout_value_32_5_is_in_the_middle_of_20_to_45() {
    let layout = Chart::new(vec![line(&[(0, 32.5), (10, 32.5)])]).layout();
    assert_eq!(series_lines(&layout)[0].0, [(0.0, 50.0), (10.0, 50.0)]);
}

#[test]
fn layout_cuts_a_line_at_fixed_limits() {
    // From the middle to 57.5, which is 50 px above the plot, and down to 7.5, 50 px below it.
    let layout = Chart::new(vec![line(&[
        (0, 32.5),
        (100, 57.5),
        (300, 7.5),
        (400, 32.5),
    ])])
    .layout();
    let lines: Vec<_> = series_lines(&layout).into_iter().map(|l| l.0).collect();
    assert_eq!(
        lines,
        [
            vec![(0.0, 50.0), (50.0, 0.0)],
            vec![(150.0, 0.0), (250.0, 100.0)],
            vec![(350.0, 100.0), (400.0, 50.0)],
        ]
    );
    let huge = Chart::new(vec![line(&[(0, 32.5), (100, f64::MAX), (200, 32.5)])]).layout();
    let points = series_lines(&huge).into_iter().flat_map(|line| line.0);
    assert!(
        points
            .into_iter()
            .all(|(x, y)| x.is_finite() && (0.0..=100.0).contains(&y))
    );
    // A line that is outside for the whole window draws nothing.
    let outside = Chart::new(vec![line(&[(0, 50.0), (100, 60.0)])]).layout();
    assert!(series_lines(&outside).is_empty());
}

#[test]
fn layout_fill_goes_to_the_lower_edge_at_10_percent() {
    let mut chart = Chart::new(vec![line(&[(0, 32.5), (100, 57.5)])]);
    assert!(areas(&chart.layout()).is_empty(), "no fill by default");
    chart.setup("nct6798_temp1").fill = true;
    assert_eq!(
        areas(&chart.layout()),
        [(
            vec![
                (0.0, 50.0),
                (50.0, 0.0),
                (100.0, 0.0),
                (100.0, 100.0),
                (0.0, 100.0)
            ],
            0.1
        )]
    );
}

#[test]
fn layout_band_for_minute_rows_at_20_percent() {
    let run = vec![(0, 20.0, 32.5, 45.0), (60, 32.5, 32.5, 45.0)];
    let mut chart = Chart::new(vec![run]);
    assert!(areas(&chart.layout()).is_empty());
    chart.resolution = Resolution::Minutes;
    let layout = chart.layout();
    let (points, opacity) = areas(&layout).remove(0);
    assert_eq!(opacity, 0.2);
    let start = points[0].0;
    assert_eq!(
        points,
        [
            (start, 0.0),
            (start + 60.0, 0.0),
            (start + 60.0, 50.0),
            (start, 100.0)
        ]
    );
}

#[test]
fn layout_gap_area() {
    let run = |from: i64, to: i64| line(&(from..=to).map(|t| (t, 30.0)).collect::<Vec<_>>());
    let layout = Chart::new(vec![run(0, 1000), run(1600, 3600)]).layout();
    let gaps: Vec<_> = layout
        .shapes
        .iter()
        .filter(|shape| matches!(shape, Shape::Gap { .. }))
        .collect();
    assert_eq!(
        gaps,
        [&Shape::Gap {
            x: 1000.0,
            width: 600.0
        }]
    );
}

#[test]
fn layout_marker_lines() {
    let mut chart = Chart::new(vec![line(&[(0, 30.0), (3600, 30.0)])]);
    let marker = |t: i64, severity: Severity| AlarmRecord {
        instance: format!("a{t}"),
        event: "leakshield.leak-alarm".into(),
        severity,
        source: "s".into(),
        response: Response::Notify,
        raised_us: (T0 - 3600 + t) as u64 * 1_000_000,
        cleared_us: None,
        outcome: Outcome::None,
        closed_by_restart: false,
        details: Default::default(),
    };
    chart.state.snapshot.alarm_history = vec![
        marker(900, Severity::Alarm),
        marker(1800, Severity::Warning),
    ];
    let layout = chart.layout();
    for (x, wanted) in [(900.0, Ink::Alarm), (1800.0, Ink::Warning)] {
        let found = layout.shapes.iter().any(|shape| {
            matches!(shape, Shape::Line { points, ink, .. }
                if *ink == wanted && points == &[(x, 0.0), (x, 100.0)])
        });
        assert!(found, "{wanted:?}");
    }
    assert_eq!(layout.labels.markers, [900.0, 1800.0]);
}

#[test]
fn layout_line_has_the_width_and_the_color_of_the_series() {
    let mut chart = Chart::new(vec![line(&[(0, 30.0), (10, 30.0)])]);
    let green = SeriesColor::Custom(0x3A_944A);
    let setup = chart.setup("nct6798_temp1");
    setup.width = 4;
    setup.color = Some(green);
    let (_, width, color, dashed) = series_lines(&chart.layout()).remove(0);
    assert_eq!((width, color, dashed), (4.0, green, false));
}

#[test]
fn layout_dashes_the_seventh_series() {
    let mut chart = Chart::new(vec![line(&[(0, 30.0), (10, 30.0)])]);
    for i in 1..7 {
        chart.add(&format!("s{i}"), vec![line(&[(0, 30.0), (10, 30.0)])]);
    }
    let lines = series_lines(&chart.layout());
    let dashed: Vec<bool> = lines.iter().map(|line| line.3).collect();
    assert_eq!(dashed, [false, false, false, false, false, false, true]);
    assert_eq!(lines[6].2, SeriesColor::Series(0));
}

#[test]
fn layout_leaves_a_hidden_series_out() {
    let mut chart = Chart::new(vec![line(&[(0, 30.0), (10, 30.0)])]);
    chart.add("k10temp_tctl", vec![line(&[(0, 40.0), (10, 40.0)])]);
    chart.setup("nct6798_temp1").fill = true;
    chart.ui.toggle_series("nct6798_temp1");
    let layout = chart.layout();
    let lines = series_lines(&layout);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].2, SeriesColor::Series(1));
    assert!(areas(&layout).is_empty());
}

#[test]
fn layout_note_line_and_icon_place() {
    let mut chart = Chart::new(vec![line(&[(0, 30.0), (3600, 30.0)])]);
    chart.ui.notes = vec![Note {
        id: 1,
        t: T0 - 3600 + 200,
        text: "Fan curve changed".into(),
    }];
    let layout = chart.layout();
    let notes: Vec<_> = layout
        .shapes
        .iter()
        .filter(|shape| matches!(shape, Shape::Line { ink: Ink::Note, .. }))
        .collect();
    let [Shape::Line { points, dash, .. }] = notes.as_slice() else {
        panic!("one line: {notes:?}");
    };
    assert_eq!(points, &[(200.0, 0.0), (200.0, 100.0)]);
    assert!(dash.is_some());
    assert_eq!(layout.labels.notes, [200.0]);
}

#[test]
fn gap_label_is_in_the_middle_of_the_widest_gap_with_room() {
    let gap = |x: f32, width: f32| Shape::Gap { x, width };
    let shapes = [gap(0.0, 100.0), gap(200.0, 300.0), gap(900.0, 150.0)];
    assert_eq!(gap_label_place(&shapes, 200.0), Some(350.0));
    assert_eq!(gap_label_place(&shapes, 288.0), Some(350.0));
    assert_eq!(gap_label_place(&shapes, 289.0), None, "no gap has room");
    assert_eq!(gap_label_place(&[], 10.0), None);
}

#[test]
fn automatic_axis_has_round_steps() {
    for (min, max, range) in [
        (30.0, 31.0, (29.5, 31.5)),
        (28.0, 36.0, (28.0, 36.0)),
        (0.0, 100.0, (0.0, 100.0)),
        (28.7, 35.8, (28.0, 36.0)),
        (36.0, 56.0, (35.0, 60.0)),
        (0.0, 0.0, (0.0, 2.0)),
        (640.0, 2840.0, (0.0, 4000.0)),
        (-3.0, 4.0, (-4.0, 4.0)),
    ] {
        let (low, high) = nice_range(min, max);
        assert!(low <= min && max <= high, "{min} to {max}: {low} to {high}");
        let step = (high - low) / 4.0;
        let digit = step / 10_f64.powf(step.log10().floor());
        assert!(
            [1.0, 2.0, 2.5, 5.0]
                .iter()
                .any(|d| (d - digit).abs() < 1e-9),
            "{min} to {max}: step {step}"
        );
        if range != (35.0, 60.0) {
            assert_eq!((low, high), range, "{min} to {max}");
        }
    }
    assert!(nice_range(-1e6, 1e6).0 <= -1e6);
}

#[test]
fn tick_labels_show_their_value() {
    let texts = |limits: (f64, f64)| {
        let mut chart = Chart::new(vec![line(&[(0, 30.0), (10, 30.0)])]);
        chart.ui.limits.insert("degC".into(), limits);
        tick_texts(&chart.layout().labels.axes[0], EN)
    };
    assert_eq!(
        texts((20.0, 45.0)),
        ["45.00", "38.75", "32.50", "26.25", "20.00"]
    );
    assert_eq!(texts((20.0, 60.0)), ["60", "50", "40", "30", "20"]);
    assert_eq!(
        texts((29.0, 31.0)),
        ["31.0", "30.5", "30.0", "29.5", "29.0"]
    );
    // Limits with no short step: two labels are never the same.
    for limits in [(0.0, 1.0 / 3.0), (20.0, 20.01), (-1e6, 999_999.5)] {
        let mut texts = texts(limits);
        texts.dedup();
        assert_eq!(texts.len(), 5, "{limits:?}: {texts:?}");
    }
}
