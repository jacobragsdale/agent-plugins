//! Application service: the marketplace sync and every change a person asks for.

mod items;
mod setup;
pub use setup::{
    apply_app_choices, cleanup_legacy_marketplace_mcp, connector_preview, set_connector_access,
    setup_report,
};
mod packages;
mod project;
mod reconcile;
mod status;
mod sync;

use tokio::sync::Mutex;

pub use items::{
    install_item, install_local, install_local_at, plan_items, replace_item, resolve_mcp_server,
    run_items, save_connector_settings, set_excluded_apps, set_manual_invocation, set_pin,
    uninstall_item, ResolvedMcpServer, Shown,
};
pub use sync::{load_cached_app_state, sync_app_state};

pub struct RuntimeState {
    pub(super) operation_lock: Mutex<()>,
    pub(super) sync_lock: Mutex<()>,
}

impl Default for RuntimeState {
    fn default() -> Self {
        Self::new()
    }
}

impl RuntimeState {
    pub fn new() -> Self {
        Self {
            operation_lock: Mutex::new(()),
            sync_lock: Mutex::new(()),
        }
    }
}

/// How `run_blocking` reports a worker that died instead of returning.
pub const WORKER_FAILED: &str = "worker failed";

pub(super) async fn run_blocking<T, F>(context: &'static str, task: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tokio::task::spawn_blocking(task)
        .await
        .map_err(|error| format!("{context} {WORKER_FAILED}: {error}"))?
}

/// Holds `operation_lock` while `task` runs on a blocking worker. Installs
/// read and write files that antivirus scans, and `fs_retry` sleeps while a
/// file is locked; neither may occupy one of the few async workers a small VM
/// has, which every other command needs.
pub(super) async fn locked<T, F>(
    runtime: &RuntimeState,
    context: &'static str,
    task: F,
) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let _guard = runtime.operation_lock.lock().await;
    run_blocking(context, task).await
}

pub use crate::marketplace::epoch_seconds_now as current_epoch_seconds;
