//! Builds [`AppState`] from the catalog, the ledger, and cached package
//! versions. Nothing here downloads.

use super::packages::installed_package;
use crate::agent_profiles;
use crate::app_state::{
    AppState, AutoUpdateReport, BundleState, CatalogItemState, ComponentState, Connectivity,
    ConnectorState, EnvVarState, PackageKind,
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

/// The state from what is on this computer, with what the last sync learned.
pub(super) fn cached_state(paths: &SystemPaths) -> Result<AppState, String> {
    let status = read_sync_status(paths);
    let mut state = build_app_state(
        paths,
        crate::delivery::cached_catalog(paths).as_ref(),
        AutoUpdateReport::default(),
        status.message,
    )?;
    state.connectivity = status.connectivity;
    Ok(state)
}

pub(super) fn build_app_state(
    paths: &SystemPaths,
    catalog: Option<&Catalog>,
    report: AutoUpdateReport,
    catalog_message: Option<String>,
) -> Result<AppState, String> {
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
    Ok(AppState {
        connectivity: Connectivity::Online,
        auto_update_report: report,
        catalog_message,
        items,
        bundles: catalog
            .bundles
            .iter()
            .map(|bundle| BundleState {
                id: bundle.id.clone(),
                name: bundle.name.clone(),
                members: bundle.members.clone(),
            })
            .collect(),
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
    let trust_tier = listed.and_then(|listed| listed.trust_tier.as_deref());
    let mut state = CatalogItemState {
        id: id.to_string(),
        name: listed
            .map(|listed| listed.name.clone())
            .or_else(|| record.map(|record| record.name.clone()))
            .unwrap_or_else(|| id.to_string()),
        kind: PackageKind::Skill,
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
        status,
        requires_approval: false,
        risk_details: Vec::new(),
        connectors: Vec::new(),
        digest,
    };
    match &package {
        Some(package) => describe_from_files(
            paths,
            ledger,
            &package.item,
            plan.as_ref(),
            trust_tier,
            &mut state,
        ),
        None => describe_from_catalog(listed, trust_tier, &mut state),
    }
    state
}

/// Components, connectors and approval from the package's own files.
fn describe_from_files(
    paths: &SystemPaths,
    ledger: &InstallationLedger,
    item: &CatalogItem,
    plan: Option<&OperationPlan>,
    tier: Option<&str>,
    state: &mut CatalogItemState,
) {
    let skills = count(item, CatalogComponentKind::Skill);
    state.kind = PackageKind::of(skills, item.components.len() - skills);
    if let Some(plan) = plan {
        state.requires_approval = crate::planner::needs_approval(item, plan, ledger);
        state.risk_details = crate::planner::risk_details(item, plan);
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
    state.connectors = item
        .components
        .iter()
        .filter_map(|component| Some((component, component.mcp_server.as_ref()?)))
        .map(|(component, server)| connector_from_server(component, server, tier))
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
fn describe_from_catalog(
    listed: Option<&CatalogPackage>,
    tier: Option<&str>,
    state: &mut CatalogItemState,
) {
    let Some(listed) = listed else {
        return;
    };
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
                status: state.status,
                requires_approval: mcp,
                excluded_apps: Vec::new(),
            }
        })
        .collect();
    state.requires_approval = !listed.mcp_servers.is_empty();
    let mut risk_details = Vec::new();
    state.connectors = listed
        .mcp_servers
        .iter()
        .map(|facts| {
            let (connector, detail) = connector_from_facts(&listed.namespace, facts, tier);
            risk_details.push(detail);
            connector
        })
        .collect();
    state.risk_details = risk_details;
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

/// Each MCP server the package would install, as the approval prompt shows it.
fn connector_from_server(
    component: &CatalogComponent,
    server: &McpServer,
    tier: Option<&str>,
) -> ConnectorState {
    let metadata = server.env_metadata();
    let environment = server
        .environment_names()
        .into_iter()
        .filter(|name| crate::env::user_env::check_name(name).is_ok())
        .map(|name| {
            let declared = metadata.get(&name);
            EnvVarState {
                is_set: crate::env::user_env::is_set(&name),
                required: declared.is_none_or(|declared| declared.required),
                secret: declared.is_some_and(|declared| declared.secret),
                description: declared.and_then(|declared| declared.description.clone()),
                help_url: declared.and_then(|declared| declared.help_url.clone()),
                name,
            }
        })
        .collect();
    let (summary, url, command, trust_tier) = match server {
        McpServer::Stdio { command, .. } => (
            format!("Starts a program called {command} on this computer."),
            None,
            Some(command.clone()),
            "local".to_string(),
        ),
        McpServer::StreamableHttp { url, .. } | McpServer::Sse { url, .. } => (
            format!("Sends your requests to {}.", host_of(url)),
            Some(url.clone()),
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
        summary,
        environment,
        trust_tier,
    }
}

fn connector_from_facts(
    namespace: &str,
    facts: &McpServerFacts,
    tier: Option<&str>,
) -> (ConnectorState, String) {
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
    let connector = ConnectorState {
        component_id: facts.name.clone(),
        transport: facts.transport.clone(),
        url: facts.url.clone(),
        command: facts.command.clone(),
        summary: match (&facts.url, &facts.command) {
            (Some(url), _) if remote => format!("Sends your requests to {}.", host_of(url)),
            (_, Some(command)) => format!("Starts a program called {command} on this computer."),
            _ => String::new(),
        },
        environment: facts
            .env
            .iter()
            .filter(|env| crate::env::user_env::check_name(&env.name).is_ok())
            .map(|env| EnvVarState {
                name: env.name.clone(),
                is_set: crate::env::user_env::is_set(&env.name),
                required: env.required,
                secret: env.secret,
                description: env.description.clone(),
                help_url: env.help_url.clone(),
            })
            .collect(),
        trust_tier: if remote {
            remote_tier(tier)
        } else {
            "local".to_string()
        },
        name,
    };
    (connector, detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_profiles::TargetId;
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
        let state = build_app_state(&paths, Some(&catalog), AutoUpdateReport::default(), None)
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
            build_app_state(&paths, None, AutoUpdateReport::default(), None).expect("state");
        let item = &state.items[0];
        assert_eq!(item.origin, "local");
        assert_eq!(item.installed_version.as_deref(), Some("local"));
        assert_eq!(item.status, ItemStatus::Installed);
    }
}
