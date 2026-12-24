//! The deletes of the history: the counts of a confirmation, the period requests, the range, the
//! whole history and the compaction.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use nicecooling::history::db;
use nicecooling::history::delete::{
    self, HistoryCount, HistoryRange, MIN_FREE_BYTES, RangeCount, Table, count_all,
    count_older_than, count_range, should_compact,
};
use nicecooling::history::prefs::{HistoryPrefs, MinutePeriod, SamplePeriod};
use nicecooling::history::request::{Done, HistoryHandle, HistoryReply, HistoryRequest};
use nicecooling::history::service::{HistoryService, StepInput};
use nicecooling::history::{HistoryDb, MinuteRow, SampleRow};
use nicecooling::model::{DaemonEvent, SensorSample};

#[path = "fixtures/old_history_schema.rs"]
mod old_schema;

/// A Unix time on a minute boundary.
const T0: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

/// A new empty directory for one test.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "nicecooling-history-delete-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("test directory");
        Self(path)
    }

    fn database(&self) -> PathBuf {
        self.0.join("history.db")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sample(sensor: &str, t: i64) -> SampleRow {
    SampleRow {
        sensor: sensor.into(),
        unit: "degC".into(),
        t,
        value: Some(1.0),
    }
}

fn minute(sensor: &str, t: i64) -> MinuteRow {
    MinuteRow {
        sensor: sensor.into(),
        unit: "degC".into(),
        t,
        mean: Some(1.0),
        min: Some(1.0),
        max: Some(1.0),
        n: 60,
    }
}

fn keep_samples(period: SamplePeriod, delete_before: Option<i64>) -> HistoryRequest {
    HistoryRequest::SetSamplePeriod {
        period,
        delete_before,
    }
}

fn keep_minutes(period: MinutePeriod, delete_before: Option<i64>) -> HistoryRequest {
    HistoryRequest::SetMinutePeriod {
        period,
        delete_before,
    }
}

fn reader(path: &Path) -> HistoryDb {
    HistoryDb::open_reader(path).unwrap().expect("a store")
}

struct Rig {
    service: HistoryService,
    handle: HistoryHandle,
}

impl Rig {
    /// A service that compacts from 64 000 free bytes on.
    fn compacting(path: &Path) -> Self {
        Self::with_compaction(path, |_| Ok(u64::MAX / 4), HistoryDb::compact)
    }

    fn with_compaction(
        path: &Path,
        free_space: impl Fn(&Path) -> std::io::Result<u64> + Send + 'static,
        compact: impl Fn(&HistoryDb) -> rusqlite::Result<()> + Send + 'static,
    ) -> Self {
        let Self { service, handle } = Self::new(path);
        Self {
            service: service.with_compaction(64_000, free_space, compact),
            handle,
        }
    }

    fn new(path: &Path) -> Self {
        let (handle, requests) = HistoryHandle::channel();
        let prefs = Arc::new(Mutex::new(HistoryPrefs::default()));
        let path = path.to_owned();
        let open = move || HistoryDb::open(&path);
        Self {
            service: HistoryService::new(open, prefs, requests),
            handle,
        }
    }

    /// The sensor event of the second `t` with a value of "a" and of "b". The clock is `clock`.
    fn event(&mut self, t: i64, clock: i64) {
        let event = DaemonEvent::Sensors(SensorSample {
            time_us: t as u64 * 1_000_000,
            sensors: vec![("a".into(), 1.0, 0), ("b".into(), 1.0, 0)],
            channels: Vec::new(),
        });
        self.service.step(StepInput::Event(&event), clock);
    }

    /// Delete `from..=to` of the sensors of `scope`, or of all.
    fn delete_range(&mut self, from: i64, to: i64, scope: Option<&[&str]>, now: i64) -> Done {
        let request = HistoryRequest::DeleteRange {
            range: HistoryRange { from, to },
            scope: scope.map(ids),
        };
        self.request(request, now).unwrap()
    }

    /// Send a request and run the step that answers it. `now` is the clock.
    fn request(&mut self, request: HistoryRequest, now: i64) -> HistoryReply {
        let answer = self.handle.send(request, self.handle.begin());
        self.service.step(StepInput::NoEvent, now);
        answer.try_recv().expect("a reply")
    }
}

fn ids(sensors: &[&str]) -> Vec<String> {
    sensors.iter().map(|id| (*id).to_owned()).collect()
}

/// The times of the Samples of a sensor, from `T0`.
fn sample_times(path: &Path, sensor: &str) -> Vec<i64> {
    let rows = reader(path).samples(sensor, 0, i64::MAX).unwrap();
    rows.iter().map(|row| row.0 - T0).collect()
}

/// The start, from `T0`, and the number of Samples of each Minute row of a sensor.
fn minute_rows(path: &Path, sensor: &str) -> Vec<(i64, i64)> {
    let rows = reader(path).minutes(sensor, 0, i64::MAX).unwrap();
    rows.iter().map(|row| (row.t - T0, row.n)).collect()
}

/// A store with a Sample per second and a Minute row per minute of each sensor in
/// `T0 + from..T0 + to`.
fn fill(path: &Path, sensors: &[&str], from: i64, to: i64) {
    let mut samples = Vec::new();
    let mut minutes = Vec::new();
    for sensor in sensors {
        samples.extend((from..to).map(|t| sample(sensor, T0 + t)));
        minutes.extend((from..to).step_by(60).map(|t| minute(sensor, T0 + t)));
    }
    HistoryDb::open(path)
        .unwrap()
        .write_batch(&samples, &minutes)
        .unwrap();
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

fn assert_key_search(db: &HistoryDb, sql: &str) {
    let plan = query_plan(db, sql);
    assert!(
        plan.len() == 1 && plan[0].contains("USING PRIMARY KEY (series=? AND t"),
        "{sql}: {plan:?}"
    );
}

#[test]
fn count_older_than_counts_each_table() {
    let mut db = HistoryDb::open_in_memory().unwrap();
    db.write_batch(
        &[
            sample("a", T0 - 2),
            sample("a", T0 - 1),
            sample("a", T0),
            sample("b", T0 - 1),
        ],
        &[minute("a", T0 - 60), minute("a", T0), minute("b", T0)],
    )
    .unwrap();
    assert_eq!(count_older_than(&db, Table::Samples, T0).unwrap(), 3);
    assert_eq!(count_older_than(&db, Table::Minutes, T0).unwrap(), 1);
}

#[test]
fn count_is_0_when_no_row_is_older() {
    let mut db = HistoryDb::open_in_memory().unwrap();
    assert_eq!(count_older_than(&db, Table::Samples, T0).unwrap(), 0);
    db.write_batch(&[sample("a", T0)], &[minute("a", T0)])
        .unwrap();
    assert_eq!(count_older_than(&db, Table::Samples, T0).unwrap(), 0);
    assert_eq!(count_older_than(&db, Table::Minutes, T0).unwrap(), 0);
}

#[test]
fn count_statements_search_the_primary_key() {
    let db = HistoryDb::open_in_memory().unwrap();
    assert_key_search(&db, delete::COUNT_OLD_SAMPLES);
    assert_key_search(&db, delete::COUNT_OLD_MINUTES);
}

#[test]
fn period_request_prunes_with_the_new_period() {
    let dir = Dir::new();
    let path = dir.database();
    HistoryDb::open(&path)
        .unwrap()
        .write_batch(
            &[
                sample("a", T0 - 36 * 3600),
                sample("b", T0 - 30 * 3600),
                sample("a", T0 - 3600),
            ],
            &[minute("a", T0 - 36 * 3600)],
        )
        .unwrap();
    let mut rig = Rig::new(&path);
    let reply = rig.request(keep_samples(SamplePeriod::Day, Some(T0 - DAY)), T0);
    assert_eq!(
        reply,
        Ok(Done {
            samples: 2,
            ..Done::default()
        })
    );
    let db = reader(&path);
    assert_eq!(db.sample_period().unwrap(), Some(SamplePeriod::Day));
    assert_eq!(db.count("samples").unwrap(), 1);
    assert_eq!(db.count("minutes").unwrap(), 1);
}

#[test]
fn period_request_with_a_longer_period_removes_nothing() {
    let dir = Dir::new();
    let path = dir.database();
    HistoryDb::open(&path)
        .unwrap()
        .write_batch(
            // The last prune was some time ago: rows are older than the old and the new period.
            &[sample("a", T0 - 47 * 3600), sample("a", T0 - 8 * DAY)],
            &[minute("a", T0 - 364 * DAY), minute("a", T0 - 800 * DAY)],
        )
        .unwrap();
    let mut rig = Rig::new(&path);
    for request in [
        keep_samples(SamplePeriod::Week, None),
        keep_minutes(MinutePeriod::TwoYears, None),
    ] {
        assert_eq!(rig.request(request, T0), Ok(Done::default()));
    }
    let db = reader(&path);
    assert_eq!(db.count("samples").unwrap(), 2);
    assert_eq!(db.count("minutes").unwrap(), 2);
}

#[test]
fn period_request_for_a_key_that_is_not_valid_starts_its_prune_again() {
    let dir = Dir::new();
    let path = dir.database();
    let mut db = HistoryDb::open(&path).unwrap();
    db.write_batch(&[sample("a", T0 - 20 * DAY)], &[]).unwrap();
    db.connection()
        .execute_batch("UPDATE meta SET value = '3d' WHERE key = 'sample_period'")
        .unwrap();
    drop(db);
    let mut rig = Rig::new(&path);
    rig.service.step(StepInput::NoEvent, T0);
    assert_eq!(reader(&path).count("samples").unwrap(), 1);
    // The user confirms the default.
    let reply = rig.request(
        keep_samples(SamplePeriod::default(), Some(T0 + 1 - 2 * DAY)),
        T0 + 1,
    );
    assert_eq!(reply.unwrap().samples, 1);
    let db = reader(&path);
    assert_eq!(db.sample_period().unwrap(), Some(SamplePeriod::TwoDays));
    assert_eq!(db.count("samples").unwrap(), 0);
}

#[test]
fn disk_size_sums_the_three_files() {
    let dir = Dir::new();
    let path = dir.database();
    std::fs::write(&path, vec![0; 1000]).unwrap();
    assert_eq!(delete::disk_size(&path), 1000);
    std::fs::write(dir.0.join("history.db-wal"), vec![0; 200]).unwrap();
    std::fs::write(dir.0.join("history.db-shm"), vec![0; 30]).unwrap();
    std::fs::write(dir.0.join("history.db.bak"), vec![0; 4]).unwrap();
    assert_eq!(delete::disk_size(&path), 1230);
}

#[test]
fn disk_size_of_a_missing_file_is_0() {
    let dir = Dir::new();
    assert_eq!(delete::disk_size(&dir.database()), 0);
}

#[test]
fn count_of_600_s_of_3_series_is_1_800_samples_and_30_minute_rows() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a", "b", "c", "d"], -120, 720);
    let range = HistoryRange {
        from: T0,
        to: T0 + 599,
    };
    let db = reader(&path);
    let shown = ids(&["a", "b", "c"]);
    assert_eq!(
        count_range(&db, range, Some(&shown)).unwrap(),
        RangeCount {
            samples: 1800,
            minutes: 30,
            series: 3
        }
    );
    assert_eq!(count_range(&db, range, None).unwrap().samples, 2400);
    let unknown = ids(&["a", "never recorded"]);
    assert_eq!(count_range(&db, range, Some(&unknown)).unwrap().series, 1);
    let mut rig = Rig::new(&path);
    let done = rig.delete_range(T0, T0 + 599, Some(&["a", "b", "c"]), T0 + 720);
    assert_eq!((done.samples, done.minutes), (1800, 30));
}

#[test]
fn delete_of_shown_series_keeps_the_other_series() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a", "b"], 0, 600);
    let mut rig = Rig::new(&path);
    rig.delete_range(T0 + 60, T0 + 119, Some(&["a"]), T0 + 600);
    let left: Vec<i64> = (0..60).chain(120..600).collect();
    assert_eq!(sample_times(&path, "a"), left);
    assert_eq!(minute_rows(&path, "a").len(), 9);
    assert_eq!(sample_times(&path, "b").len(), 600);
    assert_eq!(minute_rows(&path, "b").len(), 10);
}

#[test]
fn delete_of_all_series_in_a_range() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a", "b"], 0, 600);
    let mut rig = Rig::new(&path);
    let done = rig.delete_range(T0 + 60, T0 + 119, None, T0 + 600);
    assert_eq!((done.samples, done.minutes), (120, 2));
    for sensor in ["a", "b"] {
        assert_eq!(sample_times(&path, sensor).len(), 540);
        assert_eq!(minute_rows(&path, sensor).len(), 9);
    }
}

#[test]
fn edge_minutes_are_deleted_whole() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a"], 0, 600);
    let mut rig = Rig::new(&path);
    rig.delete_range(T0 + 90, T0 + 210, None, T0 + 600);
    let samples = sample_times(&path, "a");
    assert!(samples.contains(&89) && samples.contains(&211));
    assert!(!samples.contains(&90) && !samples.contains(&210));
    let minutes: Vec<i64> = minute_rows(&path, "a").iter().map(|row| row.0).collect();
    assert_eq!(minutes, [0, 240, 300, 360, 420, 480, 540]);
}

#[test]
fn minutes_13_59_and_14_11_stay() {
    let dir = Dir::new();
    let path = dir.database();
    // T0 is 14:00:00.
    fill(&path, &["a"], -120, 900);
    let mut rig = Rig::new(&path);
    rig.delete_range(T0 + 30, T0 + 630, None, T0 + 900);
    let minutes: Vec<i64> = minute_rows(&path, "a").iter().map(|row| row.0).collect();
    assert_eq!(minutes, [-120, -60, 660, 720, 780, 840]);
}

#[test]
fn samples_in_memory_of_the_range_are_dropped() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = Rig::new(&path);
    for t in 0..=35 {
        rig.event(T0 + t, T0 + t);
    }
    // The batch of the second 30 is in the store. The seconds 31 to 35 are in memory.
    assert_eq!(sample_times(&path, "a").last(), Some(&30));
    rig.delete_range(T0 + 20, T0 + 33, Some(&["a"]), T0 + 35);
    rig.service.step(StepInput::NoEvent, T0 + 90);
    let left: Vec<i64> = (0..20).chain(34..36).collect();
    assert_eq!(sample_times(&path, "a"), left);
    assert_eq!(minute_rows(&path, "a"), [], "its minute sum is dropped");
    assert_eq!(sample_times(&path, "b").len(), 36);
    assert_eq!(minute_rows(&path, "b"), [(0, 36)]);
}

#[test]
fn sample_of_the_range_that_arrives_after_the_delete_is_dropped() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = Rig::new(&path);
    rig.event(T0, T0);
    rig.delete_range(T0, T0 + 20, Some(&["a"]), T0 + 20);
    // These events waited in the channel.
    for t in 1..=30 {
        rig.event(T0 + t, T0 + 30);
    }
    rig.service.step(StepInput::NoEvent, T0 + 40);
    assert_eq!(sample_times(&path, "a"), (21..=30).collect::<Vec<_>>());
    assert_eq!(sample_times(&path, "b"), (0..=30).collect::<Vec<_>>());
}

#[test]
fn range_is_forgotten_after_a_sample_with_a_later_time() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = Rig::new(&path);
    rig.delete_range(T0, T0 + 20, None, T0 + 20);
    rig.event(T0 + 10, T0 + 21);
    rig.event(T0 + 21, T0 + 21);
    // The clock of the machine went back: the app records again.
    rig.event(T0 + 11, T0 + 21);
    rig.service.step(StepInput::NoEvent, T0 + 40);
    assert_eq!(sample_times(&path, "a"), [11, 21]);
}

#[test]
fn range_that_ends_now_leaves_no_late_row() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = Rig::new(&path);
    for t in 0..=95 {
        rig.event(T0 + t, T0 + t);
    }
    rig.delete_range(T0, T0 + 95, None, T0 + 95);
    assert_eq!(reader(&path).count("samples").unwrap(), 0);
    assert_eq!(reader(&path).count("minutes").unwrap(), 0);
    rig.service.step(StepInput::NoEvent, T0 + 300);
    assert_eq!(reader(&path).count("samples").unwrap(), 0);
    assert_eq!(reader(&path).count("minutes").unwrap(), 0);
}

#[test]
fn minute_of_the_range_end_holds_only_the_samples_after_the_range() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = Rig::new(&path);
    for t in 0..=90 {
        rig.event(T0 + t, T0 + t);
    }
    rig.delete_range(T0, T0 + 90, None, T0 + 90);
    for t in 91..=130 {
        rig.event(T0 + t, T0 + t);
    }
    assert_eq!(minute_rows(&path, "a"), [(60, 29)]);
    assert_eq!(sample_times(&path, "a").first(), Some(&91));
}

#[test]
fn recording_goes_on_after_a_range_delete() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = Rig::new(&path);
    for t in 0..=100 {
        rig.event(T0 + t, T0 + t);
        if t == 50 {
            rig.delete_range(T0 + 10, T0 + 20, None, T0 + t);
        }
    }
    let left: Vec<i64> = (0..10).chain(21..=100).collect();
    assert_eq!(sample_times(&path, "a"), left);
}

#[test]
fn range_delete_statements_search_the_primary_key() {
    let store = HistoryDb::open_in_memory().unwrap();
    for sql in [
        db::COUNT_SAMPLES_OF_RANGE,
        db::COUNT_MINUTES_OF_RANGE,
        db::DELETE_SAMPLES_OF_RANGE,
        db::DELETE_MINUTES_OF_RANGE,
    ] {
        assert_key_search(&store, sql);
    }
}

fn add_notes(path: &Path, count: i64) {
    let db = HistoryDb::open(path).unwrap();
    for i in 0..count {
        db.connection()
            .execute(
                "INSERT INTO notes (t, text) VALUES (?1, 'note')",
                [T0 + i * 10],
            )
            .unwrap();
    }
}

fn note_count(path: &Path) -> i64 {
    reader(path)
        .connection()
        .query_row("SELECT count(*) FROM notes", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn range_delete_keeps_the_notes() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a"], 0, 600);
    add_notes(&path, 5);
    let mut rig = Rig::new(&path);
    let done = rig.delete_range(T0, T0 + 599, None, T0 + 600);
    assert_eq!((done.samples, done.notes), (600, 0));
    assert_eq!(note_count(&path), 5);
}

#[test]
fn count_of_the_whole_history() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a", "b"], 0, 600);
    add_notes(&path, 12);
    // A series with no row, and one with Minute rows only.
    let mut db = HistoryDb::open(&path).unwrap();
    db.write_batch(&[sample("empty", T0)], &[minute("c", T0)])
        .unwrap();
    db.connection()
        .execute_batch(
            "DELETE FROM samples WHERE series = (SELECT id FROM series WHERE sensor = 'empty')",
        )
        .unwrap();
    assert_eq!(
        count_all(&reader(&path)).unwrap(),
        HistoryCount {
            samples: 1200,
            minutes: 21,
            series: 3,
            notes: 12
        }
    );
}

#[test]
fn count_of_the_notes_is_0_for_a_version_1_file() {
    let dir = Dir::new();
    let path = dir.database();
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(old_schema::SCHEMA).unwrap();
    conn.execute(old_schema::WRITE_VERSION, []).unwrap();
    conn.execute_batch(&format!(
        "INSERT INTO series (sensor, unit) VALUES ('a', 'degC');
         INSERT INTO samples VALUES (1, {T0}, 1.0);"
    ))
    .unwrap();
    drop(conn);
    assert_eq!(
        count_all(&reader(&path)).unwrap(),
        HistoryCount {
            samples: 1,
            series: 1,
            ..HistoryCount::default()
        }
    );
}

#[test]
fn delete_all_empties_samples_and_minutes() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a", "b"], 0, 600);
    let mut rig = Rig::new(&path);
    let done = rig
        .request(HistoryRequest::DeleteHistory { notes: false }, T0 + 700)
        .unwrap();
    assert_eq!((done.samples, done.minutes, done.notes), (1200, 20, 0));
    assert_eq!(count_all(&reader(&path)).unwrap(), HistoryCount::default());
}

#[test]
fn delete_all_keeps_the_notes_by_default() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a"], 0, 60);
    add_notes(&path, 12);
    let mut rig = Rig::new(&path);
    rig.request(HistoryRequest::DeleteHistory { notes: false }, T0 + 700)
        .unwrap();
    assert_eq!(note_count(&path), 12);
}

#[test]
fn delete_all_with_the_switch_removes_the_notes() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a"], 0, 60);
    add_notes(&path, 12);
    let mut rig = Rig::new(&path);
    let done = rig
        .request(HistoryRequest::DeleteHistory { notes: true }, T0 + 700)
        .unwrap();
    assert_eq!(done.notes, 12);
    assert_eq!(note_count(&path), 0);
}

#[test]
fn series_ids_stay_after_delete_all() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = Rig::new(&path);
    rig.event(T0, T0);
    let series = |path: &Path| -> Vec<(i64, String)> {
        reader(path)
            .connection()
            .prepare("SELECT id, sensor FROM series ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let before = series(&path);
    assert_eq!(before.len(), 2);
    rig.request(HistoryRequest::DeleteHistory { notes: true }, T0 + 5)
        .unwrap();
    rig.event(T0 + 20, T0 + 20);
    assert_eq!(series(&path), before);
    assert_eq!(sample_times(&path, "a"), [20]);
}

#[test]
fn sample_before_delete_all_that_arrives_later_is_dropped() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = Rig::new(&path);
    rig.event(T0, T0);
    rig.request(HistoryRequest::DeleteHistory { notes: false }, T0 + 50)
        .unwrap();
    for t in 1..=70 {
        rig.event(T0 + t, T0 + 70);
    }
    rig.service.step(StepInput::NoEvent, T0 + 90);
    assert_eq!(sample_times(&path, "a"), (50..=70).collect::<Vec<_>>());
}

#[test]
fn minute_in_progress_at_delete_all_holds_only_later_samples() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = Rig::new(&path);
    for t in 0..=30 {
        rig.event(T0 + t, T0 + t);
    }
    rig.request(HistoryRequest::DeleteHistory { notes: false }, T0 + 31)
        .unwrap();
    for t in 31..=70 {
        rig.event(T0 + t, T0 + t);
    }
    assert_eq!(minute_rows(&path, "a"), [(0, 29)]);
}

#[test]
fn next_sample_is_recorded_after_delete_all() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = Rig::new(&path);
    rig.event(T0, T0);
    rig.request(HistoryRequest::DeleteHistory { notes: false }, T0 + 1)
        .unwrap();
    rig.event(T0 + 1, T0 + 1);
    rig.service.step(StepInput::NoEvent, T0 + 20);
    assert_eq!(sample_times(&path, "a"), [1]);
}

const MB: u64 = 1_000_000;

#[test]
fn rule_10_gb_with_23_mb_free_does_not_compact() {
    assert!(!should_compact(10_000 * MB, 23 * MB, MIN_FREE_BYTES));
}

#[test]
fn rule_400_mb_with_120_mb_free_compacts() {
    assert!(should_compact(400 * MB, 120 * MB, MIN_FREE_BYTES));
}

#[test]
fn rule_200_mb_with_60_mb_free_does_not_compact() {
    assert!(!should_compact(200 * MB, 60 * MB, MIN_FREE_BYTES));
}

#[test]
fn rule_1_gb_with_100_mb_free_does_not_compact() {
    assert!(!should_compact(1000 * MB, 100 * MB, MIN_FREE_BYTES));
}

#[test]
fn rule_256_mb_with_64_mb_free_compacts() {
    // Both limits at once.
    assert!(should_compact(256 * MB, 64 * MB, MIN_FREE_BYTES));
    assert!(!should_compact(256 * MB, 64 * MB - 1, MIN_FREE_BYTES));
    assert!(!should_compact(256 * MB + 1, 64 * MB, MIN_FREE_BYTES));
}

#[test]
fn page_sizes_follow_a_delete_and_scan_no_table() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a"], 0, 20_000);
    let db = HistoryDb::open(&path).unwrap();
    let (file, free) = db.page_sizes().unwrap();
    assert!(file > 300_000, "{file}");
    assert_eq!(free, 0);
    assert_eq!(db.used_bytes().unwrap(), file);
    // The reads of the header give the numbers with every table gone from the schema.
    db.connection()
        .execute_batch("DELETE FROM samples; DROP TABLE samples; DROP TABLE minutes;")
        .unwrap();
    let (after, free) = db.page_sizes().unwrap();
    assert_eq!(after, file, "a delete keeps the size of the file");
    assert!(free * 10 > file * 9, "{free} of {file}");
    assert_eq!(db.used_bytes().unwrap(), file - free);
}

/// The bytes of the pages of the file and of its free pages.
fn pages(path: &Path) -> (u64, u64) {
    reader(path).page_sizes().unwrap()
}

#[test]
fn delete_that_leaves_few_free_pages_does_not_compact() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a"], 0, 50_000);
    let mut rig = Rig::compacting(&path);
    let before = pages(&path).0;
    // One fifth of the rows: more than 64 000 bytes, less than a quarter.
    let done = rig.delete_range(T0, T0 + 9_999, None, T0 + 50_000);
    assert_eq!(done.not_compacted, None);
    let (file, free) = pages(&path);
    assert_eq!(file, before);
    assert!(free > 64_000 && free * 4 < file, "{free} of {file}");
}

#[test]
fn period_request_that_leaves_enough_free_pages_compacts() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a"], 0, 50_000);
    let mut rig = Rig::compacting(&path);
    let before = pages(&path).0;
    let now = T0 + 25_000 + DAY;
    let done = rig
        .request(keep_samples(SamplePeriod::Day, Some(now - DAY)), now)
        .unwrap();
    assert_eq!((done.samples, done.not_compacted), (25_000, None));
    let (file, free) = pages(&path);
    assert_eq!(free, 0);
    assert!(file * 4 < before * 3, "{file} of {before}");
}

#[test]
fn scheduled_prune_that_leaves_enough_free_pages_does_not_compact() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a"], 0, 50_000);
    let mut rig = Rig::compacting(&path);
    let before = pages(&path).0;
    let now = T0 + 25_000 + 2 * DAY;
    rig.service.step(StepInput::NoEvent, now - 600);
    assert_eq!(reader(&path).count("samples").unwrap(), 50_000);
    rig.service.step(StepInput::NoEvent, now);
    let (file, free) = pages(&path);
    assert_eq!(reader(&path).count("samples").unwrap(), 25_000);
    assert_eq!(file, before);
    assert!(free > 64_000 && free * 4 >= file, "{free} of {file}");
}

#[test]
fn delete_all_leaves_files_below_1_mb() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a", "b"], 0, 50_000);
    let mut rig = Rig::compacting(&path);
    assert!(delete::disk_size(&path) > MB);
    let done = rig
        .request(HistoryRequest::DeleteHistory { notes: false }, T0 + 50_000)
        .unwrap();
    assert_eq!(done.not_compacted, None);
    let size = delete::disk_size(&path);
    assert!(size < MB, "{size} B");
}

#[test]
fn too_little_free_space_skips_the_compaction_with_the_reason() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a"], 0, 50_000);
    let mut rig = Rig::with_compaction(
        &path,
        |_| Ok(100_000),
        |_| panic!("the compaction must not run"),
    );
    let done = rig.delete_range(T0, T0 + 24_999, None, T0 + 50_000);
    assert_eq!(done.samples, 25_000);
    let reason = done.not_compacted.expect("a reason");
    assert!(reason.contains("free space"), "{reason}");
    assert_eq!(sample_times(&path, "a").len(), 25_000);
    // Twice the pages in use is the limit.
    assert!(delete::has_space_to_compact(200, 100));
    assert!(!delete::has_space_to_compact(199, 100));
}

#[test]
fn failed_compaction_keeps_the_rows_deleted_and_gives_the_error() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a"], 0, 50_000);
    let mut rig = Rig::with_compaction(
        &path,
        |_| Ok(u64::MAX / 4),
        |_| Err(rusqlite::Error::InvalidQuery),
    );
    let done = rig.delete_range(T0, T0 + 24_999, None, T0 + 50_000);
    assert_eq!(
        done.not_compacted,
        Some(rusqlite::Error::InvalidQuery.to_string())
    );
    assert_eq!(sample_times(&path, "a").len(), 25_000);
}

#[test]
fn compaction_keeps_its_copy_in_a_file() {
    let dir = Dir::new();
    let db = HistoryDb::open(&dir.database()).unwrap();
    db.compact().unwrap();
    let store: i64 = db
        .connection()
        .pragma_query_value(None, "temp_store", |row| row.get(0))
        .unwrap();
    assert_eq!(store, 1, "1 is FILE");
}

#[test]
fn sqlite_temp_dir_is_the_directory_of_the_store() {
    assert_eq!(
        db::sqlite_temp_dir(Path::new("/home/u/.local/share/nicecooling/history.db")),
        Path::new("/home/u/.local/share/nicecooling")
    );
}

#[test]
fn reader_works_after_a_compaction() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a"], 0, 50_000);
    let reader = reader(&path);
    assert_eq!(reader.samples("a", 0, i64::MAX).unwrap().len(), 50_000);
    let mut rig = Rig::compacting(&path);
    let done = rig.delete_range(T0, T0 + 24_999, None, T0 + 50_000);
    assert_eq!(done.not_compacted, None);
    assert_eq!(pages(&path).1, 0, "the file is compact");
    assert_eq!(reader.samples("a", 0, i64::MAX).unwrap().len(), 25_000);
}

#[test]
fn period_request_deletes_the_rows_that_were_counted() {
    let dir = Dir::new();
    let path = dir.database();
    let counted = T0 - DAY;
    let rows: Vec<_> = (-5..5).map(|i| sample("a", counted + i)).collect();
    HistoryDb::open(&path)
        .unwrap()
        .write_batch(&rows, &[minute("a", T0 - 400 * DAY)])
        .unwrap();
    let count = count_older_than(&reader(&path), Table::Samples, counted).unwrap();
    let mut rig = Rig::new(&path);
    // The user reads the dialog for one minute.
    let done = rig
        .request(keep_samples(SamplePeriod::Day, Some(counted)), T0 + 60)
        .unwrap();
    assert_eq!((done.samples, done.minutes), (count, 0));
    assert_eq!(sample_times(&path, "a").first(), Some(&(counted - T0)));
}

#[test]
fn longer_period_does_not_compact() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a"], 0, 50_000);
    let mut rig = Rig::with_compaction(
        &path,
        |_| Ok(u64::MAX / 4),
        |_| panic!("the user confirmed no delete"),
    );
    // Earlier prunes left enough free pages for a compaction.
    let db = HistoryDb::open(&path).unwrap();
    db.connection()
        .execute("DELETE FROM samples WHERE t < ?1", [T0 + 25_000])
        .unwrap();
    drop(db);
    let (file, free) = pages(&path);
    assert!(delete::should_compact(file, free, 64_000));
    let now = T0 + 50_000 + 8 * DAY;
    let done = rig
        .request(keep_samples(SamplePeriod::Week, None), now)
        .unwrap();
    assert_eq!(done, Done::default());
    assert_eq!(reader(&path).count("samples").unwrap(), 25_000);
}

#[test]
fn period_key_that_cannot_be_written_deletes_nothing() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a"], 0, 600);
    let mut rig = Rig::new(&path);
    HistoryDb::open(&path)
        .unwrap()
        .connection()
        .execute_batch(
            "CREATE TRIGGER no_write BEFORE INSERT ON meta WHEN NEW.key = 'sample_period'
             BEGIN SELECT RAISE(ABORT, 'no write'); END",
        )
        .unwrap();
    let error = rig
        .request(keep_samples(SamplePeriod::Day, Some(T0 + 600)), T0 + 600)
        .unwrap_err();
    assert!(error.contains("no write"), "{error}");
    assert!(!rig.handle.busy());
    let db = reader(&path);
    assert_eq!(db.count("samples").unwrap(), 600);
    assert_eq!(db.sample_period().unwrap(), Some(SamplePeriod::TwoDays));
}

#[test]
fn range_delete_that_fails_in_the_middle_keeps_the_other_series() {
    let dir = Dir::new();
    let path = dir.database();
    fill(&path, &["a", "b"], 0, 600);
    let mut rig = Rig::with_compaction(
        &path,
        |_| Ok(u64::MAX / 4),
        |_| panic!("a failed delete does not compact"),
    );
    let db = HistoryDb::open(&path).unwrap();
    db.connection()
        .execute_batch(
            "CREATE TRIGGER no_delete BEFORE DELETE ON minutes WHEN OLD.series = 2
             BEGIN SELECT RAISE(ABORT, 'no delete'); END",
        )
        .unwrap();
    let request = |from: i64, to: i64| HistoryRequest::DeleteRange {
        range: HistoryRange { from, to },
        scope: None,
    };
    let error = rig.request(request(T0, T0 + 599), T0 + 600).unwrap_err();
    assert!(error.contains("no delete"), "{error}");
    assert!(!rig.handle.busy());
    assert!(sample_times(&path, "a").is_empty());
    // The rows of a series go together: its Samples stay with its Minute rows.
    assert_eq!(sample_times(&path, "b").len(), 600);
    assert_eq!(minute_rows(&path, "b").len(), 10);
    // The user starts it again.
    db.connection()
        .execute_batch("DROP TRIGGER no_delete")
        .unwrap();
    let mut rig = Rig::new(&path);
    let done = rig.request(request(T0, T0 + 599), T0 + 601).unwrap();
    assert_eq!((done.samples, done.minutes), (600, 10));
}

#[test]
fn clock_set_back_after_a_delete_keeps_the_new_samples() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = Rig::new(&path);
    rig.event(T0, T0);
    rig.request(HistoryRequest::DeleteHistory { notes: false }, T0 + 50)
        .unwrap();
    rig.service.channel_empty();
    // The event of the second before the delete was on its way.
    rig.event(T0 + 49, T0 + 50);
    rig.service.channel_empty();
    // The clock goes back by 40 s.
    for t in 11..=40 {
        rig.event(T0 + t, T0 + t);
        rig.service.channel_empty();
    }
    rig.service.step(StepInput::NoEvent, T0 + 60);
    assert_eq!(sample_times(&path, "a"), (11..=40).collect::<Vec<_>>());
}
