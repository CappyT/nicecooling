use std::path::{Path, PathBuf};

use nicecooling::history::delete::{Table, count_older_than, disk_size};
use nicecooling::history::prefs::{HistoryPrefs, MinutePeriod, SamplePeriod};
use nicecooling::history::prune::{Clock, PruneSchedule};
use nicecooling::history::{
    HistoryDb, HistoryWriter, MinuteRow, OpenError, SampleRow, WAL_SIZE_LIMIT, prune,
};
use rusqlite::Connection;

#[path = "fixtures/old_history_schema.rs"]
mod old_schema;

/// A Unix time on a minute boundary: 1_800_000_000 is a multiple of 60.
const T0: i64 = 1_800_000_000;

fn writer() -> HistoryWriter {
    HistoryWriter::new(HistoryDb::open_in_memory().expect("in-memory database"))
}

/// The periods of a new store.
fn sample_retention() -> i64 {
    SamplePeriod::default().seconds() as i64
}

fn minute_retention() -> i64 {
    MinutePeriod::default().seconds() as i64
}

/// Run `seconds` of simulated time. Each second records `value(sensor, t)` for every sensor.
fn simulate(
    writer: &mut HistoryWriter,
    start: i64,
    seconds: i64,
    sensors: &[&str],
    value: impl Fn(&str, i64) -> Option<f64>,
) {
    for t in start..start + seconds {
        for sensor in sensors {
            writer.record(t, sensor, "degC", value(sensor, t));
        }
        writer.tick(t).expect("tick");
    }
}

#[test]
fn one_transaction_every_10s() {
    let mut writer = writer();
    simulate(&mut writer, T0, 60, &["a", "b", "c"], |_, t| Some(t as f64));
    // The first tick writes the first sample, then one batch per 10 s: 0, 10, 20, 30, 40, 50.
    assert_eq!(writer.transactions(), 6);
    // 60 s x 3 sensors, minus the 9 s of samples still in the buffer.
    let stored = writer.db().count("samples").unwrap();
    assert_eq!(stored, 51 * 3);
    // A batch holds 10 s of samples: no tick between two flushes writes.
    let mut writer = self::writer();
    simulate(&mut writer, T0, 9, &["a"], |_, _| Some(1.0));
    assert_eq!(writer.transactions(), 1, "9 s write only the first batch");
    assert_eq!(writer.db().count("samples").unwrap(), 1);
}

#[test]
fn minute_aggregates_mean_min_max_n() {
    let mut writer = writer();
    // Values 0..59 in the minute T0, a no-value sample at second 7, then the minute T0 + 60.
    simulate(&mut writer, T0, 125, &["temp"], |_, t| {
        let second = t - T0;
        if second == 7 {
            None
        } else {
            Some((second % 60) as f64)
        }
    });
    let minutes = writer.db().minutes("temp", T0, T0 + 120).unwrap();
    assert_eq!(minutes.len(), 2, "the two complete minutes are written");
    let first = &minutes[0];
    assert_eq!(first.t, T0);
    assert_eq!(first.n, 59, "the no-value sample is not counted");
    assert_eq!(first.min, Some(0.0));
    assert_eq!(first.max, Some(59.0));
    let expected_mean = (0..60).filter(|v| *v != 7).sum::<i64>() as f64 / 59.0;
    assert!((first.mean.unwrap() - expected_mean).abs() < 1e-9);
    assert_eq!(minutes[1].t, T0 + 60);
    assert_eq!(minutes[1].n, 60);
    // The no-value sample is a NULL row, not a missing row.
    let row = writer.db().samples("temp", T0 + 7, T0 + 7).unwrap();
    assert_eq!(row, vec![(T0 + 7, None)]);
}

#[test]
fn minute_without_any_value_has_null_aggregates() {
    let mut writer = writer();
    simulate(&mut writer, T0, 70, &["dead"], |_, _| None);
    let minutes = writer.db().minutes("dead", T0, T0).unwrap();
    assert_eq!(
        minutes,
        vec![MinuteRow {
            sensor: "dead".into(),
            unit: "degC".into(),
            t: T0,
            mean: None,
            min: None,
            max: None,
            n: 0,
        }]
    );
}

#[test]
fn hourly_prune_48h_samples_365d_minutes() {
    let mut db = HistoryDb::open_in_memory().unwrap();
    let now = T0 + 400 * 24 * 3600;
    let sample = |t| SampleRow {
        sensor: "s".into(),
        unit: "degC".into(),
        t,
        value: Some(1.0),
    };
    let minute = |t| MinuteRow {
        sensor: "s".into(),
        unit: "degC".into(),
        t,
        mean: Some(1.0),
        min: Some(1.0),
        max: Some(1.0),
        n: 60,
    };
    db.write_batch(
        &[
            sample(now - sample_retention() - 1),
            sample(now - sample_retention()),
            sample(now - 60),
        ],
        &[
            minute(now - minute_retention() - 60),
            minute(now - minute_retention()),
            minute(now - 3600),
        ],
    )
    .unwrap();
    let mut writer = HistoryWriter::new(db);
    writer.prune_now(now).unwrap();
    let samples = writer.db().samples("s", 0, i64::MAX).unwrap();
    assert_eq!(
        samples.iter().map(|row| row.0).collect::<Vec<_>>(),
        vec![now - sample_retention(), now - 60]
    );
    let minutes = writer.db().minutes("s", 0, i64::MAX).unwrap();
    assert_eq!(
        minutes.iter().map(|row| row.t).collect::<Vec<_>>(),
        vec![now - minute_retention(), now - 3600]
    );
    writer.prune_now(now + 3600).unwrap();
    assert_eq!(writer.db().count("samples").unwrap(), 1);
}

#[test]
fn gap_is_a_missing_row() {
    let mut writer = writer();
    simulate(&mut writer, T0, 20, &["s"], |_, _| Some(1.0));
    // The daemon is offline from T0 + 20 to T0 + 49: the app records nothing.
    simulate(&mut writer, T0 + 50, 20, &["s"], |_, _| Some(2.0));
    writer.tick(T0 + 200).unwrap();
    let rows = writer.db().samples("s", T0, T0 + 70).unwrap();
    let gap: Vec<_> = rows
        .iter()
        .filter(|(t, _)| (T0 + 20..T0 + 50).contains(t))
        .collect();
    assert!(gap.is_empty(), "no row in the gap, found {gap:?}");
    assert!(
        rows.iter().all(|(_, value)| value.is_some()),
        "no NULL fill"
    );
    assert_eq!(rows.len(), 40);
    // The minute row counts the samples that exist: seconds 0-19 and 50-59.
    let minutes = writer.db().minutes("s", T0, T0).unwrap();
    assert_eq!(minutes[0].n, 30);
}

#[test]
fn open_creates_a_wal_database_with_the_schema() {
    let dir = scratch_dir("schema");
    let path = dir.join("nicecooling/history.db");
    let db = HistoryDb::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), "2");
    let mode: String = db
        .connection()
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    drop(db);
    // A second open keeps the data and the version.
    let db = HistoryDb::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), "2");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn wal_file_shrinks_to_the_limit_after_a_large_transaction() {
    let dir = scratch_dir("wal-limit");
    let path = dir.join("history.db");
    let wal = dir.join("history.db-wal");
    let db = HistoryDb::open(&path).unwrap();
    let conn = db.connection();
    // One transaction of 80 MiB grows the WAL file above the limit, like a large prune.
    conn.execute_batch(
        "CREATE TABLE bulk (b BLOB);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 80)
         INSERT INTO bulk SELECT randomblob(1048576) FROM n;",
    )
    .unwrap();
    let grown = std::fs::metadata(&wal).unwrap().len();
    assert!(grown > WAL_SIZE_LIMIT, "WAL file {grown} B");
    // The automatic checkpoint copies the WAL into the database. The next write starts the WAL
    // again from the beginning, and SQLite cuts the file to the limit.
    conn.execute_batch("DROP TABLE bulk;").unwrap();
    conn.execute_batch("CREATE TABLE small (x); DROP TABLE small;")
        .unwrap();
    let left = std::fs::metadata(&wal).unwrap().len();
    assert!(left <= WAL_SIZE_LIMIT, "WAL file {left} B");
    drop(db);
    std::fs::remove_dir_all(dir).unwrap();
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("nicecooling-history-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The 60 sensors of the size tests.
fn sensors() -> Vec<String> {
    (0..60)
        .map(|n| format!("chip{}_temp{}", n / 6, n % 6))
        .collect()
}

/// Pseudo-random numbers from 0 to 1.
fn noise() -> impl FnMut() -> f64 {
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Write 48 h of 60 sensors at 1 Hz to a new database: 10 368 000 Samples. Returns the time of the
/// last tick.
fn write_48h_of_60_sensors(path: &Path) -> i64 {
    let mut writer = HistoryWriter::new(HistoryDb::open(path).unwrap());
    let sensors = sensors();
    let mut noise = noise();
    let seconds = 48 * 3600;
    for t in T0..T0 + seconds {
        for sensor in &sensors {
            writer.record(t, sensor, "degC", Some(20.0 + 40.0 * noise()));
        }
        writer.tick(t).unwrap();
    }
    writer.tick(T0 + seconds).unwrap();
    assert_eq!(writer.db().count("samples").unwrap(), seconds * 60);
    T0 + seconds
}

/// 48 h of 60 sensors at 1 Hz. It writes about 10 million rows, so it runs on request:
/// `cargo test --release -p nicecooling --test history -- --ignored --nocapture`.
#[test]
#[ignore = "writes a 250 MB database"]
fn history_size_48h_60_sensors() {
    let dir = scratch_dir("size");
    let path = dir.join("history.db");
    write_48h_of_60_sensors(&path);
    let total = disk_size(&path);
    println!(
        "history size after 48 h of 60 sensors: {} MB",
        total / 1_000_000
    );
    assert!(total <= 300_000_000, "database is {total} bytes");
    std::fs::remove_dir_all(dir).unwrap();
}

/// The time of a change of the Sample period from 48 to 24 hours. It runs on request, as
/// `history_size_48h_60_sensors`.
#[test]
#[ignore = "writes a 250 MB database"]
fn compaction_time_after_48h_to_24h_60_sensors() {
    let dir = scratch_dir("compaction");
    let path = dir.join("history.db");
    let now = write_48h_of_60_sensors(&path);
    let before = disk_size(&path);
    let started = std::time::Instant::now();
    let reader = HistoryDb::open_reader(&path).unwrap().unwrap();
    let old = count_older_than(&reader, Table::Samples, now - DAY).unwrap();
    let count_time = started.elapsed();
    drop(reader);
    let mut writer = HistoryWriter::new(HistoryDb::open(&path).unwrap());
    writer.db().set_sample_period(SamplePeriod::Day).unwrap();
    let started = std::time::Instant::now();
    let (samples, _) = writer.prune_now(now).unwrap();
    let prune_time = started.elapsed();
    assert_eq!(samples as u64, old);
    let started = std::time::Instant::now();
    writer.db().compact().unwrap();
    let compact_time = started.elapsed();
    let after = disk_size(&path);
    println!(
        "count of {old} Samples: {:.2} s, prune: {:.2} s, compaction: {:.2} s, {} MB -> {} MB",
        count_time.as_secs_f64(),
        prune_time.as_secs_f64(),
        compact_time.as_secs_f64(),
        before / 1_000_000,
        after / 1_000_000
    );
    assert!(after < before * 3 / 4, "{before} B -> {after} B");
    drop(writer);
    std::fs::remove_dir_all(dir).unwrap();
}

fn meta(db: &HistoryDb, key: &str) -> Option<String> {
    use rusqlite::OptionalExtension as _;
    db.connection()
        .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()
        .unwrap()
}

fn set_meta(db: &HistoryDb, key: &str, value: &str) {
    db.connection()
        .execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            [key, value],
        )
        .unwrap();
}

fn remove_meta(db: &HistoryDb, key: &str) {
    db.connection()
        .execute("DELETE FROM meta WHERE key = ?1", [key])
        .unwrap();
}

#[test]
fn new_database_has_the_periods_48h_and_1y() {
    let dir = scratch_dir("new-periods");
    for db in [
        HistoryDb::open(&dir.join("history.db")).unwrap(),
        HistoryDb::open_in_memory().unwrap(),
    ] {
        assert_eq!(meta(&db, "sample_period").as_deref(), Some("48h"));
        assert_eq!(meta(&db, "minute_period").as_deref(), Some("1y"));
        assert_eq!(db.sample_period().unwrap(), Some(SamplePeriod::TwoDays));
        assert_eq!(db.minute_period().unwrap(), Some(MinutePeriod::Year));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn periods_roundtrip_in_the_meta_table() {
    let dir = scratch_dir("periods");
    let path = dir.join("history.db");
    for period in SamplePeriod::ALL {
        HistoryDb::open(&path)
            .unwrap()
            .set_sample_period(period)
            .unwrap();
        let db = HistoryDb::open(&path).unwrap();
        assert_eq!(meta(&db, "sample_period").as_deref(), Some(period.text()));
        assert_eq!(db.sample_period().unwrap(), Some(period));
    }
    for period in MinutePeriod::ALL {
        HistoryDb::open(&path)
            .unwrap()
            .set_minute_period(period)
            .unwrap();
        let db = HistoryDb::open(&path).unwrap();
        assert_eq!(meta(&db, "minute_period").as_deref(), Some(period.text()));
        assert_eq!(db.minute_period().unwrap(), Some(period));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn absent_period_key_gets_its_default_and_the_other_key_stays() {
    let db = HistoryDb::open_in_memory().unwrap();
    db.set_sample_period(SamplePeriod::Month).unwrap();
    remove_meta(&db, "minute_period");
    // The read gives the default before the key is there.
    assert_eq!(db.minute_period().unwrap(), Some(MinutePeriod::Year));
    assert_eq!(meta(&db, "minute_period"), None);
    db.write_default_periods().unwrap();
    assert_eq!(meta(&db, "sample_period").as_deref(), Some("30d"));
    assert_eq!(meta(&db, "minute_period").as_deref(), Some("1y"));
}

#[test]
fn default_periods_do_not_replace_a_stored_period() {
    let db = HistoryDb::open_in_memory().unwrap();
    db.set_sample_period(SamplePeriod::Day).unwrap();
    set_meta(&db, "minute_period", "3d");
    db.write_default_periods().unwrap();
    assert_eq!(meta(&db, "sample_period").as_deref(), Some("24h"));
    assert_eq!(
        meta(&db, "minute_period").as_deref(),
        Some("3d"),
        "a value that is not a choice stays until the user picks one"
    );
}

#[test]
fn period_value_3d_reads_as_not_valid() {
    let db = HistoryDb::open_in_memory().unwrap();
    set_meta(&db, "sample_period", "3d");
    assert_eq!(db.sample_period().unwrap(), None);
    assert_eq!(db.minute_period().unwrap(), Some(MinutePeriod::Year));
    set_meta(&db, "minute_period", "48h");
    assert_eq!(db.minute_period().unwrap(), None);
    db.set_sample_period(SamplePeriod::TwoDays).unwrap();
    assert_eq!(db.sample_period().unwrap(), Some(SamplePeriod::TwoDays));
}

/// A version 1 file with 1 000 Samples and 20 Minute rows of one sensor.
fn version_1_file(path: &Path) {
    let conn = Connection::open(path).unwrap();
    conn.pragma_update(None, "journal_mode", "WAL").unwrap();
    conn.execute_batch(old_schema::SCHEMA).unwrap();
    conn.execute(old_schema::WRITE_VERSION, []).unwrap();
    conn.execute_batch(&format!(
        "INSERT INTO series (sensor, unit) VALUES ('s', 'degC');
         WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 999)
         INSERT INTO samples SELECT 1, {T0} + i, i * 0.5 FROM n;
         WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 19)
         INSERT INTO minutes SELECT 1, {T0} + i * 60, i, i - 1, i + 1, 60 FROM n;"
    ))
    .unwrap();
}

fn tables(conn: &Connection) -> Vec<String> {
    conn.prepare("SELECT name FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn version_1_database_migrates_and_keeps_1_000_samples() {
    let dir = scratch_dir("migrate");
    let path = dir.join("history.db");
    version_1_file(&path);
    let old = HistoryDb::open_reader(&path).unwrap().unwrap();
    let samples = old.samples("s", 0, i64::MAX).unwrap();
    let minutes = old.minutes("s", 0, i64::MAX).unwrap();
    assert_eq!((samples.len(), minutes.len()), (1000, 20));
    drop(old);
    let db = HistoryDb::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), "2");
    assert_eq!(db.samples("s", 0, i64::MAX).unwrap(), samples);
    assert_eq!(db.minutes("s", 0, i64::MAX).unwrap(), minutes);
    assert_eq!(db.count("samples").unwrap(), 1000);
    assert_eq!(
        tables(db.connection()),
        ["meta", "minutes", "notes", "notes_t", "samples", "series"]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn version_1_database_gets_the_periods_48h_and_1y() {
    let dir = scratch_dir("migrate-periods");
    let path = dir.join("history.db");
    version_1_file(&path);
    let db = HistoryDb::open(&path).unwrap();
    assert_eq!(meta(&db, "sample_period").as_deref(), Some("48h"));
    assert_eq!(meta(&db, "minute_period").as_deref(), Some("1y"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn version_2_database_with_no_period_key_gets_the_default() {
    let dir = scratch_dir("no-period-key");
    let path = dir.join("history.db");
    let db = HistoryDb::open(&path).unwrap();
    db.set_sample_period(SamplePeriod::Month).unwrap();
    remove_meta(&db, "minute_period");
    drop(db);
    let db = HistoryDb::open(&path).unwrap();
    assert_eq!(meta(&db, "sample_period").as_deref(), Some("30d"));
    assert_eq!(meta(&db, "minute_period").as_deref(), Some("1y"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn two_openers_migrate_once() {
    let dir = scratch_dir("two-openers");
    let path = dir.join("history.db");
    version_1_file(&path);
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                start.wait();
                let db = HistoryDb::open(&path).expect("both openers get the store");
                assert_eq!(db.schema_version().unwrap(), "2");
                assert_eq!(db.count("samples").unwrap(), 1000);
            });
        }
    });
    let db = HistoryDb::open(&path).unwrap();
    let keys: i64 = db
        .connection()
        .query_row("SELECT count(*) FROM meta", [], |row| row.get(0))
        .unwrap();
    assert_eq!(keys, 3, "the version and the two periods, once each");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A file that a later version of the app wrote.
fn version_3_file(path: &Path) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO meta VALUES ('schema_version', '3');
         CREATE TABLE samples (other TEXT);",
    )
    .unwrap();
}

#[test]
fn version_3_database_is_not_changed() {
    let dir = scratch_dir("version-3");
    let path = dir.join("history.db");
    version_3_file(&path);
    let before = std::fs::read(&path).unwrap();
    let error = HistoryDb::open(&path).err().expect("no store");
    assert!(matches!(error, OpenError::Newer { found: 3 }), "{error}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn wal_size_limit_is_64_mib() {
    let dir = scratch_dir("wal-limit-pragma");
    let db = HistoryDb::open(&dir.join("history.db")).unwrap();
    let limit: i64 = db
        .connection()
        .query_row("PRAGMA journal_size_limit", [], |row| row.get(0))
        .unwrap();
    assert_eq!(limit, 67_108_864);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn in_memory_database_has_version_2_and_the_notes_table() {
    let db = HistoryDb::open_in_memory().unwrap();
    assert_eq!(db.schema_version().unwrap(), "2");
    let names = tables(db.connection());
    assert!(
        names.contains(&"notes".into()) && names.contains(&"notes_t".into()),
        "{names:?}"
    );
}

#[test]
fn reader_open_cannot_write() {
    let dir = scratch_dir("reader-write");
    let path = dir.join("history.db");
    HistoryDb::open(&path).unwrap();
    let mut reader = HistoryDb::open_reader(&path).unwrap().unwrap();
    assert!(reader.set_sample_period(SamplePeriod::Day).is_err());
    let row = SampleRow {
        sensor: "s".into(),
        unit: "degC".into(),
        t: T0,
        value: Some(1.0),
    };
    assert!(reader.write_batch(&[row], &[]).is_err());
    assert_eq!(reader.sample_period().unwrap(), Some(SamplePeriod::TwoDays));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reader_open_reads_while_the_writer_writes() {
    let dir = scratch_dir("reader-while-writing");
    let path = dir.join("history.db");
    let mut db = HistoryDb::open(&path).unwrap();
    let row = |t| SampleRow {
        sensor: "s".into(),
        unit: "degC".into(),
        t,
        value: Some(1.0),
    };
    db.write_batch(&[row(T0)], &[]).unwrap();
    db.connection()
        .execute_batch(&format!(
            "BEGIN IMMEDIATE; INSERT INTO samples VALUES (1, {}, 2.0);",
            T0 + 1
        ))
        .unwrap();
    let reader = HistoryDb::open_reader(&path).unwrap().unwrap();
    assert_eq!(reader.samples("s", 0, i64::MAX).unwrap().len(), 1);
    db.connection().execute_batch("COMMIT").unwrap();
    assert_eq!(reader.samples("s", 0, i64::MAX).unwrap().len(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reader_open_of_a_missing_file_gives_none_and_creates_no_file() {
    let dir = scratch_dir("reader-missing");
    let path = dir.join("sub/history.db");
    assert!(HistoryDb::open_reader(&path).unwrap().is_none());
    assert!(!dir.join("sub").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reader_open_of_a_file_with_no_meta_table_gives_none() {
    let dir = scratch_dir("reader-no-meta");
    let path = dir.join("history.db");
    std::fs::write(&path, "").unwrap();
    assert!(HistoryDb::open_reader(&path).unwrap().is_none());
    Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE other (x)")
        .unwrap();
    assert!(HistoryDb::open_reader(&path).unwrap().is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reader_open_does_not_migrate_a_version_1_file() {
    let dir = scratch_dir("reader-version-1");
    let path = dir.join("history.db");
    version_1_file(&path);
    let reader = HistoryDb::open_reader(&path).unwrap().unwrap();
    assert_eq!(reader.schema_version().unwrap(), "1");
    assert_eq!(reader.samples("s", 0, i64::MAX).unwrap().len(), 1000);
    assert_eq!(
        tables(reader.connection()),
        ["meta", "minutes", "samples", "series"]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reader_open_of_a_version_1_file_reads_the_default_periods() {
    let dir = scratch_dir("reader-version-1-periods");
    let path = dir.join("history.db");
    version_1_file(&path);
    let reader = HistoryDb::open_reader(&path).unwrap().unwrap();
    assert_eq!(meta(&reader, "sample_period"), None);
    assert_eq!(reader.sample_period().unwrap(), Some(SamplePeriod::TwoDays));
    assert_eq!(reader.minute_period().unwrap(), Some(MinutePeriod::Year));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reader_open_of_a_version_3_file_gives_newer() {
    let dir = scratch_dir("reader-version-3");
    let path = dir.join("history.db");
    version_3_file(&path);
    assert!(matches!(
        HistoryDb::open_reader(&path),
        Err(OpenError::Newer { found: 3 })
    ));
    std::fs::remove_dir_all(dir).unwrap();
}

fn excluding(sensors: &[&str]) -> HistoryPrefs {
    HistoryPrefs {
        excluded: sensors.iter().map(|id| (*id).to_owned()).collect(),
    }
}

fn sample_count(db: &HistoryDb, sensor: &str) -> usize {
    db.samples(sensor, 0, i64::MAX).unwrap().len()
}

#[test]
fn sensors_and_channels_are_recorded_with_an_empty_list() {
    let mut writer = writer();
    writer.set_prefs(&HistoryPrefs::default());
    simulate(&mut writer, T0, 11, &["temp", "pump"], |_, _| Some(1.0));
    assert_eq!(sample_count(writer.db(), "temp"), 11);
    assert_eq!(sample_count(writer.db(), "pump"), 11);
}

#[test]
fn excluded_sensor_gets_no_sample() {
    let mut writer = writer();
    writer.set_prefs(&excluding(&["temp"]));
    simulate(&mut writer, T0, 121, &["temp", "pump"], |_, _| Some(1.0));
    let db = writer.db();
    assert_eq!(sample_count(db, "temp"), 0);
    assert!(db.minutes("temp", 0, i64::MAX).unwrap().is_empty());
    assert_eq!(sample_count(db, "pump"), 121);
    assert_eq!(db.minutes("pump", 0, i64::MAX).unwrap().len(), 2);
}

#[test]
fn excluded_sensor_keeps_its_old_rows() {
    let mut writer = writer();
    simulate(&mut writer, T0, 121, &["temp"], |_, _| Some(1.0));
    writer.set_prefs(&excluding(&["temp"]));
    simulate(&mut writer, T0 + 121, 120, &["temp"], |_, _| Some(1.0));
    let db = writer.db();
    assert_eq!(sample_count(db, "temp"), 121);
    assert_eq!(
        db.minutes("temp", T0, T0 + 60).unwrap().len(),
        2,
        "the complete minutes stay"
    );
}

#[test]
fn minute_of_the_change_has_31_samples_or_fewer() {
    let mut writer = writer();
    simulate(&mut writer, T0, 31, &["temp"], |_, _| Some(1.0));
    writer.set_prefs(&excluding(&["temp"]));
    simulate(&mut writer, T0 + 31, 90, &["temp"], |_, _| Some(1.0));
    let minutes = writer.db().minutes("temp", 0, i64::MAX).unwrap();
    assert_eq!(minutes.len(), 1);
    assert_eq!((minutes[0].t, minutes[0].n), (T0, 31));
}

#[test]
fn sensor_back_on_records_from_the_next_second() {
    let mut writer = writer();
    writer.set_prefs(&excluding(&["temp"]));
    simulate(&mut writer, T0, 30, &["temp"], |_, _| Some(1.0));
    writer.set_prefs(&excluding(&[]));
    simulate(&mut writer, T0 + 30, 11, &["temp"], |_, _| Some(1.0));
    let samples = writer.db().samples("temp", 0, i64::MAX).unwrap();
    assert_eq!(samples.first().unwrap().0, T0 + 30);
    assert_eq!(samples.last().unwrap().0, T0 + 40);
}

#[test]
fn new_sensor_is_recorded() {
    let mut writer = writer();
    writer.set_prefs(&excluding(&["temp"]));
    simulate(&mut writer, T0, 20, &["temp"], |_, _| Some(1.0));
    simulate(&mut writer, T0 + 20, 21, &["temp", "new"], |_, _| Some(1.0));
    assert_eq!(sample_count(writer.db(), "temp"), 0);
    assert_eq!(sample_count(writer.db(), "new"), 21);
}

const DAY: i64 = 86_400;

/// A writer whose store holds one Sample and one Minute row of each age in seconds.
fn writer_with_ages(now: i64, samples: &[i64], minutes: &[i64]) -> HistoryWriter {
    let mut db = HistoryDb::open_in_memory().unwrap();
    let samples: Vec<_> = samples
        .iter()
        .map(|age| SampleRow {
            sensor: "s".into(),
            unit: "degC".into(),
            t: now - age,
            value: Some(1.0),
        })
        .collect();
    let minutes: Vec<_> = minutes
        .iter()
        .map(|age| MinuteRow {
            sensor: "s".into(),
            unit: "degC".into(),
            t: now - age,
            mean: Some(1.0),
            min: Some(1.0),
            max: Some(1.0),
            n: 60,
        })
        .collect();
    db.write_batch(&samples, &minutes).unwrap();
    HistoryWriter::new(db)
}

/// The ages of the rows that are left in each table.
fn ages(writer: &HistoryWriter, now: i64) -> (Vec<i64>, Vec<i64>) {
    let db = writer.db();
    (
        db.samples("s", 0, i64::MAX)
            .unwrap()
            .iter()
            .map(|row| now - row.0)
            .collect(),
        db.minutes("s", 0, i64::MAX)
            .unwrap()
            .iter()
            .map(|row| now - row.t)
            .collect(),
    )
}

#[test]
fn prune_with_24h_removes_a_25h_sample_and_keeps_its_minute_row() {
    let mut writer = writer_with_ages(T0, &[25 * 3600, 23 * 3600], &[25 * 3600]);
    writer.db().set_sample_period(SamplePeriod::Day).unwrap();
    assert_eq!(writer.prune_now(T0).unwrap(), (1, 0));
    assert_eq!(ages(&writer, T0), (vec![23 * 3600], vec![25 * 3600]));
}

#[test]
fn prune_with_7d_keeps_a_6d_sample() {
    let mut writer = writer_with_ages(T0, &[8 * DAY, 6 * DAY], &[]);
    writer.db().set_sample_period(SamplePeriod::Week).unwrap();
    writer.prune_now(T0).unwrap();
    assert_eq!(ages(&writer, T0).0, [6 * DAY]);
}

#[test]
fn prune_with_90d_removes_a_91d_minute_row() {
    let mut writer = writer_with_ages(T0, &[], &[91 * DAY, 89 * DAY]);
    writer
        .db()
        .set_minute_period(MinutePeriod::ThreeMonths)
        .unwrap();
    writer.prune_now(T0).unwrap();
    assert_eq!(ages(&writer, T0).1, [89 * DAY]);
}

#[test]
fn prune_with_2y_removes_a_731d_minute_row() {
    let mut writer = writer_with_ages(T0, &[], &[731 * DAY, 729 * DAY]);
    writer
        .db()
        .set_minute_period(MinutePeriod::TwoYears)
        .unwrap();
    writer.prune_now(T0).unwrap();
    assert_eq!(ages(&writer, T0).1, [729 * DAY]);
}

/// The seconds of the first hours of an app in which the schedule prunes. `clock` gives the clock
/// at each second.
fn prunes(clock: impl Fn(i64) -> Clock) -> Vec<i64> {
    let mut schedule = PruneSchedule::default();
    (0..9000)
        .filter(|second| {
            let clock = clock(*second);
            let due = schedule.due(clock);
            if due {
                schedule.done(clock);
            }
            due
        })
        .collect()
}

#[test]
fn prune_runs_10_minutes_after_the_start_and_then_hourly() {
    assert_eq!(prunes(|second| (T0 + second).into()), [600, 4200, 7800]);
}

#[test]
fn prune_waits_10_minutes_after_a_jump_of_the_clock() {
    // The clock of `second`, with the wall clock `ahead` seconds ahead.
    let clock = |second: i64, ahead: i64| Clock {
        unix_s: T0 + second + ahead,
        monotonic_s: second,
    };
    // The clock is 2 years ahead at the start, and the time server sets it after 5 minutes.
    let start = prunes(|second| clock(second, if second < 300 { 730 * DAY } else { 0 }));
    assert_eq!(start, [900, 4500, 8100]);
    // A jump just before the prune of the hour, ahead or back.
    for jump in [730 * DAY, -2 * DAY] {
        let later = prunes(|second| clock(second, if second < 4190 { 0 } else { jump }));
        assert_eq!(later, [600, 4790, 8390], "{jump}");
    }
    // A small correction is no jump.
    let small = prunes(|second| clock(second, if second < 300 { 0 } else { 3600 }));
    assert_eq!(small, [600, 4200, 7800]);
    // Many small ones are a jump each time that their sum passes 1 hour: here at the seconds 1801,
    // 3602, 5403, 7204. The prune of the hour then waits 10 minutes from the last of them.
    let drift = prunes(|second| clock(second, second * 2));
    assert_eq!(drift, [600, 4202, 7804]);
}

/// Record one Sample per second from `from` for `seconds` seconds.
fn record_from(writer: &mut HistoryWriter, from: i64, seconds: i64, value: f64) {
    for t in from..from + seconds {
        writer.record(t, "s", "degC", Some(value));
        writer.tick(t).unwrap();
    }
}

#[test]
fn clock_that_goes_back_keeps_the_writes_and_the_minute_rows() {
    let mut writer = writer();
    // The clock is a year ahead, and then the time server sets it.
    record_from(&mut writer, T0 + 365 * DAY, 150, 1.0);
    // A wait with no event can come first.
    writer.tick(T0 - 1).unwrap();
    record_from(&mut writer, T0, 150, 2.0);
    let db = writer.db();
    let of_today = db.samples("s", T0, T0 + DAY).unwrap();
    assert!(of_today.len() >= 140, "{} Samples", of_today.len());
    let minutes: Vec<_> = db.minutes("s", 0, i64::MAX).unwrap();
    let rows: Vec<_> = minutes.iter().map(|row| (row.t - T0, row.n)).collect();
    let ahead = 365 * DAY;
    assert_eq!(
        rows,
        [
            (0, 60),
            (60, 60),
            (ahead, 60),
            (ahead + 60, 60),
            // The minute that was open at the change of the clock.
            (ahead + 120, 30)
        ]
    );
}

#[test]
fn clock_that_goes_back_10_s_writes_no_minute_twice() {
    let mut writer = writer();
    record_from(&mut writer, T0, 125, 1.0);
    record_from(&mut writer, T0 + 115, 80, 1.0);
    let minutes = writer.db().minutes("s", 0, i64::MAX).unwrap();
    let rows: Vec<_> = minutes.iter().map(|row| (row.t - T0, row.n)).collect();
    assert_eq!(rows[..2], [(0, 60), (60, 60)]);
}

#[test]
fn prune_reads_the_period_keys_before_each_run() {
    let mut writer = writer_with_ages(T0, &[36 * 3600], &[60 * DAY]);
    writer.prune_now(T0).unwrap();
    assert_eq!(ages(&writer, T0), (vec![36 * 3600], vec![60 * DAY]));
    // A second app process of the same user changes the keys.
    set_meta(writer.db(), "sample_period", "24h");
    set_meta(writer.db(), "minute_period", "30d");
    writer.prune_now(T0 + 3600).unwrap();
    assert_eq!(ages(&writer, T0), (vec![], vec![]));
}

#[test]
fn sample_period_3d_prunes_no_sample_and_keeps_the_prune_of_the_minute_rows() {
    let mut writer = writer_with_ages(T0, &[20 * DAY], &[91 * DAY, DAY]);
    set_meta(writer.db(), "sample_period", "3d");
    writer
        .db()
        .set_minute_period(MinutePeriod::ThreeMonths)
        .unwrap();
    writer.prune_now(T0).unwrap();
    assert_eq!(ages(&writer, T0), (vec![20 * DAY], vec![DAY]));
}

#[test]
fn minute_period_that_is_not_a_choice_prunes_no_minute_row() {
    let mut writer = writer_with_ages(T0, &[3 * DAY, DAY], &[4000 * DAY]);
    set_meta(writer.db(), "minute_period", "10y");
    writer.prune_now(T0).unwrap();
    assert_eq!(ages(&writer, T0), (vec![DAY], vec![4000 * DAY]));
}

/// The steps of the query plan of a statement.
fn query_plan(db: &HistoryDb, sql: &str) -> Vec<String> {
    let mut statement = db
        .connection()
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap();
    let arguments = vec![0_i64; statement.parameter_count()];
    statement
        .query_map(rusqlite::params_from_iter(arguments), |row| row.get(3))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn prune_statements_search_the_primary_key() {
    let db = HistoryDb::open_in_memory().unwrap();
    for sql in [prune::PRUNE_SAMPLES, prune::PRUNE_MINUTES] {
        let plan = query_plan(&db, sql);
        assert!(
            plan.iter().all(|step| !step.starts_with("SCAN")),
            "{plan:?}"
        );
        assert!(
            plan[0].contains("USING PRIMARY KEY (series=? AND t<?)"),
            "{plan:?}"
        );
    }
}

/// 30 days of Minute rows of 60 sensors. It runs on request, as `history_size_48h_60_sensors`.
#[test]
#[ignore = "writes a 120 MB database"]
fn history_size_30d_minute_rows_60_sensors() {
    let dir = scratch_dir("minute-size");
    let path = dir.join("history.db");
    let mut db = HistoryDb::open(&path).unwrap();
    let mut noise = noise();
    let minutes = 30 * 24 * 60;
    for hour in 0..minutes / 60 {
        let mut rows = Vec::new();
        for minute in hour * 60..(hour + 1) * 60 {
            for sensor in sensors() {
                let mean = 20.0 + 40.0 * noise();
                rows.push(MinuteRow {
                    sensor,
                    unit: "degC".into(),
                    t: T0 + minute * 60,
                    mean: Some(mean),
                    min: Some(mean - noise()),
                    max: Some(mean + noise()),
                    n: 60,
                });
            }
        }
        db.write_batch(&[], &rows).unwrap();
    }
    let rows = db.count("minutes").unwrap();
    assert_eq!(rows, 2_592_000);
    db.connection()
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .unwrap();
    let bytes = disk_size(&path);
    println!(
        "{bytes} B for {rows} Minute rows: {:.1} B per row",
        bytes as f64 / rows as f64
    );
    drop(db);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_migration_keeps_the_version_1_file() {
    let dir = scratch_dir("migrate-fails");
    let path = dir.join("history.db");
    version_1_file(&path);
    // A table with the name of the new one makes the index fail, after the first statements.
    Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE notes (other TEXT)")
        .unwrap();
    let error = HistoryDb::open(&path).err().expect("the migration fails");
    assert!(matches!(error, OpenError::Sqlite(_)), "{error}");
    let reader = HistoryDb::open_reader(&path).unwrap().unwrap();
    assert_eq!(reader.schema_version().unwrap(), "1");
    assert_eq!(meta(&reader, "sample_period"), None);
    assert_eq!(reader.count("samples").unwrap(), 1000);
    assert_eq!(reader.count("minutes").unwrap(), 20);
    drop(reader);
    // The next open works when the cause is gone.
    Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE notes")
        .unwrap();
    let db = HistoryDb::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), "2");
    assert_eq!(db.count("samples").unwrap(), 1000);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn interrupted_migration_runs_again_at_the_next_open() {
    let dir = scratch_dir("migrate-stops");
    let path = dir.join("history.db");
    version_1_file(&path);
    let conn = Connection::open(&path).unwrap();
    // A small cache writes pages of the open transaction to the WAL file.
    conn.execute_batch(&format!(
        "PRAGMA cache_size = 5; BEGIN IMMEDIATE;
         CREATE TABLE notes (id INTEGER PRIMARY KEY, t INTEGER NOT NULL, text TEXT NOT NULL);
         UPDATE meta SET value = '2' WHERE key = 'schema_version';
         INSERT INTO notes (t, text) SELECT t, hex(randomblob(200)) FROM samples;
         DELETE FROM samples WHERE t < {};",
        T0 + 500
    ))
    .unwrap();
    // The files of an app that stops now: a copy, because this process holds the locks.
    let stopped = dir.join("stopped");
    std::fs::create_dir(&stopped).unwrap();
    for name in ["history.db", "history.db-wal"] {
        std::fs::copy(dir.join(name), stopped.join(name)).unwrap();
    }
    let wal = std::fs::metadata(stopped.join("history.db-wal")).unwrap();
    assert!(wal.len() > 100_000, "{} B of the transaction", wal.len());
    drop(conn);
    let db = HistoryDb::open(&stopped.join("history.db")).unwrap();
    assert_eq!(db.schema_version().unwrap(), "2");
    assert_eq!(db.count("samples").unwrap(), 1000);
    let notes: i64 = db
        .connection()
        .query_row("SELECT count(*) FROM notes", [], |row| row.get(0))
        .unwrap();
    assert_eq!(notes, 0);
    std::fs::remove_dir_all(dir).unwrap();
}
