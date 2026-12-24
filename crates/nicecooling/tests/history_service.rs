//! The step of the history service thread and its request channel.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use nicecooling::history::csv::Column;
use nicecooling::history::delete::HistoryRange;
use nicecooling::history::export::{self, Export, Outcome};
use nicecooling::history::prefs::{HistoryPrefs, MinutePeriod, SamplePeriod};
use nicecooling::history::prune::Clock;
use nicecooling::history::query::{Resolution, load_series, window_kind};
use nicecooling::history::request;
use nicecooling::history::request::{Done, HistoryHandle, HistoryReply, HistoryRequest};
use nicecooling::history::service::{HistoryService, StepInput};
use nicecooling::history::{HistoryDb, HistoryWriter, SampleRow};
use nicecooling::model::{DaemonEvent, FLAG_NO_VALUE, SensorSample};
use nicecooling::services::{NextEvent, next_event};
use tokio::sync::broadcast;

/// A Unix time on a minute boundary.
const T0: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

/// A new empty directory for one test.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "nicecooling-history-service-{}-{}",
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

struct Rig {
    service: HistoryService,
    handle: HistoryHandle,
    prefs: Arc<Mutex<HistoryPrefs>>,
}

fn rig(path: &Path) -> Rig {
    let (handle, requests) = HistoryHandle::channel();
    let prefs = Arc::new(Mutex::new(HistoryPrefs::default()));
    let path = path.to_owned();
    let open = move || HistoryDb::open(&path);
    Rig {
        service: HistoryService::new(open, prefs.clone(), requests),
        handle,
        prefs,
    }
}

fn reader(path: &Path) -> HistoryDb {
    HistoryDb::open_reader(path).unwrap().expect("a store")
}

/// The sensor event of the second `t`: one temperature and one Channel.
fn event(t: i64) -> DaemonEvent {
    DaemonEvent::Sensors(SensorSample {
        time_us: t as u64 * 1_000_000,
        sensors: vec![
            ("temp".into(), (t % 7) as f64, 0),
            ("dead".into(), 0.0, FLAG_NO_VALUE),
        ],
        channels: vec![("pump".into(), 60.0, 0.0, 0.0, 0)],
    })
}

fn sample(t: i64) -> SampleRow {
    SampleRow {
        sensor: "temp".into(),
        unit: "degC".into(),
        t,
        value: Some(1.0),
    }
}

fn keep_samples(period: SamplePeriod, delete_before: Option<i64>) -> HistoryRequest {
    HistoryRequest::SetSamplePeriod {
        period,
        delete_before,
    }
}

/// A change of the Minute period that deletes no row.
fn keep_minutes(period: MinutePeriod) -> HistoryRequest {
    HistoryRequest::SetMinutePeriod {
        period,
        delete_before: None,
    }
}

/// The one reply that is there after the step.
fn reply(answer: &Receiver<HistoryReply>) -> HistoryReply {
    answer.try_recv().expect("a reply")
}

#[test]
fn service_records_as_the_writer_does() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = rig(&path);
    let mut writer = HistoryWriter::new(HistoryDb::open_in_memory().unwrap());
    for t in T0..T0 + 130 {
        rig.service.step(StepInput::Event(&event(t)), t);
        writer.record(t, "temp", "", Some((t % 7) as f64));
        writer.record(t, "dead", "", None);
        writer.record(t, "pump", "%", Some(60.0));
        writer.tick(t).unwrap();
    }
    let db = reader(&path);
    for id in ["temp", "dead", "pump"] {
        let samples = db.samples(id, 0, i64::MAX).unwrap();
        assert_eq!(samples.len(), 121, "{id}");
        assert_eq!(samples, writer.db().samples(id, 0, i64::MAX).unwrap());
        let minutes = db.minutes(id, 0, i64::MAX).unwrap();
        assert_eq!(minutes.len(), 2, "{id}");
        assert_eq!(minutes, writer.db().minutes(id, 0, i64::MAX).unwrap());
    }
}

#[test]
fn period_request_writes_the_key_and_prunes_in_the_next_step() {
    let dir = Dir::new();
    let path = dir.database();
    let now = T0 + 10 * DAY;
    HistoryDb::open(&path)
        .unwrap()
        .write_batch(&[sample(now - 3 * DAY), sample(now - DAY)], &[])
        .unwrap();
    let mut rig = rig(&path);
    let answer = rig.handle.send(
        keep_samples(SamplePeriod::TwoDays, Some(now - 2 * DAY)),
        rig.handle.begin(),
    );
    assert_eq!(reader(&path).count("samples").unwrap(), 2);
    rig.service.step(StepInput::NoEvent, now);
    assert_eq!(
        reply(&answer),
        Ok(Done {
            samples: 1,
            ..Done::default()
        })
    );
    let answer = rig
        .handle
        .send(keep_minutes(MinutePeriod::FiveYears), rig.handle.begin());
    rig.service.step(StepInput::NoEvent, now + 1);
    assert_eq!(reply(&answer), Ok(Done::default()));
    let db = reader(&path);
    assert_eq!(db.count("samples").unwrap(), 1);
    assert_eq!(db.sample_period().unwrap(), Some(SamplePeriod::TwoDays));
    assert_eq!(db.minute_period().unwrap(), Some(MinutePeriod::FiveYears));
}

#[test]
fn reply_reaches_the_sender() {
    let dir = Dir::new();
    let mut rig = rig(&dir.database());
    let first = rig
        .handle
        .send(keep_samples(SamplePeriod::Week, None), rig.handle.begin());
    let second = rig
        .handle
        .clone()
        .send(keep_minutes(MinutePeriod::Month), None);
    assert!(first.try_recv().is_err(), "no reply before the step");
    assert!(rig.handle.busy());
    rig.service.step(StepInput::NoEvent, T0);
    assert_eq!(reply(&first), Ok(Done::default()));
    assert_eq!(reply(&second), Ok(Done::default()));
    assert!(!rig.handle.busy(), "the reply ends the operation");
}

#[test]
fn send_without_a_service_thread_gives_an_error() {
    let (handle, requests) = HistoryHandle::channel();
    drop(requests);
    let answer = handle.send(keep_samples(SamplePeriod::Day, None), handle.begin());
    let text = reply(&answer).unwrap_err();
    assert!(!text.is_empty());
    assert!(!handle.busy());
}

#[test]
fn second_guard_is_refused_while_one_exists() {
    let (handle, _requests) = HistoryHandle::channel();
    assert!(!handle.busy());
    let guard = handle.begin();
    assert!(guard.is_some());
    assert!(handle.clone().begin().is_none());
    assert!(
        handle.busy(),
        "the refused start does not end the operation"
    );
    drop(guard);
}

#[test]
fn dropped_guard_frees_the_operation() {
    let (handle, _requests) = HistoryHandle::channel();
    drop(handle.begin());
    assert!(!handle.busy());
    assert!(handle.begin().is_some());
}

#[test]
fn service_reads_the_shared_settings_at_each_step() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = rig(&path);
    for t in T0..T0 + 31 {
        if t == T0 + 5 {
            rig.prefs.lock().unwrap().excluded.insert("temp".into());
        }
        if t == T0 + 20 {
            rig.prefs.lock().unwrap().excluded.clear();
        }
        rig.service.step(StepInput::Event(&event(t)), t);
    }
    let db = reader(&path);
    let times: Vec<i64> = db
        .samples("temp", 0, i64::MAX)
        .unwrap()
        .iter()
        .map(|row| row.0 - T0)
        .collect();
    let expected: Vec<i64> = (0..5).chain(20..31).collect();
    assert_eq!(times, expected);
    assert_eq!(db.samples("pump", 0, i64::MAX).unwrap().len(), 31);
}

#[test]
fn newer_database_records_nothing_and_answers_with_the_error() {
    let dir = Dir::new();
    let path = dir.database();
    let db = HistoryDb::open(&path).unwrap();
    db.connection()
        .execute_batch("UPDATE meta SET value = '3' WHERE key = 'schema_version'")
        .unwrap();
    drop(db);
    let before = std::fs::read(&path).unwrap();
    let mut rig = rig(&path);
    for t in T0..T0 + 25 {
        rig.service.step(StepInput::Event(&event(t)), t);
    }
    let answer = rig
        .handle
        .send(keep_samples(SamplePeriod::Day, None), rig.handle.begin());
    rig.service.step(StepInput::NoEvent, T0 + 25);
    let text = reply(&answer).unwrap_err();
    assert!(text.contains("version 3"), "{text}");
    assert!(!rig.handle.busy());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
}

/// The start and the number of Samples of each Minute row of the temperature.
fn minutes(path: &Path) -> Vec<(i64, i64)> {
    reader(path)
        .minutes("temp", 0, i64::MAX)
        .unwrap()
        .iter()
        .map(|row| (row.t - T0, row.n))
        .collect()
}

#[test]
fn lagged_receiver_gives_lost() {
    let runtime = runtime();
    let (sender, mut events) = broadcast::channel(2);
    for t in 0..3 {
        sender.send(event(T0 + t)).unwrap();
    }
    assert!(matches!(next_event(&runtime, &mut events), NextEvent::Lost));
    for t in 1..3 {
        let NextEvent::Event(DaemonEvent::Sensors(sample)) = next_event(&runtime, &mut events)
        else {
            panic!("the event of second {t}");
        };
        assert_eq!(sample.time_us, (T0 + t) as u64 * 1_000_000);
    }
    assert!(matches!(next_event(&runtime, &mut events), NextEvent::Wait));
    drop(sender);
    assert!(matches!(
        next_event(&runtime, &mut events),
        NextEvent::Closed
    ));
}

#[test]
fn events_of_120_s_that_waited_get_complete_minute_rows() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = rig(&path);
    // The clock is at the end of the wait for all of them.
    for t in T0..T0 + 121 {
        rig.service.step(StepInput::Event(&event(t)), T0 + 125);
    }
    assert_eq!(minutes(&path), [(0, 60), (60, 60)]);
}

#[test]
fn samples_that_waited_keep_their_own_times() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = rig(&path);
    for t in T0..T0 + 31 {
        rig.service.step(StepInput::Event(&event(t)), T0 + 500);
    }
    let times: Vec<i64> = reader(&path)
        .samples("temp", 0, i64::MAX)
        .unwrap()
        .iter()
        .map(|row| row.0 - T0)
        .collect();
    assert_eq!(times, (0..31).collect::<Vec<_>>());
}

#[test]
fn minute_is_complete_by_the_clock_after_a_wait_with_no_event() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = rig(&path);
    for t in T0..T0 + 60 {
        rig.service.step(StepInput::Event(&event(t)), t);
    }
    assert_eq!(minutes(&path), []);
    rig.service.step(StepInput::NoEvent, T0 + 61);
    assert_eq!(minutes(&path), [(0, 60)]);
}

#[test]
fn lost_events_result_keeps_the_sample_time() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = rig(&path);
    for t in T0..T0 + 30 {
        rig.service.step(StepInput::Event(&event(t)), t);
    }
    rig.service.step(StepInput::Lost, T0 + 5000);
    assert_eq!(minutes(&path), [], "the minute is still open");
    for t in T0 + 30..T0 + 61 {
        rig.service.step(StepInput::Event(&event(t)), T0 + 5000);
    }
    assert_eq!(minutes(&path), [(0, 60)]);
}

#[test]
fn after_lost_events_the_next_1024_events_get_their_minute_rows() {
    let dir = Dir::new();
    let path = dir.database();
    let mut rig = rig(&path);
    let runtime = runtime();
    let (sender, mut events) = broadcast::channel(1024);
    // 3 000 events arrive while the thread works. The last 1 024 are there after it.
    for t in 0..3000 {
        sender.send(event(T0 + t)).unwrap();
    }
    let clock = T0 + 3000;
    let mut lost = 0;
    loop {
        let next = next_event(&runtime, &mut events);
        let input = match &next {
            NextEvent::Event(event) => StepInput::Event(event),
            NextEvent::Lost => {
                lost += 1;
                StepInput::Lost
            }
            NextEvent::Wait | NextEvent::Closed => break,
        };
        rig.service.step(input, clock);
    }
    assert_eq!(lost, 1);
    rig.service.step(StepInput::NoEvent, clock + 10);
    // The first of them is the second 1976: 4 Samples of the minute 1920, then 17 full minutes.
    let mut expected = vec![(1920, 4)];
    expected.extend((0..17).map(|i| (1980 + i * 60, 60)));
    assert_eq!(minutes(&path), expected);
}

/// A store with one Sample per second of the last `count` seconds before `T0`.
fn filled(path: &Path, count: i64) {
    let samples: Vec<_> = (T0 - count..T0).map(sample).collect();
    HistoryDb::open(path)
        .unwrap()
        .write_batch(&samples, &[])
        .unwrap();
}

#[test]
fn guard_is_held_until_the_reply_after_the_compaction() {
    let dir = Dir::new();
    let path = dir.database();
    filled(&path, 20_000);
    let Rig {
        service, handle, ..
    } = rig(&path);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (busy, log) = (handle.clone(), seen.clone());
    let mut service = service.with_compaction(
        64_000,
        |_| Ok(u64::MAX / 4),
        move |_| {
            log.lock().unwrap().push(busy.busy());
            Ok(())
        },
    );
    let answer = handle.send(
        HistoryRequest::DeleteHistory { notes: false },
        handle.begin(),
    );
    service.step(StepInput::NoEvent, T0);
    assert_eq!(*seen.lock().unwrap(), [true]);
    assert_eq!(reply(&answer).unwrap().samples, 20_000);
    assert!(!handle.busy());
}

#[test]
fn busy_is_true_while_a_request_with_a_guard_waits() {
    let dir = Dir::new();
    let mut rig = rig(&dir.database());
    let request = HistoryRequest::DeleteRange {
        range: HistoryRange { from: 0, to: T0 },
        scope: None,
    };
    let _answer = rig.handle.send(request, rig.handle.begin());
    assert!(rig.handle.busy());
    assert!(rig.handle.begin().is_none());
    rig.service.step(StepInput::NoEvent, T0);
    assert!(!rig.handle.busy());
}

#[test]
fn export_holds_its_guard_until_the_file_is_complete() {
    let dir = Dir::new();
    let path = dir.database();
    filled(&path, 200);
    let db = reader(&path);
    let (handle, _requests) = HistoryHandle::channel();
    let columns = [Column {
        sensor: "temp".into(),
        name: "Temperature".into(),
        unit: "°C".into(),
    }];
    let plan = export::plan(
        &db,
        &export::Request {
            columns: &columns,
            range: (T0 - 200, T0),
            now: T0,
            kind: None,
            min_max: false,
        },
    )
    .unwrap();
    let mut busy = Vec::new();
    let file = dir.0.join("out.csv");
    let outcome = Export {
        db: &db,
        columns: &columns,
        plan: &plan,
        offset: &|_| 0,
        guard: handle.begin().unwrap(),
    }
    .run(
        &file,
        |part| std::fs::File::create(part),
        &mut |_| busy.push(handle.busy()),
        &std::sync::atomic::AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(outcome, Outcome::Complete { rows: 200 });
    assert!(!busy.is_empty() && busy.iter().all(|busy| *busy));
    assert!(file.exists());
    assert!(!handle.busy());
}

#[test]
fn chart_read_works_while_an_operation_runs() {
    let dir = Dir::new();
    let path = dir.database();
    filled(&path, 20_000);
    let Rig {
        service, handle, ..
    } = rig(&path);
    let points = Arc::new(Mutex::new(None));
    let (found, file) = (points.clone(), path.clone());
    // The read runs inside the compaction step of a delete.
    let mut service = service.with_compaction(
        64_000,
        |_| Ok(u64::MAX / 4),
        move |_| {
            let db = reader(&file);
            let ids = ["temp".to_owned()];
            let kind = window_kind(&db, &ids, T0 - 20_000, T0)?;
            assert_eq!(kind, Resolution::Samples);
            let series = load_series(&db, "temp", T0 - 20_000, T0, kind)?;
            *found.lock().unwrap() = Some(series.points().count());
            Ok(())
        },
    );
    let request = HistoryRequest::DeleteRange {
        range: HistoryRange {
            from: T0 - 20_000,
            to: T0 - 5_001,
        },
        scope: None,
    };
    let _answer = handle.send(request, handle.begin());
    service.step(StepInput::NoEvent, T0);
    assert_eq!(*points.lock().unwrap(), Some(5_000));
}

#[test]
fn wrong_clock_at_the_start_deletes_nothing() {
    let dir = Dir::new();
    let path = dir.database();
    filled(&path, 1000);
    let mut rig = rig(&path);
    let clock = |second: i64, ahead: i64| Clock {
        unix_s: T0 + second + ahead,
        monotonic_s: second,
    };
    // The clock is 10 years ahead for 9 minutes.
    for second in 0..540 {
        rig.service
            .step(StepInput::NoEvent, clock(second, 3650 * DAY));
    }
    for second in 540..1200 {
        rig.service.step(StepInput::NoEvent, clock(second, 0));
    }
    assert_eq!(reader(&path).count("samples").unwrap(), 1000);
}

/// Give a file these access bits.
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn store_without_access_opens_again_after_one_minute() {
    let dir = Dir::new();
    let path = dir.database();
    filled(&path, 10);
    set_mode(&path, 0o000);
    if std::fs::File::open(&path).is_ok() {
        // The user who runs the test reads every file.
        return;
    }
    assert!(HistoryDb::open_reader(&path).is_err(), "not an empty store");
    let mut rig = rig(&path);
    assert!(rig.handle.store_error().is_some());
    for t in T0..T0 + 30 {
        rig.service.step(StepInput::Event(&event(t)), t);
    }
    let answer = rig.handle.send(keep_minutes(MinutePeriod::Month), None);
    rig.service.step(StepInput::NoEvent, T0 + 30);
    assert_eq!(reply(&answer).err(), rig.handle.store_error());

    set_mode(&path, 0o600);
    rig.service.step(StepInput::NoEvent, T0 + 59);
    assert!(rig.handle.store_error().is_some(), "one try per minute");
    rig.service.step(StepInput::NoEvent, T0 + 60);
    assert_eq!(rig.handle.store_error(), None);
    for t in T0 + 60..T0 + 71 {
        rig.service.step(StepInput::Event(&event(t)), t);
    }
    let samples = reader(&path).samples("temp", 0, i64::MAX).unwrap();
    assert_eq!(samples.len(), 10 + 11);
}

/// Wait for a state of the service thread. It works once per second.
fn wait_for(what: &str, done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("no {what} after 10 s");
}

#[test]
fn service_thread_records_and_answers() {
    let dir = Dir::new();
    let path = dir.database();
    let (events, inbox) = broadcast::channel(64);
    let (handle, requests) = HistoryHandle::channel();
    let prefs = Arc::new(Mutex::new(HistoryPrefs::default()));
    nicecooling::services::spawn_history(inbox, path.clone(), prefs, requests);
    for t in T0..T0 + 25 {
        events.send(event(t)).unwrap();
    }
    wait_for("batch", || {
        HistoryDb::open_reader(&path)
            .ok()
            .flatten()
            .is_some_and(|db| db.count("samples").unwrap_or(0) >= 21 * 3)
    });
    let answer = handle.send(keep_samples(SamplePeriod::Week, None), handle.begin());
    let reply = answer
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("a reply");
    assert_eq!(reply, Ok(Done::default()));
    assert!(!handle.busy());
    assert_eq!(
        reader(&path).sample_period().unwrap(),
        Some(SamplePeriod::Week)
    );
    // The end of the event channel ends the thread.
    drop(events);
    wait_for("end of the thread", || {
        let answer = handle.send(keep_samples(SamplePeriod::Week, None), None);
        answer.recv() == Ok(Err(request::NOT_RUNNING.to_owned()))
    });
}
