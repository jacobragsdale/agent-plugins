//! Changes a person asks for: install, update to or pin a version,
//! uninstall, app and invocation choices, local installs, Cowork exports,
//! and reset.

use super::packages::{self, installed_package};
use super::{locked, run_blocking, RuntimeState};
use crate::app_state::{BulkAction, BulkFailure, BulkPlanEntry, BulkResult, ItemsPlan};
use crate::catalog::{CatalogComponentKind, CatalogItem};
use crate::install::{ItemStatus, OperationOutcome};
use crate::ledger::InstallationLedger;
use crate::marketplace::{self, ClientEvent};
use crate::package::{PackageOrigin, PackageSnapshot};
use crate::paths::SystemPaths;
use crate::planner;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// What the window's approval dialog showed: the digest of each package in
/// it (`digest` in the app state).
pub type Shown = BTreeMap<String, String>;

/// Target IDs of the agents the app currently configures, for usage events.
pub(super) fn enabled_agent_ids(paths: &SystemPaths) -> Vec<String> {
    crate::agent_profiles::read(paths)
        .into_iter()
        .filter(|profile| profile.enabled)
        .map(|profile| profile.target_id.as_str().to_string())
        .collect()
}

/// Target IDs the ledger binds `id` to, for usage events.
pub(super) fn installed_agent_ids(ledger: &InstallationLedger, id: &str) -> Vec<String> {
    let Some(record) = ledger.items.get(id) else {
        return Vec::new();
    };
    record
        .binding_ids
        .iter()
        .filter_map(|binding_id| ledger.bindings.get(binding_id))
        .map(|binding| binding.target_id.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Reports a completed install or uninstall to the marketplace, best-effort.
/// A local install is this computer's own and is not reported.
fn report_operation(paths: &SystemPaths, kind: BulkAction, ids: &[String]) {
    let Ok(ledger) = crate::executor::read_ledger(paths) else {
        return;
    };
    let agents = enabled_agent_ids(paths);
    let events = ids
        .iter()
        .filter_map(|id| match kind {
            BulkAction::Install | BulkAction::Replace => {
                let record = ledger.items.get(id)?;
                (record.origin == PackageOrigin::Marketplace).then(|| {
                    ClientEvent::install(
                        id,
                        Some(record.version.clone()),
                        installed_agent_ids(&ledger, id),
                    )
                })
            }
            BulkAction::Uninstall => Some(ClientEvent::uninstall(id, agents.clone())),
        })
        .collect::<Vec<_>>();
    if !events.is_empty() {
        marketplace::send_events_background(events);
    }
}

/// The digest an approval names: the archive's, or for a local folder, the
/// package content's.
pub(super) fn approval_digest(package: &PackageSnapshot) -> &str {
    if package.archive_digest.is_empty() {
        &package.item.digest
    } else {
        &package.archive_digest
    }
}

/// An approval covers the package as the dialog showed it. One with a
/// connector that changed since (a sync brought a new version while the dialog
/// was open) is asked about again instead. The CLI's `--approve-mcp` shows
/// nothing, so it has nothing to compare.
fn check_shown(
    package: &PackageSnapshot,
    trust_approved: bool,
    shown: Option<&Shown>,
) -> Result<(), String> {
    let has_connector = package
        .item
        .components
        .iter()
        .any(|component| component.kind == CatalogComponentKind::McpServer);
    match shown {
        Some(shown)
            if trust_approved
                && has_connector
                && shown.get(&package.item.id).map(String::as_str)
                    != Some(approval_digest(package)) =>
        {
            Err(format!(
                "{} changed while you were deciding. Look at what it runs now, then allow it again.",
                package.item.name
            ))
        }
        _ => Ok(()),
    }
}

fn requested_component_ids(
    item: &CatalogItem,
    component_id: Option<&str>,
) -> Result<Option<Vec<String>>, String> {
    match component_id {
        None => Ok(None),
        Some(component_id) => {
            planner::validate_component_id(item, component_id)?;
            Ok(Some(vec![component_id.to_string()]))
        }
    }
}

/// The version `id` installs: an installed local package's folder, the
/// pinned version, or the catalog's current one.
fn package_to_install(paths: &SystemPaths, id: &str) -> Result<PackageSnapshot, String> {
    let ledger = crate::executor::read_ledger(paths)?;
    let record = ledger.items.get(id);
    if let Some(record) = record.filter(|record| record.origin != PackageOrigin::Marketplace) {
        return installed_package(paths, record)
            .ok_or_else(|| format!("The folder {id} was installed from is gone."));
    }
    let pinned = record.and_then(|record| record.pinned_version.as_deref());
    packages::resolve(paths, &packages::catalog(paths)?, id, pinned)
}

async fn install_or_replace(
    runtime: &RuntimeState,
    id: &str,
    trust_approved: bool,
    shown: Option<&Shown>,
    component_id: Option<&str>,
    action: BulkAction,
) -> Result<OperationOutcome, String> {
    let id = id.to_string();
    let shown = shown.cloned();
    let component_id = component_id.map(str::to_string);
    locked(runtime, "Install", move || {
        let paths = SystemPaths::from_system()?;
        let package = package_to_install(&paths, &id)?;
        check_shown(&package, trust_approved, shown.as_ref())?;
        let ids = requested_component_ids(&package.item, component_id.as_deref())?;
        let outcome = crate::executor::install_components(
            &paths,
            &package,
            action == BulkAction::Replace,
            trust_approved,
            ids.as_deref(),
        )?;
        report_operation(&paths, action, std::slice::from_ref(&id));
        Ok(outcome)
    })
    .await
}

/// Installs `id` (`namespace/package`), or one of its components, at its
/// pinned version or else the catalog's current one. An installed package
/// moves to that version, and a managed copy someone changed is backed up and
/// restored. A folder Agent Plugins did not write blocks it; see
/// [`replace_item`].
pub async fn install_item(
    runtime: &RuntimeState,
    id: &str,
    trust_approved: bool,
    shown: Option<&Shown>,
    component_id: Option<&str>,
) -> Result<OperationOutcome, String> {
    install_or_replace(
        runtime,
        id,
        trust_approved,
        shown,
        component_id,
        BulkAction::Install,
    )
    .await
}

/// Like [`install_item`], but a folder or entry Agent Plugins did not write
/// is moved to the backups folder first.
pub async fn replace_item(
    runtime: &RuntimeState,
    id: &str,
    trust_approved: bool,
    shown: Option<&Shown>,
    component_id: Option<&str>,
) -> Result<OperationOutcome, String> {
    install_or_replace(
        runtime,
        id,
        trust_approved,
        shown,
        component_id,
        BulkAction::Replace,
    )
    .await
}

/// Pins an installed marketplace package at `version`, installing that
/// version first when it is not the one on this computer, so automatic
/// updates leave it there. `None` removes the pin; the next sync updates it.
pub async fn set_pin(
    runtime: &RuntimeState,
    id: &str,
    version: Option<String>,
    trust_approved: bool,
    shown: Option<&Shown>,
) -> Result<OperationOutcome, String> {
    let id = id.to_string();
    let shown = shown.cloned();
    locked(runtime, "Version pin", move || {
        let paths = SystemPaths::from_system()?;
        let record = crate::executor::read_ledger(&paths)?
            .items
            .get(&id)
            .cloned()
            .ok_or_else(|| format!("{id} is not installed."))?;
        if record.origin != PackageOrigin::Marketplace {
            return Err(format!(
                "{id} was installed from a folder; only marketplace packages have versions."
            ));
        }
        let Some(version) = version else {
            crate::executor::set_pin(&paths, &id, None)?;
            return Ok(OperationOutcome::default());
        };
        let mut outcome = OperationOutcome::default();
        if record.version != version {
            let package =
                packages::resolve(&paths, &packages::catalog(&paths)?, &id, Some(&version))?;
            check_shown(&package, trust_approved, shown.as_ref())?;
            let selected = planner::selected_component_ids(&record, &package.item);
            outcome = crate::executor::install_components(
                &paths,
                &package,
                false,
                trust_approved,
                Some(&selected),
            )?;
            report_operation(&paths, BulkAction::Install, std::slice::from_ref(&id));
        }
        crate::executor::set_pin(&paths, &id, Some(version))?;
        Ok(outcome)
    })
    .await
}

/// Removes a package or one component. A managed copy someone changed is
/// saved to the backups folder first.
pub async fn uninstall_item(
    runtime: &RuntimeState,
    id: &str,
    component_id: Option<&str>,
) -> Result<OperationOutcome, String> {
    let id = id.to_string();
    let component_id = component_id.map(str::to_string);
    locked(runtime, "Uninstall", move || {
        let paths = SystemPaths::from_system()?;
        let ledger = crate::executor::read_ledger(&paths)?;
        // A component the package doesn't have installed would uninstall nothing and still report success.
        if let (Some(component), Some(record)) = (&component_id, ledger.items.get(&id)) {
            let installed = record
                .binding_ids
                .iter()
                .filter_map(|binding_id| ledger.bindings.get(binding_id))
                .any(|binding| binding.component_id == *component);
            if !installed {
                return Err(format!("{id}/{component} is not installed."));
            }
        }
        let ids = component_id.map(|component_id| vec![component_id]);
        let outcome = crate::executor::uninstall_components(&paths, &id, ids.as_deref())?;
        if ids.is_none() {
            forget_choices(&paths, &id);
            report_operation(&paths, BulkAction::Uninstall, std::slice::from_ref(&id));
        }
        Ok(outcome)
    })
    .await
}

/// App choices belong to the install they were made on; installing again
/// starts fresh.
pub(super) fn forget_choices(paths: &SystemPaths, id: &str) {
    let mut choices = crate::choices::read_or_default(paths);
    let before = choices.clone();
    choices.forget(id);
    if choices != before {
        if let Err(error) = crate::choices::write(paths, &choices) {
            eprintln!("Could not forget the agent choices of {id}: {error}");
        }
    }
}

/// The installed package's files, or the catalog's current version.
fn known_package(paths: &SystemPaths, id: &str) -> Result<PackageSnapshot, String> {
    let installed = crate::executor::read_ledger(paths)?
        .items
        .get(id)
        .and_then(|record| installed_package(paths, record));
    match installed {
        Some(package) => Ok(package),
        None => package_to_install(paths, id),
    }
}

/// Saves whether the package's skills (or one of them) run only when asked,
/// then reinstalls the installed ones so their SKILL.md carries the choice.
/// A reinstall that fails puts the previous choice back.
pub async fn set_manual_invocation(
    runtime: &RuntimeState,
    id: &str,
    component_id: Option<&str>,
    manual: bool,
) -> Result<OperationOutcome, String> {
    let id = id.to_string();
    let component_id = component_id.map(str::to_string);
    locked(runtime, "Skill invocation change", move || {
        let paths = SystemPaths::from_system()?;
        let package = known_package(&paths, &id)?;
        let item = &package.item;
        if let Some(component_id) = &component_id {
            planner::validate_component_id(item, component_id)?;
        }
        let skills = item
            .components
            .iter()
            .filter(|component| {
                component.kind == CatalogComponentKind::Skill
                    && component_id.as_deref().is_none_or(|id| component.id == id)
            })
            .collect::<Vec<_>>();
        if skills.is_empty() {
            return Err(format!("{} has no skill to change.", item.id));
        }
        let previous = crate::invocation::read(&paths)?;
        let mut next = previous.clone();
        for component in &skills {
            crate::invocation::set(&mut next, &item.id, component, manual);
        }
        if next == previous {
            return Ok(OperationOutcome::default());
        }
        crate::invocation::write(&paths, &next)?;
        let installed = crate::executor::read_ledger(&paths)?
            .items
            .get(&item.id)
            .map(|record| planner::selected_component_ids(record, item))
            .unwrap_or_default();
        let reinstall = skills
            .iter()
            .filter(|component| installed.contains(&component.id))
            .map(|component| component.id.clone())
            .collect::<Vec<_>>();
        if reinstall.is_empty() {
            return Ok(OperationOutcome::default());
        }
        crate::executor::install_components(&paths, &package, false, false, Some(&reinstall))
            .inspect_err(|_| {
                if let Err(error) = crate::invocation::write(&paths, &previous) {
                    eprintln!("Could not restore the skill invocation choices: {error}");
                }
            })
    })
    .await
}

/// Keeps a component out of some agents and applies it at once. Leaving an app
/// only removes what it had; adding one back installs there, which for an MCP
/// server needs the approval the window asked for.
pub async fn set_excluded_apps(
    runtime: &RuntimeState,
    id: &str,
    component_id: &str,
    excluded: Vec<String>,
    trust_approved: bool,
    shown: Option<&Shown>,
) -> Result<OperationOutcome, String> {
    let id = id.to_string();
    let component_id = component_id.to_string();
    let shown = shown.cloned();
    locked(runtime, "Agent choice", move || {
        let paths = SystemPaths::from_system()?;
        let package = known_package(&paths, &id)?;
        let item = &package.item;
        check_shown(&package, trust_approved, shown.as_ref())?;
        planner::validate_component_id(item, &component_id)?;
        // Skills share one folder across agents, so only a connector can be kept out of some (ADR 0008).
        if item.components.iter().any(|component| {
            component.id == component_id && component.kind != CatalogComponentKind::McpServer
        }) {
            return Err(format!(
                "{component_id} is a skill; only a connector can be kept out of some agents."
            ));
        }
        if let Some(unknown) = excluded.iter().find(|id| {
            !crate::agent_profiles::TargetId::ALL
                .iter()
                .any(|target| target.as_str() == id.as_str())
        }) {
            return Err(format!("{unknown} is not an agent Agent Plugins knows."));
        }
        let previous = crate::choices::read(&paths)?;
        let before = previous.excluded(&item.id, &component_id);
        let excluded = excluded.into_iter().collect::<BTreeSet<_>>();
        let mut next = previous.clone();
        next.set_excluded(&item.id, &component_id, excluded.clone());
        if next == previous {
            return Ok(OperationOutcome::default());
        }
        crate::choices::write(&paths, &next)?;
        let restore = |_: &String| {
            if let Err(error) = crate::choices::write(&paths, &previous) {
                eprintln!("Could not restore the agent choices: {error}");
            }
        };
        let installed = crate::executor::read_ledger(&paths)?
            .items
            .get(&item.id)
            .is_some_and(|record| {
                planner::selected_component_ids(record, item).contains(&component_id)
            });
        if !installed {
            return Ok(OperationOutcome::default());
        }
        // Only keeping it out of more apps: take it out of those, nothing else.
        if before.iter().all(|app| excluded.contains(app)) {
            let newly = excluded
                .into_iter()
                .filter(|app| !before.contains(app))
                .collect::<BTreeSet<_>>();
            return crate::executor::release_component(&paths, &item.id, &component_id, &newly)
                .inspect_err(restore);
        }
        crate::executor::install_components(
            &paths,
            &package,
            false,
            trust_approved,
            Some(std::slice::from_ref(&component_id)),
        )
        .inspect_err(restore)
    })
    .await
}

/// Saves connector settings such as API keys where the person's AI agents read
/// environment variables.
pub async fn save_connector_settings(values: BTreeMap<String, String>) -> Result<(), String> {
    let values = values
        .into_iter()
        .map(|(name, value)| (name, value.trim().to_string()))
        .collect::<Vec<_>>();
    // Announcing the change to every window can wait seconds on a hung one.
    run_blocking("Connector settings", move || {
        crate::env::user_env::save(&values)
    })
    .await
}

/// The status of `id` from the ledger and the catalog alone, without
/// downloading anything.
fn quick_status(
    paths: &SystemPaths,
    ledger: &InstallationLedger,
    catalog: Option<&crate::delivery::Catalog>,
    id: &str,
) -> ItemStatus {
    let listed = catalog.and_then(|catalog| catalog.package(id));
    let package = ledger
        .items
        .get(id)
        .and_then(|record| installed_package(paths, record));
    super::status::package_status(paths, ledger, id, listed, package.as_ref(), None)
}

fn plan_entries(
    paths: &SystemPaths,
    ids: &[String],
    action: BulkAction,
) -> Result<Vec<BulkPlanEntry>, String> {
    let ledger = crate::executor::read_ledger(paths)?;
    let catalog = crate::delivery::cached_catalog(paths);
    let mut seen = BTreeSet::new();
    Ok(ids
        .iter()
        .filter(|id| seen.insert(id.as_str()))
        .filter(|id| {
            ledger.items.contains_key(*id)
                || catalog
                    .as_ref()
                    .is_some_and(|catalog| catalog.package(id).is_some())
        })
        .map(|id| {
            let status = quick_status(paths, &ledger, catalog.as_ref(), id);
            BulkPlanEntry {
                id: id.clone(),
                status,
                will_run: match action {
                    BulkAction::Install => matches!(
                        status,
                        ItemStatus::Available | ItemStatus::UpdateAvailable | ItemStatus::Missing
                    ),
                    BulkAction::Replace => status == ItemStatus::Conflict,
                    BulkAction::Uninstall => {
                        super::status::counts_as_installed(status) || status == ItemStatus::Removed
                    }
                },
            }
        })
        .collect())
}

/// What `action` does to each package in `ids`. Packages neither installed
/// nor in the catalog are left out.
pub async fn plan_items(
    runtime: &RuntimeState,
    ids: &[String],
    action: BulkAction,
) -> Result<ItemsPlan, String> {
    let ids = ids.to_vec();
    locked(runtime, "Plan", move || {
        let paths = SystemPaths::from_system()?;
        Ok(ItemsPlan {
            action,
            entries: plan_entries(&paths, &ids, action)?,
        })
    })
    .await
}

/// Applies `action` to every package in `ids` that it would change. Each
/// package is its own transaction, so one that fails leaves the others to
/// finish and reports its own message.
pub async fn run_items(
    runtime: &RuntimeState,
    ids: &[String],
    action: BulkAction,
    trust_approved: bool,
    shown: Option<&Shown>,
) -> Result<BulkResult, String> {
    let ids = ids.to_vec();
    let shown = shown.cloned();
    locked(runtime, "Batch", move || {
        let paths = SystemPaths::from_system()?;
        let entries = plan_entries(&paths, &ids, action)?;
        let mut result = BulkResult {
            completed: Vec::new(),
            failures: Vec::new(),
            backup_paths: Vec::new(),
        };
        if action != BulkAction::Uninstall {
            result.failures = ids
                .iter()
                .filter(|id| !entries.iter().any(|entry| entry.id == **id))
                .map(|id| BulkFailure {
                    id: id.clone(),
                    message: format!(
                        "{id} isn't in the marketplace catalog on this computer. Refresh, then try again."
                    ),
                })
                .collect();
        }
        for entry in entries.into_iter().filter(|entry| entry.will_run) {
            let outcome = match action {
                BulkAction::Install | BulkAction::Replace => {
                    package_to_install(&paths, &entry.id).and_then(|package| {
                        check_shown(&package, trust_approved, shown.as_ref())?;
                        let selected = crate::executor::read_ledger(&paths)?
                            .items
                            .get(&entry.id)
                            .map(|record| planner::selected_component_ids(record, &package.item));
                        crate::executor::install_components(
                            &paths,
                            &package,
                            action == BulkAction::Replace,
                            trust_approved,
                            selected.as_deref(),
                        )
                    })
                }
                BulkAction::Uninstall => {
                    crate::executor::uninstall_components(&paths, &entry.id, None).inspect(|_| {
                        forget_choices(&paths, &entry.id);
                    })
                }
            };
            match outcome {
                Ok(outcome) => {
                    result.completed.push(entry.id);
                    result.backup_paths.extend(outcome.backup_paths);
                }
                Err(message) => result.failures.push(BulkFailure {
                    id: entry.id,
                    message,
                }),
            }
        }
        report_operation(&paths, action, &result.completed);
        Ok(result)
    })
    .await
}

/// Installs the package in the folder `path` (`install --local`), through
/// the same planner and executor as a marketplace package. A folder whose
/// manifest declares several packages needs `package_id`.
pub fn install_local_at(
    paths: &SystemPaths,
    path: &Path,
    package_id: Option<&str>,
    trust_approved: bool,
    replace_unmanaged: bool,
) -> Result<(String, OperationOutcome), String> {
    let package = crate::package::read_local_package(path, package_id)?;
    let ledger = crate::executor::read_ledger(paths)?;
    if let Some(record) = ledger.items.get(&package.item.id) {
        if record.origin != package.origin {
            return Err(format!(
                "{} is already installed from the marketplace. Uninstall it first to try a local copy.",
                package.item.id
            ));
        }
    }
    let outcome = crate::executor::install_components(
        paths,
        &package,
        replace_unmanaged,
        trust_approved,
        None,
    )?;
    Ok((package.item.id, outcome))
}

pub async fn install_local(
    runtime: &RuntimeState,
    path: PathBuf,
    package_id: Option<String>,
    trust_approved: bool,
    replace_unmanaged: bool,
) -> Result<(String, OperationOutcome), String> {
    locked(runtime, "Local install", move || {
        install_local_at(
            &SystemPaths::from_system()?,
            &path,
            package_id.as_deref(),
            trust_approved,
            replace_unmanaged,
        )
    })
    .await
}

/// Writes a Claude Cowork plugin zip at `out_path` for the package or bundle
/// `id`. Installed packages export the version on this computer; others the
/// catalog's current version, downloaded and verified like an install.
pub async fn export_cowork(
    id: String,
    out_path: String,
) -> Result<crate::cowork::CoworkSummary, String> {
    run_blocking("Cowork export", move || {
        let paths = SystemPaths::from_system()?;
        let catalog = crate::delivery::cached_catalog(&paths).unwrap_or_default();
        let (members, plugin) = match catalog.bundles.iter().find(|bundle| bundle.id == id) {
            Some(bundle) => (
                bundle.members.clone(),
                crate::cowork::CoworkPlugin {
                    name: id.replace('/', "-"),
                    version: "1.0.0".to_string(),
                    description: bundle.description.clone(),
                    author: None,
                },
            ),
            None => {
                let package = known_package(&paths, &id)?;
                let version = match package.origin {
                    PackageOrigin::Marketplace => package.version.clone(),
                    PackageOrigin::Local { .. } => "0.0.0".to_string(),
                };
                let author = catalog
                    .package(&id)
                    .and_then(|listed| listed.publisher.as_ref())
                    .map(|publisher| {
                        publisher
                            .display_name
                            .clone()
                            .unwrap_or_else(|| publisher.account.clone())
                    });
                (
                    vec![id.clone()],
                    crate::cowork::CoworkPlugin {
                        name: id.replace('/', "-"),
                        version,
                        description: package.item.description.clone(),
                        author,
                    },
                )
            }
        };
        let roots = members
            .iter()
            .map(|member| known_package(&paths, member).map(|package| package.root))
            .collect::<Result<Vec<_>, _>>()?;
        crate::cowork::export(&plugin, &roots, Path::new(&out_path))
    })
    .await
}

/// An installed MCP server as `agent-plugins mcp-bridge` runs it.
#[derive(Clone, Debug)]
pub struct ResolvedMcpServer {
    /// `namespace/package`.
    pub installation_id: String,
    pub component_id: String,
    /// The name the agents list it under, `<ns>-<server>`.
    pub name: String,
    pub server: crate::mcp::McpServer,
    /// Every `${NAME}` the server reads, declared in `envMetadata` or not.
    pub environment: Vec<String>,
}

/// Resolves `server` (`ns/pkg`, or `ns/pkg/<component>` for a package with
/// several MCP servers) from the ledger and the installed version's files.
/// Only a server installed (and so approved) on this computer resolves.
pub fn resolve_mcp_server(paths: &SystemPaths, server: &str) -> Result<ResolvedMcpServer, String> {
    let mut parts = server.splitn(3, '/');
    let (Some(namespace), Some(package_id)) = (parts.next(), parts.next()) else {
        return Err(format!(
            "{server} is not an installed server such as data-team/warehouse."
        ));
    };
    let component_id = parts.next();
    let installation_id = format!("{namespace}/{package_id}");
    let ledger = crate::executor::read_ledger(paths)?;
    let record = ledger
        .items
        .get(&installation_id)
        .ok_or_else(|| format!("{installation_id} is not installed."))?;
    let package = installed_package(paths, record).ok_or_else(|| {
        format!("The files of {installation_id} are not on this computer; refresh to download them again.")
    })?;
    let bound = record
        .binding_ids
        .iter()
        .filter_map(|binding_id| ledger.bindings.get(binding_id))
        .map(|binding| binding.component_id.as_str())
        .collect::<BTreeSet<_>>();
    let candidates = package
        .item
        .components
        .iter()
        .filter(|component| component.kind == CatalogComponentKind::McpServer)
        .filter(|component| bound.contains(component.id.as_str()))
        .filter(|component| component_id.is_none_or(|id| component.id == id))
        .collect::<Vec<_>>();
    let component = match candidates.as_slice() {
        [component] => *component,
        [] => return Err(format!("{server} has no installed MCP server.")),
        _ => {
            return Err(format!(
            "{installation_id} has several MCP servers; name one, such as {installation_id}/{}.",
            candidates[0].id
        ))
        }
    };
    let definition = component
        .mcp_server
        .clone()
        .ok_or_else(|| format!("{server} has no server definition."))?;
    Ok(ResolvedMcpServer {
        installation_id,
        component_id: component.id.clone(),
        name: component.effective_name.clone(),
        environment: definition.environment_names().into_iter().collect(),
        server: definition,
    })
}

pub async fn reset_app(runtime: &RuntimeState) -> Result<BulkResult, String> {
    let _sync_guard = runtime.sync_lock.lock().await;
    let _guard = runtime.operation_lock.lock().await;
    run_blocking("Reset", move || {
        let paths = SystemPaths::from_system()?;
        // Reset must work when the ledger cannot be read; the executor then
        // removes what it can find and the state wipe takes the rest.
        let records = crate::executor::read_ledger(&paths)
            .map(|ledger| ledger.items.into_keys().collect::<Vec<_>>())
            .unwrap_or_default();
        let outcome = match crate::executor::reset_app(&paths) {
            Ok(outcome) => outcome,
            Err(message) => {
                let failures = records
                    .into_iter()
                    .map(|id| BulkFailure {
                        id,
                        message: format!("App reset transaction rolled back: {message}"),
                    })
                    .collect();
                return Ok(BulkResult {
                    completed: Vec::new(),
                    failures,
                    backup_paths: Vec::new(),
                });
            }
        };
        if crate::executor::read_ledger(&paths)
            .is_ok_and(|ledger| !ledger.read_only && !ledger.items.is_empty())
        {
            return Ok(BulkResult {
                completed: Vec::new(),
                failures: vec![BulkFailure {
                    id: "app".to_string(),
                    message: "Resources were reset, but ledger cleanup was incomplete.".to_string(),
                }],
                backup_paths: Vec::new(),
            });
        }
        wipe_app_state(&paths)?;
        Ok(BulkResult {
            completed: records,
            failures: Vec::new(),
            backup_paths: outcome.backup_paths,
        })
    })
    .await
}

fn wipe_app_state(paths: &SystemPaths) -> Result<(), String> {
    crate::state::forget_connection(paths);
    for root in paths.state_roots() {
        match crate::fs_retry::remove_dir_all(&root) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!("Could not remove {}: {error}", root.display()));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::test_paths;

    fn enable(paths: &SystemPaths, targets: &[crate::agent_profiles::TargetId]) {
        let profiles = targets
            .iter()
            .map(|target_id| crate::agent_profiles::AgentProfile {
                target_id: *target_id,
                enabled: true,
                scopes: vec!["user".to_string()],
                dialect_id: target_id.current_dialect(),
            })
            .collect::<Vec<_>>();
        crate::agent_profiles::write(paths, &profiles).expect("profiles");
    }

    const REMOTE: &str = r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json","mcpServers":{"query":{"type":"streamable-http","url":"https://warehouse.contoso.internal/mcp","headers":{"X-Region":"${WAREHOUSE_REGION}"},"auth":"negotiate"}}}"#;

    #[test]
    fn an_installed_mcp_server_resolves_with_its_variables() {
        let root = tempfile::tempdir().expect("root");
        let paths = test_paths(root.path());
        enable(&paths, &[crate::agent_profiles::TargetId::Cursor]);
        let source = root.path().join("package");
        crate::package::tests::write_package(
            &source,
            "data-team",
            "warehouse",
            "sql",
            Some(REMOTE),
        );
        let (id, _) = install_local_at(&paths, &source, None, true, false).expect("install");
        assert_eq!(id, "data-team/warehouse");
        let resolved = resolve_mcp_server(&paths, "data-team/warehouse").expect("resolved");
        assert_eq!(resolved.component_id, "server");
        assert_eq!(resolved.name, "data-team-query");
        assert_eq!(resolved.environment, ["WAREHOUSE_REGION"]);
        assert!(resolved.server.is_remote());
        assert!(resolve_mcp_server(&paths, "data-team/other").is_err());
        assert!(resolve_mcp_server(&paths, "data-team/warehouse/sql").is_err());
    }

    #[test]
    fn an_approval_covers_only_the_archive_the_dialog_showed() {
        let root = tempfile::tempdir().expect("root");
        crate::package::tests::write_package(root.path(), "acme", "tools", "review", Some(REMOTE));
        let package = crate::package::tests::snapshot_of(root.path(), "tools");
        let mut shown = Shown::new();
        shown.insert("acme/tools".to_string(), "b".repeat(64));
        assert!(check_shown(&package, true, Some(&shown)).is_err());
        shown.insert("acme/tools".to_string(), package.archive_digest.clone());
        assert!(check_shown(&package, true, Some(&shown)).is_ok());
        assert!(check_shown(&package, true, None).is_ok());
    }

    #[test]
    fn a_local_install_does_not_take_over_a_marketplace_one() {
        let root = tempfile::tempdir().expect("root");
        let paths = test_paths(root.path());
        enable(&paths, &[crate::agent_profiles::TargetId::Cursor]);
        let source = root.path().join("package");
        crate::package::tests::write_package(&source, "acme", "review", "review", None);
        crate::executor::install(
            &paths,
            &crate::package::tests::snapshot_of(&source, "review"),
            false,
            false,
        )
        .expect("marketplace install");
        let error = install_local_at(&paths, &source, None, false, false).expect_err("refused");
        assert!(error.contains("from the marketplace"), "{error}");
    }

    #[test]
    fn wiping_the_app_state_removes_every_state_root() {
        let root = tempfile::tempdir().expect("root");
        let paths = test_paths(root.path());
        crate::state::kv_set(&paths, "probe", &1).expect("state");
        for state_root in paths.state_roots() {
            std::fs::create_dir_all(&state_root).expect("root");
        }
        wipe_app_state(&paths).expect("wipe");
        assert!(paths.state_roots().iter().all(|path| !path.exists()));
        wipe_app_state(&paths).expect("missing roots are fine");
    }
}
