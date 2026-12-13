//! What runs while the window starts: host preparation off the UI thread, and
//! the cached catalog read in parallel with WebView2 so the first paint does
//! not wait for it.

use agent_plugins_core::app_state::AppState;
use agent_plugins_core::application::{self, RuntimeState};
use agent_plugins_core::host_setup;
use std::sync::{Mutex, PoisonError};
use tauri::{AppHandle, Manager, Runtime};
use tokio::sync::{oneshot, watch};

/// What `load_cached_app_state` returns.
pub(crate) type CachedLoad = Result<Option<AppState>, String>;

/// Opens once host preparation (PATH, proxy, `uv`) has run.
struct HostReady(watch::Sender<bool>);

impl HostReady {
    fn new() -> Self {
        Self(watch::Sender::new(false))
    }

    fn open(&self) {
        self.0.send_replace(true);
    }

    async fn wait(&self) {
        // The sender lives as long as this value, so the wait only ends ready.
        let _ = self.0.subscribe().wait_for(|ready| *ready).await;
    }
}

/// One value computed ahead of its first use. Whoever takes it first gets it;
/// after that, or once invalidated, `take` returns `None`.
pub(crate) struct Preload<T>(Mutex<Option<oneshot::Receiver<T>>>);

impl<T> Preload<T> {
    fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// Arms the slot; the first `take` waits for what the sender delivers.
    fn arm(&self) -> oneshot::Sender<T> {
        let (sender, receiver) = oneshot::channel();
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(receiver);
        sender
    }

    /// Throws away a value not taken yet, so it can never be handed out.
    fn invalidate(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
    }

    async fn take(&self) -> Option<T> {
        let receiver = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()?;
        receiver.await.ok()
    }
}

/// Managed state that gates commands on host preparation and holds the
/// preloaded cached catalog.
pub(crate) struct Startup {
    host: HostReady,
    cached: Preload<CachedLoad>,
}

impl Startup {
    pub(crate) fn new() -> Self {
        Self {
            host: HostReady::new(),
            cached: Preload::new(),
        }
    }

    /// For anything that starts programs or reaches the network: waits until
    /// the host is prepared. Showing the cached catalog never waits on it.
    pub(crate) async fn prepared(&self) {
        self.host.wait().await;
    }

    /// For anything that changes state: drops the preloaded catalog, which
    /// would be stale afterwards, then waits until the host is prepared.
    pub(crate) async fn prepared_for_change(&self) {
        self.cached.invalidate();
        self.host.wait().await;
    }

    /// The preloaded catalog, on the first call only.
    pub(crate) async fn take_cached(&self) -> Option<CachedLoad> {
        self.cached.take().await
    }
}

/// Starts reading the cached catalog now, while WebView2 starts, and keeps it
/// for the window's first `load_cached_manifest_state`.
pub(crate) fn preload_cached_state<R: Runtime>(app: &AppHandle<R>) {
    let sender = app.state::<Startup>().cached.arm();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let runtime = app.state::<RuntimeState>();
        // A send fails only when a change already invalidated the preload.
        let _ = sender.send(application::load_cached_app_state(runtime.inner()).await);
    });
}

/// Prepares the host on a blocking worker, opens the gate, then runs `then`
/// (registry chores nothing waits on) on another.
pub(crate) fn prepare_host<R, F>(app: &AppHandle<R>, then: F)
where
    R: Runtime,
    F: FnOnce() + Send + 'static,
{
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = tauri::async_runtime::spawn_blocking(host_setup::prepare_host).await {
            eprintln!("Agent Plugins host setup stopped unexpectedly: {error}");
        }
        // Open even after a failure: commands then report their own errors
        // instead of waiting forever.
        app.state::<Startup>().host.open();
        if let Err(error) = tauri::async_runtime::spawn_blocking(then).await {
            eprintln!("Agent Plugins startup chores stopped unexpectedly: {error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tauri::async_runtime::block_on;

    #[test]
    fn preload_is_handed_out_once() {
        let preload = Preload::new();
        preload.arm().send(7).expect("receiver is armed");
        assert_eq!(block_on(preload.take()), Some(7));
        assert_eq!(block_on(preload.take()), None);
    }

    #[test]
    fn take_waits_for_a_preload_still_running() {
        let preload = Preload::new();
        let sender = preload.arm();
        let _ = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            let _ = sender.send("ready");
        });
        assert_eq!(block_on(preload.take()), Some("ready"));
    }

    #[test]
    fn invalidated_preload_is_never_returned() {
        let preload = Preload::new();
        let sender = preload.arm();
        preload.invalidate();
        assert!(sender.send(1).is_err(), "the stale value has nowhere to go");
        assert_eq!(block_on(preload.take()), None);
    }

    #[test]
    fn unarmed_preload_is_empty() {
        assert_eq!(block_on(Preload::<u8>::new().take()), None);
    }

    #[test]
    fn change_invalidates_and_waits_for_the_host() {
        let startup = Startup::new();
        startup
            .cached
            .arm()
            .send(Ok(None))
            .expect("receiver is armed");
        let waiting = std::sync::Arc::new(startup);
        let opener = waiting.clone();
        let _ = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            opener.host.open();
        });
        block_on(waiting.prepared_for_change());
        assert!(block_on(waiting.take_cached()).is_none());
        // Once open, the gate stays open.
        block_on(waiting.prepared());
    }
}
