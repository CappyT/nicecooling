//! The Dashboards screen (`docs/ui/screens/dashboards.md`): the view of each Tile.

use crate::dashboards::chart::{ChartEntry, Runs};
use crate::dashboards::{Direction, Kind, TextKind, Tile, TileLimit};
use crate::i18n::Locale;
use crate::screens::ScreenInput;
use crate::screens::format::{digits, unit_text};
use crate::screens::leakshield::charts::GAUGE_MAX;
use crate::widgets::loop_diagram::last_value_time;

/// The state of the Dashboards screen.
#[derive(Clone, Debug, Default)]
pub struct DashboardsUi {}

/// The decimals of a new Tile on a sensor with this unit.
pub fn default_decimals(unit: &str) -> usize {
    digits(unit)
}

/// The minimum and the maximum of a new gauge or bar on a sensor with this unit.
pub fn default_range(unit: &str) -> (f64, f64) {
    match unit {
        "rpm" => (0.0, 3000.0),
        "l/h" => (0.0, 300.0),
        "mbar" => (0.0, GAUGE_MAX),
        _ => (0.0, 100.0),
    }
}

/// The text style of the number of a Tile (`docs/ui/DESIGN.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberStyle {
    Value,
    Numeral,
}

/// Whether the value of a Tile is over a limit of the user. It is not an Alarm of the daemon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LimitState {
    #[default]
    None,
    Warning,
    Alarm,
}

/// The icon before the title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileIcon {
    Warning,
    Alarm,
    /// The sensor has no value.
    Missing,
}

/// A token of `docs/ui/DESIGN.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileColor {
    Card,
    /// The ground of a heading.
    Transparent,
    WarningTint,
    AlarmTint,
    Fg,
    FgDim,
    Warning,
    Alarm,
    S1,
    Track,
}

/// The color of each part of a Tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileColors {
    pub ground: TileColor,
    pub number: TileColor,
    /// The filled part of a ring or a bar.
    pub filled: TileColor,
    /// The rest of a ring or a bar.
    pub track: TileColor,
    /// The line of a chart.
    pub line: TileColor,
    /// The title, the unit and the caption.
    pub text: TileColor,
}

/// The dashed line of a Tile limit in a chart.
#[derive(Clone, Debug, PartialEq)]
pub struct LimitLine {
    pub value: f64,
    pub color: TileColor,
    pub label: String,
}

/// The plot of a chart Tile.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plot {
    pub runs: Runs,
    /// The text in the plot while it has no line.
    pub empty: Option<String>,
    /// The value labels of the axis.
    pub y_labels: bool,
}

/// What a Tile shows.
#[derive(Clone, Debug, PartialEq)]
pub struct TileView {
    pub kind: Kind,
    pub col: usize,
    pub row: usize,
    pub col_span: usize,
    pub row_span: usize,
    pub decimals: usize,
    /// The title line. `None` for a text Tile, and for a sensor that does not exist.
    pub title: Option<String>,
    /// The value that shows. The view rounds it to the width of the Tile with `fit_number`.
    pub value: Option<f64>,
    /// The number with all the decimals that the Tile sets.
    pub number: String,
    pub unit: String,
    pub style: NumberStyle,
    /// The filled part of a ring or a bar, 0 to 1. `None` shows the track only.
    pub fraction: Option<f64>,
    /// The text of a text Tile.
    pub text: Option<(TextKind, String)>,
    pub limit: LimitState,
    pub icon: Option<TileIcon>,
    pub colors: TileColors,
    /// "above 35.0 °C", in a limit state and from 2 rows up.
    pub caption: Option<String>,
    pub limit_lines: Vec<LimitLine>,
    /// The lines of the tooltip. A text Tile has none.
    pub tooltip: Vec<String>,
    pub accessible: String,
    /// The sensor is not in the sensor list: "Sensor not found" and the stored id.
    pub not_found: Option<(String, String)>,
    /// `None` for a Tile that is no chart, and for a sensor that does not exist.
    pub plot: Option<Plot>,
}

impl TileView {
    /// `chart` holds the reads of a chart Tile, `None` before the first one.
    pub fn build(tile: &Tile, input: &ScreenInput<'_>, chart: Option<&ChartEntry>) -> Self {
        let (state, locale) = (input.state, input.locale);
        let info = state.snapshot.sensors.get(&tile.sensor);
        let unit = info.map_or("", |info| unit_text(&info.unit));
        let online = state.is_online();
        // Without a sensor list of this run the app cannot tell that a sensor does not exist.
        let is_missing =
            tile.kind.has_sensor() && info.is_none() && !state.snapshot.sensors.is_empty();
        // While the daemon is away, the last value shows.
        let value = if is_missing {
            None
        } else if online {
            state.sensor_value(&tile.sensor)
        } else {
            let last = state.last_sensors.as_ref();
            last.and_then(|sample| sample.sensor_value(&tile.sensor))
        };
        let numeral = match tile.kind {
            Kind::Value => tile.row_span >= 2,
            Kind::Gauge => tile.col_span >= 3 && tile.row_span >= 3,
            _ => false,
        };
        let title = if tile.title.is_empty() {
            info.map_or_else(|| tile.sensor.clone(), |info| info.name.clone())
        } else {
            tile.title.clone()
        };
        let number = value.map_or_else(
            || "--".to_owned(),
            |value| locale.decimal(value, tile.decimals),
        );
        let with_unit = |value: f64| {
            let number = locale.decimal(value, tile.decimals);
            if unit.is_empty() {
                number
            } else {
                format!("{number} {unit}")
            }
        };
        let limit_text = |limit: TileLimit| {
            let key = match limit.direction {
                Direction::Above => "dashboards.limit.above",
                Direction::Below => "dashboards.limit.below",
            };
            locale.fmt(key, &[("value", &with_unit(limit.value))])
        };
        let warning = tile.warning.map(|limit| {
            let text = limit_text(limit);
            (
                locale.fmt("dashboards.limit.warning", &[("limit", &text)]),
                text,
            )
        });
        let alarm = tile.alarm.map(|limit| {
            let text = limit_text(limit);
            (
                locale.fmt("dashboards.limit.alarm", &[("limit", &text)]),
                text,
            )
        });

        let limit = limit_state(tile, value.filter(|_| online));
        let state_text = match limit {
            LimitState::None => None,
            LimitState::Warning => warning.as_ref(),
            LimitState::Alarm => alarm.as_ref(),
        };
        let not_found = is_missing.then(|| locale.tr("dashboards.sensor_not_found"));
        let shown = not_found
            .clone()
            .unwrap_or_else(|| value.map_or_else(|| "--".to_owned(), with_unit));

        let mut tooltip = Vec::new();
        if tile.kind.has_sensor() {
            tooltip.push(info.map_or_else(|| tile.sensor.clone(), |info| info.name.clone()));
            tooltip.push(shown.clone());
            tooltip.extend(
                [&warning, &alarm]
                    .into_iter()
                    .flatten()
                    .map(|l| l.0.clone()),
            );
            if let Some(sample) = state.sensors.as_ref().filter(|_| value.is_some()) {
                let seconds = input.now_us.saturating_sub(sample.time_us) / 1_000_000;
                tooltip.push(locale.fmt("dashboards.age", &[("seconds", &seconds.to_string())]));
            }
        }
        if tile.kind.has_range() {
            let min = locale.decimal(tile.min, tile.decimals);
            let max = with_unit(tile.max);
            tooltip.push(locale.fmt("dashboards.range", &[("min", &min), ("max", &max)]));
        }
        if tile.kind == Kind::Chart {
            let span = span_text(locale, tile.span_min);
            tooltip.push(locale.fmt("dashboards.span", &[("span", &span)]));
        }

        let icon = match limit {
            LimitState::Warning => Some(TileIcon::Warning),
            LimitState::Alarm => Some(TileIcon::Alarm),
            LimitState::None => (tile.kind.has_sensor() && value.is_none() && !is_missing)
                .then_some(TileIcon::Missing),
        };
        let accessible = if tile.kind == Kind::Text {
            tile.text.clone()
        } else {
            let mut text = format!("{title} {shown}.");
            if let Some((limit, _)) = state_text {
                text.push_str(&format!(" {limit}."));
            }
            text
        };
        let limit_lines = [
            (tile.warning, TileColor::Warning),
            (tile.alarm, TileColor::Alarm),
        ]
        .into_iter()
        .filter(|_| tile.kind == Kind::Chart && !is_missing)
        .filter_map(|(limit, color)| {
            let value = limit?.value;
            Some(LimitLine {
                value,
                color,
                label: locale.decimal(value, tile.decimals),
            })
        })
        .collect();

        Self {
            limit,
            icon,
            colors: colors(tile, limit, online),
            caption: state_text
                .filter(|_| tile.row_span >= 2)
                .map(|(_, caption)| caption.clone()),
            limit_lines,
            plot: (tile.kind == Kind::Chart && !is_missing).then(|| Plot {
                runs: chart.map_or_else(Vec::new, |entry| entry.runs.clone()),
                empty: chart.and_then(|entry| empty_text(entry, locale)),
                y_labels: tile.col_span >= 4 && tile.row_span >= 3,
            }),
            tooltip,
            accessible,
            kind: tile.kind,
            col: tile.col,
            row: tile.row,
            col_span: tile.col_span,
            row_span: tile.row_span,
            decimals: tile.decimals,
            // Without an own title, the id under "Sensor not found" names the sensor.
            title: (tile.kind.has_sensor() && !(is_missing && tile.title.is_empty()))
                .then_some(title),
            value,
            number,
            unit: value.map_or_else(String::new, |_| unit.to_owned()),
            style: if numeral {
                NumberStyle::Numeral
            } else {
                NumberStyle::Value
            },
            fraction: value
                .filter(|_| tile.kind.has_range())
                .map(|value| ((value - tile.min) / (tile.max - tile.min)).clamp(0.0, 1.0)),
            text: (tile.kind == Kind::Text).then(|| (tile.style, tile.text.clone())),
            not_found: not_found.map(|text| (text, tile.sensor.clone())),
        }
    }
}

/// "Last values 21:40:12", while the daemon is offline or down and gave values in this run.
pub fn last_values_line(input: &ScreenInput<'_>) -> Option<String> {
    let time = last_value_time(input).filter(|_| !input.state.is_online())?;
    Some(
        input
            .locale
            .fmt("dashboards.last_values", &[("time", &time)]),
    )
}

/// The text of a plot with no line.
fn empty_text(entry: &ChartEntry, locale: Locale) -> Option<String> {
    if entry.has_read {
        entry
            .runs
            .is_empty()
            .then(|| locale.tr("dashboards.chart.no_data"))
    } else {
        entry
            .failed
            .then(|| locale.tr("dashboards.chart.unreadable"))
    }
}

/// The limit that the value is over. The alarm limit wins.
fn limit_state(tile: &Tile, value: Option<f64>) -> LimitState {
    let over = |limit: Option<TileLimit>| {
        limit
            .zip(value)
            .is_some_and(|(limit, value)| match limit.direction {
                Direction::Above => value > limit.value,
                Direction::Below => value < limit.value,
            })
    };
    if over(tile.alarm) {
        LimitState::Alarm
    } else if over(tile.warning) {
        LimitState::Warning
    } else {
        LimitState::None
    }
}

fn colors(tile: &Tile, limit: LimitState, online: bool) -> TileColors {
    let heading = tile.kind == Kind::Text && tile.style == TextKind::Heading;
    let (ground, number, filled, text) = match limit {
        LimitState::None => (
            if heading {
                TileColor::Transparent
            } else {
                TileColor::Card
            },
            if online {
                TileColor::Fg
            } else {
                TileColor::FgDim
            },
            TileColor::S1,
            TileColor::FgDim,
        ),
        // `fg-dim` has not enough contrast on a tint.
        LimitState::Warning => (
            TileColor::WarningTint,
            TileColor::Warning,
            TileColor::Warning,
            TileColor::Fg,
        ),
        LimitState::Alarm => (
            TileColor::AlarmTint,
            TileColor::Alarm,
            TileColor::Alarm,
            TileColor::Fg,
        ),
    };
    TileColors {
        ground,
        number,
        filled,
        track: TileColor::Track,
        line: TileColor::S1,
        text,
    }
}

/// The time spans that the Tile settings offer, in minutes.
pub const SPANS: [usize; 5] = [5, 15, 60, 360, 1440];

/// "1 h" for a time span of the list, "90 min" for another one.
pub fn span_text(locale: Locale, minutes: usize) -> String {
    match minutes {
        5 => locale.tr("dashboards.spans.m5"),
        15 => locale.tr("dashboards.spans.m15"),
        60 => locale.tr("dashboards.spans.m60"),
        360 => locale.tr("dashboards.spans.m360"),
        1440 => locale.tr("dashboards.spans.m1440"),
        _ => locale.fmt("dashboards.spans.other", &[("count", &minutes.to_string())]),
    }
}

/// The number of a Tile in the free width: rounded to the most decimals that fit, and with the
/// size factor of its text. `width` gives the width of a number text, with its unit when both
/// are on one line.
pub fn fit_number(
    locale: Locale,
    value: f64,
    decimals: usize,
    free_width: f32,
    width: impl Fn(&str) -> f32,
) -> (String, f32) {
    let texts = (0..=decimals)
        .rev()
        .map(|decimals| locale.decimal(value, decimals));
    let mut last = (String::new(), 0.0);
    for text in texts {
        let wide = width(&text);
        if wide <= free_width {
            return (text, 1.0);
        }
        last = (text, wide);
    }
    (last.0, free_width.max(0.0) / last.1)
}

/// The room in the header of a chart for the state icon and the gaps.
const CHART_HEADER_ROOM: f32 = 25.0;
/// The room between the number of a gauge and its ring.
const RING_ROOM: f32 = 8.0;
/// The title line of a gauge with its gap.
const RING_TOP: f32 = 20.0;
const RING_MAX: f32 = 240.0;

/// The outer diameter of the ring in a Tile with this inside.
pub fn ring_diameter(inside_width: f32, inside_height: f32) -> f32 {
    inside_width.min(inside_height - RING_TOP).min(RING_MAX)
}

pub fn ring_width(diameter: f32) -> f32 {
    if diameter < 140.0 { 8.0 } else { 12.0 }
}

/// The free width of the number: with its unit for a bar, a chart and a value of 1 row, alone
/// for a gauge and a higher value. `ring_diameter` counts for a gauge only.
pub fn free_width(kind: Kind, inside_width: f32, ring_diameter: f32) -> f32 {
    match kind {
        Kind::Gauge => ring_diameter - 2.0 * ring_width(ring_diameter) - RING_ROOM,
        Kind::Chart => inside_width - CHART_HEADER_ROOM,
        Kind::Value | Kind::Bar | Kind::Text => inside_width,
    }
}
