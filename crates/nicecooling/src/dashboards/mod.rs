//! The Dashboards of the user: the model and its TOML form (`docs/storage.md`).

pub mod chart;
pub mod generate;
pub mod grid;
pub mod store;

use serde::{Deserialize, Serialize};

/// Dashboards of one user.
pub const MAX_DASHBOARDS: usize = 16;
/// Tiles of one Dashboard.
pub const MAX_TILES: usize = 48;
/// Chart Tiles of one Dashboard: each one reads the history store.
pub const MAX_CHART_TILES: usize = 12;
pub const COLUMNS: usize = 12;
pub const ROWS: usize = 64;
pub const MAX_ROW_SPAN: usize = 8;
/// The name of a Dashboard and the own title of a Tile.
pub const MAX_NAME_CHARS: usize = 40;
pub const MAX_TEXT_CHARS: usize = 200;
pub const MAX_SPAN_MIN: usize = 1440;
pub const MAX_DECIMALS: usize = 3;

/// A version that changes a count limit or a minimum size raises this number.
const SCHEMA_VERSION: i64 = 1;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dashboard {
    pub name: String,
    pub tiles: Vec<Tile>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Value,
    Gauge,
    Bar,
    Chart,
    Text,
}

impl Kind {
    pub const ALL: [Self; 5] = [Self::Value, Self::Gauge, Self::Bar, Self::Chart, Self::Text];

    /// The smallest size, in columns and rows.
    pub fn min_size(self) -> (usize, usize) {
        match self {
            Self::Value | Self::Bar => (2, 1),
            Self::Gauge => (2, 2),
            Self::Chart => (3, 2),
            Self::Text => (1, 1),
        }
    }

    /// The size of a new Tile, in columns and rows.
    pub fn default_size(self) -> (usize, usize) {
        match self {
            Self::Value => (3, 1),
            Self::Gauge => (3, 3),
            Self::Bar | Self::Text => (4, 1),
            Self::Chart => (6, 3),
        }
    }

    pub fn has_sensor(self) -> bool {
        self != Self::Text
    }

    /// The kind has a minimum and a maximum.
    pub fn has_range(self) -> bool {
        matches!(self, Self::Gauge | Self::Bar)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Above,
    Below,
}

/// A limit that colors its Tile. It is not an Alarm of the daemon.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TileLimit {
    pub direction: Direction,
    pub value: f64,
}

/// The style of a text Tile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextKind {
    Heading,
    #[default]
    Note,
}

/// One box of a Dashboard. A field that the kind does not use holds its default.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub kind: Kind,
    pub col: usize,
    pub row: usize,
    pub col_span: usize,
    pub row_span: usize,
    pub sensor: String,
    /// Empty: the name of the sensor.
    pub title: String,
    pub decimals: usize,
    pub min: f64,
    pub max: f64,
    /// The time span of a chart, in minutes.
    pub span_min: usize,
    pub text: String,
    pub style: TextKind,
    pub warning: Option<TileLimit>,
    pub alarm: Option<TileLimit>,
}

const DEFAULT_MAX: f64 = 100.0;
const DEFAULT_SPAN_MIN: usize = 60;

impl Tile {
    /// A Tile at the first cell, with the default size of its kind.
    pub fn new(kind: Kind) -> Self {
        let (col_span, row_span) = kind.default_size();
        Self {
            kind,
            col: 0,
            row: 0,
            col_span,
            row_span,
            sensor: String::new(),
            title: String::new(),
            decimals: 0,
            min: 0.0,
            max: DEFAULT_MAX,
            span_min: DEFAULT_SPAN_MIN,
            text: String::new(),
            style: TextKind::default(),
            warning: None,
            alarm: None,
        }
    }

    /// Set each field that the kind does not use to its default.
    pub fn normalize(&mut self) {
        let empty = Self::new(self.kind);
        if self.kind.has_sensor() {
            self.text = empty.text;
            self.style = empty.style;
        } else {
            self.sensor = empty.sensor;
            self.title = empty.title;
            self.decimals = empty.decimals;
            self.warning = None;
            self.alarm = None;
        }
        if !self.kind.has_range() {
            self.min = empty.min;
            self.max = empty.max;
        }
        if self.kind != Kind::Chart {
            self.span_min = empty.span_min;
        }
    }
}

/// Why a text gives no Dashboards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TomlError {
    /// The file of a newer version of the app.
    Newer,
    Parse(String),
}

#[derive(Serialize, Deserialize)]
struct FileToml {
    schema_version: i64,
    #[serde(default)]
    dashboards: Vec<DashboardToml>,
}

#[derive(Serialize, Deserialize)]
struct DashboardToml {
    #[serde(default)]
    name: String,
    #[serde(default)]
    tiles: Vec<TileToml>,
}

/// A field with `None` is not in the file.
#[derive(Serialize, Deserialize)]
struct TileToml {
    kind: Kind,
    col: usize,
    row: usize,
    col_span: usize,
    row_span: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    sensor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    decimals: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    span_min: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    style: Option<TextKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    warning: Option<TileLimit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    alarm: Option<TileLimit>,
}

impl From<&Tile> for TileToml {
    fn from(tile: &Tile) -> Self {
        let (sensor, range) = (tile.kind.has_sensor(), tile.kind.has_range());
        let text = tile.kind == Kind::Text;
        Self {
            kind: tile.kind,
            col: tile.col,
            row: tile.row,
            col_span: tile.col_span,
            row_span: tile.row_span,
            sensor: sensor.then(|| tile.sensor.clone()),
            title: sensor.then(|| tile.title.clone()),
            decimals: sensor.then_some(tile.decimals),
            min: range.then_some(tile.min),
            max: range.then_some(tile.max),
            span_min: (tile.kind == Kind::Chart).then_some(tile.span_min),
            text: text.then(|| tile.text.clone()),
            style: text.then_some(tile.style),
            warning: tile.warning.filter(|_| sensor),
            alarm: tile.alarm.filter(|_| sensor),
        }
    }
}

impl From<TileToml> for Tile {
    fn from(raw: TileToml) -> Self {
        let empty = Self::new(raw.kind);
        let mut tile = Self {
            kind: raw.kind,
            col: raw.col,
            row: raw.row,
            col_span: raw.col_span,
            row_span: raw.row_span,
            sensor: raw.sensor.unwrap_or_default(),
            title: raw.title.unwrap_or_default(),
            decimals: raw.decimals.unwrap_or(empty.decimals),
            min: raw.min.unwrap_or(empty.min),
            max: raw.max.unwrap_or(empty.max),
            span_min: raw.span_min.unwrap_or(empty.span_min),
            text: raw.text.unwrap_or_default(),
            style: raw.style.unwrap_or_default(),
            warning: raw.warning,
            alarm: raw.alarm,
        };
        tile.normalize();
        tile
    }
}

/// The content of `dashboards.toml`.
pub fn to_toml(dashboards: &[Dashboard]) -> Result<String, toml::ser::Error> {
    toml::to_string(&FileToml {
        schema_version: SCHEMA_VERSION,
        dashboards: dashboards
            .iter()
            .map(|dashboard| DashboardToml {
                name: dashboard.name.clone(),
                tiles: dashboard.tiles.iter().map(TileToml::from).collect(),
            })
            .collect(),
    })
}

/// Read the content of `dashboards.toml`. The Tiles keep the order of the file. The result can
/// break a rule of the grid: `grid::check` tells.
pub fn from_toml(text: &str) -> Result<Vec<Dashboard>, TomlError> {
    let parse = |error: toml::de::Error| TomlError::Parse(error.to_string().trim_end().to_owned());
    // The version first: the rest of a newer file can have a form that this version cannot read.
    let table: toml::Table = toml::from_str(text).map_err(parse)?;
    match table.get("schema_version") {
        Some(toml::Value::Integer(version)) if *version > SCHEMA_VERSION => {
            return Err(TomlError::Newer);
        }
        Some(toml::Value::Integer(SCHEMA_VERSION)) => {}
        Some(value) => {
            return Err(TomlError::Parse(format!(
                "`schema_version` is not valid: {value}"
            )));
        }
        None => {
            return Err(TomlError::Parse(
                "missing field `schema_version`".to_owned(),
            ));
        }
    }
    let file: FileToml = toml::from_str(text).map_err(parse)?;
    Ok(file
        .dashboards
        .into_iter()
        .map(|dashboard| Dashboard {
            name: dashboard.name,
            tiles: dashboard.tiles.into_iter().map(Tile::from).collect(),
        })
        .collect())
}
