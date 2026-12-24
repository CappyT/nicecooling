//! The Notes of the history.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use nicecooling::history::HistoryDb;
use nicecooling::history::notes::{Note, all_notes, note_text, notes_between, show_end};
use nicecooling::history::request::{HistoryHandle, HistoryReply, HistoryRequest};
use nicecooling::history::service::{HistoryService, StepInput};

#[path = "fixtures/old_history_schema.rs"]
mod old_schema;

const T0: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

/// A history service with a database in a directory of its own.
struct Rig {
    dir: PathBuf,
    handle: HistoryHandle,
    service: HistoryService,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Rig {
    fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "nicecooling-history-notes-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test directory");
        let (handle, requests) = HistoryHandle::channel();
        let path = dir.join("history.db");
        let open = move || HistoryDb::open(&path);
        Self {
            dir,
            handle,
            service: HistoryService::new(open, Default::default(), requests),
        }
    }

    fn reader(&self) -> HistoryDb {
        HistoryDb::open_reader(&self.dir.join("history.db"))
            .unwrap()
            .unwrap()
    }

    fn request(&mut self, request: HistoryRequest) -> HistoryReply {
        // The app window sends the requests for a Note with no guard.
        let answer = self.handle.send(request, None);
        self.service.step(StepInput::NoEvent, T0);
        answer.try_recv().expect("a reply")
    }

    fn add(&mut self, t: i64, text: &str) -> HistoryReply {
        self.request(HistoryRequest::AddNote {
            t,
            text: text.into(),
        })
    }

    fn texts(&self) -> Vec<String> {
        let notes = all_notes(&self.reader()).unwrap();
        notes.into_iter().map(|note| note.text).collect()
    }
}

#[test]
fn note_roundtrip_through_the_service() {
    let mut rig = Rig::new();
    rig.add(T0, " Fan curve changed ").unwrap();
    assert!(!rig.handle.busy());
    let notes = all_notes(&rig.reader()).unwrap();
    assert_eq!(
        notes,
        [Note {
            id: notes[0].id,
            t: T0,
            text: "Fan curve changed".into()
        }]
    );
}

#[test]
fn notes_of_a_window() {
    let mut rig = Rig::new();
    for (t, text) in [(20, "c"), (0, "a"), (10, "b"), (21, "d")] {
        rig.add(T0 + t, text).unwrap();
    }
    let window = |from: i64, to: i64| -> Vec<String> {
        let notes = notes_between(&rig.reader(), T0 + from, T0 + to).unwrap();
        notes.into_iter().map(|note| note.text).collect()
    };
    assert_eq!(window(0, 20), ["a", "b", "c"]);
    assert_eq!(window(1, 9), [""; 0]);
}

#[test]
fn version_1_file_reads_as_no_notes() {
    let rig = Rig::new();
    let path = rig.dir.join("old.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(old_schema::SCHEMA).unwrap();
    conn.execute(old_schema::WRITE_VERSION, []).unwrap();
    drop(conn);
    let db = HistoryDb::open_reader(&path).unwrap().unwrap();
    assert!(all_notes(&db).unwrap().is_empty());
    assert!(notes_between(&db, 0, i64::MAX).unwrap().is_empty());
}

#[test]
fn text_is_cut_at_120_characters() {
    let mut rig = Rig::new();
    rig.add(T0, &"\u{e8}".repeat(121)).unwrap();
    assert_eq!(rig.texts(), ["\u{e8}".repeat(120)]);
    let exact = "x".repeat(120);
    assert_eq!(note_text(&exact), Some(exact.clone()));
}

#[test]
fn empty_text_is_refused() {
    let mut rig = Rig::new();
    assert!(rig.add(T0, "").is_err());
    assert!(rig.add(T0, "  ").is_err());
    rig.add(T0, "a").unwrap();
    let id = all_notes(&rig.reader()).unwrap()[0].id;
    let text = String::new();
    assert!(rig.request(HistoryRequest::EditNote { id, text }).is_err());
    assert_eq!(rig.texts(), ["a"]);
}

#[test]
fn note_501_is_refused() {
    let mut rig = Rig::new();
    for i in 0..500 {
        rig.add(T0 + i, "n").unwrap();
    }
    assert!(rig.add(T0 + 500, "one more").is_err());
    assert_eq!(rig.texts().len(), 500);
    let id = all_notes(&rig.reader()).unwrap()[0].id;
    rig.request(HistoryRequest::DeleteNote { id }).unwrap();
    rig.add(T0 + 500, "one more").unwrap();
}

#[test]
fn edit_keeps_the_time() {
    let mut rig = Rig::new();
    rig.add(T0, "Fan curve changed").unwrap();
    let id = all_notes(&rig.reader()).unwrap()[0].id;
    rig.request(HistoryRequest::EditNote {
        id,
        text: "Fan curve changed, 40% floor".into(),
    })
    .unwrap();
    assert_eq!(
        all_notes(&rig.reader()).unwrap(),
        [Note {
            id,
            t: T0,
            text: "Fan curve changed, 40% floor".into()
        }]
    );
}

#[test]
fn delete_removes_one_note() {
    let mut rig = Rig::new();
    rig.add(T0, "a").unwrap();
    // Two Notes can have the same time.
    rig.add(T0, "b").unwrap();
    let notes = all_notes(&rig.reader()).unwrap();
    let id = notes.iter().find(|note| note.text == "a").unwrap().id;
    let done = rig.request(HistoryRequest::DeleteNote { id }).unwrap();
    assert_eq!((done.notes, done.not_compacted), (1, None));
    assert_eq!(rig.texts(), ["b"]);
}

#[test]
fn list_is_newest_first() {
    let mut rig = Rig::new();
    for (t, text) in [(10, "middle"), (0, "old"), (20, "new")] {
        rig.add(T0 + t, text).unwrap();
    }
    assert_eq!(rig.texts(), ["new", "middle", "old"]);
}

#[test]
fn show_puts_a_24h_window_around_the_note() {
    let note = T0 - 15 * DAY;
    assert_eq!(show_end(note, DAY, T0), Some(note + DAY / 2));
}

#[test]
fn show_of_a_recent_note_follows_now() {
    assert_eq!(show_end(T0 - 1800, DAY, T0), None);
    assert_eq!(show_end(T0 - DAY / 2, DAY, T0), None);
    assert_eq!(show_end(T0 - DAY / 2 - 1, DAY, T0), Some(T0 - 1));
}
