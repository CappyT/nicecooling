//! The history store: `$XDG_DATA_HOME/nicecooling/history.db` (`docs/storage.md`).

pub mod csv;
pub mod db;
pub mod delete;
pub mod export;
pub mod notes;
pub mod prefs;
pub mod prune;
pub mod query;
pub mod request;
pub mod service;
pub mod views;
pub mod writer;

pub use db::{HistoryDb, MinuteRow, OpenError, SampleRow};
pub use writer::HistoryWriter;

/// Seconds between two write transactions.
pub const BATCH_INTERVAL_S: i64 = 10;
/// Seconds between two prunes of the schedule.
pub const PRUNE_INTERVAL_S: i64 = 3600;
/// The clock must run without a jump for this time before a prune of the schedule: a clock that is
/// years ahead at the start of the system would delete the whole history.
pub const CLOCK_SETTLE_S: i64 = 600;
/// A larger change of the wall clock against the monotonic clock is a jump.
pub const CLOCK_JUMP_S: i64 = 3600;
/// A Sample that is older than the last write by more than this comes after a clock set back. The
/// order of the events explains a smaller step.
pub const CLOCK_SET_BACK_S: i64 = 60;
/// The WAL file keeps at most this size after a checkpoint. Without a limit it keeps the size of
/// the largest transaction, such as the first prune after the app was off for days.
pub const WAL_SIZE_LIMIT: u64 = 64 * 1024 * 1024;
