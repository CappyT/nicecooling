//! The Dashboards screen (`docs/ui/screens/dashboards.md`): the view of each Tile.

use crate::dashboards::{Kind, TextKind, Tile};
use crate::i18n::Locale;
use crate::screens::ScreenInput;
use crate::screens::format::{digits, unit_text};
use crate::screens::leakshield::charts::GAUGE_MAX;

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

/// What a Tile shows.
#[derive(Clone, Debug, PartialEq)]
pub struct TileView {
    pub kind: Kind,
    pub col: usize,
    pub row: usize,
    pub col_span: usize,
    pub row_span: usize,
    pub decimals: usize,
    /// The title line. `None` for a text Tile.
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
}

impl TileView {
    pub fn build(tile: &Tile, input: &ScreenInput<'_>) -> Self {
        let state = input.state;
        let info = state.snapshot.sensors.get(&tile.sensor);
        let unit = info.map_or("", |info| unit_text(&info.unit));
        let value = state.sensor_value(&tile.sensor);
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
        Self {
            kind: tile.kind,
            col: tile.col,
            row: tile.row,
            col_span: tile.col_span,
            row_span: tile.row_span,
            decimals: tile.decimals,
            title: tile.kind.has_sensor().then_some(title),
            value,
            number: value.map_or_else(
                || "--".to_owned(),
                |value| input.locale.decimal(value, tile.decimals),
            ),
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
        }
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
