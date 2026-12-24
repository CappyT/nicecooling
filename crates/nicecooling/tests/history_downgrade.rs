//! A downgrade: the settings loader and the history statements of the app before schema version 2,
//! on the files of this version.

use std::path::PathBuf;

use nicecooling::app_settings::AppSettings;
use nicecooling::history::prefs::{MinutePeriod, SamplePeriod};
use nicecooling::history::{HistoryDb, MinuteRow, SampleRow};
use rusqlite::{Connection, params};

#[path = "fixtures/old_history_schema.rs"]
mod old_schema;
#[path = "fixtures/old_app_settings.rs"]
mod old_settings;

const T0: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nicecooling-history-downgrade-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn new_settings() -> AppSettings {
    let mut settings = AppSettings {
        language: "it".into(),
        tray: false,
        ..AppSettings::default()
    };
    settings.history.excluded = vec!["gpu_temp".into()];
    settings
}

#[test]
fn old_settings_loader_ignores_the_history_table() {
    let dir = scratch_dir("load");
    let path = dir.join("settings.toml");
    new_settings().save(&path).unwrap();
    let old = old_settings::AppSettings::load(&path);
    assert_eq!(old.language, "it", "the file parses");
    assert!(!old.tray);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn old_settings_save_drops_the_history_table() {
    let dir = scratch_dir("save");
    let path = dir.join("settings.toml");
    new_settings().save(&path).unwrap();
    old_settings::AppSettings::load(&path).save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("history"), "{text}");
    let loaded = AppSettings::load(&path);
    assert_eq!(loaded.language, "it");
    assert!(loaded.history.excluded.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

/// What an older app does when it opens the database.
fn old_open(path: &std::path::Path) -> Connection {
    let conn = Connection::open(path).unwrap();
    conn.pragma_update(None, "journal_mode", "WAL").unwrap();
    conn.execute_batch(old_schema::SCHEMA).unwrap();
    conn.execute(old_schema::WRITE_VERSION, []).unwrap();
    conn
}

fn sample(t: i64) -> SampleRow {
    SampleRow {
        sensor: "s".into(),
        unit: "degC".into(),
        t,
        value: Some(1.0),
    }
}

fn minute(t: i64) -> MinuteRow {
    MinuteRow {
        sensor: "s".into(),
        unit: "degC".into(),
        t,
        mean: Some(1.0),
        min: Some(1.0),
        max: Some(1.0),
        n: 60,
    }
}

#[test]
fn old_schema_statements_keep_a_version_2_database() {
    let dir = scratch_dir("schema");
    let path = dir.join("history.db");
    let mut db = HistoryDb::open(&path).unwrap();
    db.write_batch(&[sample(T0)], &[minute(T0)]).unwrap();
    db.connection()
        .execute("INSERT INTO notes (t, text) VALUES (?1, 'pump')", [T0])
        .unwrap();
    drop(db);
    let old = old_open(&path);
    old.execute(
        "INSERT OR REPLACE INTO samples (series, t, value) VALUES (1, ?1, 2.0)",
        [T0 + 1],
    )
    .unwrap();
    drop(old);
    let db = HistoryDb::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), "2");
    assert_eq!(db.count("samples").unwrap(), 2);
    assert_eq!(db.count("minutes").unwrap(), 1);
    let note: String = db
        .connection()
        .query_row("SELECT text FROM notes", [], |row| row.get(0))
        .unwrap();
    assert_eq!(note, "pump");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn old_schema_statements_keep_the_period_keys() {
    let dir = scratch_dir("periods");
    let path = dir.join("history.db");
    let db = HistoryDb::open(&path).unwrap();
    db.set_sample_period(SamplePeriod::Month).unwrap();
    db.set_minute_period(MinutePeriod::FiveYears).unwrap();
    drop(db);
    drop(old_open(&path));
    let db = HistoryDb::open(&path).unwrap();
    assert_eq!(db.sample_period().unwrap(), Some(SamplePeriod::Month));
    assert_eq!(db.minute_period().unwrap(), Some(MinutePeriod::FiveYears));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn old_prune_removes_rows_beyond_48h_and_365d() {
    let dir = scratch_dir("prune");
    let path = dir.join("history.db");
    let now = T0 + 1000 * DAY;
    let mut db = HistoryDb::open(&path).unwrap();
    db.write_batch(
        &[sample(now - 3 * DAY), sample(now - DAY)],
        &[minute(now - 400 * DAY), minute(now - 300 * DAY)],
    )
    .unwrap();
    db.set_sample_period(SamplePeriod::Month).unwrap();
    db.set_minute_period(MinutePeriod::FiveYears).unwrap();
    drop(db);
    let old = old_open(&path);
    old.execute(
        old_schema::PRUNE_SAMPLES,
        params![now - old_schema::SAMPLE_RETENTION_S],
    )
    .unwrap();
    old.execute(
        old_schema::PRUNE_MINUTES,
        params![now - old_schema::MINUTE_RETENTION_S],
    )
    .unwrap();
    drop(old);
    let db = HistoryDb::open(&path).unwrap();
    assert_eq!(
        db.samples("s", 0, i64::MAX).unwrap(),
        [(now - DAY, Some(1.0))]
    );
    assert_eq!(
        db.minutes("s", 0, i64::MAX).unwrap(),
        [minute(now - 300 * DAY)]
    );
    std::fs::remove_dir_all(dir).unwrap();
}
