//! Application service for source synchronization and file installation.

mod items;
mod project;
mod sources;
pub mod status;
mod sync;

use crate::app_state::SourceStatus;
use crate::source::SourceCandidate;
use crate::source::{ConfiguredRepository, ConfiguredSource, RepositorySnapshot, SourceSnapshot};
use std::collections::BTreeMap;
use tokio::sync::Mutex;

pub use items::{
    bulk_plan, bulk_run, install_item, keep_my_version, plan_items, plan_source_removal,
    remove_source, replace_item, reset_app, run_items, save_connector_settings, set_excluded_apps,
    set_held, set_manual_invocation, uninstall_item, Shown,
};
pub use sources::{cancel_prepared_source, confirm_source, prepare_source};
pub use sync::{
    load_cached_app_state, pass_record, run_preflight, sync_app_state, sync_in_progress,
};

/// Focusing the window syncs when the last sync is older than this.
const FOCUS_SYNC_AFTER_SECONDS: u64 = 60;

pub struct RuntimeState {
    pub(super) operation_lock: Mutex<()>,
    pub(super) sync_lock: Mutex<()>,
    pub(super) pending_sources: Mutex<BTreeMap<String, SourceCandidate>>,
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
            pending_sources: Mutex::new(BTreeMap::new()),
        }
    }
}

pub(super) struct LoadedSource {
    pub(super) definition: ConfiguredSource,
    pub(super) snapshot: Option<SourceSnapshot>,
    pub(super) status: SourceStatus,
    pub(super) refresh_failed: bool,
    pub(super) message: Option<String>,
    pub(super) last_success_at: Option<u64>,
}

pub(super) struct LoadedRepository {
    pub(super) definition: ConfiguredRepository,
    pub(super) snapshot: Option<RepositorySnapshot>,
    pub(super) status: SourceStatus,
    pub(super) refresh_failed: bool,
    pub(super) message: Option<String>,
    pub(super) last_success_at: Option<u64>,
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

pub use crate::marketplace::epoch_seconds_now as current_epoch_seconds;

/// Calls the marketplace API off the async runtime and returns its JSON
/// answer as it is, or `null` for an answer without a body.
pub async fn marketplace_call(
    method: reqwest::Method,
    path: String,
    body: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    run_blocking("Marketplace request", move || {
        let text = crate::marketplace::api(method, &path, body.as_ref())?;
        if text.trim().is_empty() {
            return Ok(serde_json::Value::Null);
        }
        serde_json::from_str(&text).map_err(|error| {
            format!("The marketplace answered with something Agent Plugins can't read: {error}")
        })
    })
    .await
}

/// Seconds to wait after a sync before the next scheduled one: 15 minutes
/// after a good pass; 1, 2, then 5 minutes after failed passes in a row; then
/// back to 15 minutes.
pub fn scheduled_sync_delay(failed_passes: u32) -> u64 {
    match failed_passes {
        1 => 60,
        2 => 2 * 60,
        3 => 5 * 60,
        _ => 15 * 60,
    }
}

/// A changed agent set always syncs: a sync already running may have read the
/// old set, so this one queues behind it on the sync lock. Otherwise focus
/// syncs only when none is running and the last one finished long enough ago.
pub fn focus_wants_sync(agents_changed: bool, in_progress: bool, finished: u64, now: u64) -> bool {
    agents_changed || (!in_progress && now >= finished + FOCUS_SYNC_AFTER_SECONDS)
}

#[cfg(test)]
mod tests {
    #[test]
    fn failed_passes_retry_sooner_then_fall_back_to_the_normal_interval() {
        let delays = (0..6).map(super::scheduled_sync_delay).collect::<Vec<_>>();
        assert_eq!(delays, [900, 60, 120, 300, 900, 900]);
    }

    #[test]
    fn focus_syncs_on_changed_agents_or_an_old_sync_but_not_over_a_running_one() {
        use super::focus_wants_sync;
        assert!(focus_wants_sync(true, true, 1_000, 1_001));
        assert!(!focus_wants_sync(false, false, 1_000, 1_059));
        assert!(focus_wants_sync(false, false, 1_000, 1_060));
        assert!(!focus_wants_sync(false, true, 1_000, 5_000));
        assert!(focus_wants_sync(false, false, 0, 1_000));
    }
}
