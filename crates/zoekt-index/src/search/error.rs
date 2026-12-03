//! Errors a search or list over the live shard set returns.

use crate::{ContextError, ListFieldError, MatchTreeError};

/// Why a search or list over the shard set failed.
#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    #[error(transparent)]
    Context(#[from] ContextError),
    #[error("search rejected because the server is overloaded")]
    Overloaded,
    #[error(transparent)]
    ListField(#[from] ListFieldError),
    #[error(transparent)]
    MatchTree(#[from] MatchTreeError),
}
