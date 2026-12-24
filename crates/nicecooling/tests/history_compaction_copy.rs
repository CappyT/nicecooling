//! Where SQLite writes the copy of a compaction. The test sets a variable of its process, so it is
//! alone in this file.

use std::sync::atomic::{AtomicBool, Ordering};

use nicecooling::history::HistoryDb;
use nicecooling::history::db::{set_sqlite_temp_dir, sqlite_temp_dir};

/// The open files of this process that have no name: a temporary file of SQLite never has one, and
/// the link then ends with "(deleted)".
fn unnamed_files() -> Vec<String> {
    let links = std::fs::read_dir("/proc/self/fd").into_iter().flatten();
    links
        .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
        .map(|link| link.to_string_lossy().into_owned())
        .filter(|link| link.ends_with(" (deleted)"))
        .collect()
}

#[test]
fn copy_of_a_compaction_is_in_the_directory_of_the_store() {
    let dir = std::env::temp_dir().join(format!("nicecooling-copy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("history.db");
    set_sqlite_temp_dir(&sqlite_temp_dir(&path));
    let db = HistoryDb::open(&path).unwrap();
    db.connection()
        .execute_batch(
            "INSERT INTO series (sensor, unit) VALUES ('a', 'degC');
             WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 999999)
             INSERT INTO samples SELECT 1, i, i * 0.5 FROM n;",
        )
        .unwrap();
    let done = AtomicBool::new(false);
    let seen = std::thread::scope(|scope| {
        let watch = scope.spawn(|| {
            let mut seen = Vec::new();
            while !done.load(Ordering::Relaxed) {
                seen.extend(unnamed_files());
                seen.dedup();
            }
            seen
        });
        db.compact().unwrap();
        done.store(true, Ordering::Relaxed);
        watch.join().unwrap()
    });
    let copy = seen
        .iter()
        .any(|file| file.starts_with(dir.to_str().unwrap()));
    assert!(copy, "{seen:?}");
    let elsewhere = seen
        .iter()
        .any(|file| !file.starts_with(dir.to_str().unwrap()));
    assert!(!elsewhere, "{seen:?}");
    drop(db);
    std::fs::remove_dir_all(dir).unwrap();
}
