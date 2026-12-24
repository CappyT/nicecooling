//! The work of the history service thread: record the sensor events and answer the requests of the
//! app window. The caller gives the events and the clock, so a test needs no thread.

use std::path::Path;
use std::sync::{Arc, Mutex};

use super::delete::{MIN_FREE_BYTES, has_space_to_compact, should_compact};
use super::notes::{MAX_NOTES, note_text};
use super::prefs::HistoryPrefs;
use super::prune::{Clock, PruneSchedule, prune};
use super::request::{Done, HistoryReply, HistoryRequest, HistoryRequests};
use super::{HistoryDb, HistoryWriter, OpenError};
use crate::model::{AppState, DaemonEvent, FLAG_NO_VALUE};

pub enum StepInput<'a> {
    Event(&'a DaemonEvent),
    /// A wait of 1 s ended with no event.
    NoEvent,
    /// The event channel dropped its oldest events. Newer ones still wait.
    Lost,
}

/// Seconds between two tries to open a database that did not open.
const OPEN_RETRY_S: i64 = 60;

type Open = Box<dyn FnMut() -> Result<HistoryDb, OpenError> + Send>;
type FreeSpace = Box<dyn Fn(&Path) -> std::io::Result<u64> + Send>;
type Compact = Box<dyn Fn(&HistoryDb) -> rusqlite::Result<()> + Send>;

/// When and how a confirmed delete compacts the file.
struct Compaction {
    min_free_bytes: u64,
    /// The free bytes of the disk that holds a path.
    free_space: FreeSpace,
    compact: Compact,
}

impl Compaction {
    /// Compact the file when a compaction gives enough space back. `Some` is the reason why a
    /// compaction that is due did not run.
    fn run(&self, db: &HistoryDb) -> Option<String> {
        self.try_run(db)
            .unwrap_or_else(|error| Some(error.to_string()))
    }

    fn try_run(&self, db: &HistoryDb) -> Result<Option<String>, Box<dyn std::error::Error>> {
        let (file, free) = db.page_sizes()?;
        if !should_compact(file, free, self.min_free_bytes) {
            return Ok(None);
        }
        let used = file - free;
        let disk = (self.free_space)(Path::new(db.connection().path().unwrap_or_default()))?;
        if !has_space_to_compact(disk, used) {
            return Ok(Some(format!(
                "The disk has {} MB of free space. The compaction needs {} MB.",
                disk / 1_000_000,
                (used * 2).div_ceil(1_000_000)
            )));
        }
        (self.compact)(db)?;
        Ok(None)
    }
}

fn free_space(path: &Path) -> std::io::Result<u64> {
    let disk = rustix::fs::statvfs(path)?;
    Ok(disk.f_bavail * disk.f_frsize)
}

pub struct HistoryService {
    /// The text of the error when the database did not open.
    writer: Result<HistoryWriter, String>,
    open: Open,
    /// The monotonic time of the last try to open the database.
    last_open: Option<i64>,
    prefs: Arc<Mutex<HistoryPrefs>>,
    requests: HistoryRequests,
    state: AppState,
    /// The time of the newest Sample, in Unix seconds.
    newest: Option<i64>,
    schedule: PruneSchedule,
    compaction: Compaction,
}

impl HistoryService {
    pub fn new(
        open: impl FnMut() -> Result<HistoryDb, OpenError> + Send + 'static,
        prefs: Arc<Mutex<HistoryPrefs>>,
        requests: HistoryRequests,
    ) -> Self {
        let mut service = Self {
            writer: Err(String::new()),
            open: Box::new(open),
            last_open: None,
            prefs,
            requests,
            state: AppState::default(),
            newest: None,
            schedule: PruneSchedule::default(),
            compaction: Compaction {
                min_free_bytes: MIN_FREE_BYTES,
                free_space: Box::new(free_space),
                compact: Box::new(HistoryDb::compact),
            },
        };
        service.open_store();
        service
    }

    /// The migration runs here, so the caller can be blocked for some seconds.
    fn open_store(&mut self) {
        let opened = (self.open)()
            .map(HistoryWriter::new)
            .map_err(|error| error.to_string());
        if let Err(error) = &opened
            && self.writer.as_ref().err() != Some(error)
        {
            eprintln!("nicecooling: history database: {error}");
        }
        self.requests
            .set_store_error(opened.as_ref().err().cloned());
        self.writer = opened;
    }

    /// Replace the least size of the free pages, the free space of the disk and the compaction,
    /// for a test.
    pub fn with_compaction(
        mut self,
        min_free_bytes: u64,
        free_space: impl Fn(&Path) -> std::io::Result<u64> + Send + 'static,
        compact: impl Fn(&HistoryDb) -> rusqlite::Result<()> + Send + 'static,
    ) -> Self {
        self.compaction = Compaction {
            min_free_bytes,
            free_space: Box::new(free_space),
            compact: Box::new(compact),
        };
        self
    }

    /// Record the event, answer the waiting requests, and write what is due.
    pub fn step(&mut self, input: StepInput<'_>, clock: impl Into<Clock>) {
        let clock = clock.into();
        let clock_s = clock.unix_s;
        let last_open = *self.last_open.get_or_insert(clock.monotonic_s);
        if self.writer.is_err() && clock.monotonic_s - last_open >= OPEN_RETRY_S {
            self.last_open = Some(clock.monotonic_s);
            self.open_store();
        }
        if let Ok(writer) = &mut self.writer {
            let prefs = self.prefs.lock().unwrap_or_else(|e| e.into_inner());
            writer.set_prefs(&prefs);
        }
        if let StepInput::Event(event) = input {
            self.state.apply(event);
            self.record(event);
        }
        // Events can wait for minutes behind a delete. Their own times decide when a minute is
        // complete: with the clock, the minute would close before its Samples arrive.
        let now = match input {
            StepInput::NoEvent => clock_s,
            StepInput::Event(_) | StepInput::Lost => self.newest.unwrap_or(clock_s),
        };
        while let Some(message) = self.requests.next() {
            let reply = self.answer(message.request, clock_s);
            // The guard goes first: the window reads the state of the operation at the reply.
            drop(message.guard);
            let _ = message.reply.send(reply);
        }
        let Ok(writer) = &mut self.writer else {
            return;
        };
        if let Err(error) = writer.tick(now) {
            eprintln!("nicecooling: history write: {error}");
        }
        if self.schedule.due(clock) {
            // A Sample from before the clock was set back does not move the prune ahead.
            match writer.prune_now(now.min(clock_s)) {
                Ok(_) => self.schedule.done(clock),
                Err(error) => eprintln!("nicecooling: history prune: {error}"),
            }
        }
    }

    /// The caller found no waiting event after a step.
    pub fn channel_empty(&mut self) {
        if let Ok(writer) = &mut self.writer {
            writer.channel_empty();
        }
    }

    fn record(&mut self, event: &DaemonEvent) {
        let (Ok(writer), DaemonEvent::Sensors(sample)) = (&mut self.writer, event) else {
            return;
        };
        let t = (sample.time_us / 1_000_000) as i64;
        self.newest = Some(t);
        for (id, value, flags) in &sample.sensors {
            let unit = self
                .state
                .snapshot
                .sensors
                .get(id)
                .map_or("", |s| s.unit.as_str());
            writer.record(t, id, unit, (flags & FLAG_NO_VALUE == 0).then_some(*value));
        }
        for (id, duty, _, _, flags) in &sample.channels {
            writer.record(t, id, "%", (flags & FLAG_NO_VALUE == 0).then_some(*duty));
        }
    }

    fn answer(&mut self, request: HistoryRequest, clock_s: i64) -> HistoryReply {
        let writer = self.writer.as_mut().map_err(|error| error.clone())?;
        // Only a delete that the user confirmed compacts the file.
        let confirmed = match &request {
            HistoryRequest::SetSamplePeriod { delete_before, .. }
            | HistoryRequest::SetMinutePeriod { delete_before, .. } => delete_before.is_some(),
            HistoryRequest::DeleteRange { .. } | HistoryRequest::DeleteHistory { .. } => true,
            HistoryRequest::AddNote { .. }
            | HistoryRequest::EditNote { .. }
            | HistoryRequest::DeleteNote { .. } => false,
        };
        let (samples, minutes, notes) = match request {
            // The key first: when its write fails, no row goes.
            HistoryRequest::SetSamplePeriod {
                period,
                delete_before,
            } => writer
                .db()
                .set_sample_period(period)
                .and_then(|()| prune(writer.db(), delete_before, None))
                .map(rows),
            HistoryRequest::SetMinutePeriod {
                period,
                delete_before,
            } => writer
                .db()
                .set_minute_period(period)
                .and_then(|()| prune(writer.db(), None, delete_before))
                .map(rows),
            HistoryRequest::DeleteRange { range, scope } => writer
                .delete_range(range, scope)
                .map(|(samples, minutes)| (samples, minutes, 0)),
            // The clock, and not the time of the newest sample: older samples can still wait.
            HistoryRequest::DeleteHistory { notes } => writer.delete_all(notes, clock_s),
            HistoryRequest::AddNote { t, text } => {
                let text = note_text(&text).ok_or("the text of the Note is empty")?;
                let count = writer
                    .db()
                    .note_count()
                    .map_err(|error| error.to_string())?;
                if count >= MAX_NOTES as u64 {
                    return Err(format!("{MAX_NOTES} Notes exist"));
                }
                writer.db().add_note(t, &text).map(|_| (0, 0, 0))
            }
            HistoryRequest::EditNote { id, text } => {
                let text = note_text(&text).ok_or("the text of the Note is empty")?;
                writer.db().edit_note(id, &text).map(|_| (0, 0, 0))
            }
            HistoryRequest::DeleteNote { id } => writer
                .db()
                .delete_note(id)
                .map(|notes| (0, 0, notes as u64)),
        }
        .map_err(|error| error.to_string())?;
        Ok(Done {
            samples,
            minutes,
            notes,
            not_compacted: confirmed
                .then(|| self.compaction.run(writer.db()))
                .flatten(),
        })
    }
}

fn rows((samples, minutes): (usize, usize)) -> (u64, u64, u64) {
    (samples as u64, minutes as u64, 0)
}
