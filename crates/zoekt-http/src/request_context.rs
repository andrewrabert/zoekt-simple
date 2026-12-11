use zoekt_index::SearchContext;

/// The search context of one HTTP request (Go `r.Context()`). Dropping it,
/// which axum does when the client goes away, cancels the searches it runs.
#[derive(Debug)]
pub(crate) struct RequestContext(SearchContext);

impl RequestContext {
    pub(crate) fn new() -> RequestContext {
        RequestContext(SearchContext::background().with_cancel())
    }

    pub(crate) fn context(&self) -> &SearchContext {
        &self.0
    }

    /// Runs blocking search work under this request's context on the blocking
    /// thread pool. A panic in the work is resumed here, so the connection is
    /// dropped without a response, as Go's net/http does for a handler panic.
    pub(crate) async fn run<T>(&self, work: impl FnOnce(&SearchContext) -> T + Send + 'static) -> T
    where
        T: Send + 'static,
    {
        let ctx = self.context().clone();
        match tokio::task::spawn_blocking(move || work(&ctx)).await {
            Ok(value) => value,
            Err(err) => std::panic::resume_unwind(err.into_panic()),
        }
    }
}

impl Drop for RequestContext {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zoekt_index::ContextError;

    #[tokio::test]
    async fn runs_work_with_a_live_context_and_returns_its_value() {
        let request = RequestContext::new();
        let value = request.run(|ctx| ctx.check().map(|()| 42)).await;
        assert_eq!(value, Ok(42));
    }

    #[test]
    fn dropping_the_request_cancels_its_searches() {
        let request = RequestContext::new();
        let ctx = request.context().clone();
        assert_eq!(ctx.check(), Ok(()));
        drop(request);
        assert_eq!(ctx.check(), Err(ContextError::Canceled));
    }

    #[tokio::test]
    #[should_panic(expected = "search work panicked")]
    async fn panicking_work_resumes_the_panic() {
        let request = RequestContext::new();
        request
            .run(|_| -> () { panic!("search work panicked") })
            .await;
    }
}
