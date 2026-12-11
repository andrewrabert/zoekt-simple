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

#[cfg(test)]
mod tests {
    use super::*;

    fn refresh(name: &str) -> Request {
        Request::Refresh(zoekt_git::GitDir::from(std::path::PathBuf::from(name)))
    }

    #[tokio::test]
    async fn high_priority_requests_are_dequeued_first() {
        let (sender, mut receiver) = QueueSender::channel();
        let shutdown = CancellationToken::new();
        sender.push_low(refresh("low-1"));
        sender.push_low(refresh("low-2"));
        sender.push_high(refresh("high")).unwrap();
        assert_eq!(
            receiver.next(&shutdown).await,
            Dequeued::Request(refresh("high"))
        );
        assert_eq!(
            receiver.next(&shutdown).await,
            Dequeued::Request(refresh("low-1"))
        );
        assert_eq!(
            receiver.next(&shutdown).await,
            Dequeued::Request(refresh("low-2"))
        );
    }

    #[tokio::test]
    async fn a_reindex_request_carries_its_repo_and_task() {
        let (sender, mut receiver) = QueueSender::channel();
        let request = Request::Reindex {
            repo: RepoPath::from("h/o/r".to_owned()),
            dir: zoekt_git::GitDir::from(std::path::PathBuf::from("/data/repos/h/o/r.git")),
            task: TaskId::from("task-1".to_owned()),
        };
        sender.push_high(request.clone()).unwrap();
        assert_eq!(
            receiver.next(&CancellationToken::new()).await,
            Dequeued::Request(request)
        );
    }

    #[test]
    fn a_full_high_priority_queue_rejects_requests() {
        let (sender, _receiver) = QueueSender::channel();
        for n in 0..HIGH_CAPACITY {
            sender.push_high(refresh(&format!("r{n}"))).unwrap();
        }
        assert_eq!(sender.push_high(refresh("overflow")), Err(QueueFull));
        assert_eq!(QueueFull.to_string(), "index queue full");
    }

    #[test]
    fn a_closed_queue_rejects_high_priority_requests() {
        let (sender, receiver) = QueueSender::channel();
        drop(receiver);
        assert_eq!(sender.push_high(refresh("r")), Err(QueueFull));
        // Low-priority requests are dropped silently.
        sender.push_low(refresh("r"));
    }

    #[tokio::test]
    async fn a_full_low_priority_queue_drops_requests_silently() {
        let (sender, mut receiver) = QueueSender::channel();
        for n in 0..=LOW_CAPACITY {
            sender.push_low(refresh(&format!("r{n}")));
        }
        let shutdown = CancellationToken::new();
        shutdown.cancel();
        let mut received = Vec::new();
        while let Dequeued::Request(request) = receiver.next(&shutdown).await {
            received.push(request);
        }
        assert_eq!(received.len(), LOW_CAPACITY);
        assert_eq!(received.first(), Some(&refresh("r0")));
        assert_eq!(
            received.last(),
            Some(&refresh(&format!("r{}", LOW_CAPACITY - 1)))
        );
    }

    #[tokio::test]
    async fn shutdown_ends_a_wait_on_empty_queues() {
        let (_sender, mut receiver) = QueueSender::channel();
        let shutdown = CancellationToken::new();
        shutdown.cancel();
        assert_eq!(receiver.next(&shutdown).await, Dequeued::Shutdown);
    }

    #[tokio::test]
    async fn waiting_requests_win_over_shutdown() {
        let (sender, mut receiver) = QueueSender::channel();
        sender.push_low(refresh("low"));
        let shutdown = CancellationToken::new();
        shutdown.cancel();
        assert_eq!(
            receiver.next(&shutdown).await,
            Dequeued::Request(refresh("low"))
        );
        assert_eq!(receiver.next(&shutdown).await, Dequeued::Shutdown);
    }

    #[tokio::test]
    async fn a_queue_without_senders_waits_for_shutdown() {
        let (sender, mut receiver) = QueueSender::channel();
        drop(sender);
        let shutdown = CancellationToken::new();
        let waiting = tokio::time::timeout(
            std::time::Duration::from_millis(20),
            receiver.next(&shutdown),
        )
        .await;
        assert!(waiting.is_err(), "next returned {waiting:?}");
        shutdown.cancel();
        assert_eq!(receiver.next(&shutdown).await, Dequeued::Shutdown);
    }

    #[tokio::test]
    async fn a_request_pushed_while_waiting_is_delivered() {
        let (sender, mut receiver) = QueueSender::channel();
        let shutdown = CancellationToken::new();
        let pusher = tokio::spawn(async move {
            tokio::task::yield_now().await;
            sender.push_low(refresh("late"));
            sender
        });
        assert_eq!(
            receiver.next(&shutdown).await,
            Dequeued::Request(refresh("late"))
        );
        drop(pusher.await.unwrap());
    }
}
