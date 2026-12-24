mod support;

use nicecooling::history::query::{ChartPoint, Resolution, SeriesData, load_series, window_kind};
use nicecooling::history::views::{AxisLimits, SeriesColor, View, ViewSeries};
use nicecooling::history::{HistoryDb, HistoryWriter};
use nicecooling::i18n::{EN, IT};
use nicecooling::model::{AlarmRecord, AppState, Link, Outcome, Response, Severity};
use nicecooling::screens::history::{
    ChartData, HistoryModel, HistoryState, HistoryUi, Range, SeriesSetup, Side, missing_rows,
    picker_rows, picker_rows_with, series_color,
};
use nicecooling::screens::{Feedback, ScreenInput};
use nicecooling::tokens::Palette;
use support::fixtures::{LEAKSHIELD, alarm, full};
use support::labels;

/// A Unix time on a minute boundary.
const T0: i64 = 1_800_000_000;

fn input<'a>(state: &'a AppState, feedback: &'a Feedback) -> ScreenInput<'a> {
    ScreenInput {
        state,
        now_us: (T0 as u64 + 600) * 1_000_000,
        locale: EN,
        down_since_us: None,
        feedback,
    }
}

/// Two sensors with 1 s samples. "temp" has a gap of 60 s after T0 + 100.
fn loaded(ui: &HistoryUi, now: i64) -> ChartData {
    // The data go into one database, as the writer of the app does.
    let mut writer = HistoryWriter::new(HistoryDb::open_in_memory().unwrap());
    for t in T0..T0 + 400 {
        if !(T0 + 100..T0 + 160).contains(&t) {
            writer.record(
                t,
                "nct6798_temp1",
                "degC",
                Some(30.0 + (t - T0) as f64 / 100.0),
            );
        }
        if t % 2 == 0 {
            writer.record(t, "nct6798_pwm6", "%", Some(60.0));
        }
        writer.tick(t).unwrap();
    }
    writer.tick(T0 + 410).unwrap();
    let (from, to) = ui.window(now);
    let kind = window_kind(writer.db(), &ui.selected, from, to).unwrap();
    ChartData::Loaded(
        ui.selected
            .iter()
            .map(|id| load_series(writer.db(), id, from, to, kind).unwrap())
            .collect(),
    )
}

#[test]
fn history_states() {
    let state = full();
    let feedback = Feedback::default();
    let now = T0 + 400;
    let mut ui = HistoryUi::default();

    // Empty: no sensor selected, with the picker open.
    let empty = HistoryModel::build(
        &input(&state, &feedback),
        &ui,
        &ChartData::Loaded(vec![]),
        now,
        800,
    );
    assert_eq!(empty.state, HistoryState::Empty);
    assert_eq!(empty.empty_text, "Select sensors to chart.");
    assert_eq!(empty.sensors_label, "Sensors");
    assert_eq!(
        empty
            .ranges
            .iter()
            .map(|r| r.label.as_str())
            .collect::<Vec<_>>(),
        ["1 h", "24 h", "48 h", "7 d", "30 d", "1 y"]
    );
    assert!(empty.ranges[0].active && empty.now_active);

    // Ready: two units give two axes, the series have their colors and their legend.
    ui.toggle_sensor("nct6798_temp1");
    ui.toggle_sensor("nct6798_pwm6");
    ui.cursor = Some(T0 + 50);
    let ready = HistoryModel::build(&input(&state, &feedback), &ui, &loaded(&ui, now), now, 800);
    assert_eq!(ready.state, HistoryState::Ready);
    assert_eq!(ready.sensors_label, "2 sensors");
    assert_eq!(ready.charts.len(), 1);
    let axes = &ready.charts[0].axes;
    assert_eq!((axes[0].unit.as_str(), axes[0].side), ("degC", Side::Left));
    assert_eq!((axes[1].unit.as_str(), axes[1].side), ("%", Side::Right));
    assert_eq!(ready.series[0].color, SeriesColor::Series(0));
    assert_eq!(ready.series[1].color, SeriesColor::Series(1));
    assert!(!ready.series[0].dashed);
    assert_eq!(ready.series[0].name, "Water temperature");
    assert_eq!(ready.series[1].name, "Waterpump");
    assert_eq!(ready.series[0].resolution, Resolution::Samples);
    assert!(ready.aggregate_hint.is_none());
    // The legend shows the value at the cursor with the minimum and the maximum of the window.
    assert_eq!(ready.series[0].legend.value, "30.5 °C");
    assert_eq!(
        ready.series[0].legend.text,
        "Water temperature 30.5 °C, min 30.0, max 34.0"
    );

    // No data: the range holds no sample.
    ui.zoom_to(T0 - 5000, T0 - 4000);
    let none = HistoryModel::build(&input(&state, &feedback), &ui, &loaded(&ui, now), now, 800);
    assert_eq!(none.state, HistoryState::NoData);
    assert_eq!(
        none.no_data_text,
        "No data in this range. The app records the history while it runs."
    );

    // Database error: the text and the path.
    ui.reset_zoom();
    let broken = HistoryModel::build(
        &input(&state, &feedback),
        &ui,
        &ChartData::Error {
            path: "/home/u/.local/share/nicecooling/history.db".into(),
            message: "database disk image is malformed".into(),
        },
        now,
        800,
    );
    assert_eq!(broken.state, HistoryState::DatabaseError);
    assert_eq!(broken.error_text, "The history database cannot be read.");
    assert!(
        broken
            .error_path
            .unwrap()
            .starts_with("/home/u/.local/share/nicecooling/history.db")
    );

    // A third unit gets its own chart under the first. A seventh series repeats the colors.
    let mut wide = HistoryUi::default();
    for id in [
        "nct6798_temp1",
        "nct6798_pwm6",
        "loop_1_flow",
        "a",
        "b",
        "c",
        "d",
    ] {
        wide.toggle_sensor(id);
    }
    let data = ChartData::Loaded(
        wide.selected
            .iter()
            .enumerate()
            .map(|(i, id)| nicecooling::history::query::SeriesData {
                sensor: id.clone(),
                unit: ["degC", "%", "l/h", "degC", "degC", "degC", "degC"][i].into(),
                resolution: Resolution::Samples,
                segments: vec![vec![nicecooling::history::query::ChartPoint {
                    t: T0,
                    mean: 1.0,
                    min: 1.0,
                    max: 1.0,
                }]],
            })
            .collect(),
    );
    let many = HistoryModel::build(&input(&state, &feedback), &wide, &data, now, 800);
    assert_eq!(many.charts.len(), 2);
    assert_eq!(many.charts[1].axes[0].unit, "l/h");
    assert_eq!(many.series[6].color, SeriesColor::Series(0));
    assert!(many.series[6].dashed && !many.series[5].dashed);

    // Hiding a legend row keeps the series, flagged.
    let mut hide = HistoryUi::default();
    hide.toggle_sensor("nct6798_temp1");
    hide.toggle_series("nct6798_temp1");
    assert!(
        HistoryModel::build(
            &input(&state, &feedback),
            &hide,
            &loaded(&hide, now),
            now,
            800
        )
        .series[0]
            .hidden
    );

    // Daemon offline: the chart works, the history is in the app.
    let mut offline = full();
    offline.link = nicecooling::model::Link::Offline;
    let model = HistoryModel::build(
        &input(&offline, &feedback),
        &ui,
        &loaded(&ui, now),
        now,
        800,
    );
    assert_eq!(model.state, HistoryState::Ready);

    // The aggregates after 48 hours: the hint shows.
    let mut old = HistoryUi::default();
    old.toggle_sensor("nct6798_temp1");
    old.set_range(Range::Week);
    let mut writer = HistoryWriter::new(HistoryDb::open_in_memory().unwrap());
    for t in T0..T0 + 180 {
        writer.record(t, "nct6798_temp1", "degC", Some((t - T0) as f64));
        writer.tick(t).unwrap();
    }
    let later = T0 + 3 * 24 * 3600;
    let (from, to) = old.window(later);
    let kind = window_kind(writer.db(), &old.selected, from, to).unwrap();
    let series = load_series(writer.db(), "nct6798_temp1", from, to, kind).unwrap();
    assert_eq!(series.resolution, Resolution::Minutes);
    let aggregate = HistoryModel::build(
        &input(&state, &feedback),
        &old,
        &ChartData::Loaded(vec![series]),
        later,
        800,
    );
    assert_eq!(
        aggregate.aggregate_hint.as_deref(),
        Some("1 minute rows: the line is the mean, the band goes from the minimum to the maximum.")
    );
    let first = aggregate.series[0].segments[0][0];
    assert!(
        first.min <= first.mean && first.mean <= first.max && first.min < first.max,
        "the band holds the minute"
    );
}

#[test]
fn gap_drawn_as_break() {
    let ui = {
        let mut ui = HistoryUi::default();
        ui.toggle_sensor("nct6798_temp1");
        ui
    };
    let now = T0 + 400;
    let state = full();
    let feedback = Feedback::default();
    let model = HistoryModel::build(&input(&state, &feedback), &ui, &loaded(&ui, now), now, 800);
    let series = &model.series[0];
    // The line does not cross the gap: two runs of points, 100 and 240 samples.
    assert_eq!(series.segments.len(), 2);
    assert_eq!(series.segments[0].len(), 100);
    assert_eq!(series.segments[1].len(), 240);
    assert_eq!(series.segments[0].last().unwrap().t, T0 + 99);
    assert_eq!(series.segments[1][0].t, T0 + 160);
    // The hatched ground covers the gap and the time before the app first ran. The writer
    // keeps the last 9 s of the run in its buffer.
    assert!(
        model.gaps.contains(&(T0 + 99, T0 + 160)),
        "{:?}",
        model.gaps
    );
    assert_eq!(model.gap_label, "No data: the app did not run");
    // A no-value sample is a break too.
    let mut writer = HistoryWriter::new(HistoryDb::open_in_memory().unwrap());
    for t in T0..T0 + 60 {
        writer.record(t, "x", "degC", if t == T0 + 30 { None } else { Some(1.0) });
        writer.tick(t).unwrap();
    }
    let kind = window_kind(writer.db(), &["x".to_owned()], T0, T0 + 60).unwrap();
    let series = load_series(writer.db(), "x", T0, T0 + 60, kind).unwrap();
    assert_eq!(series.segments.len(), 2);
    assert_eq!(series.segments[0].len(), 30);

    // A picker lists the sensors and the Channels, with their value.
    let rows = picker_rows(&input(&state, &feedback));
    let pump = rows.iter().find(|r| r.id == "nct6798_pwm6").unwrap();
    assert_eq!(
        (pump.name.as_str(), pump.value.as_str()),
        ("Waterpump", "62 %")
    );
}

#[test]
fn the_window_follows_the_toolbar() {
    let now = T0 + 100_000;
    let mut ui = HistoryUi::default();
    assert_eq!(ui.window(now), (now - 3600, now));
    ui.set_range(Range::Day);
    assert_eq!(ui.window(now), (now - 86_400, now));
    ui.back(now);
    assert_eq!(ui.window(now), (now - 2 * 86_400, now - 86_400));
    assert!(!ui.follows_now());
    ui.forward(now);
    assert!(ui.follows_now(), "forward to the end is \"Now\"");
    ui.zoom_to(now - 600, now - 300);
    assert_eq!(ui.window(now), (now - 600, now - 300));
    ui.reset_zoom();
    ui.zoom_around(now, now - 1800, 0.5);
    let (from, to) = ui.window(now);
    assert_eq!(to - from, 43_200);
    ui.go_now();
    assert!(ui.follows_now());
}

#[test]
fn history_labels() {
    let en = labels::load("en");
    let it = labels::load("it");
    // The copy table of docs/ui/screens/history.md.
    let table = [
        ("history.sensors", "Sensors", "Sensori"),
        ("history.range.1h", "1 h", "1 h"),
        ("history.range.24h", "24 h", "24 h"),
        ("history.range.48h", "48 h", "48 h"),
        ("history.range.7d", "7 d", "7 g"),
        ("history.range.30d", "30 d", "30 g"),
        ("history.range.1y", "1 y", "1 a"),
        ("history.now", "Now", "Adesso"),
        ("history.reset_zoom", "Reset zoom", "Reimposta lo zoom"),
        (
            "history.aggregate_hint",
            "1 minute rows: the line is the mean, the band goes from the minimum to the maximum.",
            "Righe al minuto: la linea è la media, la banda va dal minimo al massimo.",
        ),
        (
            "history.gap",
            "No data: the app did not run",
            "Nessun dato: l'app non era in esecuzione",
        ),
        (
            "history.gap_not_recorded",
            "No data: not recorded",
            "Nessun dato: non registrato",
        ),
        ("history.not_recorded", "Not recorded", "Non registrato"),
        (
            "history.empty",
            "Select sensors to chart.",
            "Seleziona i sensori da mostrare.",
        ),
        (
            "history.no_data",
            "No data in this range. The app records the history while it runs.",
            "Nessun dato in questo intervallo. L'app registra la cronologia mentre è in esecuzione.",
        ),
        (
            "history.error",
            "The history database cannot be read.",
            "Il database della cronologia non può essere letto.",
        ),
    ];
    for (key, english, italian) in table {
        assert_eq!(en[key], english, "{key}");
        assert_eq!(it[key], italian, "{key}");
    }
    let state = full();
    let feedback = Feedback::default();
    let mut ui = HistoryUi::default();
    ui.toggle_sensor("nct6798_temp1");
    ui.cursor = Some(T0 + 50);
    let italian = HistoryModel::build(
        &ScreenInput {
            locale: IT,
            ..input(&state, &feedback)
        },
        &ui,
        &loaded(&ui, T0 + 400),
        T0 + 400,
        800,
    );
    assert_eq!(italian.sensors_label, "1 sensore");
    assert_eq!(italian.series[0].legend.value, "30,5 °C");
    assert_eq!(
        italian.series[0].legend.text,
        "Water temperature 30,5 °C, min 30,0, max 34,0"
    );
}

#[test]
fn markers_from_daemon_history() {
    let feedback = Feedback::default();
    let now = T0 + 400;
    let mut ui = HistoryUi::default();
    ui.toggle_sensor("nct6798_temp1");
    let record =
        |instance: &str, event: &str, severity, raised: i64, cleared: Option<i64>| AlarmRecord {
            instance: instance.into(),
            event: event.into(),
            severity,
            source: LEAKSHIELD.into(),
            response: Response::Notify,
            raised_us: raised as u64 * 1_000_000,
            cleared_us: cleared.map(|t| t as u64 * 1_000_000),
            outcome: Outcome::Notified,
            closed_by_restart: false,
            details: Default::default(),
        };
    // A closed row and an active row are markers. The App was not running at the first raise.
    let mut state = full();
    state.snapshot.alarm_history = vec![
        record(
            "a2",
            "leakshield.leak-alarm",
            Severity::Alarm,
            T0 + 300,
            None,
        ),
        record(
            "w1",
            "leakshield.leak-warning",
            Severity::Warning,
            T0 + 200,
            Some(T0 + 250),
        ),
        record(
            "old",
            "leakshield.leak-alarm",
            Severity::Alarm,
            T0 - 5000,
            Some(T0 - 4900),
        ),
    ];
    let markers =
        HistoryModel::build(&input(&state, &feedback), &ui, &loaded(&ui, now), now, 800).markers;
    let shown: Vec<(i64, &str, &str)> = markers
        .iter()
        .map(|m| (m.t, m.title.as_str(), m.instance.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            (T0 + 300, "Large leak Alarm", "a2"),
            (T0 + 200, "Leak Warning", "w1"),
        ]
    );

    // The active Alarms of the snapshot alone are no markers: the history rows are.
    let mut active_only = full();
    active_only.snapshot.alarms = vec![alarm(
        "a1",
        "leakshield.leak-alarm",
        LEAKSHIELD,
        Response::Notify,
        0,
    )];
    assert!(
        HistoryModel::build(
            &input(&active_only, &feedback),
            &ui,
            &loaded(&ui, now),
            now,
            800
        )
        .markers
        .is_empty()
    );
}

#[test]
fn newer_database_shows_its_own_text_with_the_path() {
    let state = full();
    let feedback = Feedback::default();
    let mut ui = HistoryUi::default();
    ui.toggle_sensor("nct6798_temp1");
    let path = "/home/u/.local/share/nicecooling/history.db";
    let model = HistoryModel::build(
        &input(&state, &feedback),
        &ui,
        &ChartData::Newer { path: path.into() },
        T0,
        800,
    );
    assert_eq!(model.state, HistoryState::DatabaseError);
    assert_eq!(
        model.error_text,
        "The history database is from a newer version of nicecooling."
    );
    assert_eq!(model.error_path.as_deref(), Some(path));
    assert!(model.charts.is_empty());
}

#[test]
fn minute_rows_hint_text() {
    let state = full();
    let feedback = Feedback::default();
    let mut ui = HistoryUi::default();
    ui.toggle_sensor("nct6798_temp1");
    let mut data = loaded(&ui, T0 + 400);
    let build = |data: &ChartData, locale| {
        HistoryModel::build(
            &ScreenInput {
                locale,
                ..input(&state, &feedback)
            },
            &ui,
            data,
            T0 + 400,
            800,
        )
        .aggregate_hint
    };
    assert_eq!(build(&data, EN), None);
    if let ChartData::Loaded(series) = &mut data {
        series[0].resolution = Resolution::Minutes;
    }
    assert_eq!(
        build(&data, EN).as_deref(),
        Some("1 minute rows: the line is the mean, the band goes from the minimum to the maximum.")
    );
    assert_eq!(
        build(&data, IT).as_deref(),
        Some("Righe al minuto: la linea è la media, la banda va dal minimo al massimo.")
    );
}

#[test]
fn not_recorded_tag_in_legend_and_picker() {
    let state = full();
    let feedback = Feedback::default();
    let mut ui = HistoryUi::default();
    ui.toggle_sensor("nct6798_temp1");
    ui.toggle_sensor("nct6798_pwm6");
    ui.excluded = ["nct6798_temp1".to_owned()].into();
    let input = input(&state, &feedback);
    let model = HistoryModel::build(&input, &ui, &loaded(&ui, T0 + 400), T0 + 400, 800);
    assert_eq!(model.series[0].legend.tags, ["Not recorded"]);
    assert!(model.series[1].legend.tags.is_empty());
    assert!(!model.series[0].segments.is_empty(), "the old rows stay");
    let tags = |rows: Vec<nicecooling::screens::history::PickerRow>| -> Vec<(String, String)> {
        rows.into_iter()
            .filter_map(|row| Some((row.id, row.tag?)))
            .collect()
    };
    assert_eq!(
        tags(picker_rows_with(&input, &ui.excluded)),
        [("nct6798_temp1".to_owned(), "Not recorded".to_owned())]
    );
    assert!(tags(picker_rows(&input)).is_empty());
}

/// The gap label of a chart of the temperature and the Channel, with this list and these hidden
/// rows.
fn gap_label(excluded: &[&str], hidden: &[&str]) -> String {
    let state = full();
    let feedback = Feedback::default();
    let mut ui = HistoryUi::default();
    ui.toggle_sensor("nct6798_temp1");
    ui.toggle_sensor("nct6798_pwm6");
    ui.excluded = excluded.iter().map(|id| (*id).to_owned()).collect();
    ui.hidden = hidden.iter().map(|id| (*id).to_owned()).collect();
    let data = loaded(&ui, T0 + 400);
    HistoryModel::build(&input(&state, &feedback), &ui, &data, T0 + 400, 800).gap_label
}

#[test]
fn gap_label_is_not_recorded_when_every_series_is_excluded() {
    let both = ["nct6798_temp1", "nct6798_pwm6"];
    assert_eq!(gap_label(&both, &[]), "No data: not recorded");
    // A hidden Series does not count.
    assert_eq!(gap_label(&both[..1], &both[1..]), "No data: not recorded");
}

#[test]
fn gap_label_is_app_did_not_run_with_a_recorded_series() {
    let both = ["nct6798_temp1", "nct6798_pwm6"];
    assert_eq!(gap_label(&[], &[]), "No data: the app did not run");
    assert_eq!(gap_label(&both[..1], &[]), "No data: the app did not run");
    assert_eq!(gap_label(&both, &both), "No data: the app did not run");
}

fn view_series(sensor: &str, name: &str, color: SeriesColor) -> ViewSeries {
    ViewSeries {
        sensor: sensor.into(),
        name: name.into(),
        color,
        width: 2,
        fill: false,
        hidden: false,
    }
}

/// "Loop temperatures": four Series over 24 hours, with 20 to 45 for degC.
fn loop_view() -> View {
    View {
        name: "Loop temperatures".into(),
        range: Range::Day,
        series: vec![
            view_series(
                "nct6798_temp1",
                "Water temperature",
                SeriesColor::Custom(0x21_90A4),
            ),
            ViewSeries {
                width: 4,
                fill: true,
                ..view_series("k10temp_tctl", "CPU temperature", SeriesColor::Series(0))
            },
            ViewSeries {
                hidden: true,
                ..view_series("nct6798_pwm6", "Waterpump", SeriesColor::Series(2))
            },
            view_series("gpu_temp", "GPU temperature", SeriesColor::Series(3)),
        ],
        axes: vec![AxisLimits {
            unit: "degC".into(),
            min: 20.0,
            max: 45.0,
        }],
    }
}

/// The chart of `ui` with `segments` of values for each selected sensor, one value per second.
fn model_with(ui: &HistoryUi, state: &AppState, values: &[f64]) -> HistoryModel {
    let feedback = Feedback::default();
    let data = ChartData::Loaded(
        ui.selected
            .iter()
            .map(|id| SeriesData {
                sensor: id.clone(),
                unit: if id == "nct6798_pwm6" { "%" } else { "degC" }.into(),
                resolution: Resolution::Samples,
                segments: vec![
                    values
                        .iter()
                        .enumerate()
                        .map(|(i, value)| ChartPoint {
                            t: T0 - 100 + i as i64,
                            mean: *value,
                            min: *value,
                            max: *value,
                        })
                        .collect(),
                ],
            })
            .collect(),
    );
    HistoryModel::build(&input(state, &feedback), ui, &data, T0, 800)
}

#[test]
fn load_view_sets_series_range_styles_and_limits() {
    let mut ui = HistoryUi::default();
    ui.toggle_sensor("fan1");
    ui.load(&loop_view());
    assert_eq!(
        ui.selected,
        ["nct6798_temp1", "k10temp_tctl", "nct6798_pwm6", "gpu_temp"]
    );
    assert_eq!(ui.range, Range::Day);
    assert_eq!(ui.hidden, ["nct6798_pwm6".to_owned()].into());
    let model = model_with(&ui, &full(), &[30.0, 31.0]);
    assert_eq!(model.series[0].color, SeriesColor::Custom(0x21_90A4));
    assert_eq!((model.series[1].width, model.series[1].fill), (4, true));
    let axis = &model.charts[0].axes[0];
    assert_eq!((axis.min, axis.max), (20.0, 45.0));
}

#[test]
fn load_view_follows_now_with_no_zoom() {
    let mut ui = HistoryUi::default();
    ui.zoom_to(T0 - 700_000, T0 - 600_000);
    ui.end = Some(T0 - 5000);
    ui.load(&loop_view());
    assert!(ui.follows_now());
    assert_eq!(ui.window(T0), (T0 - 86_400, T0));
}

#[test]
fn fifth_series_marks_the_view_as_changed() {
    let state = full();
    let mut ui = HistoryUi::default();
    assert!(!ui.changed(&state), "no View is loaded");
    ui.load(&loop_view());
    assert!(!ui.changed(&state));
    // A zoom and a new time are no part of a View.
    ui.zoom_to(T0 - 700, T0 - 100);
    assert!(!ui.changed(&state));
    ui.toggle_sensor("loop_1_flow");
    assert!(ui.changed(&state));
    ui.toggle_sensor("loop_1_flow");
    assert!(!ui.changed(&state));
    ui.setups.get_mut("gpu_temp").unwrap().width = 3;
    assert!(ui.changed(&state));
}

#[test]
fn save_view_clears_the_mark() {
    let state = full();
    let mut ui = HistoryUi::default();
    ui.load(&loop_view());
    ui.toggle_sensor("loop_1_flow");
    let saved = ui.as_view("Loop temperatures", &state);
    assert_eq!(saved.series.len(), 5);
    assert_eq!(saved.series[4].color, SeriesColor::Series(4));
    assert_eq!(saved.axes, loop_view().axes);
    ui.view = Some(saved);
    assert!(!ui.changed(&state));
}

#[test]
fn save_keeps_a_series_that_is_not_found() {
    let mut ui = HistoryUi::default();
    ui.load(&loop_view());
    let saved = ui.as_view("Copy", &full());
    assert_eq!(saved.series[3].sensor, "gpu_temp");
    assert_eq!(saved.series[3].name, "GPU temperature");
}

#[test]
fn default_style_is_the_position_color_2_px_and_no_fill() {
    let mut ui = HistoryUi::default();
    for sensor in ["nct6798_temp1", "k10temp_tctl", "nct6798_pwm6"] {
        ui.toggle_sensor(sensor);
    }
    let model = model_with(&ui, &full(), &[30.0, 31.0]);
    let third = &model.series[2];
    assert_eq!(third.color, SeriesColor::Series(2));
    assert_eq!((third.width, third.fill, third.dashed), (2, false, false));
}

#[test]
fn seventh_series_is_dashed_with_any_color() {
    let mut ui = HistoryUi::default();
    for i in 0..8 {
        ui.toggle_sensor(&format!("s{i}"));
    }
    ui.setups.insert(
        "s7".into(),
        SeriesSetup {
            color: Some(SeriesColor::Custom(0x3A_944A)),
            ..SeriesSetup::default()
        },
    );
    let model = model_with(&ui, &full(), &[1.0, 2.0]);
    let dashed: Vec<bool> = model.series.iter().map(|s| s.dashed).collect();
    assert_eq!(
        dashed,
        [false, false, false, false, false, false, true, true]
    );
    assert_eq!(model.series[6].color, SeriesColor::Series(0));
    assert_eq!(model.series[7].color, SeriesColor::Custom(0x3A_944A));
}

#[test]
fn series_color_follows_the_palette() {
    let (light, dark) = (Palette::new(false), Palette::new(true));
    let second = SeriesColor::Series(1);
    assert_eq!(series_color(second, &light), light.series[1]);
    assert_eq!(series_color(second, &dark), dark.series[1]);
    assert_ne!(light.series[1], dark.series[1]);
}

#[test]
fn custom_color_is_the_same_in_both_palettes() {
    let green = SeriesColor::Custom(0x3A_944A);
    let color = series_color(green, &Palette::new(false));
    assert_eq!(color, series_color(green, &Palette::new(true)));
    assert_eq!(color, gpui::rgb(0x3A_944A).into());
}

/// A chart of `sensors` with the limits 20 to 45 for degC.
fn limited(sensors: &[&str]) -> HistoryUi {
    let mut ui = HistoryUi::default();
    for sensor in sensors {
        ui.toggle_sensor(sensor);
    }
    ui.limits.insert("degC".into(), (20.0, 45.0));
    ui
}

#[test]
fn fixed_limits_20_to_45_set_the_axis() {
    let mut ui = limited(&["nct6798_temp1", "nct6798_pwm6"]);
    let state = full();
    let axes = |ui: &HistoryUi| -> Vec<(String, f64, f64)> {
        let model = model_with(ui, &state, &[30.0, 31.0]);
        let axes = model.charts[0].axes.iter();
        axes.map(|a| (a.unit.clone(), a.min, a.max)).collect()
    };
    let fixed = axes(&ui);
    assert_eq!(fixed[0], ("degC".into(), 20.0, 45.0));
    ui.limits.clear();
    let automatic = axes(&ui);
    assert_ne!(automatic[0], fixed[0]);
    assert_eq!(automatic[1], fixed[1], "the other unit is automatic");
}

#[test]
fn fixed_limits_apply_to_every_chart_of_the_unit() {
    // The third unit has a chart of its own: its limits come from the same place.
    let mut ui = HistoryUi::default();
    for sensor in ["nct6798_temp1", "nct6798_pwm6", "loop_1_flow"] {
        ui.toggle_sensor(sensor);
    }
    for unit in ["degC", "%", "l/h"] {
        ui.limits.insert(unit.into(), (20.0, 45.0));
    }
    let model = model_with(&ui, &full(), &[30.0, 31.0]);
    assert_eq!(model.charts.len(), 2);
    for axis in model.charts.iter().flat_map(|chart| &chart.axes) {
        assert_eq!((axis.min, axis.max), (20.0, 45.0), "{}", axis.unit);
    }
}

#[test]
fn value_47_2_sets_the_caption_and_keeps_the_legend_maximum() {
    let ui = limited(&["nct6798_temp1", "nct6798_pwm6"]);
    let model = model_with(&ui, &full(), &[30.0, 47.2, 31.0]);
    let legend = &model.series[0].legend;
    assert_eq!(
        legend.caption.as_deref(),
        Some("Values outside the axis limits")
    );
    assert_eq!(legend.extremes, "min 30.0, max 47.2");
    assert_eq!(model.series[1].legend.caption, None, "another unit");
}

#[test]
fn values_inside_the_limits_show_no_caption() {
    let ui = limited(&["nct6798_temp1"]);
    let model = model_with(&ui, &full(), &[20.0, 45.0]);
    assert_eq!(model.series[0].legend.caption, None);
}

/// The View of `loop_view` in a daemon state.
fn gpu_legend(state: &AppState) -> (String, Vec<String>) {
    let mut ui = HistoryUi::default();
    ui.load(&loop_view());
    let model = model_with(&ui, state, &[30.0, 31.0]);
    let gpu = &model.series[3];
    assert!(!gpu.segments.is_empty(), "the stored rows show");
    (gpu.legend.name.clone(), gpu.legend.tags.clone())
}

#[test]
fn sensor_not_found_keeps_the_stored_name_and_the_tag() {
    assert_eq!(
        gpu_legend(&full()),
        ("GPU temperature".into(), vec!["Sensor not found".into()])
    );
    // The picker has a row that takes the Series out of the chart.
    let (state, feedback) = (full(), Feedback::default());
    let mut ui = HistoryUi::default();
    ui.load(&loop_view());
    let rows = missing_rows(&input(&state, &feedback), &ui);
    let rows: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(rows, ["GPU temperature"]);
}

#[test]
fn returned_sensor_has_no_tag() {
    let mut state = full();
    let mut gpu = state.snapshot.sensors["nct6798_temp1"].clone();
    gpu.id = "gpu_temp".into();
    gpu.name = "GPU edge".into();
    state.snapshot.sensors.insert("gpu_temp".into(), gpu);
    assert_eq!(gpu_legend(&state), ("GPU edge".into(), Vec::new()));
}

#[test]
fn no_not_found_tag_while_the_daemon_is_offline() {
    let mut state = full();
    state.link = Link::Offline;
    assert_eq!(gpu_legend(&state).1, Vec::<String>::new());
    let never = AppState {
        link: Link::Offline,
        ..AppState::default()
    };
    assert_eq!(gpu_legend(&never), ("GPU temperature".into(), Vec::new()));
}

#[test]
fn first_open_from_the_sidebar_loads_the_last_view() {
    let view = loop_view();
    let mut ui = HistoryUi::default();
    ui.open(None, Some(&view));
    assert_eq!(ui.view.as_ref(), Some(&view));
    assert_eq!(ui.selected.len(), 4);
    // A later open keeps the chart that the user changed.
    ui.toggle_sensor("gpu_temp");
    ui.open(None, Some(&view));
    assert_eq!(ui.selected.len(), 3);
    let mut empty = HistoryUi::default();
    empty.open(None, None);
    assert!(empty.selected.is_empty() && empty.view.is_none());
}

#[test]
fn open_from_the_sensors_screen_loads_no_view() {
    let mut ui = HistoryUi::default();
    ui.load(&loop_view());
    ui.open(Some("nct6798_temp1"), Some(&loop_view()));
    assert_eq!(ui.selected, ["nct6798_temp1"]);
    assert_eq!(ui.view, None);
    assert!(ui.setups.is_empty() && ui.limits.is_empty() && ui.hidden.is_empty());
}

#[test]
fn open_from_the_sidebar_after_a_sensor_open_keeps_the_chart() {
    let mut ui = HistoryUi::default();
    ui.open(Some("nct6798_temp1"), Some(&loop_view()));
    ui.open(None, Some(&loop_view()));
    assert_eq!(ui.selected, ["nct6798_temp1"]);
    assert_eq!(ui.view, None);
}
