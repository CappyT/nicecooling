//! The Views: the saved chart setups of the History screen, in `history-views.toml`
//! (`docs/storage.md`). The app window reads and writes this file, not the service thread.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::app_settings::write_atomic;
use crate::screens::history::Range;

const SCHEMA_VERSION: u32 = 1;
/// The most Views in the file, the most Series in a View, and the longest name.
pub const MAX_VIEWS: usize = 32;
pub const MAX_SERIES: usize = 32;
pub const MAX_NAME: usize = 48;
pub const MAX_WIDTH: u8 = 4;
/// A fixed axis limit goes from `-MAX_LIMIT` to `MAX_LIMIT`.
pub const MAX_LIMIT: f64 = 1_000_000.0;

/// `history-views.toml` next to the settings file.
pub fn views_path(settings: &Path) -> PathBuf {
    settings.with_file_name("history-views.toml")
}

/// The color of a Series.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum SeriesColor {
    /// 0 to 5: the colors `s1` to `s6` of the theme.
    Series(u8),
    /// `0xRRGGBB`: the same in every theme.
    Custom(u32),
}

impl SeriesColor {
    /// `#` and six hexadecimal digits.
    pub fn parse_custom(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        // The parser of a number takes a sign too.
        (digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| u32::from_str_radix(digits, 16).ok().map(Self::Custom))?
    }

    /// A custom color that reads as an Alarm or a Warning: a hue from 345 degrees through 0 to 55
    /// degrees, with a saturation of 40% or more.
    pub fn is_red_or_amber(self) -> bool {
        let Self::Custom(rgb) = self else {
            return false;
        };
        let [_, red, green, blue] = rgb.to_be_bytes().map(i32::from);
        let max = red.max(green).max(blue);
        let min = red.min(green).min(blue);
        let chroma = max - min;
        // The saturation of HSL is `chroma / scale`.
        let sum = max + min;
        let scale = if sum <= 255 { sum } else { 510 - sum };
        // With red as the largest part, the hue is `60 * (green - blue) / chroma` degrees.
        let hue = 60 * (green - blue);
        chroma > 0
            && red == max
            && 100 * chroma >= 40 * scale
            && (-15 * chroma..=55 * chroma).contains(&hue)
    }
}

impl TryFrom<String> for SeriesColor {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        match text.as_bytes() {
            [b's', digit @ b'1'..=b'6'] => Ok(Self::Series(digit - b'1')),
            _ => Self::parse_custom(&text).ok_or_else(|| format!("{text:?} is no color")),
        }
    }
}

impl From<SeriesColor> for String {
    fn from(color: SeriesColor) -> Self {
        match color {
            SeriesColor::Series(index) => format!("s{}", index + 1),
            SeriesColor::Custom(rgb) => format!("#{rgb:06X}"),
        }
    }
}

/// One Series of a View.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewSeries {
    pub sensor: String,
    /// The name at the time of the save.
    pub name: String,
    pub color: SeriesColor,
    pub width: u8,
    pub fill: bool,
    pub hidden: bool,
}

/// The fixed limits of the axis of a unit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AxisLimits {
    pub unit: String,
    pub min: f64,
    pub max: f64,
}

impl AxisLimits {
    fn valid(&self) -> bool {
        self.min >= -MAX_LIMIT && self.max <= MAX_LIMIT && self.min < self.max
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub name: String,
    pub range: Range,
    #[serde(default)]
    pub series: Vec<ViewSeries>,
    #[serde(default)]
    pub axes: Vec<AxisLimits>,
}

impl View {
    /// The user can write the file: bring each value into the limits that the chart needs.
    fn normalize(&mut self) {
        let mut seen = BTreeSet::new();
        self.series
            .retain(|series| seen.insert(series.sensor.clone()));
        for series in &mut self.series {
            series.width = series.width.clamp(1, MAX_WIDTH);
        }
        self.axes.retain(AxisLimits::valid);
    }
}

#[derive(Serialize, Deserialize)]
struct File {
    #[serde(default = "first_version")]
    schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_view: Option<String>,
    #[serde(default)]
    views: Vec<View>,
}

fn first_version() -> u32 {
    1
}

/// Why the file gave no View.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The file cannot be read, or it does not parse. It stays unchanged until a save.
    Damaged(String),
    /// A newer version of the app wrote the file. It is not written.
    Newer,
}

/// Why the user cannot take a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    TooLong,
    InUse,
}

/// Why a View cannot be saved.
#[derive(Debug)]
pub enum SaveError {
    Name(NameError),
    TooManyViews,
    TooManySeries,
    Newer,
    Io(io::Error),
}

impl From<io::Error> for SaveError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// The Views in memory and their file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewStore {
    /// `None` in a test that writes no file.
    path: Option<PathBuf>,
    views: Vec<View>,
    last: Option<String>,
    problem: Option<Problem>,
}

impl ViewStore {
    /// Read the file. A missing file holds no View.
    pub fn load(path: &Path) -> Self {
        let mut store = Self {
            path: Some(path.to_owned()),
            ..Self::default()
        };
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return store,
            Err(error) => {
                store.problem = Some(Problem::Damaged(error.to_string()));
                return store;
            }
        };
        // The version first: a newer file can have another form.
        let version = text
            .parse::<toml::Table>()
            .ok()
            .and_then(|table| table.get("schema_version")?.as_integer());
        if version.is_some_and(|version| version > i64::from(SCHEMA_VERSION)) {
            store.problem = Some(Problem::Newer);
            return store;
        }
        match toml::from_str::<File>(&text) {
            Ok(file) => {
                store.views = file.views;
                store.views.iter_mut().for_each(View::normalize);
                store.last = file.last_view;
            }
            Err(error) => store.problem = Some(Problem::Damaged(error.to_string())),
        }
        store
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn views(&self) -> &[View] {
        &self.views
    }

    pub fn problem(&self) -> Option<&Problem> {
        self.problem.as_ref()
    }

    pub fn get(&self, name: &str) -> Option<&View> {
        self.views.iter().find(|view| view.name == name)
    }

    /// The last loaded View.
    pub fn last(&self) -> Option<&View> {
        self.get(self.last.as_deref()?)
    }

    /// The name without the spaces at its ends, when a View can take it. `own` is the present name
    /// of a View that gets a new one.
    pub fn check_name(&self, name: &str, own: Option<&str>) -> Result<String, NameError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(NameError::Empty);
        }
        if name.chars().count() > MAX_NAME {
            return Err(NameError::TooLong);
        }
        let folded = name.to_lowercase();
        let in_use = self
            .views
            .iter()
            .any(|view| Some(view.name.as_str()) != own && view.name.to_lowercase() == folded);
        if in_use {
            Err(NameError::InUse)
        } else {
            Ok(name.to_owned())
        }
    }

    /// Why no new View with this number of Series can be saved, with any name.
    pub fn check_new(&self, series: usize) -> Result<(), SaveError> {
        if self.problem == Some(Problem::Newer) {
            Err(SaveError::Newer)
        } else if self.views.len() >= MAX_VIEWS {
            Err(SaveError::TooManyViews)
        } else if series > MAX_SERIES {
            Err(SaveError::TooManySeries)
        } else {
            Ok(())
        }
    }

    /// Save a new View. It is then the last loaded View.
    pub fn add(&mut self, mut view: View) -> Result<(), SaveError> {
        self.check_new(view.series.len())?;
        view.name = self.check_name(&view.name, None).map_err(SaveError::Name)?;
        let last = Some(view.name.clone());
        let mut views = self.views.clone();
        views.push(view);
        self.write(views, last)
    }

    /// Save over the View of the same name.
    pub fn replace(&mut self, view: View) -> Result<(), SaveError> {
        if view.series.len() > MAX_SERIES {
            return Err(SaveError::TooManySeries);
        }
        let mut views = self.views.clone();
        if let Some(old) = views.iter_mut().find(|old| old.name == view.name) {
            *old = view;
        }
        self.write(views, self.last.clone())
    }

    pub fn rename(&mut self, name: &str, new: &str) -> Result<(), SaveError> {
        let new = self.check_name(new, Some(name)).map_err(SaveError::Name)?;
        let mut views = self.views.clone();
        for view in views.iter_mut().filter(|view| view.name == name) {
            view.name.clone_from(&new);
        }
        let last = if self.last.as_deref() == Some(name) {
            Some(new)
        } else {
            self.last.clone()
        };
        self.write(views, last)
    }

    pub fn delete(&mut self, name: &str) -> Result<(), SaveError> {
        let mut views = self.views.clone();
        views.retain(|view| view.name != name);
        let last = self.last.clone().filter(|last| last != name);
        self.write(views, last)
    }

    /// The user loads a View.
    pub fn set_last(&mut self, name: &str) -> Result<(), SaveError> {
        if self.last.as_deref() == Some(name) {
            return Ok(());
        }
        self.write(self.views.clone(), Some(name.to_owned()))
    }

    /// Write the file, then take the new content.
    fn write(&mut self, views: Vec<View>, last: Option<String>) -> Result<(), SaveError> {
        if self.problem == Some(Problem::Newer) {
            return Err(SaveError::Newer);
        }
        let file = File {
            schema_version: SCHEMA_VERSION,
            last_view: last,
            views,
        };
        if let Some(path) = &self.path {
            let text = toml::to_string(&file).map_err(io::Error::other)?;
            if self.problem.is_some() {
                let mut copy = path.as_os_str().to_owned();
                copy.push(".bad");
                match std::fs::copy(path, copy) {
                    // The user moved the damaged file away: nothing is lost.
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    result => drop(result?),
                }
            }
            write_atomic(path, text.as_bytes(), 0o666)?;
        }
        self.problem = None;
        self.views = file.views;
        self.last = file.last_view;
        Ok(())
    }
}
