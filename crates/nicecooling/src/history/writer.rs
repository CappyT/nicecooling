use std::collections::BTreeMap;

use super::db::{HistoryDb, MinuteRow, SampleRow};
use super::delete::{self, HistoryRange};
use super::prefs::HistoryPrefs;
use super::prune::prune;
use super::{BATCH_INTERVAL_S, CLOCK_SET_BACK_S};

#[derive(Default)]
struct MinuteAcc {
    unit: String,
    sum: f64,
    min: f64,
    max: f64,
    n: i64,
}

impl MinuteAcc {
    fn add(&mut self, value: Option<f64>) {
        let Some(value) = value else { return };
        if self.n == 0 {
            self.min = value;
            self.max = value;
        } else {
            self.min = self.min.min(value);
            self.max = self.max.max(value);
        }
        self.sum += value;
        self.n += 1;
    }
}

/// A range that the user deleted. Its samples can still wait in the event channel.
struct Deleted {
    range: HistoryRange,
    /// The channel was empty once after the delete. One event can still be on its way then.
    waited: bool,
    /// `None`: all sensors.
    scope: Option<Vec<String>>,
}

impl Deleted {
    fn holds(&self, sensor: &str) -> bool {
        self.scope
            .as_ref()
            .is_none_or(|scope| scope.iter().any(|id| id == sensor))
    }
}

/// Buffers samples and writes them in one transaction every 10 s. The caller gives the time,
/// so a test drives it with a simulated clock.
pub struct HistoryWriter {
    db: HistoryDb,
    prefs: HistoryPrefs,
    pending: Vec<SampleRow>,
    minutes: BTreeMap<(String, i64), MinuteAcc>,
    deleted: Vec<Deleted>,
    last_flush: Option<i64>,
    minute_floor: i64,
    transactions: u64,
}

impl HistoryWriter {
    pub fn new(db: HistoryDb) -> Self {
        Self {
            db,
            prefs: HistoryPrefs::default(),
            pending: Vec::new(),
            minutes: BTreeMap::new(),
            deleted: Vec::new(),
            last_flush: None,
            minute_floor: i64::MIN,
            transactions: 0,
        }
    }

    pub fn db(&self) -> &HistoryDb {
        &self.db
    }

    /// The number of committed write transactions.
    pub fn transactions(&self) -> u64 {
        self.transactions
    }

    /// Take the list of the sensors that `record` skips.
    pub fn set_prefs(&mut self, prefs: &HistoryPrefs) {
        if self.prefs != *prefs {
            self.prefs = prefs.clone();
        }
    }

    /// Queue one sample. `t` is in Unix seconds.
    pub fn record(&mut self, t: i64, sensor: &str, unit: &str, value: Option<f64>) {
        if self.prefs.excluded.contains(sensor) {
            return;
        }
        self.deleted.retain(|deleted| t <= deleted.range.to);
        if self
            .deleted
            .iter()
            .any(|deleted| deleted.range.contains(t) && deleted.holds(sensor))
        {
            return;
        }
        self.follow_clock(t);
        let minute = t - t.rem_euclid(60);
        if minute >= self.minute_floor {
            self.minutes
                .entry((sensor.to_owned(), minute))
                .or_insert_with(|| MinuteAcc {
                    unit: unit.to_owned(),
                    ..MinuteAcc::default()
                })
                .add(value);
        }
        self.pending.push(SampleRow {
            sensor: sensor.to_owned(),
            unit: unit.to_owned(),
            t,
            value,
        });
    }

    /// Write the batch when 10 s passed since the last one, or when the clock went back.
    pub fn tick(&mut self, now: i64) -> rusqlite::Result<()> {
        self.follow_clock(now);
        let flush_due = self
            .last_flush
            .is_none_or(|last| now < last || now - last >= BATCH_INTERVAL_S);
        if flush_due {
            self.flush(now)?;
        }
        Ok(())
    }

    /// After a clock that was set back, the minutes from here on are new ones.
    fn follow_clock(&mut self, now: i64) {
        if self
            .last_flush
            .is_some_and(|last| last - now > CLOCK_SET_BACK_S)
        {
            self.minute_floor = i64::MIN;
        }
    }

    /// Prune at once with the two periods of the database. A stored period that is not a choice
    /// deletes nothing. Returns the number of deleted rows of each table.
    pub fn prune_now(&mut self, now: i64) -> rusqlite::Result<(usize, usize)> {
        let samples = self.db.sample_period()?;
        let minutes = self.db.minute_period()?;
        prune(
            &self.db,
            samples.map(|period| now - period.seconds() as i64),
            minutes.map(|period| now - period.seconds() as i64),
        )
    }

    /// Delete a range from the store and from memory, for the sensors of `scope` or for all. A
    /// sample of the range that arrives later is dropped. Returns the deleted rows of each table.
    pub(super) fn delete_range(
        &mut self,
        range: HistoryRange,
        scope: Option<Vec<String>>,
    ) -> rusqlite::Result<(u64, u64)> {
        let deleted = Deleted {
            range,
            waited: false,
            scope,
        };
        self.pending
            .retain(|row| !(range.contains(row.t) && deleted.holds(&row.sensor)));
        self.minutes
            .retain(|(sensor, minute), _| !(range.overlaps(*minute) && deleted.holds(sensor)));
        let rows = delete::delete_range(&self.db, range, deleted.scope.as_deref());
        self.deleted.push(deleted);
        rows
    }

    /// No event waits in the channel. The samples from before a delete are then behind, and a clock
    /// that is set back can give a new sample a time of a deleted range.
    pub(super) fn channel_empty(&mut self) {
        self.deleted
            .retain_mut(|deleted| !std::mem::replace(&mut deleted.waited, true));
    }

    /// Empty the store and the memory at the time `now`. A sample from before that time that
    /// arrives later is dropped. Returns the deleted samples, minute rows and notes.
    pub(super) fn delete_all(
        &mut self,
        with_notes: bool,
        now: i64,
    ) -> rusqlite::Result<(u64, u64, u64)> {
        self.pending.clear();
        self.minutes.clear();
        self.deleted.push(Deleted {
            range: HistoryRange {
                from: i64::MIN,
                to: now - 1,
            },
            waited: false,
            scope: None,
        });
        self.db.delete_all(with_notes)
    }

    fn flush(&mut self, now: i64) -> rusqlite::Result<()> {
        self.last_flush = Some(now);
        let done: Vec<(String, i64)> = self
            .minutes
            .keys()
            // A minute after the present one is from before the clock was set back.
            .filter(|(_, minute)| minute + 60 <= now || *minute > now + CLOCK_SET_BACK_S)
            .cloned()
            .collect();
        let minute_rows: Vec<MinuteRow> = done
            .iter()
            .map(|key| {
                let acc = &self.minutes[key];
                let has_value = acc.n > 0;
                MinuteRow {
                    sensor: key.0.clone(),
                    unit: acc.unit.clone(),
                    t: key.1,
                    mean: has_value.then(|| acc.sum / acc.n as f64),
                    min: has_value.then_some(acc.min),
                    max: has_value.then_some(acc.max),
                    n: acc.n,
                }
            })
            .collect();
        if self.pending.is_empty() && minute_rows.is_empty() {
            return Ok(());
        }
        self.db.write_batch(&self.pending, &minute_rows)?;
        self.transactions += 1;
        self.pending.clear();
        for key in done {
            self.minutes.remove(&key);
        }
        self.minute_floor = self.minute_floor.max(now - now.rem_euclid(60));
        Ok(())
    }
}
