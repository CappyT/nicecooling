//! The export of a range to a CSV file: the plan that the dialog shows, and the writer. The writer
//! merges one cursor per Series, so its memory does not grow with the file.

use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{Row, Rows, params};

use super::csv::{self, Column};
use super::db::HistoryDb;
use super::query::{Resolution, data_kind};
use super::request::OperationGuard;

/// The size of a row: the time field with the line end, and one value column.
const ROW_BYTES: u64 = 26;
const VALUE_BYTES: u64 = 9;
/// An estimate above this has the Warning icon.
pub const LARGE_EXPORT_BYTES: u64 = 100_000_000;

/// What the user asks for.
pub struct Request<'a> {
    /// The shown Series, in the order of the legend.
    pub columns: &'a [Column],
    pub range: (i64, i64),
    pub now: i64,
    /// The kind that the user picked. `None` takes the Samples when the store holds them.
    pub kind: Option<Resolution>,
    pub min_max: bool,
}

impl Request<'_> {
    /// The range, cut at the present time.
    fn cut(&self) -> (i64, i64) {
        let (from, to) = self.range;
        (from, to.min(self.now).max(from))
    }
}

/// What the export writes, and what its dialog shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The range, cut at the present time.
    pub range: (i64, i64),
    pub kind: Resolution,
    /// The store holds the Samples of the range: the dialog offers both kinds.
    pub can_choose: bool,
    /// The columns of the minimum and the maximum. Only Minute rows have them.
    pub min_max: bool,
    /// The highest number of rows.
    pub rows: u64,
    pub bytes: u64,
    /// The estimate has the Warning icon.
    pub large: bool,
}

pub fn plan(db: &HistoryDb, request: &Request<'_>) -> rusqlite::Result<Plan> {
    Ok(plan_with(holds_samples(db, request)?, request))
}

/// Whether the store holds the Samples of the request.
pub fn holds_samples(db: &HistoryDb, request: &Request<'_>) -> rusqlite::Result<bool> {
    let (from, to) = request.cut();
    let sensors: Vec<String> = request.columns.iter().map(|c| c.sensor.clone()).collect();
    Ok(data_kind(db, &sensors, from, to)? == Resolution::Samples)
}

/// `plan` with the answer of `holds_samples`.
pub fn plan_with(can_choose: bool, request: &Request<'_>) -> Plan {
    let (from, to) = request.cut();
    let kind = if can_choose {
        request.kind.unwrap_or(Resolution::Samples)
    } else {
        Resolution::Minutes
    };
    let (step, min_max) = match kind {
        Resolution::Samples => (1, false),
        Resolution::Minutes => (60, request.min_max),
    };
    let rows = ((to - from) / step) as u64 + 1;
    let values = request.columns.len() as u64 * if min_max { 3 } else { 1 };
    let bytes = rows * (ROW_BYTES + VALUE_BYTES * values);
    Plan {
        range: (from, to),
        kind,
        can_choose,
        min_max,
        rows,
        bytes,
        large: bytes > LARGE_EXPORT_BYTES,
    }
}

/// "nicecooling-history-20261124T171305-20261125T171305.csv".
pub fn proposed_name(range: (i64, i64), offset: &dyn Fn(i64) -> i32, extension: &str) -> String {
    let time = |t| csv::local(t, offset, "%Y%m%dT%H%M%S");
    format!(
        "nicecooling-history-{}-{}.{extension}",
        time(range.0),
        time(range.1)
    )
}

#[derive(Debug)]
pub enum ExportError {
    /// The file cannot be written.
    File(io::Error),
    /// The database cannot be opened, or it is not there.
    NotOpen(String),
    /// The store cannot be read.
    Store(rusqlite::Error),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(error) => error.fmt(f),
            Self::NotOpen(error) => error.fmt(f),
            Self::Store(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ExportError {}

impl From<io::Error> for ExportError {
    fn from(error: io::Error) -> Self {
        Self::File(error)
    }
}

impl From<rusqlite::Error> for ExportError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Store(error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The file is complete and holds this number of data rows.
    Complete {
        rows: u64,
    },
    Cancelled,
}

pub struct Export<'a> {
    pub db: &'a HistoryDb,
    pub columns: &'a [Column],
    pub plan: &'a Plan,
    pub offset: &'a dyn Fn(i64) -> i32,
    /// The history operation. It ends when the file is complete or removed.
    pub guard: OperationGuard,
}

impl Export<'_> {
    /// Write the file `path`. `open` creates the temporary file next to it, which gets the name of
    /// `path` at the end. A cancel or an error removes the temporary file. `progress` takes the
    /// percent each time it changes.
    pub fn run<W: Write>(
        self,
        path: &Path,
        open: impl Fn(&Path) -> io::Result<W>,
        progress: &mut dyn FnMut(u8),
        cancel: &AtomicBool,
    ) -> Result<Outcome, ExportError> {
        let (part, file) = create_part(path, open)?;
        let result = self
            .write(BufWriter::new(file), progress, cancel)
            .and_then(|outcome| {
                if matches!(outcome, Outcome::Complete { .. }) {
                    std::fs::File::open(&part)?.sync_all()?;
                    std::fs::rename(&part, path)?;
                }
                Ok(outcome)
            });
        if !matches!(result, Ok(Outcome::Complete { .. })) {
            let _ = std::fs::remove_file(&part);
        }
        drop(self.guard);
        result
    }

    fn write(
        &self,
        mut file: impl Write,
        progress: &mut dyn FnMut(u8),
        cancel: &AtomicBool,
    ) -> Result<Outcome, ExportError> {
        let (from, to) = self.plan.range;
        let sql = match self.plan.kind {
            Resolution::Samples => {
                "SELECT t, value, value, value FROM samples
                 WHERE series = (SELECT id FROM series WHERE sensor = ?1)
                 AND t BETWEEN ?2 AND ?3 ORDER BY t"
            }
            Resolution::Minutes => {
                "SELECT t, mean, min, max FROM minutes
                 WHERE series = (SELECT id FROM series WHERE sensor = ?1)
                 AND t BETWEEN ?2 AND ?3 ORDER BY t"
            }
        };
        let mut statements = self
            .columns
            .iter()
            .map(|_| self.db.connection().prepare(sql))
            .collect::<Result<Vec<_>, _>>()?;
        let mut cursors = statements
            .iter_mut()
            .zip(self.columns)
            .map(|(statement, column)| {
                Cursor::new(statement.query(params![column.sensor, from, to])?)
            })
            .collect::<Result<Vec<_>, _>>()?;

        writeln!(file, "{}", csv::header(self.columns, self.plan.min_max))?;
        let values = if self.plan.min_max { 3 } else { 1 };
        let mut rows = 0;
        let mut shown = 0;
        while let Some(t) = cursors
            .iter()
            .filter_map(|cursor| Some(cursor.head.as_ref()?.0))
            .min()
        {
            if cancel.load(Ordering::Relaxed) {
                return Ok(Outcome::Cancelled);
            }
            let mut line = csv::time(t, self.offset);
            for cursor in &mut cursors {
                let head = cursor.take_at(t)?;
                for index in 0..values {
                    line.push(',');
                    if let Some(value) = head.and_then(|head| head[index]) {
                        line.push_str(&csv::number(value));
                    }
                }
            }
            writeln!(file, "{line}")?;
            rows += 1;
            let percent = ((t - from) * 100 / (to - from).max(1)) as u8;
            if percent != shown {
                shown = percent;
                progress(percent);
            }
        }
        file.flush()?;
        Ok(Outcome::Complete { rows })
    }
}

/// Create the temporary file of an export or an image: `<name>.part` in the directory of the file.
/// A name that is in use gets a number, because the file can be one of the user. `open` creates a
/// new file and never opens an old one.
pub(crate) fn create_part<W>(
    path: &Path,
    open: impl Fn(&Path) -> io::Result<W>,
) -> io::Result<(PathBuf, W)> {
    let mut number = 1;
    loop {
        let mut part = path.as_os_str().to_owned();
        if number > 1 {
            part.push(format!(".{number}"));
        }
        part.push(".part");
        let part = PathBuf::from(part);
        match open(&part) {
            Ok(file) => return Ok((part, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && number < 100 => {
                number += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

type Values = [Option<f64>; 3];

/// The rows of one Series, with the next one read ahead.
struct Cursor<'a> {
    rows: Rows<'a>,
    head: Option<(i64, Values)>,
}

impl<'a> Cursor<'a> {
    fn new(rows: Rows<'a>) -> rusqlite::Result<Self> {
        let mut cursor = Self { rows, head: None };
        cursor.advance()?;
        Ok(cursor)
    }

    /// Read the next row that has a value.
    fn advance(&mut self) -> rusqlite::Result<()> {
        self.head = None;
        while let Some(row) = self.rows.next()? {
            let (t, values) = read(row)?;
            if values[0].is_some() {
                self.head = Some((t, values));
                break;
            }
        }
        Ok(())
    }

    /// The values at the time `t`. The cursor then goes to its next row.
    fn take_at(&mut self, t: i64) -> rusqlite::Result<Option<Values>> {
        match self.head {
            Some((head, values)) if head == t => {
                self.advance()?;
                Ok(Some(values))
            }
            _ => Ok(None),
        }
    }
}

fn read(row: &Row<'_>) -> rusqlite::Result<(i64, Values)> {
    Ok((row.get(0)?, [row.get(1)?, row.get(2)?, row.get(3)?]))
}
