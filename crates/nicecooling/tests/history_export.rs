//! The CSV export of the history: the text of the file, the plan of the dialog and the writer.

use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use nicecooling::history::csv::{self, Column};
use nicecooling::history::export::{
    self, Export, ExportError, LARGE_EXPORT_BYTES, Outcome, Plan, Request, proposed_name,
};
use nicecooling::history::query::Resolution;
use nicecooling::history::request::{HistoryHandle, OperationGuard};
use nicecooling::history::{HistoryDb, HistoryWriter, MinuteRow, SampleRow};

fn column(sensor: &str, name: &str, unit: &str) -> Column {
    Column {
        sensor: sensor.into(),
        name: name.into(),
        unit: unit.into(),
    }
}

/// Europe/Rome around the clock change of 2026-10-25 01:00 UTC.
fn rome(t: i64) -> i32 {
    if t < 1_792_890_000 { 7200 } else { 3600 }
}

#[test]
fn field_with_a_comma_is_quoted() {
    assert_eq!(csv::field("Radiator, top"), "\"Radiator, top\"");
    assert_eq!(csv::field("two\nlines"), "\"two\nlines\"");
    assert_eq!(csv::field("Radiator top"), "Radiator top");
    assert_eq!(
        csv::header(&[column("a", "Radiator, top", "°C")], false),
        "time,\"Radiator, top (°C)\""
    );
}

#[test]
fn field_with_a_quote_doubles_it() {
    assert_eq!(csv::field("the \"big\" fan"), "\"the \"\"big\"\" fan\"");
}

#[test]
fn header_of_two_series() {
    let columns = [
        column("a", "Water temperature", "°C"),
        column("b", "Waterpump", "%"),
    ];
    assert_eq!(
        csv::header(&columns, false),
        "time,Water temperature (°C),Waterpump (%)"
    );
}

#[test]
fn header_without_a_unit_has_the_name_only() {
    assert_eq!(
        csv::header(&[column("a", "State", "")], false),
        "time,State"
    );
}

#[test]
fn same_name_twice_gets_the_ids() {
    let columns = [
        column("nct6798_temp1", "Temperature", "°C"),
        column("nct6798_temp2", "Temperature", "°C"),
        // The same name with another unit is another header.
        column("x", "Temperature", "%"),
    ];
    assert_eq!(
        csv::header(&columns, false),
        "time,Temperature [nct6798_temp1] (°C),Temperature [nct6798_temp2] (°C),Temperature (%)"
    );
}

#[test]
fn min_max_header_has_three_columns() {
    assert_eq!(
        csv::header(&[column("a", "Water temperature", "°C")], true),
        "time,Water temperature (°C),Water temperature min (°C),Water temperature max (°C)"
    );
}

#[test]
fn number_has_3_decimals_at_most() {
    assert_eq!(csv::number(31.416666), "31.417");
    assert_eq!(csv::number(31.4), "31.4");
    assert_eq!(csv::number(-1.25), "-1.25");
    assert_eq!(csv::number(0.1 + 0.2), "0.3");
}

#[test]
fn whole_number_has_no_point() {
    assert_eq!(csv::number(2840.0), "2840");
    assert_eq!(csv::number(100.0), "100");
    assert_eq!(csv::number(0.0), "0");
    assert_eq!(csv::number(1e15), "1000000000000000");
}

#[test]
fn negative_zero_is_0() {
    assert_eq!(csv::number(-0.0), "0");
    assert_eq!(csv::number(-0.0001), "0");
}

#[test]
fn same_name_twice_with_min_max_columns() {
    let columns = [
        column("nct6798_temp1", "Temperature", "°C"),
        column("nct6798_temp2", "Temperature", "°C"),
    ];
    let header = csv::header(&columns, true);
    let fields: Vec<&str> = header.split(',').collect();
    assert_eq!(fields.len(), 7);
    assert_eq!(fields[1], "Temperature [nct6798_temp1] (°C)");
    assert_eq!(fields[2], "Temperature [nct6798_temp1] min (°C)");
    assert_eq!(fields[6], "Temperature [nct6798_temp2] max (°C)");
}

#[test]
fn time_in_rome_in_winter() {
    assert_eq!(csv::time(1_795_623_185, &rome), "2026-11-25T17:13:05+01:00");
}

#[test]
fn negative_offset_has_a_minus_sign() {
    assert_eq!(
        csv::time(1_795_623_185, &|_| -(3 * 3600 + 1800)),
        "2026-11-25T12:43:05-03:30"
    );
}

#[test]
fn repeated_hour_has_two_offsets() {
    assert_eq!(csv::time(1_792_888_200, &rome), "2026-10-25T02:30:00+02:00");
    assert_eq!(csv::time(1_792_891_800, &rome), "2026-10-25T02:30:00+01:00");
}

#[test]
fn minute_row_time_is_the_minute_start() {
    // The row of the store has the start of its minute as its time.
    let start = 1_795_623_185 - 1_795_623_185 % 60;
    assert!(csv::time(start, &rome).ends_with("T17:13:00+01:00"));
}

/// 2026-11-25 17:13:05 in Rome.
const NOW: i64 = 1_795_623_185;
const DAY: i64 = 86_400;

/// A new empty directory for one test.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "nicecooling-history-export-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("test directory");
        Self(path)
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sample(sensor: &str, t: i64, value: Option<f64>) -> SampleRow {
    SampleRow {
        sensor: sensor.into(),
        unit: "degC".into(),
        t,
        value,
    }
}

fn minute(sensor: &str, t: i64, mean: f64, min: f64, max: f64) -> MinuteRow {
    MinuteRow {
        sensor: sensor.into(),
        unit: "degC".into(),
        t,
        mean: Some(mean),
        min: Some(min),
        max: Some(max),
        n: 60,
    }
}

fn store(samples: &[SampleRow], minutes: &[MinuteRow]) -> HistoryDb {
    let mut db = HistoryDb::open_in_memory().unwrap();
    db.write_batch(samples, minutes).unwrap();
    db
}

fn columns(count: usize) -> Vec<Column> {
    (0..count)
        .map(|i| column(&format!("s{i}"), &format!("Sensor {i}"), "°C"))
        .collect()
}

fn plan_of(
    db: &HistoryDb,
    columns: &[Column],
    range: (i64, i64),
    kind: Option<Resolution>,
    min_max: bool,
) -> Plan {
    export::plan(
        db,
        &Request {
            columns,
            range,
            now: NOW,
            kind,
            min_max,
        },
    )
    .unwrap()
}

#[test]
fn plan_of_24h_and_4_series_is_86_401_rows_and_5_356_862_bytes() {
    let db = store(&[], &[]);
    let plan = plan_of(&db, &columns(4), (NOW - DAY, NOW), None, true);
    assert_eq!(plan.kind, Resolution::Samples);
    assert_eq!((plan.rows, plan.bytes), (86_401, 5_356_862));
    assert!(!plan.large);
    assert!(!plan.min_max, "a Sample has no minimum and no maximum");
}

#[test]
fn plan_of_30d_and_60_series_is_above_the_icon_limit() {
    let db = store(&[], &[]);
    let plan = plan_of(&db, &columns(60), (NOW - 30 * DAY, NOW), None, false);
    assert_eq!(plan.rows, 2_592_001);
    assert_eq!(plan.bytes, 2_592_001 * 566);
    assert_eq!(LARGE_EXPORT_BYTES, 100_000_000);
    assert!(plan.large);
}

#[test]
fn plan_offers_minute_rows_when_samples_exist() {
    let db = store(
        &[
            sample("s0", NOW - 120, Some(1.0)),
            sample("s0", NOW, Some(1.0)),
        ],
        &[],
    );
    let columns = columns(1);
    let range = (NOW - 120, NOW);
    let samples = plan_of(&db, &columns, range, None, false);
    assert!(samples.can_choose);
    assert_eq!(samples.kind, Resolution::Samples);
    let minutes = plan_of(&db, &columns, range, Some(Resolution::Minutes), true);
    assert!(minutes.can_choose);
    assert_eq!(minutes.kind, Resolution::Minutes);
    assert_eq!((minutes.rows, minutes.bytes), (3, 3 * (26 + 27)));
}

#[test]
fn plan_of_7_days_as_minute_rows_is_10_081_rows() {
    let db = store(&[], &[]);
    let kind = Some(Resolution::Minutes);
    let plan = plan_of(&db, &columns(1), (NOW - 7 * DAY, NOW), kind, false);
    assert_eq!(plan.rows, 10_081);
}

#[test]
fn plan_of_an_old_range_has_minute_rows_only() {
    let start = NOW - NOW % 60;
    let db = store(
        &[sample("s0", start - DAY, Some(1.0))],
        &[
            minute("s0", start - 7 * DAY, 1.0, 1.0, 1.0),
            minute("s0", start - DAY, 1.0, 1.0, 1.0),
        ],
    );
    let kind = Some(Resolution::Samples);
    let plan = plan_of(&db, &columns(1), (start - 7 * DAY, NOW), kind, false);
    assert!(!plan.can_choose);
    assert_eq!(plan.kind, Resolution::Minutes);
}

#[test]
fn plan_ends_at_now() {
    let db = store(&[], &[]);
    let plan = plan_of(&db, &columns(1), (NOW - 100, NOW + 500), None, false);
    assert_eq!(plan.range, (NOW - 100, NOW));
    assert_eq!(plan.rows, 101);
}

#[test]
fn proposed_csv_name_has_both_times() {
    assert_eq!(
        proposed_name((NOW - DAY, NOW), &rome, "csv"),
        "nicecooling-history-20261124T171305-20261125T171305.csv"
    );
}

/// A guard of a history that has no other operation.
fn guard() -> OperationGuard {
    HistoryHandle::channel().0.begin().unwrap()
}

/// Export the range of `db` to `path`.
fn export_to(
    db: &HistoryDb,
    columns: &[Column],
    plan: &Plan,
    path: &Path,
) -> Result<Outcome, ExportError> {
    Export {
        db,
        columns,
        plan,
        offset: &rome,
        guard: guard(),
    }
    .run(
        path,
        |part| File::create_new(part),
        &mut |_| {},
        &AtomicBool::new(false),
    )
}

/// The text of a complete export.
fn text_of(db: &HistoryDb, columns: &[Column], plan: &Plan) -> String {
    let dir = Dir::new();
    let path = dir.0.join("out.csv");
    let outcome = export_to(db, columns, plan, &path).unwrap();
    assert_eq!(dir.files(), ["out.csv"], "no temporary file stays");
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        outcome,
        Outcome::Complete {
            rows: text.lines().count() as u64 - 1
        }
    );
    text
}

#[test]
fn export_of_10_s_of_2_series_has_11_lines() {
    let samples: Vec<_> = (0..10)
        .flat_map(|i| {
            [
                sample("s0", NOW - 9 + i, Some(31.4)),
                sample("s1", NOW - 9 + i, Some(52.0)),
            ]
        })
        .collect();
    let db = store(&samples, &[]);
    let columns = columns(2);
    let plan = plan_of(&db, &columns, (NOW - 9, NOW), None, false);
    let text = text_of(&db, &columns, &plan);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 11);
    assert!(lines.iter().all(|line| line.matches(',').count() == 2));
    assert_eq!(lines[0], "time,Sensor 0 (°C),Sensor 1 (°C)");
    assert_eq!(lines[10], "2026-11-25T17:13:05+01:00,31.4,52");
}

#[test]
fn file_has_no_byte_order_mark_and_lf_ends() {
    let db = store(&[sample("s0", NOW, Some(1.0))], &[]);
    let columns = columns(1);
    let plan = plan_of(&db, &columns, (NOW - 5, NOW), None, false);
    let text = text_of(&db, &columns, &plan);
    assert!(text.starts_with("time,"));
    assert!(text.ends_with(",1\n"));
    assert!(!text.contains('\r'));
}

#[test]
fn gap_in_one_series_is_an_empty_field() {
    let db = store(
        &[
            sample("s0", NOW, Some(31.4)),
            sample("s0", NOW + 1, Some(31.5)),
            sample("s1", NOW, Some(52.0)),
            sample("s1", NOW + 1, None),
        ],
        &[],
    );
    let columns = columns(2);
    let plan = Plan {
        range: (NOW, NOW + 1),
        ..plan_of(&db, &columns, (NOW, NOW), None, false)
    };
    let text = text_of(&db, &columns, &plan);
    let lines: Vec<&str> = text.lines().skip(1).collect();
    assert_eq!(
        lines,
        [
            "2026-11-25T17:13:05+01:00,31.4,52",
            "2026-11-25T17:13:06+01:00,31.5,"
        ]
    );
}

#[test]
fn time_without_a_value_has_no_row() {
    let db = store(
        &[
            sample("s0", NOW - 5, Some(1.0)),
            sample("s0", NOW - 4, None),
            sample("s1", NOW - 4, None),
            sample("s0", NOW, Some(1.0)),
        ],
        &[],
    );
    let columns = columns(2);
    let plan = plan_of(&db, &columns, (NOW - 10, NOW), None, false);
    let text = text_of(&db, &columns, &plan);
    let times: Vec<&str> = text.lines().skip(1).map(|line| &line[17..19]).collect();
    assert_eq!(times, ["00", "05"]);
}

#[test]
fn minute_export_with_min_max_values() {
    let start = NOW - NOW % 60;
    let db = store(&[], &[minute("s0", start, 31.4, 30.9, 31.8)]);
    let columns = columns(1);
    let plan = plan_of(&db, &columns, (NOW - 3600, NOW), None, true);
    assert!(plan.min_max);
    assert_eq!(
        text_of(&db, &columns, &plan),
        "time,Sensor 0 (°C),Sensor 0 min (°C),Sensor 0 max (°C)\n\
         2026-11-25T17:13:00+01:00,31.4,30.9,31.8\n"
    );
}

/// One Sample per second of one Series, the last one at `NOW`.
fn seconds(count: i64) -> HistoryDb {
    let samples: Vec<_> = (0..count)
        .map(|i| sample("s0", NOW - count + 1 + i, Some(i as f64)))
        .collect();
    store(&samples, &[])
}

#[test]
fn export_gives_the_exact_row_count() {
    let db = seconds(500);
    let columns = columns(1);
    // The range is longer than the data.
    let plan = plan_of(&db, &columns, (NOW - 3600, NOW), None, false);
    let dir = Dir::new();
    let mut percents = Vec::new();
    let outcome = Export {
        db: &db,
        columns: &columns,
        plan: &plan,
        offset: &rome,
        guard: guard(),
    }
    .run(
        &dir.0.join("out.csv"),
        |part| File::create_new(part),
        &mut |percent| percents.push(percent),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(outcome, Outcome::Complete { rows: 500 });
    assert_eq!(percents.last(), Some(&100));
    assert!(percents.is_sorted());
}

#[test]
fn cancel_removes_the_part_file() {
    let db = seconds(1000);
    let columns = columns(1);
    let plan = plan_of(&db, &columns, (NOW - 999, NOW), None, false);
    let dir = Dir::new();
    let cancel = AtomicBool::new(false);
    let mut seen = Vec::new();
    let outcome = Export {
        db: &db,
        columns: &columns,
        plan: &plan,
        offset: &rome,
        guard: guard(),
    }
    .run(
        &dir.0.join("out.csv"),
        |part| File::create_new(part),
        &mut |percent| {
            if percent == 40 {
                seen = dir.files();
                cancel.store(true, Ordering::Relaxed);
            }
        },
        &cancel,
    )
    .unwrap();
    assert_eq!(outcome, Outcome::Cancelled);
    assert_eq!(seen, ["out.csv.part"]);
    assert!(dir.files().is_empty());
}

/// A file on a disk that is full after `left` lines.
struct FullDisk {
    file: File,
    left: usize,
}

impl Write for FullDisk {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let lines = bytes.iter().filter(|byte| **byte == b'\n').count();
        if lines > self.left {
            return Err(io::Error::from(io::ErrorKind::StorageFull));
        }
        self.left -= lines;
        self.file.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[test]
fn write_error_after_10_000_rows_removes_the_part_file_and_keeps_an_old_file() {
    let db = seconds(12_000);
    let columns = columns(1);
    let plan = plan_of(&db, &columns, (NOW - 11_999, NOW), None, false);
    let dir = Dir::new();
    let path = dir.0.join("out.csv");
    std::fs::write(&path, "old").unwrap();
    let error = Export {
        db: &db,
        columns: &columns,
        plan: &plan,
        offset: &rome,
        guard: guard(),
    }
    .run(
        &path,
        |part| {
            Ok(FullDisk {
                file: File::create_new(part)?,
                left: 10_000,
            })
        },
        &mut |_| {},
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(
        matches!(&error, ExportError::File(e) if e.kind() == io::ErrorKind::StorageFull),
        "{error}"
    );
    assert_eq!(dir.files(), ["out.csv"]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
}

#[test]
fn unwritable_directory_gives_the_system_error() {
    let db = seconds(10);
    let columns = columns(1);
    let plan = plan_of(&db, &columns, (NOW - 9, NOW), None, false);
    let dir = Dir::new();
    let locked = dir.0.join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    let error = export_to(&db, &columns, &plan, &locked.join("out.csv")).unwrap_err();
    assert!(
        matches!(&error, ExportError::File(e) if e.kind() == io::ErrorKind::PermissionDenied),
        "{error}"
    );
    assert_eq!(std::fs::read_dir(&locked).unwrap().count(), 0);
}

#[test]
fn recording_goes_on_during_an_export() {
    let dir = Dir::new();
    let database = dir.0.join("history.db");
    let mut writer = HistoryWriter::new(HistoryDb::open(&database).unwrap());
    for t in NOW - 600..=NOW {
        writer.record(t, "s0", "degC", Some(1.0));
    }
    writer.tick(NOW).unwrap();
    let db = HistoryDb::open_reader(&database).unwrap().unwrap();
    let columns = columns(1);
    let plan = plan_of(&db, &columns, (NOW - 600, NOW), None, false);
    let mut t = NOW;
    let outcome = Export {
        db: &db,
        columns: &columns,
        plan: &plan,
        offset: &rome,
        guard: guard(),
    }
    .run(
        &dir.0.join("out.csv"),
        |part| File::create_new(part),
        &mut |_| {
            t += 1;
            writer.record(t, "s0", "degC", Some(2.0));
            writer.tick(t).unwrap();
        },
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(outcome, Outcome::Complete { rows: 601 });
    writer.tick(t + 10).unwrap();
    assert_eq!(t, NOW + 100, "one Sample per percent");
    assert_eq!(writer.db().samples("s0", NOW + 1, t).unwrap().len(), 100);
}

#[test]
fn part_file_of_the_user_stays() {
    let db = seconds(10);
    let columns = columns(1);
    let plan = plan_of(&db, &columns, (NOW - 9, NOW), None, false);
    let dir = Dir::new();
    let path = dir.0.join("out.csv");
    let own = ["out.csv.part", "out.csv.2.part"];
    for name in own {
        std::fs::write(dir.0.join(name), "of the user").unwrap();
    }
    let kept = || {
        own.iter()
            .all(|name| std::fs::read_to_string(dir.0.join(name)).unwrap() == "of the user")
    };
    export_to(&db, &columns, &plan, &path).unwrap();
    assert_eq!(dir.files(), ["out.csv", "out.csv.2.part", "out.csv.part"]);
    assert!(kept());
    // A cancel removes the file of the app only.
    let outcome = Export {
        db: &db,
        columns: &columns,
        plan: &plan,
        offset: &rome,
        guard: guard(),
    }
    .run(
        &path,
        |part| File::create_new(part),
        &mut |_| {},
        &AtomicBool::new(true),
    )
    .unwrap();
    assert_eq!(outcome, Outcome::Cancelled);
    assert_eq!(dir.files(), ["out.csv", "out.csv.2.part", "out.csv.part"]);
    assert!(kept());
}
