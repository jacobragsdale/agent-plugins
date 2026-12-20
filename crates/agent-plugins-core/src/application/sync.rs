//! The marketplace sync. Every 15 minutes it fetches the catalog metadata only,
//! with `If-None-Match`; archives are downloaded only to update an installed
//! package or to replace a lost cached version.

use super::reconcile::{self, Fetched};
use super::{current_epoch_seconds, run_blocking, RuntimeState};
use crate::agent_profiles;
use crate::app_state::{AppState, AutoUpdateReport, Connectivity};
use crate::delivery::Catalog;
use crate::paths::SystemPaths;

pub async fn load_cached_app_state(runtime: &RuntimeState) -> Result<Option<AppState>, String> {
    let _guard = runtime.operation_lock.lock().await;
    run_blocking("Cached state load", || {
        let paths = SystemPaths::from_system()?;
        agent_profiles::apply_detected_defaults(&paths);
        super::project::cached_state(&paths).map(Some)
    })
    .await
}

pub async fn sync_app_state(runtime: &RuntimeState) -> Result<AppState, String> {
    let _sync_guard = runtime.sync_lock.lock().await;
    synchronize(runtime).await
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
    run_blocking("Marketplace report", move || {
        report_sync_events(&paths, &state);
        Ok(state)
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
    let mut state =
        super::project::build_app_state(paths, fetch.catalog.as_ref(), report, status.message)?;
    state.connectivity = status.connectivity;
    Ok(state)
}

/// Reports the heartbeat and any automatic updates to the marketplace.
fn report_sync_events(paths: &SystemPaths, state: &AppState) {
    if crate::locator::marketplace_base_url().is_none() {
        return;
    }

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
        std::collections::BTreeMap::new(),
    )];
    if let Some(ledger) = &ledger {
        events[0].setup = super::setup_report(paths, ledger);
    }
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
}
