//! The data of the chart Tiles: what they read from the history store, and when.

use std::path::Path;

use super::Tile;
use crate::history::db::HistoryDb;
use crate::history::query::{load_series, time_buckets, window_kind};

/// What a chart Tile reads. Two Tiles with one key share one read and one line.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChartKey {
    pub sensor: String,
    pub span_min: usize,
}

impl ChartKey {
    pub fn of(tile: &Tile) -> Self {
        Self {
            sensor: tile.sensor.clone(),
            span_min: tile.span_min,
        }
    }
}

/// The unbroken runs of a line, as `(Unix seconds, value)`.
pub type Runs = Vec<Vec<(i64, f64)>>;

/// The reads of one key.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChartEntry {
    /// The line of the last good read.
    pub runs: Runs,
    pub has_read: bool,
    /// The last read failed.
    pub failed: bool,
    /// The time of the last read, in Unix seconds.
    pub read_at: i64,
}

impl ChartEntry {
    /// Take the result of a read. A read that failed keeps the line.
    pub fn take(&mut self, runs: Option<Runs>, now: i64) {
        self.read_at = now;
        self.failed = runs.is_none();
        if let Some(runs) = runs {
            self.runs = runs;
            self.has_read = true;
        }
    }
}

/// The time between two reads of a chart of `span_min` minutes, in seconds.
pub fn interval_s(span_min: usize) -> i64 {
    (span_min as i64 / 4).clamp(10, 60)
}

/// The width of a time bucket, in seconds: a line has 601 points at most.
pub fn bucket_width_s(span_min: usize) -> i64 {
    (span_min as i64 + 9) / 10
}

/// A read in the future is due too: the clock was set back.
pub fn is_due(entry: Option<&ChartEntry>, span_min: usize, now: i64) -> bool {
    entry.is_none_or(|entry| !(entry.read_at..entry.read_at + interval_s(span_min)).contains(&now))
}

/// The time axis of a chart: the last `span_min` minutes up to `now`, in Unix seconds.
pub fn domain(span_min: usize, now: i64) -> (i64, i64) {
    (now - 60 * span_min as i64, now)
}

/// Read the line of every key, with one open of the history store. One error is the error of
/// the whole read. A store that is not there gives each key an empty line.
pub fn read(path: &Path, keys: &[ChartKey], now: i64) -> Result<Vec<Runs>, String> {
    let Some(db) = HistoryDb::open_reader(path).map_err(|error| error.to_string())? else {
        // The app recorded nothing yet: each chart has no data.
        return Ok(vec![Runs::new(); keys.len()]);
    };
    keys.iter()
        .map(|key| {
            let (from, to) = domain(key.span_min, now);
            // One kind per chart: a sensor with no samples does not change the other charts.
            let series = window_kind(&db, std::slice::from_ref(&key.sensor), from, to)
                .and_then(|kind| load_series(&db, &key.sensor, from, to, kind))
                .map_err(|error| error.to_string())?;
            Ok(time_buckets(&series, bucket_width_s(key.span_min))
                .into_iter()
                .map(|run| run.into_iter().map(|point| (point.t, point.mean)).collect())
                .collect())
        })
        .collect()
}
