use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;
use tokio_util::sync::CancellationToken;

use crate::repos_dir::RepoPath;
use crate::tasks::TaskId;

/// Capacity of the high-priority queue (requests from /api/reindex).
const HIGH_CAPACITY: usize = 16;
/// Capacity of the low-priority queue (periodic fetch and mirror).
const LOW_CAPACITY: usize = 64;

/// A request to index one repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Request {
    /// A periodic fetch or mirror found the repository.
    Refresh(zoekt_git::GitDir),
    /// POST /api/reindex asked for the repository; mirror it first when it
    /// is missing, and report the outcome on the task.
    Reindex {
        repo: RepoPath,
        dir: zoekt_git::GitDir,
        task: TaskId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Dequeued {
    Request(Request),
    Shutdown,
}

/// The sending half of Go's dual-priority Queue.
#[derive(Debug, Clone)]
pub(crate) struct QueueSender {
    high: mpsc::Sender<Request>,
    low: mpsc::Sender<Request>,
}

/// The receiving half of Go's dual-priority Queue.
#[derive(Debug)]
pub(crate) struct QueueReceiver {
    high: mpsc::Receiver<Request>,
    low: mpsc::Receiver<Request>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("index queue full")]
pub(crate) struct QueueFull;

impl QueueSender {
    pub(crate) fn channel() -> (QueueSender, QueueReceiver) {
        let (high_tx, high_rx) = mpsc::channel(HIGH_CAPACITY);
        let (low_tx, low_rx) = mpsc::channel(LOW_CAPACITY);
        (
            QueueSender {
                high: high_tx,
                low: low_tx,
            },
            QueueReceiver {
                high: high_rx,
                low: low_rx,
            },
        )
    }

    /// Go PushHigh: fails when the high-priority queue is full.
    pub(crate) fn push_high(&self, request: Request) -> Result<(), QueueFull> {
        match self.high.try_send(request) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_) | TrySendError::Closed(_)) => Err(QueueFull),
        }
    }

    /// Go PushLow: a full queue drops the request silently.
    pub(crate) fn push_low(&self, request: Request) {
        match self.low.try_send(request) {
            Ok(()) | Err(TrySendError::Full(_) | TrySendError::Closed(_)) => {}
        }
    }
}

impl QueueReceiver {
    /// Go Next: a waiting high-priority request wins; otherwise wait for
    /// either queue or for shutdown.
    pub(crate) async fn next(&mut self, shutdown: &CancellationToken) -> Dequeued {
        if let Ok(request) = self.high.try_recv() {
            return Dequeued::Request(request);
        }
        tokio::select! {
            biased;
            Some(request) = self.high.recv() => Dequeued::Request(request),
            Some(request) = self.low.recv() => Dequeued::Request(request),
            () = shutdown.cancelled() => Dequeued::Shutdown,
            else => Dequeued::Shutdown,
        }
    }
}
