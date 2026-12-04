/// The health check search failed (Go serveHealthz "not ready: %v").
#[derive(Debug, thiserror::Error)]
#[error("not ready")]
pub(crate) struct HealthError(#[from] zoekt_index::SearchError);
