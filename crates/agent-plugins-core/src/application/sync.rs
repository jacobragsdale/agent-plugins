//! The marketplace sync. Every 15 minutes (and on focus) it fetches the
//! catalog metadata only, with `If-None-Match`; archives are downloaded only
//! to update an installed package or to replace a lost cached version.

use super::reconcile::{self, Fetched};
use super::{current_epoch_seconds, run_blocking, RuntimeState};
use crate::agent_profiles;
use crate::app_state::{AppState, AutoUpdateReport, Connectivity};
use crate::delivery::Catalog;
use crate::paths::SystemPaths;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

pub async fn load_cached_app_state(runtime: &RuntimeState) -> Result<Option<AppState>, String> {
    let _guard = runtime.operation_lock.lock().await;
    run_blocking("Cached state load", || {
        let paths = SystemPaths::from_system()?;
        agent_profiles::apply_detected_defaults(&paths);
        super::project::cached_state(&paths).map(Some)
    })
    .await
}

fn ledger_problem(paths: &SystemPaths) -> Option<String> {
    match crate::executor::read_ledger(paths) {
        Ok(ledger) if ledger.read_only => Some(crate::ledger::NEWER_LEDGER_MESSAGE.to_string()),
        Ok(_) => None,
        Err(error) => Some(error),
    }
}

/// Seconds since the catalog was last fetched, for the preflight.
fn catalog_age(paths: &SystemPaths) -> Option<u64> {
    let checked = super::project::read_sync_status(paths).checked_at;
    (checked > 0).then(|| current_epoch_seconds().saturating_sub(checked))
}

/// Re-runs the preflight on demand against the cached state. The ledger is
/// read under `operation_lock`, so its journal recovery can never run in the
/// middle of an install; the server checks run after the lock is released.
pub async fn run_preflight(
    runtime: &RuntimeState,
) -> Result<crate::preflight::PreflightReport, String> {
    let _sync_guard = runtime.sync_lock.lock().await;
    let (paths, state, ledger_error) = {
        let _operation_guard = runtime.operation_lock.lock().await;
        run_blocking("Preflight", || {
            agent_profiles::clear_detection_cache();
            let paths = SystemPaths::from_system()?;
            let state = super::project::cached_state(&paths)?;
            let ledger_error = ledger_problem(&paths);
            Ok((paths, state, ledger_error))
        })
        .await?
    };
    run_blocking("Preflight", move || {
        let cache = super::project::cache_dir(&paths);
        let (report, findings) = crate::preflight::run(&crate::preflight::PreflightInput {
            paths: &paths,
            profiles: &state.agent_profiles,
            items: &state.items,
            catalog_age_seconds: catalog_age(&paths),
            ledger_error,
            marketplace_unreachable: false,
        });
        report.write_cache(&cache);
        super::project::remember_identity(&cache, &report, findings.identity);
        Ok(report)
    })
    .await
}

static SYNC_IN_PROGRESS: AtomicBool = AtomicBool::new(false);
static LAST_PASS_FINISHED: AtomicU64 = AtomicU64::new(0);
static FAILED_PASSES: AtomicU32 = AtomicU32::new(0);

/// True while a sync runs, so a cached state can say a fresher one is coming.
pub fn sync_in_progress() -> bool {
    SYNC_IN_PROGRESS.load(Ordering::SeqCst)
}

/// When the last sync finished (epoch seconds, 0 for never) and how many
/// passes in a row have failed, for the scheduler's retry ladder.
pub fn pass_record() -> (u64, u32) {
    (
        LAST_PASS_FINISHED.load(Ordering::SeqCst),
        FAILED_PASSES.load(Ordering::SeqCst),
    )
}

struct InProgress;

impl Drop for InProgress {
    fn drop(&mut self) {
        SYNC_IN_PROGRESS.store(false, Ordering::SeqCst);
    }
}

pub async fn sync_app_state(runtime: &RuntimeState) -> Result<AppState, String> {
    let _sync_guard = runtime.sync_lock.lock().await;
    SYNC_IN_PROGRESS.store(true, Ordering::SeqCst);
    let _in_progress = InProgress;
    let result = synchronize(runtime).await;
    if result
        .as_ref()
        .is_ok_and(|state| state.connectivity == Connectivity::Online)
    {
        FAILED_PASSES.store(0, Ordering::SeqCst);
    } else {
        FAILED_PASSES.fetch_add(1, Ordering::SeqCst);
    }
    LAST_PASS_FINISHED.store(current_epoch_seconds(), Ordering::SeqCst);
    result
}

/// The catalog fetch, and how it went.
struct CatalogFetch {
    catalog: Option<Catalog>,
    connectivity: Connectivity,
    message: Option<String>,
}

fn fetch_catalog(paths: &SystemPaths) -> CatalogFetch {
    let Some(base) = crate::locator::marketplace_base_url() else {
        return CatalogFetch {
            catalog: None,
            connectivity: Connectivity::Online,
            message: Some("This build has no marketplace configured.".to_string()),
        };
    };
    match crate::delivery::fetch_catalog(paths, base) {
        Ok(catalog) => CatalogFetch {
            catalog: Some(catalog),
            connectivity: Connectivity::Online,
            message: None,
        },
        Err(error) => CatalogFetch {
            catalog: crate::delivery::cached_catalog(paths),
            connectivity: if crate::artifact::is_unreachable(&error) {
                Connectivity::Offline
            } else {
                Connectivity::Degraded
            },
            message: Some(error),
        },
    }
}

/// Network I/O runs under `sync_lock` alone, so installs and removals stay
/// responsive while the server is slow. `operation_lock` is held only to read
/// what is installed, then to change it.
async fn synchronize(runtime: &RuntimeState) -> Result<AppState, String> {
    let paths = SystemPaths::from_system()?;
    let fetch = {
        let paths = paths.clone();
        run_blocking("Catalog download", move || {
            // A sync is the app looking at the machine again, apps included.
            agent_profiles::expire_detection_cache();
            crate::marketplace::reset_http_clients();
            Ok(fetch_catalog(&paths))
        })
        .await?
    };
    let wanted = match &fetch.catalog {
        Some(catalog) if fetch.connectivity == Connectivity::Online => {
            let _operation_guard = runtime.operation_lock.lock().await;
            let (paths, catalog) = (paths.clone(), catalog.clone());
            run_blocking("Update check", move || {
                agent_profiles::apply_detected_defaults(&paths);
                Ok(reconcile::wanted_versions(&paths, &catalog))
            })
            .await?
        }
        _ => Vec::new(),
    };
    let fetched = match (&fetch.catalog, wanted.is_empty()) {
        (Some(catalog), false) => {
            let (paths, catalog) = (paths.clone(), catalog.clone());
            run_blocking("Package download", move || {
                Ok(reconcile::prefetch(&paths, &catalog, wanted))
            })
            .await?
        }
        _ => Fetched::new(),
    };
    let state = {
        let _operation_guard = runtime.operation_lock.lock().await;
        let paths = paths.clone();
        run_blocking("Reconcile", move || apply(&paths, fetch, &fetched)).await?
    };
    run_blocking("Marketplace check", move || {
        Ok(enrich_with_marketplace(&paths, state))
    })
    .await
}

/// Changes what is installed to match the catalog and builds the state.
/// Runs under `operation_lock`.
fn apply(paths: &SystemPaths, fetch: CatalogFetch, fetched: &Fetched) -> Result<AppState, String> {
    agent_profiles::apply_detected_defaults(paths);
    // Removals and updates follow only a catalog this sync fetched; repairs
    // and Always-in-Sync restores need no network.
    let online = fetch.connectivity == Connectivity::Online;
    let catalog = fetch.catalog.as_ref().filter(|_| online);
    let report = if agent_profiles::read(paths)
        .iter()
        .any(|profile| profile.enabled)
    {
        reconcile::reconcile(paths, catalog, fetched)
    } else {
        AutoUpdateReport::default()
    };
    let previous = super::project::read_sync_status(paths);
    let status = super::project::SyncStatus {
        checked_at: if online {
            current_epoch_seconds()
        } else {
            previous.checked_at
        },
        connectivity: fetch.connectivity,
        message: fetch.message,
    };
    super::project::write_sync_status(paths, &status);
    let mut state = super::project::build_app_state(
        paths,
        fetch.catalog.as_ref(),
        status.checked_at,
        report,
        status.message,
    )?;
    state.connectivity = status.connectivity;
    Ok(state)
}

/// Runs the preflight, reads news, and reports the heartbeat and updates.
/// Every step is best-effort: an unreachable server leaves the cached catalog
/// and installed packages usable.
fn enrich_with_marketplace(paths: &SystemPaths, mut state: AppState) -> AppState {
    if crate::locator::marketplace_base_url().is_none() {
        return state;
    }
    let cache = super::project::cache_dir(paths);
    let unreachable = state.connectivity == Connectivity::Offline;
    let (report, findings) = crate::preflight::run(&crate::preflight::PreflightInput {
        paths,
        profiles: &state.agent_profiles,
        items: &state.items,
        catalog_age_seconds: catalog_age(paths),
        ledger_error: ledger_problem(paths),
        marketplace_unreachable: unreachable,
    });
    report.write_cache(&cache);
    state.identity = super::project::remember_identity(&cache, &report, findings.identity);
    if crate::WINDOW_RUNNING.load(Ordering::Relaxed) && state.identity.is_some() && !unreachable {
        match crate::marketplace::new_notifications(&cache) {
            Ok(news) => state.notifications = news,
            Err(error) => eprintln!("Could not read marketplace notifications: {error}"),
        }
    }
    let checks = report.status_map();
    state.preflight = Some(report);

    let ledger = crate::executor::read_ledger(paths).ok();
    let agents = super::items::enabled_agent_ids(paths);
    let installed = state
        .items
        .iter()
        .filter(|item| super::status::counts_as_installed(item.status))
        .filter(|item| item.origin == "marketplace")
        .collect::<Vec<_>>();
    let installed_versions = installed
        .iter()
        .filter_map(|item| Some((item.id.clone(), item.installed_version.clone()?)))
        .collect();
    let mut events = vec![crate::marketplace::ClientEvent::heartbeat(
        agents.clone(),
        installed.iter().map(|item| item.id.clone()).collect(),
        installed_versions,
        checks,
    )];
    for update in &state.auto_update_report.updated_items {
        let agents = ledger.as_ref().map_or_else(
            || agents.clone(),
            |ledger| super::items::installed_agent_ids(ledger, &update.id),
        );
        events.push(crate::marketplace::ClientEvent::update(
            &update.id,
            update.from_version.clone(),
            update.to_version.clone(),
            agents,
        ));
    }
    crate::marketplace::send_events_background(events);
    state
}
