//! The file of the Dashboards: `$XDG_CONFIG_HOME/nicecooling/dashboards.toml`
//! (`docs/storage.md`). The app is the only writer.

use std::io::ErrorKind;
use std::path::PathBuf;

use super::grid::{Fault, check, sort_reading_order};
use super::{Dashboard, MAX_DASHBOARDS, TomlError, from_toml, to_toml};
use crate::app_settings::{settings_path, write_atomic};

const FILE_NAME: &str = "dashboards.toml";
const BAD_NAME: &str = "dashboards.toml.bad";

/// What the store found at its path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FileState {
    #[default]
    NoFile,
    Loaded,
    /// The store does not show and does not write this file.
    NotValid {
        path: PathBuf,
        fault: FileFault,
    },
    /// The file of a newer version: the store does not show it and does not write it.
    Newer {
        path: PathBuf,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileFault {
    /// The file cannot be read or does not parse. The text is the error.
    Unreadable(String),
    Rule(Fault),
}

/// Whether a command can add a Dashboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanAdd {
    Yes,
    AtLimit,
    NotValid,
    Newer,
}

/// The Dashboards of the user and their file. The default store has no path: it keeps the
/// Dashboards in memory only.
#[derive(Clone, Debug, Default)]
pub struct DashboardStore {
    dashboards: Vec<Dashboard>,
    selected: usize,
    state: FileState,
    error: Option<String>,
    /// The next tick writes the file.
    marked: bool,
    /// The file does not hold the newest change: the write waits, or it failed.
    unsaved: bool,
    writes: usize,
    path: Option<PathBuf>,
}

impl DashboardStore {
    pub fn at(path: PathBuf) -> Self {
        let mut store = Self {
            path: Some(path),
            ..Self::default()
        };
        store.load();
        store
    }

    /// The store of the user.
    pub fn open() -> Self {
        Self::at(settings_path().with_file_name(FILE_NAME))
    }

    fn load(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        self.dashboards = Vec::new();
        self.selected = 0;
        self.error = None;
        let loaded = match std::fs::read_to_string(&path) {
            Ok(text) => from_toml(&text),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                self.state = FileState::NoFile;
                return;
            }
            Err(error) => Err(TomlError::Parse(error.to_string())),
        };
        self.state = match loaded {
            Ok(mut dashboards) => match check(&dashboards) {
                Ok(()) => {
                    for dashboard in &mut dashboards {
                        sort_reading_order(&mut dashboard.tiles);
                    }
                    self.dashboards = dashboards;
                    FileState::Loaded
                }
                Err(fault) => FileState::NotValid {
                    path,
                    fault: FileFault::Rule(fault),
                },
            },
            Err(TomlError::Newer) => FileState::Newer { path },
            Err(TomlError::Parse(text)) => FileState::NotValid {
                path,
                fault: FileFault::Unreadable(text),
            },
        };
    }

    pub fn dashboards(&self) -> &[Dashboard] {
        &self.dashboards
    }

    /// The index of the selected Dashboard. 0 while there is none.
    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn shown(&self) -> Option<&Dashboard> {
        self.dashboards.get(self.selected)
    }

    pub fn state(&self) -> &FileState {
        &self.state
    }

    /// The error of the last write, or of the rename of `start_empty`.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The count of the good writes.
    pub fn writes(&self) -> usize {
        self.writes
    }

    fn is_locked(&self) -> bool {
        matches!(
            self.state,
            FileState::NotValid { .. } | FileState::Newer { .. }
        )
    }

    /// Take a new list when the valid check accepts it, and mark the store for a write. Returns
    /// false when the file state allows no change.
    pub fn set(&mut self, mut dashboards: Vec<Dashboard>) -> Result<bool, Fault> {
        if self.is_locked() {
            return Ok(false);
        }
        for dashboard in &mut dashboards {
            for tile in &mut dashboard.tiles {
                tile.normalize();
            }
            sort_reading_order(&mut dashboard.tiles);
        }
        check(&dashboards)?;
        self.dashboards = dashboards;
        self.select(self.selected);
        self.marked = true;
        self.unsaved = true;
        Ok(true)
    }

    /// Write the file when a change waits. Returns true when it wrote the file or failed.
    pub fn write_if_marked(&mut self) -> bool {
        if !std::mem::take(&mut self.marked) {
            return false;
        }
        let Some(path) = &self.path else {
            return false;
        };
        let written = to_toml(&self.dashboards)
            .map_err(std::io::Error::other)
            .and_then(|text| write_atomic(path, text.as_bytes(), 0o666));
        match written {
            Ok(()) => {
                self.writes += 1;
                self.unsaved = false;
                self.error = None;
                self.state = FileState::Loaded;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
        true
    }

    /// The last write before the app quits: a change that waits, and a change whose write
    /// failed. Returns the error when the file does not hold the newest change after it.
    pub fn write_at_quit(&mut self) -> Option<&str> {
        self.marked = self.unsaved;
        self.write_if_marked();
        self.error().filter(|_| self.unsaved)
    }

    /// "Try again": write after a failed write, or load a file that was not valid.
    pub fn try_again(&mut self) {
        if matches!(self.state, FileState::NotValid { .. }) {
            self.load();
        } else if self.error.is_some() {
            self.marked = true;
        }
    }

    /// "Start with no Dashboard": put a file that is not valid aside.
    pub fn start_empty(&mut self) {
        let FileState::NotValid { path, .. } = &self.state else {
            return;
        };
        match std::fs::rename(path, path.with_file_name(BAD_NAME)) {
            Ok(()) => {
                self.state = FileState::NoFile;
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    pub fn select(&mut self, index: usize) {
        self.selected = index.min(self.dashboards.len().saturating_sub(1));
    }

    pub fn can_add(&self) -> CanAdd {
        match self.state {
            FileState::NotValid { .. } => CanAdd::NotValid,
            FileState::Newer { .. } => CanAdd::Newer,
            _ if self.dashboards.len() >= MAX_DASHBOARDS => CanAdd::AtLimit,
            _ => CanAdd::Yes,
        }
    }
}
