//! The work of the history service thread: record the sensor events and answer the requests of the
//! app window. The caller gives the events and the clock, so a test needs no thread.

use std::sync::{Arc, Mutex};

use super::prefs::HistoryPrefs;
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

pub struct HistoryService {
    /// The text of the error when the database did not open.
    writer: Result<HistoryWriter, String>,
    prefs: Arc<Mutex<HistoryPrefs>>,
    requests: HistoryRequests,
    state: AppState,
    /// The time of the newest Sample, in Unix seconds.
    newest: Option<i64>,
}

impl HistoryService {
    pub fn new(
        open: Result<HistoryDb, OpenError>,
        prefs: Arc<Mutex<HistoryPrefs>>,
        requests: HistoryRequests,
    ) -> Self {
        Self {
            writer: open
                .map(HistoryWriter::new)
                .map_err(|error| error.to_string()),
            prefs,
            requests,
            state: AppState::default(),
            newest: None,
        }
    }

    /// Record the event, answer the waiting requests, and write what is due. `clock_s` is the
    /// clock in Unix seconds.
    pub fn step(&mut self, input: StepInput<'_>, clock_s: i64) {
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
            let reply = self.answer(message.request, now, clock_s);
            // The guard goes first: the window reads the state of the operation at the reply.
            drop(message.guard);
            let _ = message.reply.send(reply);
        }
        if let Ok(writer) = &mut self.writer
            && let Err(error) = writer.tick(now)
        {
            eprintln!("nicecooling: history write: {error}");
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

    fn answer(&mut self, request: HistoryRequest, now: i64, clock_s: i64) -> HistoryReply {
        let writer = self.writer.as_mut().map_err(|error| error.clone())?;
        let (samples, minutes, notes) = match request {
            HistoryRequest::SetSamplePeriod(period) => writer
                .db()
                .set_sample_period(period)
                .and_then(|()| writer.prune_now(now))
                .map(rows),
            HistoryRequest::SetMinutePeriod(period) => writer
                .db()
                .set_minute_period(period)
                .and_then(|()| writer.prune_now(now))
                .map(rows),
            HistoryRequest::DeleteRange { range, scope } => writer
                .delete_range(range, scope)
                .map(|(samples, minutes)| (samples, minutes, 0)),
            // The clock, and not the time of the newest sample: older samples can still wait.
            HistoryRequest::DeleteAll { notes } => writer.delete_all(notes, clock_s),
        }
        .map_err(|error| error.to_string())?;
        Ok(Done {
            samples,
            minutes,
            notes,
            ..Done::default()
        })
    }
}

fn rows((samples, minutes): (usize, usize)) -> (u64, u64, u64) {
    (samples as u64, minutes as u64, 0)
}
