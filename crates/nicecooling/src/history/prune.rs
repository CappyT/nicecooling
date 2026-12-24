use rusqlite::params;

use super::db::HistoryDb;

// The key of both tables is `(series, t)`. A filter on `t` alone reads the whole table, several
// hundred MB, at each prune.
pub const PRUNE_SAMPLES: &str = "DELETE FROM samples WHERE series = ?1 AND t < ?2";
pub const PRUNE_MINUTES: &str = "DELETE FROM minutes WHERE series = ?1 AND t < ?2";

/// Delete the `samples` from before the Unix time `samples_before`, and the `minutes` from before
/// `minutes_before`. `None` deletes no row of that table. Returns the number of deleted rows of
/// each table.
pub fn prune(
    db: &HistoryDb,
    samples_before: Option<i64>,
    minutes_before: Option<i64>,
) -> rusqlite::Result<(usize, usize)> {
    let (mut samples, mut minutes) = (0, 0);
    for series in db.series_ids()? {
        // A commit per series lets the checkpoint empty the WAL file during a large prune.
        let tx = db.connection().unchecked_transaction()?;
        if let Some(before) = samples_before {
            samples += tx.execute(PRUNE_SAMPLES, params![series, before])?;
        }
        if let Some(before) = minutes_before {
            minutes += tx.execute(PRUNE_MINUTES, params![series, before])?;
        }
        tx.commit()?;
    }
    Ok((samples, minutes))
}
