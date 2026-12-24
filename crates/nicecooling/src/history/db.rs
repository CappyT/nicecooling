use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};

use super::prefs::{MinutePeriod, SamplePeriod};

const SCHEMA_VERSION: u32 = 2;
/// A second app process, or the checkpoint of a compaction, can hold the file.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The keys of the two periods in the table `meta`.
const SAMPLE_PERIOD: &str = "sample_period";
const MINUTE_PERIOD: &str = "minute_period";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta    (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS series  (id INTEGER PRIMARY KEY, sensor TEXT NOT NULL UNIQUE, unit TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS samples (series INTEGER NOT NULL, t INTEGER NOT NULL, value REAL,
                                    PRIMARY KEY (series, t)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS minutes (series INTEGER NOT NULL, t INTEGER NOT NULL,
                                    mean REAL, min REAL, max REAL, n INTEGER NOT NULL,
                                    PRIMARY KEY (series, t)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS notes   (id INTEGER PRIMARY KEY, t INTEGER NOT NULL, text TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS notes_t ON notes (t);
";

/// The statements of a range: a series, the first and the last time. The key of both tables is
/// `(series, t)`, so each one runs once per series.
pub const COUNT_SAMPLES_OF_RANGE: &str =
    "SELECT count(*) FROM samples WHERE series = ?1 AND t BETWEEN ?2 AND ?3";
pub const COUNT_MINUTES_OF_RANGE: &str =
    "SELECT count(*) FROM minutes WHERE series = ?1 AND t BETWEEN ?2 AND ?3";
pub const DELETE_SAMPLES_OF_RANGE: &str =
    "DELETE FROM samples WHERE series = ?1 AND t BETWEEN ?2 AND ?3";
pub const DELETE_MINUTES_OF_RANGE: &str =
    "DELETE FROM minutes WHERE series = ?1 AND t BETWEEN ?2 AND ?3";

/// The directory for the temporary files of SQLite: the one of the store. The copy of a
/// compaction is as large as the store, and `/tmp` can be in memory.
pub fn sqlite_temp_dir(path: &Path) -> PathBuf {
    path.parent().unwrap_or(Path::new(".")).to_owned()
}

/// Set the directory for the temporary files of SQLite. Call it as the first step of `main`.
pub fn set_sqlite_temp_dir(dir: &Path) {
    // SAFETY: one thread, before the runtime.
    unsafe { std::env::set_var("SQLITE_TMPDIR", dir) };
}

/// Why the history database did not open.
#[derive(Debug)]
pub enum OpenError {
    /// A newer version of the app wrote the file. This version reads and writes nothing.
    Newer {
        found: u32,
    },
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Newer { found } => write!(
                f,
                "schema version {found} is newer than version {SCHEMA_VERSION} of this app"
            ),
            Self::Sqlite(error) => error.fmt(f),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for OpenError {}

impl From<rusqlite::Error> for OpenError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

/// One 1 s sample. `value` is `None` when the sensor had no value.
#[derive(Clone, Debug, PartialEq)]
pub struct SampleRow {
    pub sensor: String,
    pub unit: String,
    pub t: i64,
    pub value: Option<f64>,
}

/// One 1 minute aggregate over the samples that have a value. `n` counts them.
#[derive(Clone, Debug, PartialEq)]
pub struct MinuteRow {
    pub sensor: String,
    pub unit: String,
    pub t: i64,
    pub mean: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub n: i64,
}

pub struct HistoryDb {
    conn: Connection,
    series: HashMap<String, i64>,
}

impl HistoryDb {
    /// The writer open: create the file, or bring it to the present schema version. Only the
    /// service thread calls it.
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        // A read-only look first: a newer file gets no pragma and no checkpoint.
        if let Err(error @ OpenError::Newer { .. }) = Self::open_reader(path) {
            return Err(error);
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(OpenError::Io)?;
        }
        // `create_new` never opens a file that is there: a close would drop the locks that the
        // readers of this process hold on it.
        match std::fs::File::create_new(path) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(OpenError::Io(error)),
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "journal_size_limit", super::WAL_SIZE_LIMIT as i64)?;
        let db = Self::with(conn);
        match db.migrate()? {
            Some(found) => Err(OpenError::Newer { found }),
            None => Ok(db),
        }
    }

    pub fn open_in_memory() -> rusqlite::Result<Self> {
        let db = Self::with(Connection::open_in_memory()?);
        db.migrate()?;
        Ok(db)
    }

    /// The reader open: read-only, with no schema statement. `None` is an empty store: the file
    /// or its table `meta` is not there.
    pub fn open_reader(path: &Path) -> Result<Option<Self>, OpenError> {
        if !path.try_exists().map_err(OpenError::Io)? {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        match stored_version(&conn)? {
            None => Ok(None),
            Some(found) if found > SCHEMA_VERSION => Err(OpenError::Newer { found }),
            Some(_) => Ok(Some(Self::with(conn))),
        }
    }

    fn with(conn: Connection) -> Self {
        Self {
            conn,
            series: HashMap::new(),
        }
    }

    /// Bring the file to the present version in one transaction. Gives the version of a newer
    /// file, which stays unchanged.
    fn migrate(&self) -> rusqlite::Result<Option<u32>> {
        // The version is read inside the write lock: a second process can migrate the same file.
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        match stored_version(&tx)? {
            Some(found) if found > SCHEMA_VERSION => return Ok(Some(found)),
            Some(SCHEMA_VERSION) => {}
            _ => {
                tx.execute_batch(SCHEMA)?;
                self.set_meta("schema_version", &SCHEMA_VERSION.to_string())?;
            }
        }
        self.write_default_periods()?;
        tx.commit()?;
        Ok(None)
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    pub fn schema_version(&self) -> rusqlite::Result<String> {
        self.conn.query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
    }

    /// The Sample period of the file. A file without the key has the default. `None` is a stored
    /// value that is not a choice.
    pub fn sample_period(&self) -> rusqlite::Result<Option<SamplePeriod>> {
        self.period(SAMPLE_PERIOD, SamplePeriod::parse)
    }

    /// The Minute period of the file, as `sample_period`.
    pub fn minute_period(&self) -> rusqlite::Result<Option<MinutePeriod>> {
        self.period(MINUTE_PERIOD, MinutePeriod::parse)
    }

    fn period<T: Default>(
        &self,
        key: &str,
        parse: fn(&str) -> Option<T>,
    ) -> rusqlite::Result<Option<T>> {
        let stored = self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                Ok(row.get_ref(0)?.as_str().ok().and_then(parse))
            })
            .optional()?;
        Ok(stored.unwrap_or_else(|| Some(T::default())))
    }

    pub fn set_sample_period(&self, period: SamplePeriod) -> rusqlite::Result<()> {
        self.set_meta(SAMPLE_PERIOD, period.text())
    }

    pub fn set_minute_period(&self, period: MinutePeriod) -> rusqlite::Result<()> {
        self.set_meta(MINUTE_PERIOD, period.text())
    }

    fn set_meta(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
                [key, value],
            )
            .map(|_| ())
    }

    /// Write the default of each period key that the file does not hold.
    pub fn write_default_periods(&self) -> rusqlite::Result<()> {
        self.conn
            .execute(
                "INSERT OR IGNORE INTO meta (key, value) VALUES (?1, ?2), (?3, ?4)",
                [
                    SAMPLE_PERIOD,
                    SamplePeriod::default().text(),
                    MINUTE_PERIOD,
                    MinutePeriod::default().text(),
                ],
            )
            .map(|_| ())
    }

    /// Write samples and minute rows in one transaction.
    pub fn write_batch(
        &mut self,
        samples: &[SampleRow],
        minutes: &[MinuteRow],
    ) -> rusqlite::Result<()> {
        let tx = self.conn.transaction()?;
        let mut ids = std::mem::take(&mut self.series);
        {
            let mut insert_sample = tx.prepare_cached(
                "INSERT OR REPLACE INTO samples (series, t, value) VALUES (?1, ?2, ?3)",
            )?;
            for sample in samples {
                let id = series_id(&tx, &mut ids, &sample.sensor, &sample.unit)?;
                insert_sample.execute(params![id, sample.t, sample.value])?;
            }
            let mut insert_minute = tx.prepare_cached(
                "INSERT OR REPLACE INTO minutes (series, t, mean, min, max, n)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for minute in minutes {
                let id = series_id(&tx, &mut ids, &minute.sensor, &minute.unit)?;
                insert_minute.execute(params![
                    id,
                    minute.t,
                    minute.mean,
                    minute.min,
                    minute.max,
                    minute.n
                ])?;
            }
        }
        let committed = tx.commit();
        // A failed commit can leave ids for rows that were rolled back: start from the table again.
        self.series = if committed.is_ok() {
            ids
        } else {
            HashMap::new()
        };
        committed
    }

    /// The `(t, value)` rows of one sensor in `from..=to`, oldest first.
    pub fn samples(
        &self,
        sensor: &str,
        from: i64,
        to: i64,
    ) -> rusqlite::Result<Vec<(i64, Option<f64>)>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT t, value FROM samples
             WHERE series = (SELECT id FROM series WHERE sensor = ?1) AND t BETWEEN ?2 AND ?3
             ORDER BY t",
        )?;
        statement
            .query_map(params![sensor, from, to], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect()
    }

    /// The minute rows of one sensor in `from..=to`, oldest first.
    pub fn minutes(&self, sensor: &str, from: i64, to: i64) -> rusqlite::Result<Vec<MinuteRow>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT s.sensor, s.unit, m.t, m.mean, m.min, m.max, m.n
             FROM minutes m JOIN series s ON s.id = m.series
             WHERE s.sensor = ?1 AND m.t BETWEEN ?2 AND ?3 ORDER BY m.t",
        )?;
        statement
            .query_map(params![sensor, from, to], |row| {
                Ok(MinuteRow {
                    sensor: row.get(0)?,
                    unit: row.get(1)?,
                    t: row.get(2)?,
                    mean: row.get(3)?,
                    min: row.get(4)?,
                    max: row.get(5)?,
                    n: row.get(6)?,
                })
            })?
            .collect()
    }

    /// The time of the first sample of a sensor in `from..=to`.
    pub(super) fn first_sample(
        &self,
        sensor: &str,
        from: i64,
        to: i64,
    ) -> rusqlite::Result<Option<i64>> {
        self.first_time(
            "SELECT t FROM samples
             WHERE series = (SELECT id FROM series WHERE sensor = ?1) AND t BETWEEN ?2 AND ?3
             ORDER BY t LIMIT 1",
            sensor,
            from,
            to,
        )
    }

    /// The start of the first minute row of a sensor in `from..=to`.
    pub(super) fn first_minute(
        &self,
        sensor: &str,
        from: i64,
        to: i64,
    ) -> rusqlite::Result<Option<i64>> {
        self.first_time(
            "SELECT t FROM minutes
             WHERE series = (SELECT id FROM series WHERE sensor = ?1) AND t BETWEEN ?2 AND ?3
             ORDER BY t LIMIT 1",
            sensor,
            from,
            to,
        )
    }

    fn first_time(
        &self,
        sql: &str,
        sensor: &str,
        from: i64,
        to: i64,
    ) -> rusqlite::Result<Option<i64>> {
        self.conn
            .prepare_cached(sql)?
            .query_row(params![sensor, from, to], |row| row.get(0))
            .optional()
    }

    pub(super) fn series_ids(&self) -> rusqlite::Result<Vec<i64>> {
        self.conn
            .prepare_cached("SELECT id FROM series")?
            .query_map([], |row| row.get(0))?
            .collect()
    }

    /// The series of these sensors, or all of them. A sensor that was never recorded has none.
    pub(super) fn series_of(&self, scope: Option<&[String]>) -> rusqlite::Result<Vec<i64>> {
        let Some(sensors) = scope else {
            return self.series_ids();
        };
        let mut statement = self
            .conn
            .prepare_cached("SELECT id FROM series WHERE sensor = ?1")?;
        let mut ids = Vec::new();
        for sensor in sensors {
            ids.extend(
                statement
                    .query_row([sensor], |row| row.get::<_, i64>(0))
                    .optional()?,
            );
        }
        Ok(ids)
    }

    /// Empty `samples` and `minutes`, and `notes` when asked. Returns the deleted rows of each
    /// table. `series` keeps its rows: a second app process holds their ids.
    pub(super) fn delete_all(&self, with_notes: bool) -> rusqlite::Result<(u64, u64, u64)> {
        let tx = self.conn.unchecked_transaction()?;
        let samples = tx.execute("DELETE FROM samples", [])?;
        let minutes = tx.execute("DELETE FROM minutes", [])?;
        let notes = if with_notes {
            tx.execute("DELETE FROM notes", [])?
        } else {
            0
        };
        tx.commit()?;
        Ok((samples as u64, minutes as u64, notes as u64))
    }

    /// The bytes of the file and the bytes of its free pages, from the header of the file.
    pub fn page_sizes(&self) -> rusqlite::Result<(u64, u64)> {
        let number = |name| {
            self.conn
                .pragma_query_value(None, name, |row| row.get::<_, i64>(0))
                .map(|value| value as u64)
        };
        let page = number("page_size")?;
        Ok((
            number("page_count")? * page,
            number("freelist_count")? * page,
        ))
    }

    /// The bytes of the pages that hold rows.
    pub fn used_bytes(&self) -> rusqlite::Result<u64> {
        let (file, free) = self.page_sizes()?;
        Ok(file - free)
    }

    /// Give the free pages back to the disk.
    pub fn compact(&self) -> rusqlite::Result<()> {
        self.conn.pragma_update(None, "temp_store", "FILE")?;
        self.conn.execute_batch("VACUUM")?;
        // A reader can hold the WAL file longer than the busy timeout. The row of the result says
        // so, and a later write ends the checkpoint.
        self.conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
    }

    /// A version 1 file has no table `notes`.
    pub(super) fn has_notes(&self) -> rusqlite::Result<bool> {
        self.conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'notes'",
            [],
            |row| row.get(0),
        )
    }

    pub(super) fn note_count(&self) -> rusqlite::Result<u64> {
        if !self.has_notes()? {
            return Ok(0);
        }
        self.conn
            .query_row("SELECT count(*) FROM notes", [], |row| row.get::<_, i64>(0))
            .map(|count| count as u64)
    }

    pub(super) fn add_note(&self, t: i64, text: &str) -> rusqlite::Result<usize> {
        self.conn.execute(
            "INSERT INTO notes (t, text) VALUES (?1, ?2)",
            params![t, text],
        )
    }

    /// The time of a Note does not change.
    pub(super) fn edit_note(&self, id: i64, text: &str) -> rusqlite::Result<usize> {
        self.conn.execute(
            "UPDATE notes SET text = ?2 WHERE id = ?1",
            params![id, text],
        )
    }

    pub(super) fn delete_note(&self, id: i64) -> rusqlite::Result<usize> {
        self.conn.execute("DELETE FROM notes WHERE id = ?1", [id])
    }

    /// The unit of a sensor series, `None` for a sensor that was never recorded.
    pub fn series_unit(&self, sensor: &str) -> rusqlite::Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT unit FROM series WHERE sensor = ?1",
                [sensor],
                |row| row.get(0),
            )
            .optional()
    }

    pub fn count(&self, table: &str) -> rusqlite::Result<i64> {
        let sql = match table {
            "samples" => "SELECT count(*) FROM samples",
            "minutes" => "SELECT count(*) FROM minutes",
            other => panic!("no history table {other}"),
        };
        self.conn.query_row(sql, [], |row| row.get(0))
    }
}

/// The schema version of a file. `None`: the file has no table `meta`.
fn stored_version(conn: &Connection) -> rusqlite::Result<Option<u32>> {
    let tables: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'meta'",
        [],
        |row| row.get(0),
    )?;
    if tables == 0 {
        return Ok(None);
    }
    let version = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |row| {
                row.get::<_, String>(0)?.parse().map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })
            },
        )
        .optional()?;
    // The first version of the app wrote the table and its version in two steps.
    Ok(Some(version.unwrap_or(1)))
}

fn series_id(
    tx: &rusqlite::Transaction<'_>,
    ids: &mut HashMap<String, i64>,
    sensor: &str,
    unit: &str,
) -> rusqlite::Result<i64> {
    if let Some(id) = ids.get(sensor) {
        return Ok(*id);
    }
    let existing: Option<i64> = tx
        .query_row("SELECT id FROM series WHERE sensor = ?1", [sensor], |row| {
            row.get(0)
        })
        .optional()?;
    let id = match existing {
        Some(id) => id,
        None => {
            tx.execute(
                "INSERT INTO series (sensor, unit) VALUES (?1, ?2)",
                [sensor, unit],
            )?;
            tx.last_insert_rowid()
        }
    };
    ids.insert(sensor.to_owned(), id);
    Ok(id)
}
