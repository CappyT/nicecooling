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
/// Seconds between two prunes.
pub const PRUNE_INTERVAL_S: i64 = 3600;
/// The WAL file keeps at most this size after a checkpoint. Without a limit it keeps the size of
/// the largest transaction, such as the first prune after the app was off for days.
pub const WAL_SIZE_LIMIT: u64 = 64 * 1024 * 1024;
