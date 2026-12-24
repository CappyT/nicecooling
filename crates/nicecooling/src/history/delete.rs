//! The deletes of the history, the counts of their rows and the size of the store on disk. The
//! counts run with the reader open. Only the service thread deletes.

use std::path::Path;

use rusqlite::params;

use super::db::{
    COUNT_MINUTES_OF_RANGE, COUNT_SAMPLES_OF_RANGE, DELETE_MINUTES_OF_RANGE,
    DELETE_SAMPLES_OF_RANGE, HistoryDb,
};

pub const COUNT_OLD_SAMPLES: &str = "SELECT count(*) FROM samples WHERE series = ?1 AND t < ?2";
pub const COUNT_OLD_MINUTES: &str = "SELECT count(*) FROM minutes WHERE series = ?1 AND t < ?2";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Table {
    Samples,
    Minutes,
}

/// The number of rows of `table` with a time before `t`. The statement runs once per series: the
/// key of both tables starts with `series`.
pub fn count_older_than(db: &HistoryDb, table: Table, t: i64) -> rusqlite::Result<u64> {
    let mut statement = db.connection().prepare(match table {
        Table::Samples => COUNT_OLD_SAMPLES,
        Table::Minutes => COUNT_OLD_MINUTES,
    })?;
    let mut count = 0;
    for series in db.series_ids()? {
        count += statement.query_row(params![series, t], |row| row.get::<_, i64>(0))? as u64;
    }
    Ok(count)
}

/// The bytes of the database file and its two WAL files. A file that is not there counts 0.
pub fn disk_size(path: &Path) -> u64 {
    ["", "-wal", "-shm"]
        .iter()
        .map(|suffix| {
            let mut file = path.as_os_str().to_owned();
            file.push(suffix);
            std::fs::metadata(file).map_or(0, |data| data.len())
        })
        .sum()
}

/// The times `from <= t <= to`, in Unix seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryRange {
    pub from: i64,
    pub to: i64,
}

impl HistoryRange {
    pub fn contains(self, t: i64) -> bool {
        self.from <= t && t <= self.to
    }

    /// The minute that starts at `minute` holds a second of the range.
    pub fn overlaps(self, minute: i64) -> bool {
        minute <= self.to && minute + 59 >= self.from
    }

    /// The starts of the minutes that overlap the range.
    fn minutes(self) -> Self {
        Self {
            from: self.from.saturating_sub(59),
            to: self.to,
        }
    }
}

/// The rows of a range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RangeCount {
    pub samples: u64,
    pub minutes: u64,
    /// The series that have a row in the range.
    pub series: usize,
}

/// Count the rows that `delete_range` removes. `scope` is the sensors, or `None` for all.
pub fn count_range(
    db: &HistoryDb,
    range: HistoryRange,
    scope: Option<&[String]>,
) -> rusqlite::Result<RangeCount> {
    let mut samples = db.connection().prepare(COUNT_SAMPLES_OF_RANGE)?;
    let mut minutes = db.connection().prepare(COUNT_MINUTES_OF_RANGE)?;
    let starts = range.minutes();
    let mut count = RangeCount::default();
    for series in db.series_of(scope)? {
        let of_samples = samples.query_row(params![series, range.from, range.to], |row| {
            row.get::<_, i64>(0)
        })? as u64;
        let of_minutes = minutes.query_row(params![series, starts.from, starts.to], |row| {
            row.get::<_, i64>(0)
        })? as u64;
        count.samples += of_samples;
        count.minutes += of_minutes;
        count.series += usize::from(of_samples + of_minutes > 0);
    }
    Ok(count)
}

/// Delete the samples of the range and each minute row that overlaps it. Returns the number of
/// deleted rows of each table.
pub(super) fn delete_range(
    db: &HistoryDb,
    range: HistoryRange,
    scope: Option<&[String]>,
) -> rusqlite::Result<(u64, u64)> {
    let starts = range.minutes();
    let (mut samples, mut minutes) = (0, 0);
    for series in db.series_of(scope)? {
        // A commit per series lets the checkpoint empty the WAL file during a large delete.
        let tx = db.connection().unchecked_transaction()?;
        samples += tx.execute(
            DELETE_SAMPLES_OF_RANGE,
            params![series, range.from, range.to],
        )? as u64;
        minutes += tx.execute(
            DELETE_MINUTES_OF_RANGE,
            params![series, starts.from, starts.to],
        )? as u64;
        tx.commit()?;
    }
    Ok((samples, minutes))
}

/// The rows of the whole store.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HistoryCount {
    pub samples: u64,
    pub minutes: u64,
    /// The series that have a row.
    pub series: usize,
    pub notes: u64,
}

pub fn count_all(db: &HistoryDb) -> rusqlite::Result<HistoryCount> {
    let everything = HistoryRange {
        from: i64::MIN,
        to: i64::MAX,
    };
    let rows = count_range(db, everything, None)?;
    // A version 1 file has no table `notes`.
    let conn = db.connection();
    let has_notes: bool = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'notes'",
        [],
        |row| row.get(0),
    )?;
    let notes = if has_notes {
        conn.query_row("SELECT count(*) FROM notes", [], |row| row.get::<_, i64>(0))? as u64
    } else {
        0
    };
    Ok(HistoryCount {
        samples: rows.samples,
        minutes: rows.minutes,
        series: rows.series,
        notes,
    })
}

/// A store with fewer free bytes keeps them: the next samples fill them in some hours.
pub const MIN_FREE_BYTES: u64 = 64_000_000;

/// A compaction writes every row that stays. It is worth its cost when it gives back a quarter of
/// the file or more.
pub fn should_compact(file_bytes: u64, free_bytes: u64, min_free_bytes: u64) -> bool {
    free_bytes * 4 >= file_bytes && free_bytes >= min_free_bytes
}

/// A compaction writes the pages in use to a copy, and then through the WAL file.
pub fn has_space_to_compact(free_disk_bytes: u64, used_bytes: u64) -> bool {
    free_disk_bytes >= used_bytes * 2
}
