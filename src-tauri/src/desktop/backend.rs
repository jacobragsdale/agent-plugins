//! The application layer, as the window reaches it. The use cases are async
//! and do their work on blocking threads, so they keep their own tokio
//! runtime; the window awaits what they return from gpui's executor and never
//! blocks its own thread.

use crate::application::{RuntimeState, WORKER_FAILED};
use gpui::Global;
use std::future::Future;
use std::sync::Arc;

struct Inner {
    runtime: tokio::runtime::Runtime,
    state: Arc<RuntimeState>,
}

#[derive(Clone)]
pub(crate) struct Backend(Arc<Inner>);

impl Global for Backend {}

impl Backend {
    pub(crate) fn new() -> Result<Self, String> {
        // The use cases themselves are light; their file and network work
        // runs on the runtime's blocking pool.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("agent-plugins-backend")
            .enable_time()
            .build()
            .map_err(|error| {
                format!("Could not start the Agent Plugins worker threads: {error}")
            })?;
        Ok(Self(Arc::new(Inner {
            runtime,
            state: Arc::new(RuntimeState::new()),
        })))
    }

    /// Starts a use case now and returns its answer as a future any executor
    /// can await.
    pub(crate) fn run<T, F, Fut>(
        &self,
        use_case: F,
    ) -> impl Future<Output = Result<T, String>> + 'static
    where
        T: Send + 'static,
        F: FnOnce(Arc<RuntimeState>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, String>> + Send,
    {
        let state = self.0.state.clone();
        let handle = self.0.runtime.spawn(async move { use_case(state).await });
        async move {
            handle
                .await
                .map_err(|error| format!("Agent Plugins {WORKER_FAILED}: {error}"))?
        }
    }

    /// Runs blocking work, such as one marketplace request, off the window's thread.
    pub(crate) fn blocking<T, F>(
        &self,
        work: F,
    ) -> impl Future<Output = Result<T, String>> + 'static
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, String> + Send + 'static,
    {
        let handle = self.0.runtime.spawn_blocking(work);
        async move {
            handle
                .await
                .map_err(|error| format!("Agent Plugins {WORKER_FAILED}: {error}"))?
        }
    }

    /// Runs a future that needs the runtime's clock or blocking pool.
    pub(crate) fn spawn<T, Fut>(&self, future: Fut) -> impl Future<Output = Option<T>> + 'static
    where
        T: Send + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        let handle = self.0.runtime.spawn(future);
        async move { handle.await.ok() }
    }
}
