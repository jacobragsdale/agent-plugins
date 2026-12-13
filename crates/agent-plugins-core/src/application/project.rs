//! Builds the window's [`AppState`] from the catalog, the ledger, and the
//! cached package versions. Nothing here downloads.

use super::packages::installed_package;
use crate::agent_profiles::{self, TargetId};
use crate::app_state::{
    AppState, AutoUpdateReport, BundleState, CatalogItemState, ComponentState, Composition,
    Connectivity, ConnectorState, DeprecationState, EnvVarState, MarketplaceMeta, PackageKind,
    ProvenanceState, StarterKitState,
};
use crate::catalog::{CatalogComponent, CatalogComponentKind, CatalogItem};
use crate::delivery::{Catalog, CatalogPackage, McpServerFacts};
use crate::ledger::{InstallationLedger, InstallationRecord};
use crate::mcp::McpServer;
use crate::package::{PackageOrigin, PackageSnapshot};
use crate::paths::SystemPaths;
use crate::resource::OperationPlan;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

/// What the last sync learned, for cached loads between syncs.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct SyncStatus {
    /// When a sync last reached the marketplace; 0 for never.
    pub(super) checked_at: u64,
    pub(super) connectivity: Connectivity,
    pub(super) message: Option<String>,
}

pub(super) const SYNC_STATUS_KV: &str = "sync-status";

pub(super) fn read_sync_status(paths: &SystemPaths) -> SyncStatus {
    crate::state::kv_get(paths, SYNC_STATUS_KV)
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub(super) fn write_sync_status(paths: &SystemPaths, status: &SyncStatus) {
    if read_sync_status(paths) == *status {
        return;
    }
    if let Err(error) = crate::state::kv_set(paths, SYNC_STATUS_KV, status) {
        eprintln!("Could not save the sync status: {error}");
    }
}

pub(super) fn cache_dir(paths: &SystemPaths) -> std::path::PathBuf {
    paths.cache.join("agent-plugins")
}

/// The state from what is on this computer, with what the last sync learned.
pub(super) fn cached_state(paths: &SystemPaths) -> Result<AppState, String> {
    let status = read_sync_status(paths);
    let mut state = build_app_state(
        paths,
        crate::delivery::cached_catalog(paths).as_ref(),
        status.checked_at,
        AutoUpdateReport::default(),
        status.message,
    )?;
    state.connectivity = status.connectivity;
    state.sync_in_progress = super::sync::sync_in_progress();
    let cache = cache_dir(paths);
    if state.marketplace_url.is_some() {
        state.identity = read_identity_cache(&cache);
        state.preflight = crate::preflight::PreflightReport::read_cache(&cache);
    }
    Ok(state)
}

pub(super) fn build_app_state(
    paths: &SystemPaths,
    catalog: Option<&Catalog>,
    checked: u64,
    report: AutoUpdateReport,
    catalog_message: Option<String>,
) -> Result<AppState, String> {
    let state_revision = crate::state::state_revision(paths);
    let ledger = crate::executor::read_ledger(paths)?;
    let profiles = crate::planner::current_profiles(paths);
    let empty = Catalog::default();
    let catalog = catalog.unwrap_or(&empty);
    let mut items = Vec::new();
    for listed in &catalog.packages {
        // A revoked package is not offered; one still installed stays below
        // so removing it can be retried.
        if catalog.revoked.contains(&listed.id) && !ledger.items.contains_key(&listed.id) {
            continue;
        }
        items.push(item_state(
            paths,
            &ledger,
            &profiles,
            &listed.id,
            Some(listed),
        ));
    }
    let listed_ids = items
        .iter()
        .map(|item| item.id.clone())
        .collect::<BTreeSet<_>>();
    for id in ledger.items.keys() {
        if !listed_ids.contains(id) {
            items.push(item_state(paths, &ledger, &profiles, id, None));
        }
    }
    items.sort_by(|left, right| left.id.cmp(&right.id));
    let marketplace_url = crate::locator::marketplace_base_url().map(str::to_string);
    Ok(AppState {
        checked_at_epoch_seconds: checked,
        connectivity: Connectivity::Online,
        sync_in_progress: false,
        state_revision,
        auto_update_report: report,
        catalog_message,
        items,
        bundles: catalog
            .bundles
            .iter()
            .map(|bundle| BundleState {
                id: bundle.id.clone(),
                namespace: bundle.namespace.clone(),
                bundle_id: bundle.bundle_id.clone(),
                name: bundle.name.clone(),
                description: bundle.description.clone(),
                members: bundle.members.clone(),
                composition: Composition {
                    skills: bundle.composition.skills,
                    mcp_servers: bundle.composition.mcp_servers,
                },
                updated_at: bundle.updated_at.clone(),
                restricted: bundle.restricted,
                shared_with_you: bundle.shared_with_you,
            })
            .collect(),
        starter_kits: catalog
            .starter_kits
            .iter()
            .map(|kit| StarterKitState {
                namespace: kit.namespace.clone(),
                team_name: kit.team_name.clone(),
                bundle: kit.bundle.clone(),
            })
            .collect(),
        onboarding_bundle: catalog.onboarding_bundle.clone(),
        agent_profiles: agent_profiles::states(paths)?,
        marketplace_url,
        download_url: crate::locator::download_url().map(str::to_string),
        identity: None,
        preflight: None,
        notifications: Vec::new(),
        log_path: Some(crate::host_setup::log_path(paths).display().to_string()),
    })
}

/// The files to describe `id` from: the installed version's, else a cached
/// copy of the catalog's version. `None` for a package not downloaded yet,
/// which is described from the catalog's facts alone.
fn known_package(
    paths: &SystemPaths,
    record: Option<&InstallationRecord>,
    listed: Option<&CatalogPackage>,
) -> Option<PackageSnapshot> {
    match record {
        Some(record) => installed_package(paths, record),
        None => {
            let listed = listed?;
            crate::delivery::cached_package(
                paths,
                &listed.id,
                &listed.version,
                &listed.archive_digest,
            )
        }
    }
}

fn item_state(
    paths: &SystemPaths,
    ledger: &InstallationLedger,
    profiles: &[agent_profiles::AgentProfile],
    id: &str,
    listed: Option<&CatalogPackage>,
) -> CatalogItemState {
    let record = ledger.items.get(id);
    let package = known_package(paths, record, listed);
    let plan = package
        .as_ref()
        .and_then(|package| crate::planner::plan(paths, package, Some(profiles), None).ok());
    let status =
        super::status::package_status(paths, ledger, id, listed, package.as_ref(), plan.as_ref());
    let (namespace, package_id) = id.split_once('/').unwrap_or((id, ""));
    // What an approval names: the archive an install would use. That is
    // the catalog's version, unless the package is pinned or local, when it
    // is the one on this computer.
    let follows_catalog = record.is_none_or(|record| {
        record.origin == PackageOrigin::Marketplace && record.pinned_version.is_none()
    });
    let digest = match (listed, &package) {
        (Some(listed), _) if follows_catalog => listed.archive_digest.clone(),
        (_, Some(package)) => super::items::approval_digest(package).to_string(),
        _ => String::new(),
    };
    let mut state = CatalogItemState {
        id: id.to_string(),
        namespace: namespace.to_string(),
        package_id: package_id.to_string(),
        name: listed
            .map(|listed| listed.name.clone())
            .or_else(|| record.map(|record| record.name.clone()))
            .unwrap_or_else(|| id.to_string()),
        description: listed
            .map(|listed| listed.description.clone())
            .or_else(|| record.map(|record| record.description.clone()))
            .unwrap_or_default(),
        kind: PackageKind::Skill,
        tags: Vec::new(),
        version: listed.map(|listed| listed.version.clone()),
        installed_version: record
            .map(|record| record.version.clone())
            .filter(|version| !version.is_empty()),
        pinned_version: record
            .and_then(|record| record.pinned_version.clone())
            .filter(|version| !version.is_empty()),
        origin: match record.map(|record| &record.origin) {
            Some(PackageOrigin::Local { .. }) => "local".to_string(),
            _ => "marketplace".to_string(),
        },
        manual_invocation: false,
        components: Vec::new(),
        compatibility: plan
            .as_ref()
            .map(|plan| plan.compatibility.clone())
            .unwrap_or_default(),
        status,
        requires_approval: false,
        risk_details: Vec::new(),
        connectors: Vec::new(),
        digest,
        trust_tier: listed.and_then(|listed| listed.trust_tier.clone()),
        deprecated: listed
            .and_then(|listed| listed.deprecated.as_ref())
            .or_else(|| {
                package
                    .as_ref()
                    .and_then(|package| package.item.deprecated.as_ref())
            })
            .map(|deprecated| DeprecationState {
                replaced_by: deprecated.replaced_by.clone(),
                message: deprecated.message.clone(),
            }),
        provenance: listed
            .and_then(|listed| listed.provenance.as_ref())
            .map(|provenance| ProvenanceState {
                source_repo_url: provenance.source_repo_url.clone(),
                source_branch: provenance.source_branch.clone(),
                source_path: provenance.source_path.clone(),
                source_commit: provenance.source_commit.clone(),
                managed_by_git: provenance.managed_by_git,
            }),
        marketplace: listed.map(|listed| MarketplaceMeta {
            publisher: listed
                .publisher
                .as_ref()
                .map(|publisher| {
                    publisher
                        .display_name
                        .clone()
                        .unwrap_or_else(|| publisher.account.clone())
                })
                .unwrap_or_default(),
            publisher_account: listed
                .publisher
                .as_ref()
                .map(|publisher| publisher.account.clone())
                .unwrap_or_default(),
            team_name: listed.team_name.clone(),
            published_at: listed.published_at.clone(),
            installs: listed.installs,
            active_users: listed.active_users,
            restricted: listed.restricted,
            shared_with_you: listed.shared_with_you,
        }),
    };
    match &package {
        Some(package) => describe_from_files(
            paths,
            ledger,
            record,
            &package.item,
            plan.as_ref(),
            &mut state,
        ),
        None => describe_from_catalog(listed, &mut state),
    }
    state
}

/// Components, connectors and approval from the package's own files.
fn describe_from_files(
    paths: &SystemPaths,
    ledger: &InstallationLedger,
    record: Option<&InstallationRecord>,
    item: &CatalogItem,
    plan: Option<&OperationPlan>,
    state: &mut CatalogItemState,
) {
    let skills = count(item, CatalogComponentKind::Skill);
    state.kind = PackageKind::of(skills, item.components.len() - skills);
    if state.tags.is_empty() {
        state.tags = item.tags.clone();
    }
    if let Some(plan) = plan {
        state.requires_approval = crate::planner::needs_approval(item, plan, ledger);
        state.risk_details = crate::planner::preview(item, plan).risk_details;
    }
    let choices = crate::choices::read_or_default(paths);
    let overrides = crate::invocation::read_or_default(paths);
    let manual = |component| crate::invocation::effective(&overrides, &item.id, component);
    let skill_components = item
        .components
        .iter()
        .filter(|component| component.kind == CatalogComponentKind::Skill)
        .collect::<Vec<_>>();
    state.manual_invocation =
        !skill_components.is_empty() && skill_components.iter().all(|component| manual(component));
    state.components = item
        .components
        .iter()
        .map(|component| ComponentState {
            id: component.id.clone(),
            kind: component_kind_label(component.kind).to_string(),
            description: component.description.clone(),
            manual_invocation: manual(component),
            status: super::status::component_status(
                paths,
                ledger,
                &item.id,
                &component.id,
                state.status,
            ),
            requires_approval: crate::planner::requires_approval(&[component])
                && !plan.is_some_and(|plan| {
                    crate::planner::mcp_entries_owned(plan, ledger, Some(&component.id))
                }),
            excluded_apps: choices.excluded(&item.id, &component.id),
        })
        .collect();
    let tier = state.trust_tier.clone();
    state.connectors = item
        .components
        .iter()
        .filter_map(|component| Some((component, component.mcp_server.as_ref()?)))
        .map(|(component, server)| {
            connector_from_server(component, server, plan, ledger, record, tier.as_deref())
        })
        .collect();
}

fn count(item: &CatalogItem, kind: CatalogComponentKind) -> usize {
    item.components
        .iter()
        .filter(|component| component.kind == kind)
        .count()
}

/// Components and connectors from the catalog's facts, for a package whose
/// archive is not on this computer.
fn describe_from_catalog(listed: Option<&CatalogPackage>, state: &mut CatalogItemState) {
    let Some(listed) = listed else {
        return;
    };
    state.tags = listed.tags.clone();
    state.kind = match listed.kind.as_str() {
        "mcp" => PackageKind::Mcp,
        "mixed" => PackageKind::Mixed,
        _ => PackageKind::Skill,
    };
    state.components = listed
        .components
        .iter()
        .map(|component| {
            let mcp = component.kind == "mcp";
            ComponentState {
                id: component.name.clone(),
                kind: if mcp { "mcpServer" } else { "skill" }.to_string(),
                description: component.description.clone().unwrap_or_default(),
                manual_invocation: false,
                status: state.status,
                requires_approval: mcp,
                excluded_apps: Vec::new(),
            }
        })
        .collect();
    state.requires_approval = !listed.mcp_servers.is_empty();
    state.connectors = listed
        .mcp_servers
        .iter()
        .map(|facts| connector_from_facts(&listed.namespace, facts, state.trust_tier.as_deref()))
        .collect();
    state.risk_details = state
        .connectors
        .iter()
        .map(|connector| connector.detail.clone())
        .collect();
}

fn component_kind_label(kind: CatalogComponentKind) -> &'static str {
    match kind {
        CatalogComponentKind::Skill => "skill",
        CatalogComponentKind::McpServer => "mcpServer",
    }
}

fn remote_tier(tier: Option<&str>) -> String {
    match tier {
        Some(tier @ ("internal-remote" | "external-remote")) => tier.to_string(),
        _ => "external-remote".to_string(),
    }
}

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_else(|| url.to_string())
}

fn app_name(target_id: &str) -> Option<String> {
    TargetId::ALL
        .into_iter()
        .find(|target| target.as_str() == target_id)
        .map(|target| target.display_name().to_string())
}

/// Each MCP server the package would install, as the approval prompt shows it.
fn connector_from_server(
    component: &CatalogComponent,
    server: &McpServer,
    plan: Option<&OperationPlan>,
    ledger: &InstallationLedger,
    record: Option<&InstallationRecord>,
    tier: Option<&str>,
) -> ConnectorState {
    let metadata = server.env_metadata();
    let environment = server
        .environment_names()
        .into_iter()
        .filter(|name| agent_plugins_env::user_env::check_name(name).is_ok())
        .map(|name| {
            let declared = metadata.get(&name);
            EnvVarState {
                is_set: agent_plugins_env::user_env::is_set(&name),
                required: declared.is_none_or(|declared| declared.required),
                secret: declared.is_some_and(|declared| declared.secret),
                description: declared.and_then(|declared| declared.description.clone()),
                help_url: declared.and_then(|declared| declared.help_url.clone()),
                name,
            }
        })
        .collect();
    let apps = plan
        .into_iter()
        .flat_map(|plan| &plan.compatibility)
        .filter(|report| report.component_id == component.id && report.capability.is_supported())
        .filter_map(|report| app_name(&report.target_id))
        .collect();
    let installed_apps = record
        .into_iter()
        .flat_map(|record| &record.binding_ids)
        .filter_map(|binding_id| ledger.bindings.get(binding_id))
        .filter(|binding| binding.component_id == component.id)
        .filter_map(|binding| app_name(&binding.target_id))
        .collect::<Vec<_>>();
    let installed = !installed_apps.is_empty();
    let (summary, url, command, missing_program, trust_tier) = match server {
        McpServer::Stdio { command, .. } => (
            format!("Starts a program called {command} on this computer."),
            None,
            Some(command.clone()),
            agent_plugins_env::find_program(command)
                .is_none()
                .then(|| program_to_install(command)),
            "local".to_string(),
        ),
        McpServer::StreamableHttp { url, .. } | McpServer::Sse { url, .. } => (
            format!("Sends your requests to {}.", host_of(url)),
            Some(url.clone()),
            None,
            None,
            remote_tier(tier),
        ),
    };
    ConnectorState {
        component_id: component.id.clone(),
        name: component.effective_name.clone(),
        transport: server.transport().to_string(),
        url,
        command,
        auth: server.auth().map(str::to_string),
        summary,
        detail: crate::planner::risk_detail(&component.effective_name, server),
        environment,
        runtime: server.runtime().map(str::to_string),
        missing_program,
        trust_tier,
        apps,
        installed_apps,
        changed: installed
            && !plan.is_some_and(|plan| {
                crate::planner::mcp_entries_owned(plan, ledger, Some(&component.id))
            }),
    }
}

fn connector_from_facts(
    namespace: &str,
    facts: &McpServerFacts,
    tier: Option<&str>,
) -> ConnectorState {
    let name = format!("{namespace}-{}", facts.name);
    let remote = facts.transport != "stdio";
    let detail = match (&facts.url, &facts.command) {
        (Some(url), _) if remote => format!("{name} connects to {url}"),
        (_, Some(command)) => {
            let mut line = format!("{name} runs: {command}");
            for arg in &facts.args {
                line.push(' ');
                line.push_str(arg);
            }
            line
        }
        _ => name.clone(),
    };
    ConnectorState {
        component_id: facts.name.clone(),
        transport: facts.transport.clone(),
        url: facts.url.clone(),
        command: facts.command.clone(),
        auth: facts.auth.clone().filter(|auth| auth != "none"),
        summary: match (&facts.url, &facts.command) {
            (Some(url), _) if remote => format!("Sends your requests to {}.", host_of(url)),
            (_, Some(command)) => format!("Starts a program called {command} on this computer."),
            _ => String::new(),
        },
        detail,
        environment: facts
            .env
            .iter()
            .filter(|env| agent_plugins_env::user_env::check_name(&env.name).is_ok())
            .map(|env| EnvVarState {
                name: env.name.clone(),
                is_set: agent_plugins_env::user_env::is_set(&env.name),
                required: env.required,
                secret: env.secret,
                description: env.description.clone(),
                help_url: env.help_url.clone(),
            })
            .collect(),
        runtime: facts.runtime.clone(),
        missing_program: facts
            .command
            .as_deref()
            .filter(|command| !remote && agent_plugins_env::find_program(command).is_none())
            .map(program_to_install),
        trust_tier: if remote {
            remote_tier(tier)
        } else {
            "local".to_string()
        },
        name,
        apps: Vec::new(),
        installed_apps: Vec::new(),
        changed: false,
    }
}

/// What a person installs to get `command`, named the way IT would know it.
fn program_to_install(command: &str) -> String {
    match command
        .to_ascii_lowercase()
        .trim_end_matches(".exe")
        .trim_end_matches(".cmd")
    {
        "npx" | "node" | "npm" => "Node.js".to_string(),
        "uvx" | "uv" => "uv".to_string(),
        "docker" => "Docker Desktop".to_string(),
        "python" | "python3" | "py" => "Python".to_string(),
        other => other.to_string(),
    }
}

pub(super) const IDENTITY_CACHE_FILE: &str = "marketplace-identity.json";

/// Stores what the marketplace said about the caller and returns the identity
/// to show. Only a 401 or 403 means the identity is gone; when the server
/// could not be asked, the cached identity stays.
pub(super) fn remember_identity(
    cache: &Path,
    report: &crate::preflight::PreflightReport,
    me: Option<crate::marketplace::Me>,
) -> Option<crate::app_state::MarketplaceIdentity> {
    let identity = me.map(|me| crate::app_state::MarketplaceIdentity {
        account: me.account,
        namespace: me.namespace,
        display_name: me.display_name,
        admin: me.admin,
        auth_mode: report.auth_mode.clone(),
        namespaces: me.namespaces,
        teams: me.teams,
        suggestions_waiting: me.suggestions_waiting,
        reports_waiting: me.reports_waiting,
        unread_notifications: me.unread_notifications,
    });
    let rejected = report.checks.iter().any(|check| {
        check.id == "auth.identity"
            && (check.detail.contains("HTTP 401") || check.detail.contains("HTTP 403"))
    });
    let path = cache.join(IDENTITY_CACHE_FILE);
    match identity {
        Some(identity) => {
            if let Ok(json) = serde_json::to_vec(&identity) {
                let _ = std::fs::create_dir_all(cache);
                let _ = crate::fs_retry::replace_file(&path, &json);
            }
            Some(identity)
        }
        None if rejected => {
            let _ = std::fs::remove_file(path);
            None
        }
        None => read_identity_cache(cache),
    }
}

pub(super) fn read_identity_cache(cache: &Path) -> Option<crate::app_state::MarketplaceIdentity> {
    let bytes = std::fs::read(cache.join(IDENTITY_CACHE_FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delivery::{ComponentFacts, EnvFact};
    use crate::install::ItemStatus;
    use crate::state::tests::test_paths;

    #[test]
    fn a_package_not_downloaded_is_described_from_the_catalog() {
        let root = tempfile::tempdir().expect("root");
        let paths = test_paths(root.path());
        let catalog = Catalog {
            packages: vec![CatalogPackage {
                id: "data-team/warehouse".to_string(),
                namespace: "data-team".to_string(),
                package_id: "warehouse".to_string(),
                kind: "mixed".to_string(),
                name: "Warehouse".to_string(),
                version: "1.2.0".to_string(),
                archive_digest: "d".repeat(64),
                tags: vec!["data".to_string()],
                trust_tier: Some("internal-remote".to_string()),
                components: vec![
                    ComponentFacts {
                        kind: "skill".to_string(),
                        name: "sql".to_string(),
                        ..ComponentFacts::default()
                    },
                    ComponentFacts {
                        kind: "mcp".to_string(),
                        name: "query".to_string(),
                        transport: Some("streamable-http".to_string()),
                        ..ComponentFacts::default()
                    },
                ],
                mcp_servers: vec![McpServerFacts {
                    name: "query".to_string(),
                    transport: "streamable-http".to_string(),
                    url: Some("https://warehouse.contoso.internal/mcp".to_string()),
                    auth: Some("negotiate".to_string()),
                    env: vec![EnvFact {
                        name: "WAREHOUSE_TEST_REGION_UNSET".to_string(),
                        required: true,
                        ..EnvFact::default()
                    }],
                    ..McpServerFacts::default()
                }],
                ..CatalogPackage::default()
            }],
            revoked: vec!["data-team/pulled".to_string()],
            ..Catalog::default()
        };
        let state = build_app_state(&paths, Some(&catalog), 7, AutoUpdateReport::default(), None)
            .expect("state");
        assert_eq!(state.items.len(), 1);
        let item = &state.items[0];
        assert_eq!(item.status, ItemStatus::Available);
        assert_eq!(item.kind, PackageKind::Mixed);
        assert_eq!(item.digest, "d".repeat(64));
        assert!(item.requires_approval);
        let connector = &item.connectors[0];
        assert_eq!(connector.name, "data-team-query");
        assert_eq!(connector.trust_tier, "internal-remote");
        assert_eq!(connector.auth.as_deref(), Some("negotiate"));
        assert!(!connector.environment[0].is_set);
        assert_eq!(item.components[1].kind, "mcpServer");
    }

    #[test]
    fn an_installed_local_package_is_listed_with_its_origin() {
        let root = tempfile::tempdir().expect("root");
        let paths = test_paths(root.path());
        crate::agent_profiles::write(
            &paths,
            &[crate::agent_profiles::AgentProfile {
                target_id: TargetId::Cursor,
                enabled: true,
                scopes: vec!["user".to_string()],
                dialect_id: TargetId::Cursor.current_dialect(),
            }],
        )
        .expect("profiles");
        let source = root.path().join("package");
        crate::package::tests::write_package(&source, "acme", "review", "review", None);
        super::super::items::install_local_at(&paths, &source, None, false, false)
            .expect("install");
        let state =
            build_app_state(&paths, None, 0, AutoUpdateReport::default(), None).expect("state");
        let item = &state.items[0];
        assert_eq!(item.origin, "local");
        assert_eq!(item.installed_version.as_deref(), Some("local"));
        assert_eq!(item.status, ItemStatus::Installed);
        assert_eq!(item.tags, ["team", "data", "sql"]);
    }
}
