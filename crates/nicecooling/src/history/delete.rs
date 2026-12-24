//! The counts of the rows that a delete removes, and the size of the store on disk. They run with
//! the reader open.

use std::path::Path;

use rusqlite::params;

use super::db::HistoryDb;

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
