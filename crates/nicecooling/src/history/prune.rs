use rusqlite::params;

use super::db::HistoryDb;
use super::{CLOCK_JUMP_S, CLOCK_SETTLE_S, PRUNE_INTERVAL_S};

/// The time of one step of the history service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    /// The wall clock, in Unix seconds.
    pub unix_s: i64,
    /// Seconds of a clock that a change of the wall clock does not move.
    pub monotonic_s: i64,
}

/// A wall clock that nobody sets.
impl From<i64> for Clock {
    fn from(unix_s: i64) -> Self {
        Self {
            unix_s,
            monotonic_s: unix_s,
        }
    }
}

impl Clock {
    fn offset(self) -> i64 {
        self.unix_s - self.monotonic_s
    }
}

/// When the prune of the schedule runs: 10 minutes after the start or after a jump of the clock,
/// and then once per hour.
#[derive(Default)]
pub struct PruneSchedule {
    /// The clock runs without a jump since then.
    settled: Option<Clock>,
    /// The monotonic time of the last prune.
    last: Option<i64>,
}

impl PruneSchedule {
    pub fn due(&mut self, clock: Clock) -> bool {
        let settled = *self.settled.get_or_insert(clock);
        if (clock.offset() - settled.offset()).abs() > CLOCK_JUMP_S {
            self.settled = Some(clock);
            return false;
        }
        clock.monotonic_s - settled.monotonic_s >= CLOCK_SETTLE_S
            && self
                .last
                .is_none_or(|last| clock.monotonic_s - last >= PRUNE_INTERVAL_S)
    }

    /// The prune ran.
    pub fn done(&mut self, clock: Clock) {
        self.last = Some(clock.monotonic_s);
    }
}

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
