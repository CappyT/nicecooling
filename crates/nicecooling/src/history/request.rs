//! The requests of the app window to the history service thread, the only writer of `history.db`.
//! One request gets one reply.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use super::delete::HistoryRange;
use super::prefs::{MinutePeriod, SamplePeriod};

#[derive(Clone, Debug, PartialEq)]
pub enum HistoryRequest {
    /// Write the period. Then delete the Samples from before `delete_before`, a Unix time: the
    /// user confirmed the number of these rows. `None` deletes no row.
    SetSamplePeriod {
        period: SamplePeriod,
        delete_before: Option<i64>,
    },
    /// As `SetSamplePeriod`, for the Minute rows.
    SetMinutePeriod {
        period: MinutePeriod,
        delete_before: Option<i64>,
    },
    /// Delete the rows of a range.
    DeleteRange {
        range: HistoryRange,
        /// The sensors, or `None` for all.
        scope: Option<Vec<String>>,
    },
    /// Delete every sample and every minute row, and the Notes when `notes` is on.
    DeleteHistory {
        notes: bool,
    },
    /// The requests for a Note have no guard.
    AddNote {
        t: i64,
        text: String,
    },
    EditNote {
        id: i64,
        text: String,
    },
    DeleteNote {
        id: i64,
    },
}

/// The error of a request that no thread answers.
pub const NOT_RUNNING: &str = "the history service does not run";

/// The rows that a request removed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Done {
    pub samples: u64,
    pub minutes: u64,
    pub notes: u64,
    /// Why the file kept its size after the delete.
    pub not_compacted: Option<String>,
}

pub type HistoryReply = Result<Done, String>;

/// The one history operation that runs. The drop of the guard ends it.
#[derive(Debug)]
pub struct OperationGuard(Arc<AtomicBool>);

impl Drop for OperationGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub(super) struct Message {
    pub request: HistoryRequest,
    pub guard: Option<OperationGuard>,
    pub reply: Sender<HistoryReply>,
}

/// The receiving end, for the service thread.
pub struct HistoryRequests {
    inbox: Receiver<Message>,
    store_error: Arc<Mutex<Option<String>>>,
}

impl HistoryRequests {
    pub(super) fn next(&self) -> Option<Message> {
        self.inbox.try_recv().ok()
    }

    /// Why the database does not open. `None`: it is open.
    pub(super) fn set_store_error(&self, error: Option<String>) {
        *self.store_error.lock().unwrap_or_else(|e| e.into_inner()) = error;
    }
}

/// The sending end, for the app window.
#[derive(Clone)]
pub struct HistoryHandle {
    requests: Sender<Message>,
    busy: Arc<AtomicBool>,
    store_error: Arc<Mutex<Option<String>>>,
}

impl HistoryHandle {
    pub fn channel() -> (Self, HistoryRequests) {
        let (requests, inbox) = mpsc::channel();
        let handle = Self {
            requests,
            busy: Arc::new(AtomicBool::new(false)),
            store_error: Arc::default(),
        };
        let store_error = handle.store_error.clone();
        (handle, HistoryRequests { inbox, store_error })
    }

    /// Why the service thread records nothing: the database does not open.
    pub fn store_error(&self) -> Option<String> {
        self.store_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Start a history operation. `None` while another one runs.
    pub fn begin(&self) -> Option<OperationGuard> {
        let free = !self.busy.swap(true, Ordering::AcqRel);
        free.then(|| OperationGuard(self.busy.clone()))
    }

    pub fn busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }

    /// Send a request. The service thread drops `guard` before it replies.
    pub fn send(
        &self,
        request: HistoryRequest,
        guard: Option<OperationGuard>,
    ) -> Receiver<HistoryReply> {
        let (reply, answer) = mpsc::channel();
        let message = Message {
            request,
            guard,
            reply,
        };
        if let Err(mpsc::SendError(message)) = self.requests.send(message) {
            drop(message.guard);
            let _ = message.reply.send(Err(NOT_RUNNING.to_owned()));
        }
        answer
    }
}
