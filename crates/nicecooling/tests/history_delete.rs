//! The deletes of the history: the counts of a confirmation, the period requests, the range, the
//! whole history and the compaction.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use nicecooling::history::delete::{self, Table, count_older_than};
use nicecooling::history::prefs::{HistoryPrefs, MinutePeriod, SamplePeriod};
use nicecooling::history::request::{Done, HistoryHandle, HistoryReply, HistoryRequest};
use nicecooling::history::service::{HistoryService, StepInput};
use nicecooling::history::{HistoryDb, MinuteRow, SampleRow};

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

fn reader(path: &Path) -> HistoryDb {
    HistoryDb::open_reader(path).unwrap().expect("a store")
}

struct Rig {
    service: HistoryService,
    handle: HistoryHandle,
}

impl Rig {
    fn new(path: &Path) -> Self {
        let (handle, requests) = HistoryHandle::channel();
        let prefs = Arc::new(Mutex::new(HistoryPrefs::default()));
        Self {
            service: HistoryService::new(HistoryDb::open(path), prefs, requests),
            handle,
        }
    }

    /// Send a request and run the step that answers it. `now` is the clock.
    fn request(&mut self, request: HistoryRequest, now: i64) -> HistoryReply {
        let answer = self.handle.send(request, self.handle.begin());
        self.service.step(StepInput::NoEvent, now);
        answer.try_recv().expect("a reply")
    }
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
    let reply = rig.request(HistoryRequest::SetSamplePeriod(SamplePeriod::Day), T0);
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
            &[sample("a", T0 - 47 * 3600)],
            &[minute("a", T0 - 364 * DAY)],
        )
        .unwrap();
    let mut rig = Rig::new(&path);
    for request in [
        HistoryRequest::SetSamplePeriod(SamplePeriod::Week),
        HistoryRequest::SetMinutePeriod(MinutePeriod::TwoYears),
    ] {
        assert_eq!(rig.request(request, T0), Ok(Done::default()));
    }
    let db = reader(&path);
    assert_eq!(db.count("samples").unwrap(), 1);
    assert_eq!(db.count("minutes").unwrap(), 1);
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
        HistoryRequest::SetSamplePeriod(SamplePeriod::default()),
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
