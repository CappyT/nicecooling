use rusqlite::params;

use super::db::HistoryDb;

// The key of both tables is `(series, t)`. A filter on `t` alone reads the whole table, several
// hundred MB, at each prune.
pub const PRUNE_SAMPLES: &str = "DELETE FROM samples WHERE series = ?1 AND t < ?2";
pub const PRUNE_MINUTES: &str = "DELETE FROM minutes WHERE series = ?1 AND t < ?2";

/// Delete the `samples` older than `sample_s` seconds and the `minutes` older than `minute_s`.
/// `None` deletes no row of that table. Returns the number of deleted rows of each table.
pub fn prune(
    db: &mut HistoryDb,
    now_s: i64,
    sample_s: Option<u64>,
    minute_s: Option<u64>,
) -> rusqlite::Result<(usize, usize)> {
    let (mut samples, mut minutes) = (0, 0);
    for series in db.series_ids()? {
        // A commit per series lets the checkpoint empty the WAL file during a large prune.
        let tx = db.connection().unchecked_transaction()?;
        if let Some(period) = sample_s {
            samples += tx.execute(PRUNE_SAMPLES, params![series, now_s - period as i64])?;
        }
        if let Some(period) = minute_s {
            minutes += tx.execute(PRUNE_MINUTES, params![series, now_s - period as i64])?;
        }
        tx.commit()?;
    }
    Ok((samples, minutes))
}
