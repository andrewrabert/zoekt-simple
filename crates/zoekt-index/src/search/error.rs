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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_each_cause() {
        assert_eq!(
            SearchError::from(ContextError::Canceled).to_string(),
            "canceled"
        );
        assert_eq!(
            SearchError::from(ContextError::DeadlineExceeded).to_string(),
            "deadline exceeded"
        );
        assert_eq!(
            SearchError::Overloaded.to_string(),
            "search rejected because the server is overloaded"
        );
        assert_eq!(
            SearchError::from(ListFieldError::Unknown(9)).to_string(),
            "unknown repository list field 9"
        );
        assert_eq!(
            SearchError::from(MatchTreeError::UnresolvedTypeRepo).to_string(),
            "type:repo must be resolved before searching a shard"
        );
    }

    #[test]
    fn converts_from_component_errors() {
        assert!(matches!(
            SearchError::from(ContextError::Canceled),
            SearchError::Context(ContextError::Canceled)
        ));
        assert!(matches!(
            SearchError::from(ListFieldError::MinimalNoLongerSupported),
            SearchError::ListField(ListFieldError::MinimalNoLongerSupported)
        ));
        assert!(matches!(
            SearchError::from(MatchTreeError::NilQuery),
            SearchError::MatchTree(MatchTreeError::NilQuery)
        ));
    }
}
