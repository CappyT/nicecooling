//! The History screen (`docs/ui/screens/history.md`): charts of any set of sensors over time.
//! The app records the history, so a gap means that no session ran the app.

use std::collections::{BTreeMap, BTreeSet};

use gpui::{Hsla, rgb};
use serde::{Deserialize, Serialize};

use crate::history::notes::{Note, show_end};
use crate::history::query::{ChartPoint, Resolution, SeriesData, downsample};
use crate::history::views::{AxisLimits, SeriesColor, View, ViewSeries};
use crate::model::{AppState, Link, Severity};
use crate::screens::ScreenInput;
use crate::screens::format::{number, unit_text, value_text};
use crate::tokens::Palette;

/// The ranges of the toolbar. The names are those of the Views file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Range {
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "24h")]
    Day,
    #[serde(rename = "48h")]
    TwoDays,
    #[serde(rename = "7d")]
    Week,
    #[serde(rename = "30d")]
    Month,
    #[serde(rename = "1y")]
    Year,
}

impl Range {
    pub const ALL: [Self; 6] = [
        Self::Hour,
        Self::Day,
        Self::TwoDays,
        Self::Week,
        Self::Month,
        Self::Year,
    ];

    pub fn seconds(self) -> i64 {
        match self {
            Self::Hour => 3600,
            Self::Day => 24 * 3600,
            Self::TwoDays => 48 * 3600,
            Self::Week => 7 * 24 * 3600,
            Self::Month => 30 * 24 * 3600,
            Self::Year => 365 * 24 * 3600,
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Hour => "history.range.1h",
            Self::Day => "history.range.24h",
            Self::TwoDays => "history.range.48h",
            Self::Week => "history.range.7d",
            Self::Month => "history.range.30d",
            Self::Year => "history.range.1y",
        }
    }
}

/// What the user set for one Series of the chart.
#[derive(Clone, Debug, PartialEq)]
pub struct SeriesSetup {
    /// `None` is the series color of the position.
    pub color: Option<SeriesColor>,
    /// 1 to 4 px.
    pub width: u8,
    pub fill: bool,
    /// The name that the loaded View holds, for a sensor that the daemon does not report.
    pub name: Option<String>,
}

impl Default for SeriesSetup {
    fn default() -> Self {
        Self {
            color: None,
            width: 2,
            fill: false,
            name: None,
        }
    }
}

/// What the user changes on the screen.
#[derive(Clone, Debug)]
pub struct HistoryUi {
    pub selected: Vec<String>,
    pub range: Range,
    /// The end of the window in Unix seconds. `None` follows "Now".
    pub end: Option<i64>,
    /// A zoom: the window that a drag or the wheel chose.
    pub zoom: Option<(i64, i64)>,
    /// The legend rows that the user switched off.
    pub hidden: BTreeSet<String>,
    /// The cursor in Unix seconds.
    pub cursor: Option<i64>,
    pub picker_open: bool,
    /// The sensors and the Channels that the app does not record.
    pub excluded: BTreeSet<String>,
    /// By sensor. A Series with no entry has the defaults.
    pub setups: BTreeMap<String, SeriesSetup>,
    /// The fixed limits by unit. A unit with no entry has an automatic axis.
    pub limits: BTreeMap<String, (f64, f64)>,
    /// The Notes of the window, from the last read of the database.
    pub notes: Vec<Note>,
    /// The loaded View, as it was loaded or saved.
    pub view: Option<View>,
    /// The screen opened since the start of the app.
    pub opened: bool,
}

impl Default for HistoryUi {
    fn default() -> Self {
        Self {
            selected: Vec::new(),
            range: Range::Hour,
            end: None,
            zoom: None,
            hidden: BTreeSet::new(),
            cursor: None,
            picker_open: false,
            excluded: BTreeSet::new(),
            setups: BTreeMap::new(),
            limits: BTreeMap::new(),
            notes: Vec::new(),
            view: None,
            opened: false,
        }
    }
}

impl HistoryUi {
    /// The window in Unix seconds.
    pub fn window(&self, now: i64) -> (i64, i64) {
        if let Some(zoom) = self.zoom {
            return zoom;
        }
        let end = self.end.unwrap_or(now);
        (end - self.range.seconds(), end)
    }

    /// "Now" is active: the chart follows the live values.
    pub fn follows_now(&self) -> bool {
        self.end.is_none() && self.zoom.is_none()
    }

    pub fn set_range(&mut self, range: Range) {
        self.range = range;
        self.zoom = None;
    }

    pub fn back(&mut self, now: i64) {
        let (from, to) = self.window(now);
        self.shift(now, -(to - from));
    }

    pub fn forward(&mut self, now: i64) {
        let (from, to) = self.window(now);
        self.shift(now, to - from);
    }

    /// Shift the window. It never goes past "now".
    pub fn shift(&mut self, now: i64, seconds: i64) {
        let (from, to) = self.window(now);
        let (from, to) = (from + seconds, to + seconds);
        if to >= now {
            match self.zoom {
                Some(_) => self.zoom = Some((now - (to - from), now)),
                None => self.end = None,
            }
            return;
        }
        match self.zoom {
            Some(_) => self.zoom = Some((from, to)),
            None => self.end = Some(to),
        }
    }

    pub fn go_now(&mut self) {
        self.end = None;
        self.zoom = None;
    }

    pub fn reset_zoom(&mut self) {
        self.zoom = None;
    }

    /// Zoom to a time range: a drag in the chart.
    pub fn zoom_to(&mut self, from: i64, to: i64) {
        if to - from >= 10 {
            self.zoom = Some((from, to));
        }
    }

    /// The mouse wheel: `factor` below 1 zooms in, around `around`.
    pub fn zoom_around(&mut self, now: i64, around: i64, factor: f64) {
        let (from, to) = self.window(now);
        let span = ((to - from) as f64 * factor).clamp(10.0, Range::Year.seconds() as f64);
        let ratio = (around - from) as f64 / (to - from).max(1) as f64;
        let new_from = around - (span * ratio) as i64;
        self.zoom = Some((new_from, new_from + span as i64));
    }

    pub fn toggle_sensor(&mut self, sensor: &str) {
        match self.selected.iter().position(|id| id == sensor) {
            Some(index) => {
                self.selected.remove(index);
                self.setups.remove(sensor);
                self.hidden.remove(sensor);
            }
            None => self.selected.push(sensor.to_owned()),
        }
    }

    pub fn toggle_series(&mut self, sensor: &str) {
        if !self.hidden.remove(sensor) {
            self.hidden.insert(sensor.to_owned());
        }
    }
}

impl HistoryUi {
    /// The screen opens. The first open from the sidebar loads the last loaded View. An open with
    /// one sensor from another screen shows that sensor only and loads no View.
    pub fn open(&mut self, sensor: Option<&str>, last: Option<&View>) {
        let first = !std::mem::replace(&mut self.opened, true);
        if let Some(sensor) = sensor {
            self.selected = vec![sensor.to_owned()];
            self.hidden.clear();
            self.setups.clear();
            self.limits.clear();
            self.view = None;
        } else if first && let Some(view) = last {
            self.load(view);
        }
    }

    /// Load a View. The window then follows the present time with no zoom.
    pub fn load(&mut self, view: &View) {
        self.selected = view.series.iter().map(|s| s.sensor.clone()).collect();
        self.hidden = view
            .series
            .iter()
            .filter(|s| s.hidden)
            .map(|s| s.sensor.clone())
            .collect();
        self.setups = view
            .series
            .iter()
            .map(|s| {
                let setup = SeriesSetup {
                    color: Some(s.color),
                    width: s.width,
                    fill: s.fill,
                    name: Some(s.name.clone()),
                };
                (s.sensor.clone(), setup)
            })
            .collect();
        self.limits = view
            .axes
            .iter()
            .map(|axis| (axis.unit.clone(), (axis.min, axis.max)))
            .collect();
        self.set_range(view.range);
        self.go_now();
        self.view = Some(view.clone());
    }

    /// Move the window: a Note is in its middle, with the range of the toolbar and no zoom.
    pub fn show_note(&mut self, t: i64, now: i64) {
        self.zoom = None;
        self.end = show_end(t, self.range.seconds(), now);
    }

    /// The setup of the chart as a View with this name.
    pub fn as_view(&self, name: &str, state: &AppState) -> View {
        View {
            name: name.to_owned(),
            range: self.range,
            series: self
                .selected
                .iter()
                .enumerate()
                .map(|(index, id)| {
                    let setup = self.setup(id);
                    ViewSeries {
                        sensor: id.clone(),
                        name: self.series_name(state, id),
                        color: setup.color.unwrap_or(position_color(index)),
                        width: setup.width,
                        fill: setup.fill,
                        hidden: self.hidden.contains(id),
                    }
                })
                .collect(),
            axes: self
                .limits
                .iter()
                .map(|(unit, (min, max))| AxisLimits {
                    unit: unit.clone(),
                    min: *min,
                    max: *max,
                })
                .collect(),
        }
    }

    /// The setup differs from the loaded View. A new name of a sensor is no change of the setup.
    pub fn changed(&self, state: &AppState) -> bool {
        let Some(view) = &self.view else {
            return false;
        };
        let without_names = |mut view: View| {
            for series in &mut view.series {
                series.name.clear();
            }
            view.axes.sort_by(|a, b| a.unit.cmp(&b.unit));
            view
        };
        without_names(self.as_view(&view.name, state)) != without_names(view.clone())
    }

    pub fn setup(&self, sensor: &str) -> SeriesSetup {
        self.setups.get(sensor).cloned().unwrap_or_default()
    }

    pub fn setup_mut(&mut self, sensor: &str) -> &mut SeriesSetup {
        self.setups.entry(sensor.to_owned()).or_default()
    }

    /// The color of a selected sensor.
    pub fn color_of(&self, sensor: &str) -> SeriesColor {
        let index = self.selected.iter().position(|id| id == sensor);
        let color = self.setups.get(sensor).and_then(|setup| setup.color);
        color.unwrap_or(position_color(index.unwrap_or(0)))
    }

    /// The name that the daemon reports, else the name that the View holds, else the id.
    pub(super) fn series_name(&self, state: &AppState, id: &str) -> String {
        if !is_reported(state, id)
            && let Some(name) = self.setups.get(id).and_then(|setup| setup.name.clone())
        {
            return name;
        }
        name_of(state, id)
    }
}

/// The color of the Series at a position of the legend.
fn position_color(index: usize) -> SeriesColor {
    SeriesColor::Series((index % 6) as u8)
}

/// The color of a Series in a theme. A custom color is the same in every theme.
pub fn series_color(color: SeriesColor, p: &Palette) -> Hsla {
    match color {
        SeriesColor::Series(index) => p.series[usize::from(index) % p.series.len()],
        SeriesColor::Custom(value) => rgb(value).into(),
    }
}

/// A query that runs this long or longer shows a thin progress bar under the toolbar.
pub const PROGRESS_DELAY: std::time::Duration = std::time::Duration::from_millis(300);

/// Whether a query that started `elapsed` ago shows the progress bar.
pub fn progress_due(elapsed: std::time::Duration) -> bool {
    elapsed >= PROGRESS_DELAY
}

/// The result of reading the database for the selected sensors.
#[derive(Clone, Debug, PartialEq)]
pub enum ChartData {
    Loaded(Vec<SeriesData>),
    /// The database cannot be read: the path and the error.
    Error {
        path: String,
        message: String,
    },
    /// A newer version of the app wrote the database.
    Newer {
        path: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryState {
    /// No sensor is selected.
    Empty,
    /// No sample exists in the window.
    NoData,
    Ready,
    DatabaseError,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Axis {
    pub unit: String,
    pub unit_text: String,
    pub min: f64,
    pub max: f64,
    pub side: Side,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LegendRow {
    /// "Water temperature 31.4 °C, min 30.9, max 31.8".
    pub text: String,
    pub name: String,
    /// "Not recorded", "Sensor not found".
    pub tags: Vec<String>,
    /// "Values outside the axis limits".
    pub caption: Option<String>,
    pub value: String,
    pub extremes: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SeriesModel {
    pub sensor: String,
    pub name: String,
    pub unit: String,
    pub color: SeriesColor,
    /// 1 to 4 px.
    pub width: u8,
    /// The area under the line has the color of the line.
    pub fill: bool,
    /// The Series at the positions from the seventh on have a dashed line.
    pub dashed: bool,
    pub hidden: bool,
    pub resolution: Resolution,
    /// The runs of points: the line does not cross a gap.
    pub segments: Vec<Vec<ChartPoint>>,
    pub legend: LegendRow,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChartModel {
    /// One or two units: the left and the right axis.
    pub axes: Vec<Axis>,
    /// The indexes in `HistoryModel::series`.
    pub series: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AlarmMarker {
    /// Unix seconds.
    pub t: i64,
    pub severity: Severity,
    pub title: String,
    pub instance: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RangeButton {
    pub range: Range,
    pub label: String,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryModel {
    pub state: HistoryState,
    pub window: (i64, i64),
    pub sensors_label: String,
    pub ranges: Vec<RangeButton>,
    pub now_active: bool,
    pub can_forward: bool,
    pub can_reset_zoom: bool,
    pub empty_text: String,
    pub no_data_text: String,
    pub error_text: String,
    pub error_path: Option<String>,
    pub charts: Vec<ChartModel>,
    pub series: Vec<SeriesModel>,
    /// The regions with no data, in Unix seconds, with the label of the hatched ground.
    pub gaps: Vec<(i64, i64)>,
    pub gap_label: String,
    /// "1 minute rows: the line is the mean, the band goes from the minimum to the maximum."
    pub aggregate_hint: Option<String>,
    pub markers: Vec<AlarmMarker>,
    /// The Notes of the window. Every chart shows them.
    pub notes: Vec<Note>,
}

/// The limits of an automatic axis: four equal steps of 1, 2, 2.5 or 5 times a power of ten that hold
/// the values. The least step is 0.5.
pub fn nice_range(min: f64, max: f64) -> (f64, f64) {
    if !min.is_finite() || !max.is_finite() {
        return (0.0, 1.0);
    }
    let mut decade = 0.1;
    loop {
        for factor in [1.0, 2.0, 2.5, 5.0] {
            let step = decade * factor;
            if step < 0.5 {
                continue;
            }
            // The middle step is nearest to the middle of the values.
            let mut low = ((min + max) / 2.0 / step).round() - 2.0;
            if min >= 0.0 {
                low = low.max(0.0);
            }
            let (low, high) = (low * step, (low + 4.0) * step);
            if low <= min && max <= high {
                return (low, high);
            }
        }
        decade *= 10.0;
    }
}

impl HistoryModel {
    /// `max_points` is the width of the chart in pixels: a segment keeps no more points.
    pub fn build(
        input: &ScreenInput<'_>,
        ui: &HistoryUi,
        data: &ChartData,
        now: i64,
        max_points: usize,
    ) -> Self {
        let locale = input.locale;
        let window = ui.window(now);
        let ranges = Range::ALL
            .iter()
            .map(|range| RangeButton {
                range: *range,
                label: locale.tr(range.label_key()),
                active: *range == ui.range && ui.zoom.is_none(),
            })
            .collect();
        let sensors_label = if ui.selected.is_empty() {
            locale.tr("history.sensors")
        } else {
            locale.plural("history.sensors_count", ui.selected.len())
        };
        let mut model = Self {
            state: HistoryState::Empty,
            window,
            sensors_label,
            ranges,
            now_active: ui.follows_now(),
            can_forward: ui.end.is_some() || ui.zoom.is_some_and(|z| z.1 < now),
            can_reset_zoom: ui.zoom.is_some(),
            empty_text: locale.tr("history.empty"),
            no_data_text: locale.tr("history.no_data"),
            error_text: locale.tr("history.error"),
            error_path: None,
            charts: Vec::new(),
            series: Vec::new(),
            gaps: Vec::new(),
            gap_label: locale.tr("history.gap"),
            aggregate_hint: None,
            markers: Vec::new(),
            notes: Vec::new(),
        };
        if ui.selected.is_empty() {
            return model;
        }
        let loaded = match data {
            ChartData::Error { path, message } => {
                model.state = HistoryState::DatabaseError;
                model.error_path = Some(format!("{path}: {message}"));
                return model;
            }
            ChartData::Newer { path } => {
                model.state = HistoryState::DatabaseError;
                model.error_text = locale.tr("history.newer");
                model.error_path = Some(path.clone());
                return model;
            }
            ChartData::Loaded(series) => series,
        };

        let online = input.state.link == Link::Online;
        for (index, id) in ui.selected.iter().enumerate() {
            let Some(data) = loaded.iter().find(|d| &d.sensor == id) else {
                continue;
            };
            let unit = unit_of(input.state, id).unwrap_or_else(|| data.unit.clone());
            let segments: Vec<Vec<ChartPoint>> = data
                .segments
                .iter()
                .map(|segment| downsample(segment, max_points))
                .collect();
            let at_cursor = ui
                .cursor
                .and_then(|t| nearest(&data.segments, t, data.resolution));
            let visible: Vec<&ChartPoint> = data.points().collect();
            let low = visible.iter().map(|p| p.min).fold(f64::INFINITY, f64::min);
            let high = visible
                .iter()
                .map(|p| p.max)
                .fold(f64::NEG_INFINITY, f64::max);
            let name = ui.series_name(input.state, id);
            let setup = ui.setup(id);
            let outside = ui
                .limits
                .get(&unit)
                .is_some_and(|(min, max)| low < *min || high > *max);
            let mut tags = Vec::new();
            if online && !is_reported(input.state, id) {
                tags.push(locale.tr("history.not_found"));
            }
            if ui.excluded.contains(id) {
                tags.push(locale.tr("history.not_recorded"));
            }
            let value =
                at_cursor.map_or_else(|| "--".to_owned(), |p| value_text(locale, p.mean, &unit));
            let extremes = if visible.is_empty() {
                String::new()
            } else {
                locale.fmt(
                    "history.legend.extremes",
                    &[
                        ("min", &number(locale, low, &unit)),
                        ("max", &number(locale, high, &unit)),
                    ],
                )
            };
            model.series.push(SeriesModel {
                sensor: id.clone(),
                legend: LegendRow {
                    text: format!(
                        "{name} {value}{}",
                        if extremes.is_empty() {
                            String::new()
                        } else {
                            format!(", {extremes}")
                        }
                    ),
                    name: name.clone(),
                    tags,
                    caption: outside.then(|| locale.tr("history.outside_limits")),
                    value,
                    extremes,
                },
                name,
                unit,
                color: setup.color.unwrap_or(position_color(index)),
                width: setup.width,
                fill: setup.fill,
                dashed: index >= 6,
                hidden: ui.hidden.contains(id),
                resolution: data.resolution,
                segments,
            });
        }

        if model.series.iter().all(|s| s.segments.is_empty()) {
            model.state = HistoryState::NoData;
            return model;
        }
        model.state = HistoryState::Ready;

        // One y axis per unit, two axes in the first chart, and a chart for each further unit.
        let mut units: Vec<String> = Vec::new();
        for series in &model.series {
            if !units.contains(&series.unit) {
                units.push(series.unit.clone());
            }
        }
        let axis_of = |unit: &str, side: Side, series: &[SeriesModel]| {
            let points = series
                .iter()
                .filter(|s| s.unit == unit && !s.hidden)
                .flat_map(|s| s.segments.iter().flatten());
            let (min, max) = points.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p.min), hi.max(p.max))
            });
            let limits = ui.limits.get(unit).copied();
            let (min, max) = limits.unwrap_or_else(|| nice_range(min, max));
            Axis {
                unit: unit.to_owned(),
                unit_text: unit_text(unit).to_owned(),
                min,
                max,
                side,
            }
        };
        let indexes = |unit: &str, series: &[SeriesModel]| -> Vec<usize> {
            series
                .iter()
                .enumerate()
                .filter(|(_, s)| s.unit == unit)
                .map(|(i, _)| i)
                .collect()
        };
        let first: Vec<&String> = units.iter().take(2).collect();
        model.charts.push(ChartModel {
            axes: first
                .iter()
                .enumerate()
                .map(|(i, unit)| {
                    axis_of(
                        unit,
                        if i == 0 { Side::Left } else { Side::Right },
                        &model.series,
                    )
                })
                .collect(),
            series: first
                .iter()
                .flat_map(|unit| indexes(unit, &model.series))
                .collect(),
        });
        for unit in units.iter().skip(2) {
            let chart = ChartModel {
                axes: vec![axis_of(unit, Side::Left, &model.series)],
                series: indexes(unit, &model.series),
            };
            model.charts.push(chart);
        }

        // The regions where no selected series has a row.
        let gap = loaded
            .first()
            .map_or(crate::history::query::SAMPLE_GAP_S, |d| {
                d.resolution.gap_s()
            });
        let mut spans: Vec<(i64, i64)> = loaded
            .iter()
            .flat_map(|d| d.segments.iter())
            .filter_map(|s| Some((s.first()?.t, s.last()?.t)))
            .collect();
        spans.sort_unstable();
        let mut cursor = window.0;
        for (start, end) in spans {
            if start - cursor > gap {
                model.gaps.push((cursor, start));
            }
            cursor = cursor.max(end);
        }
        if window.1.min(now) - cursor > gap {
            model.gaps.push((cursor, window.1.min(now)));
        }

        let mut shown = model.series.iter().filter(|s| !s.hidden).peekable();
        if shown.peek().is_some() && shown.all(|s| ui.excluded.contains(&s.sensor)) {
            model.gap_label = locale.tr("history.gap_not_recorded");
        }

        model.aggregate_hint = (model
            .series
            .iter()
            .any(|s| s.resolution == Resolution::Minutes))
        .then(|| locale.tr("history.aggregate_hint"));

        // The window can move before the next read.
        model.notes = ui
            .notes
            .iter()
            .filter(|note| (window.0..=window.1).contains(&note.t))
            .cloned()
            .collect();

        // Warnings and Alarms are vertical markers at their time.
        model.markers = input
            .state
            .snapshot
            .alarm_history
            .iter()
            .filter(|row| row.raised_us != 0)
            .map(|row| AlarmMarker {
                t: (row.raised_us / 1_000_000) as i64,
                severity: row.severity,
                title: locale.event_title(&row.event),
                instance: row.instance.clone(),
            })
            .filter(|marker| marker.t >= window.0 && marker.t <= window.1)
            .collect();
        model
    }
}

fn name_of(state: &AppState, id: &str) -> String {
    state
        .snapshot
        .sensors
        .get(id)
        .map(|sensor| sensor.name.clone())
        .or_else(|| state.snapshot.channels.get(id).map(|c| c.name.clone()))
        .unwrap_or_else(|| id.to_owned())
}

fn is_reported(state: &AppState, id: &str) -> bool {
    state.snapshot.sensors.contains_key(id) || state.snapshot.channels.contains_key(id)
}

/// The rows of the picker for the selected sensors that the daemon does not report: a click takes
/// the Series out of the chart.
pub fn missing_rows(input: &ScreenInput<'_>, ui: &HistoryUi) -> Vec<PickerRow> {
    ui.selected
        .iter()
        .filter(|id| !is_reported(input.state, id))
        .map(|id| PickerRow {
            id: id.clone(),
            name: ui.series_name(input.state, id),
            device: String::new(),
            tag: (input.state.link == Link::Online).then(|| input.locale.tr("history.not_found")),
            value: "--".to_owned(),
        })
        .collect()
}

pub(super) fn unit_of(state: &AppState, id: &str) -> Option<String> {
    state
        .snapshot
        .sensors
        .get(id)
        .map(|sensor| sensor.unit.clone())
        .or_else(|| {
            state
                .snapshot
                .channels
                .contains_key(id)
                .then(|| "%".to_owned())
        })
}

/// The point nearest to a time, when it is not in a gap.
fn nearest(segments: &[Vec<ChartPoint>], t: i64, resolution: Resolution) -> Option<ChartPoint> {
    segments
        .iter()
        .flatten()
        .min_by_key(|p| (p.t - t).abs())
        .filter(|p| (p.t - t).abs() <= resolution.gap_s())
        .copied()
}

/// The sensors that the picker offers: the sensors and the Channels, with their live value.
pub fn picker_rows(input: &ScreenInput<'_>) -> Vec<PickerRow> {
    picker_rows_with(input, &BTreeSet::new())
}

/// `picker_rows`, with the tag "Not recorded" on the ids of `excluded`.
pub fn picker_rows_with(input: &ScreenInput<'_>, excluded: &BTreeSet<String>) -> Vec<PickerRow> {
    let locale = input.locale;
    let tag = |id: &str| {
        excluded
            .contains(id)
            .then(|| locale.tr("history.not_recorded"))
    };
    let state = input.state;
    let sample = state.sensors.as_ref();
    let mut rows: Vec<PickerRow> = state
        .snapshot
        .sensors
        .values()
        .map(|sensor| PickerRow {
            id: sensor.id.clone(),
            name: sensor.name.clone(),
            device: sensor.driver.clone(),
            tag: tag(&sensor.id),
            value: sample
                .and_then(|s| s.sensor_value(&sensor.id))
                .map_or_else(|| "--".to_owned(), |v| value_text(locale, v, &sensor.unit)),
        })
        .collect();
    rows.extend(state.snapshot.channels.values().map(|channel| {
        PickerRow {
            id: channel.id.clone(),
            name: channel.name.clone(),
            device: locale.tr("nav.channels"),
            tag: tag(&channel.id),
            value: sample
                .and_then(|s| s.channel_duty(&channel.id))
                .map_or_else(|| "--".to_owned(), |v| value_text(locale, v, "%")),
        }
    }));
    rows
}

#[derive(Clone, Debug, PartialEq)]
pub struct PickerRow {
    pub id: String,
    pub name: String,
    pub device: String,
    /// "Not recorded".
    pub tag: Option<String>,
    pub value: String,
}
