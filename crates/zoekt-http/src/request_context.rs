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
