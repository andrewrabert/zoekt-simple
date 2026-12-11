/// The health check search failed (Go serveHealthz "not ready: %v").
#[derive(Debug, thiserror::Error)]
#[error("not ready")]
pub(crate) struct HealthError(#[from] zoekt_index::SearchError);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error_chain::ErrorChain;

    #[test]
    fn reports_not_ready_with_the_search_failure_as_cause() {
        let err = HealthError::from(zoekt_index::SearchError::Overloaded);
        assert_eq!(err.to_string(), "not ready");
        assert_eq!(
            ErrorChain(&err).to_string(),
            "not ready: search rejected because the server is overloaded"
        );
    }
}
