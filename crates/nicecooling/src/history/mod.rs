//! The history store: `$XDG_DATA_HOME/nicecooling/history.db` (`docs/storage.md`).

pub mod db;
pub mod prefs;
pub mod prune;
pub mod query;
pub mod request;
pub mod service;
pub mod writer;

pub use db::{HistoryDb, MinuteRow, OpenError, SampleRow};
pub use writer::HistoryWriter;

/// Seconds between two write transactions.
pub const BATCH_INTERVAL_S: i64 = 10;
/// Seconds between two prunes.
pub const PRUNE_INTERVAL_S: i64 = 3600;
/// 1 s samples stay for 48 hours.
pub const SAMPLE_RETENTION_S: i64 = 48 * 3600;
/// 1 minute aggregates stay for one year.
pub const MINUTE_RETENTION_S: i64 = 365 * 24 * 3600;
/// The WAL file keeps at most this size after a checkpoint. Without a limit it keeps the size of
/// the largest transaction, such as the first prune after the app was off for days.
pub const WAL_SIZE_LIMIT: u64 = 64 * 1024 * 1024;
