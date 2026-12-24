#![allow(dead_code)]
//! The statements that the app used before schema version 2 of `history.db`. The tests build a
//! version 1 file with them, and run them on a version 2 file as an older app does.

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta    (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS series  (id INTEGER PRIMARY KEY, sensor TEXT NOT NULL UNIQUE, unit TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS samples (series INTEGER NOT NULL, t INTEGER NOT NULL, value REAL,
                                    PRIMARY KEY (series, t)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS minutes (series INTEGER NOT NULL, t INTEGER NOT NULL,
                                    mean REAL, min REAL, max REAL, n INTEGER NOT NULL,
                                    PRIMARY KEY (series, t)) WITHOUT ROWID;
";
pub const WRITE_VERSION: &str =
    "INSERT OR IGNORE INTO meta (key, value) VALUES ('schema_version', '1')";

/// The argument is the present time minus 48 hours.
pub const PRUNE_SAMPLES: &str =
    "DELETE FROM samples WHERE series IN (SELECT id FROM series) AND t < ?1";
/// The argument is the present time minus 365 days.
pub const PRUNE_MINUTES: &str =
    "DELETE FROM minutes WHERE series IN (SELECT id FROM series) AND t < ?1";
pub const SAMPLE_RETENTION_S: i64 = 48 * 3600;
pub const MINUTE_RETENTION_S: i64 = 365 * 24 * 3600;
