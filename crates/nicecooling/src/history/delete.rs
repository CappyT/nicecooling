//! The counts of the rows that a delete removes. They run with the reader open.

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
