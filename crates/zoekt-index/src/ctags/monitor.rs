//! Progress and stuck-file logging for symbol analysis (Go index monitor).

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::duration::NanoDuration;
use crate::file_match::FileName;

/// How long one document may run before it is reported as stuck. Each later
/// report waits twice as long.
const REPORT_STUCK: Duration = Duration::from_secs(10);

/// How often overall progress is logged.
const REPORT_STATUS: Duration = Duration::from_secs(60);

/// The per-file ctags timeout, for the timeout log line.
const PARSE_TIMEOUT: Duration = Duration::from_secs(60);

/// Watches the symbol analysis of one shard from a background thread.
#[derive(Debug)]
pub(crate) struct Monitor {
    state: Arc<Mutex<MonitorState>>,
    watcher: Watcher,
}

#[derive(Debug)]
enum Watcher {
    Running {
        done: Sender<()>,
        thread: JoinHandle<()>,
    },
    Stopped,
}

#[derive(Debug)]
enum Activity {
    Idle,
    Parsing(MonitoredDocument),
}

#[derive(Debug)]
struct MonitorState {
    start: Instant,
    last_update: Instant,
    total_size: usize,
    total_symbols: usize,
    current: Activity,
}

#[derive(Debug)]
struct MonitoredDocument {
    name: FileName,
    size: usize,
    start: Instant,
    stuck_count: u32,
}

/// How the parse of one document ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParseEnd {
    Symbols(usize),
    TimedOut,
}

impl Monitor {
    pub(crate) fn start() -> Monitor {
        let now = Instant::now();
        let state = Arc::new(Mutex::new(MonitorState {
            start: now,
            last_update: now,
            total_size: 0,
            total_symbols: 0,
            current: Activity::Idle,
        }));
        let (done, stop) = mpsc::channel();
        let watched = Arc::clone(&state);
        let thread = thread::spawn(move || {
            let mut next_stuck = Instant::now() + REPORT_STUCK / 2;
            let mut next_status = Instant::now() + REPORT_STATUS;
            loop {
                let wait = next_stuck
                    .min(next_status)
                    .saturating_duration_since(Instant::now());
                match stop.recv_timeout(wait) {
                    Ok(()) | Err(RecvTimeoutError::Disconnected) => {
                        let state = watched.lock().unwrap_or_else(PoisonError::into_inner);
                        tracing::info!(
                            duration = %truncated(state.start.elapsed()),
                            symbols = state.total_symbols,
                            size_bytes = state.total_size,
                            "symbol analysis finished for shard"
                        );
                        return;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                }
                let now = Instant::now();
                if now >= next_stuck {
                    // Sampled at half the reporting interval.
                    next_stuck = now + REPORT_STUCK / 2;
                    let mut state = watched.lock().unwrap_or_else(PoisonError::into_inner);
                    let running = Duration::from_secs(
                        now.saturating_duration_since(state.last_update).as_secs(),
                    );
                    if let Activity::Parsing(document) = &mut state.current {
                        let factor = 1u32.checked_shl(document.stuck_count).unwrap_or(u32::MAX);
                        if running >= REPORT_STUCK.saturating_mul(factor) {
                            document.stuck_count += 1;
                            tracing::warn!(
                                file = %document.name,
                                size_bytes = document.size,
                                duration = %NanoDuration::from(running),
                                "symbol analysis for document is still running"
                            );
                        }
                    }
                }
                if now >= next_status {
                    next_status = now + REPORT_STATUS;
                    let state = watched.lock().unwrap_or_else(PoisonError::into_inner);
                    tracing::debug!(
                        duration = %truncated(now.saturating_duration_since(state.start)),
                        symbols = state.total_symbols,
                        size_bytes = state.total_size,
                        "symbol analysis still running for shard"
                    );
                }
            }
        });
        Monitor {
            state,
            watcher: Watcher::Running { done, thread },
        }
    }

    pub(crate) fn begin(&self, name: &FileName, size: usize) {
        let now = Instant::now();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.last_update = now;
        state.current = Activity::Parsing(MonitoredDocument {
            name: name.clone(),
            size,
            start: now,
            stuck_count: 0,
        });
    }

    pub(crate) fn end(&self, outcome: ParseEnd) {
        let now = Instant::now();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.last_update = now;
        let symbols = match outcome {
            ParseEnd::Symbols(symbols) => symbols,
            ParseEnd::TimedOut => 0,
        };
        state.total_symbols += symbols;
        let Activity::Parsing(document) = std::mem::replace(&mut state.current, Activity::Idle)
        else {
            return;
        };
        state.total_size += document.size;
        match outcome {
            ParseEnd::TimedOut => tracing::warn!(
                file = %document.name,
                parser = "universal",
                duration = %truncated(now.saturating_duration_since(document.start)),
                timeout = %NanoDuration::from(PARSE_TIMEOUT),
                size_bytes = document.size,
                "skipping symbol analysis after timeout"
            ),
            ParseEnd::Symbols(symbols) if document.stuck_count > 0 => tracing::info!(
                file = %document.name,
                size_bytes = document.size,
                symbols,
                "symbol analysis for document is done"
            ),
            ParseEnd::Symbols(_) => {}
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        if let Watcher::Running { done, thread } =
            std::mem::replace(&mut self.watcher, Watcher::Stopped)
        {
            let _ = done.send(());
            let _ = thread.join();
        }
    }
}

/// A duration truncated to whole seconds, printed as Go prints durations.
fn truncated(duration: Duration) -> NanoDuration {
    NanoDuration::from(Duration::from_secs(duration.as_secs()))
}
