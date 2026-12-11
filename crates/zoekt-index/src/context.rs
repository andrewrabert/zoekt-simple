//! Go's `context.Context` as far as search uses it: cancellation, deadlines
//! and the health-check marker.

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use crate::duration::NanoDuration;

/// A cancellable search scope with an optional deadline (Go `context.Context`).
///
/// Cloning shares the scope; `with_*` derive a child that ends when its
/// parent ends.
#[derive(Debug, Clone)]
pub struct SearchContext {
    node: std::sync::Arc<ContextNode>,
}

#[derive(Debug)]
struct ContextNode {
    err: std::sync::OnceLock<ContextError>,
    deadline: Deadline,
    purpose: SearchPurpose,
    parent: ContextParent,
}

/// Why a search runs; health checks bypass the scheduler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchPurpose {
    Query,
    HealthCheck,
}

/// When a context expires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deadline {
    Unbounded,
    At(std::time::Instant),
}

#[derive(Debug, Clone)]
enum ContextParent {
    Background,
    Derived(std::sync::Arc<ContextNode>),
}

/// Why a context ended (Go `context.Canceled` / `context.DeadlineExceeded`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ContextError {
    #[error("canceled")]
    Canceled,
    #[error("deadline exceeded")]
    DeadlineExceeded,
}

impl SearchContext {
    /// The root context: never canceled, no deadline (Go `context.Background()`).
    pub fn background() -> SearchContext {
        SearchContext {
            node: Arc::new(ContextNode {
                err: OnceLock::new(),
                deadline: Deadline::Unbounded,
                purpose: SearchPurpose::Query,
                parent: ContextParent::Background,
            }),
        }
    }

    /// A child that can be canceled on its own (Go `context.WithCancel`).
    pub fn with_cancel(&self) -> SearchContext {
        self.derive(self.node.deadline, self.node.purpose)
    }

    /// A child that expires after `timeout`, or earlier if this context does
    /// (Go `context.WithTimeout`). A non-positive timeout has already expired.
    pub fn with_timeout(&self, timeout: NanoDuration) -> SearchContext {
        let now = Instant::now();
        let own = match u64::try_from(timeout.0) {
            Ok(nanos) if nanos > 0 => now
                .checked_add(std::time::Duration::from_nanos(nanos))
                .map_or(Deadline::Unbounded, Deadline::At),
            _ => Deadline::At(now),
        };
        self.derive(self.node.deadline.earlier(own), self.node.purpose)
    }

    /// A child marked as a health check; it bypasses the scheduler.
    pub fn with_health_check(&self) -> SearchContext {
        self.derive(self.node.deadline, SearchPurpose::HealthCheck)
    }

    /// Cancels this context and its children. A context that already ended
    /// keeps its first cause.
    pub fn cancel(&self) {
        if self.node.check().is_ok() {
            // A concurrent cancel or deadline may have won; the first cause stays.
            let _ = self.node.err.set(ContextError::Canceled);
        }
    }

    pub fn deadline(&self) -> Deadline {
        self.node.deadline
    }

    /// Go `ctx.Err()`: why this context ended, if it has.
    pub fn check(&self) -> Result<(), ContextError> {
        self.node.check()
    }

    pub(crate) fn purpose(&self) -> SearchPurpose {
        self.node.purpose
    }

    fn derive(&self, deadline: Deadline, purpose: SearchPurpose) -> SearchContext {
        SearchContext {
            node: Arc::new(ContextNode {
                err: OnceLock::new(),
                deadline,
                purpose,
                parent: ContextParent::Derived(Arc::clone(&self.node)),
            }),
        }
    }
}

impl ContextNode {
    fn check(&self) -> Result<(), ContextError> {
        if let Some(err) = self.err.get() {
            return Err(*err);
        }
        if let Deadline::At(at) = self.deadline
            && Instant::now() >= at
        {
            return Err(self.end(ContextError::DeadlineExceeded));
        }
        if let ContextParent::Derived(parent) = &self.parent
            && let Err(err) = parent.check()
        {
            return Err(self.end(err));
        }
        Ok(())
    }

    /// Records the cause once; returns the cause that won.
    fn end(&self, cause: ContextError) -> ContextError {
        *self.err.get_or_init(|| cause)
    }
}

impl Deadline {
    fn earlier(self, other: Deadline) -> Deadline {
        match (self, other) {
            (Deadline::Unbounded, other) => other,
            (this, Deadline::Unbounded) => this,
            (Deadline::At(a), Deadline::At(b)) => Deadline::At(a.min(b)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_never_ends() {
        let root = SearchContext::background();
        assert_eq!(root.check(), Ok(()));
        assert_eq!(root.deadline(), Deadline::Unbounded);
        assert_eq!(root.purpose(), SearchPurpose::Query);
    }

    #[test]
    fn canceling_a_child_leaves_the_parent_running() {
        let parent = SearchContext::background().with_cancel();
        let child = parent.with_cancel();
        child.cancel();
        assert_eq!(child.check(), Err(ContextError::Canceled));
        assert_eq!(parent.check(), Ok(()));
    }

    #[test]
    fn canceling_a_parent_ends_its_children() {
        let parent = SearchContext::background().with_cancel();
        let grandchild = parent.with_cancel().with_health_check();
        parent.cancel();
        assert_eq!(grandchild.check(), Err(ContextError::Canceled));
    }

    #[test]
    fn clones_share_cancellation() {
        let ctx = SearchContext::background().with_cancel();
        let clone = ctx.clone();
        clone.cancel();
        assert_eq!(ctx.check(), Err(ContextError::Canceled));
    }

    #[test]
    fn non_positive_timeouts_have_already_expired() {
        let root = SearchContext::background();
        assert_eq!(
            root.with_timeout(NanoDuration(0)).check(),
            Err(ContextError::DeadlineExceeded)
        );
        assert_eq!(
            root.with_timeout(NanoDuration(-5)).check(),
            Err(ContextError::DeadlineExceeded)
        );
    }

    #[test]
    fn expired_parent_deadline_ends_children() {
        let expired = SearchContext::background().with_timeout(NanoDuration(0));
        let child = expired.with_cancel();
        assert_eq!(child.check(), Err(ContextError::DeadlineExceeded));
    }

    #[test]
    fn child_timeout_cannot_outlive_its_parent() {
        let hour = NanoDuration(3_600_000_000_000);
        let parent = SearchContext::background().with_timeout(hour);
        let child = parent.with_timeout(NanoDuration(2 * hour.0));
        assert_eq!(child.deadline(), parent.deadline());
        assert_eq!(child.check(), Ok(()));
    }

    #[test]
    fn shorter_child_timeout_sets_an_earlier_deadline() {
        let hour = NanoDuration(3_600_000_000_000);
        let parent = SearchContext::background().with_timeout(hour);
        let child = parent.with_timeout(NanoDuration(1_000_000_000));
        let (Deadline::At(parent_at), Deadline::At(child_at)) =
            (parent.deadline(), child.deadline())
        else {
            panic!("both contexts have deadlines");
        };
        assert!(child_at < parent_at);
    }

    #[test]
    fn first_cause_sticks_after_cancel() {
        let expired = SearchContext::background().with_timeout(NanoDuration(0));
        expired.cancel();
        assert_eq!(expired.check(), Err(ContextError::DeadlineExceeded));
    }

    #[test]
    fn health_check_purpose_is_inherited() {
        let check = SearchContext::background().with_health_check();
        assert_eq!(check.purpose(), SearchPurpose::HealthCheck);
        assert_eq!(check.with_cancel().purpose(), SearchPurpose::HealthCheck);
        assert_eq!(
            check.with_timeout(NanoDuration(1_000_000_000)).purpose(),
            SearchPurpose::HealthCheck
        );
    }

    #[test]
    fn errors_display_like_go() {
        assert_eq!(ContextError::Canceled.to_string(), "canceled");
        assert_eq!(
            ContextError::DeadlineExceeded.to_string(),
            "deadline exceeded"
        );
    }
}
