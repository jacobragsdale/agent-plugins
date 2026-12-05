//! What the window shows for each package and component.
//!
//! A changed copy of a managed skill is not a status of its own: the next sync
//! backs it up and restores the published version (Always in Sync).

use crate::delivery::CatalogPackage;
use crate::executor::ContentState;
use crate::install::ItemStatus;
use crate::ledger::{InstallationLedger, InstallationRecord};
use crate::package::{PackageOrigin, PackageSnapshot};
use crate::paths::SystemPaths;
use crate::resource::OperationPlan;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// Whether an installed marketplace package should move to the catalog's
/// version: it is not pinned and the catalog lists another version.
pub(super) fn wants_update(record: &InstallationRecord, listed: Option<&CatalogPackage>) -> bool {
    record.origin == PackageOrigin::Marketplace
        && record.pinned_version.is_none()
        && listed
            .is_some_and(|listed| !record.version.is_empty() && listed.version != record.version)
}

/// The status of package `id`. `package` is the version on this computer
/// (or, for one not installed, a cached copy of the catalog's version), and
/// `plan` its plan for every enabled app, when they could be read.
pub(super) fn package_status(
    paths: &SystemPaths,
    ledger: &InstallationLedger,
    id: &str,
    listed: Option<&CatalogPackage>,
    package: Option<&PackageSnapshot>,
    plan: Option<&OperationPlan>,
) -> ItemStatus {
    let Some(record) = ledger.items.get(id) else {
        // Someone's own copy is in the way: offer Replace rather than an
        // install that can only fail.
        if plan.is_some_and(|plan| crate::executor::blocked_by_unmanaged(ledger, plan)) {
            return ItemStatus::Conflict;
        }
        return ItemStatus::Available;
    };
    let published = if listed.is_none() && record.origin == PackageOrigin::Marketplace {
        ItemStatus::Removed
    } else if wants_update(record, listed) {
        ItemStatus::UpdateAvailable
    } else {
        ItemStatus::Installed
    };
    let key = (paths.app_data(), id.to_string());
    let status = match crate::executor::installation_state(paths, ledger, id, None) {
        ContentState::Missing if published == ItemStatus::Installed => ItemStatus::Missing,
        // A file that cannot be read right now proves nothing either way.
        ContentState::Unknown(_) => {
            return last_statuses()
                .lock()
                .ok()
                .and_then(|statuses| statuses.get(&key).copied())
                .unwrap_or(published);
        }
        _ => published,
    };
    let status = match (status, package) {
        (ItemStatus::Installed, Some(package)) if partial(record, package, plan, ledger) => {
            ItemStatus::PartiallyInstalled
        }
        _ => status,
    };
    if let Ok(mut statuses) = last_statuses().lock() {
        statuses.insert(key, status);
    }
    status
}

/// Some components were left out, or an enabled app lacks what the selected
/// ones put in the others.
fn partial(
    record: &InstallationRecord,
    package: &PackageSnapshot,
    plan: Option<&OperationPlan>,
    ledger: &InstallationLedger,
) -> bool {
    let selected = crate::planner::selected_component_ids(record, &package.item);
    selected.len() < package.item.components.len()
        || plan.is_some_and(|plan| !crate::executor::plan_satisfied(ledger, plan).unwrap_or(false))
}

pub(super) fn component_status(
    paths: &SystemPaths,
    ledger: &InstallationLedger,
    id: &str,
    component_id: &str,
    package_status: ItemStatus,
) -> ItemStatus {
    match package_status {
        ItemStatus::Removed | ItemStatus::Conflict | ItemStatus::Available => {
            return package_status
        }
        _ => {}
    }
    let Some(record) = ledger.items.get(id) else {
        return ItemStatus::Available;
    };
    let bound = record.binding_ids.iter().any(|binding_id| {
        ledger
            .bindings
            .get(binding_id)
            .is_some_and(|binding| binding.component_id == component_id)
    });
    if !bound {
        return ItemStatus::Available;
    }
    match crate::executor::installation_state(paths, ledger, id, Some(&[component_id.to_string()]))
    {
        ContentState::Missing => ItemStatus::Missing,
        _ if package_status == ItemStatus::UpdateAvailable => ItemStatus::UpdateAvailable,
        _ => ItemStatus::Installed,
    }
}

/// The status each installation last had, for when its files cannot be read.
fn last_statuses() -> &'static Mutex<BTreeMap<(PathBuf, String), ItemStatus>> {
    static STATUSES: Mutex<BTreeMap<(PathBuf, String), ItemStatus>> = Mutex::new(BTreeMap::new());
    &STATUSES
}

/// Statuses that mean the package is on this machine, for the installed set.
pub(super) fn counts_as_installed(status: ItemStatus) -> bool {
    matches!(
        status,
        ItemStatus::Installed
            | ItemStatus::UpdateAvailable
            | ItemStatus::PartiallyInstalled
            | ItemStatus::Missing
    )
}
