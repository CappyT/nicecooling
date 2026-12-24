use rusqlite::params;

use super::db::HistoryDb;
use super::{MINUTE_RETENTION_S, SAMPLE_RETENTION_S};

// The key of both tables starts with `series`. A filter on `t` alone reads the whole table, several
// hundred MB, at each prune.
const PRUNE_SAMPLES: &str =
    "DELETE FROM samples WHERE series IN (SELECT id FROM series) AND t < ?1";
const PRUNE_MINUTES: &str =
    "DELETE FROM minutes WHERE series IN (SELECT id FROM series) AND t < ?1";

/// Delete the `samples` older than 48 hours and the `minutes` older than 365 days.
/// Returns the number of deleted rows of each table.
pub fn prune(db: &mut HistoryDb, now_s: i64) -> rusqlite::Result<(usize, usize)> {
    let tx = db.connection().unchecked_transaction()?;
    let samples = tx.execute(PRUNE_SAMPLES, params![now_s - SAMPLE_RETENTION_S])?;
    let minutes = tx.execute(PRUNE_MINUTES, params![now_s - MINUTE_RETENTION_S])?;
    tx.commit()?;
    Ok((samples, minutes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prune_searches_the_key_and_scans_no_table() {
        let db = HistoryDb::open_in_memory().unwrap();
        for sql in [PRUNE_SAMPLES, PRUNE_MINUTES] {
            let plan: Vec<String> = db
                .connection()
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap()
                .query_map(params![0], |row| row.get(3))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert!(
                plan[0].contains("USING PRIMARY KEY (series=? AND t<?)"),
                "{plan:?}"
            );
        }
    }
}
