//! The Notes: a text at a time of the history. The reads run with the reader open. The service
//! thread writes.

use rusqlite::params;

use super::db::HistoryDb;

pub const MAX_NOTES: usize = 500;
/// The most characters of a Note.
pub const MAX_TEXT: usize = 120;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub id: i64,
    /// Unix seconds.
    pub t: i64,
    pub text: String,
}

/// The text that a Note stores: no space at its ends, and its first 120 characters. `None` for an
/// empty text.
pub fn note_text(text: &str) -> Option<String> {
    let text: String = text.trim().chars().take(MAX_TEXT).collect();
    (!text.is_empty()).then_some(text)
}

/// The Notes of `from..=to`, the oldest first.
pub fn notes_between(db: &HistoryDb, from: i64, to: i64) -> rusqlite::Result<Vec<Note>> {
    read(
        db,
        "SELECT id, t, text FROM notes WHERE t BETWEEN ?1 AND ?2 ORDER BY t, id",
        from,
        to,
    )
}

/// Every Note, the newest first.
pub fn all_notes(db: &HistoryDb) -> rusqlite::Result<Vec<Note>> {
    read(
        db,
        "SELECT id, t, text FROM notes WHERE t BETWEEN ?1 AND ?2 ORDER BY t DESC, id DESC",
        i64::MIN,
        i64::MAX,
    )
}

fn read(db: &HistoryDb, sql: &str, from: i64, to: i64) -> rusqlite::Result<Vec<Note>> {
    if !db.has_notes()? {
        return Ok(Vec::new());
    }
    db.connection()
        .prepare_cached(sql)?
        .query_map(params![from, to], |row| {
            Ok(Note {
                id: row.get(0)?,
                t: row.get(1)?,
                text: row.get(2)?,
            })
        })?
        .collect()
}

/// The end of the window of `length` seconds that has a Note in its middle. `None` follows the
/// present time: the window would end after it.
pub fn show_end(note_t: i64, length: i64, now: i64) -> Option<i64> {
    let end = note_t + length / 2;
    (end < now).then_some(end)
}
