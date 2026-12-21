//! Pure package planning, adapter fan-out, coalescing, and structural preflight.

use crate::adapters::{adapter, PlanningContext};
use crate::agent_profiles::{self, AgentProfile};
use crate::catalog::{CatalogComponent, CatalogComponentKind, CatalogItem};
use crate::ledger::{InstallationLedger, InstallationRecord};
use crate::package::PackageSnapshot;
use crate::paths::SystemPaths;
use crate::resource::{
    normalized_path, stable_id, BindingPlan, CompatibilityReport, DesiredPath, DesiredResource,
    OperationPlan, PathMaterialization,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const REDETECT_INTERVAL: Duration = Duration::from_secs(60);

/// Plans `package` for every enabled app. Only global (per-person) installs
/// are planned today.
pub fn plan(
    paths: &SystemPaths,
    package: &PackageSnapshot,
    profiles: Option<&[AgentProfile]>,
    component_ids: Option<&[String]>,
) -> Result<OperationPlan, String> {
    if let Some(profiles) = profiles {
        return plan_portable(paths, package, profiles, component_ids);
    }
    plan_portable(paths, package, &current_profiles(paths), component_ids)
}

/// The agent profiles to plan with. Read these once to plan many packages.
pub fn current_profiles(paths: &SystemPaths) -> Vec<AgentProfile> {
    let profiles = agent_profiles::read(paths);
    // No enabled agent usually means detection missed one; look again once
    // before telling the user to install an app.
    if !profiles.iter().any(|profile| profile.enabled) && redetect_due() {
        agent_profiles::refresh_detection();
        return agent_profiles::read(paths);
    }
    profiles
}

/// Whether planning may ask for a fresh detection. At most once a minute,
/// because every package on screen is planned and detection runs processes.
fn redetect_due() -> bool {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    if cfg!(test) {
        // Detection writes the real profile file; tests never re-detect.
        return false;
    }
    let Ok(mut last) = LAST.lock() else {
        return false;
    };
    if last.is_some_and(|at| at.elapsed() < REDETECT_INTERVAL) {
        return false;
    }
    *last = Some(Instant::now());
    true
}

pub fn package_component_ids(item: &CatalogItem) -> Vec<String> {
    item.components
        .iter()
        .map(|component| component.id.clone())
        .collect()
}

pub fn selected_component_ids(record: &InstallationRecord, item: &CatalogItem) -> Vec<String> {
    if record.selected_component_ids.is_empty() {
        return package_component_ids(item);
    }
    record
        .selected_component_ids
        .iter()
        .filter(|id| item.components.iter().any(|component| component.id == **id))
        .cloned()
        .collect()
}

pub fn validate_component_id(item: &CatalogItem, component_id: &str) -> Result<(), String> {
    if item
        .components
        .iter()
        .any(|component| component.id == component_id)
    {
        Ok(())
    } else {
        Err(format!("{} has no component {component_id}.", item.id))
    }
}

fn selected_components<'a>(
    item: &'a CatalogItem,
    component_ids: Option<&[String]>,
) -> Result<Vec<&'a CatalogComponent>, String> {
    let Some(component_ids) = component_ids else {
        return Ok(item.components.iter().collect());
    };
    if component_ids.is_empty() {
        return Ok(item.components.iter().collect());
    }
    let mut selected = Vec::new();
    for component_id in component_ids {
        validate_component_id(item, component_id)?;
        let component = item
            .components
            .iter()
            .find(|component| component.id == *component_id)
            .expect("validated");
        selected.push(component);
    }
    Ok(selected)
}

fn plan_portable(
    paths: &SystemPaths,
    package: &PackageSnapshot,
    profiles: &[AgentProfile],
    component_ids: Option<&[String]>,
) -> Result<OperationPlan, String> {
    let item = &package.item;
    let enabled = profiles
        .iter()
        .filter(|profile| profile.enabled)
        .collect::<Vec<_>>();
    if enabled.is_empty() {
        return Err(format!(
            "No supported AI agent was detected. {}",
            crate::agent_profiles::INSTALL_AN_APP
        ));
    }
    let context = PlanningContext {
        paths,
        source_root: &package.root,
    };
    let components = selected_components(item, component_ids)?;
    if components.is_empty() {
        return Err(format!("{} has no components to install.", item.id));
    }
    let mut plan = OperationPlan::default();
    let overrides = crate::invocation::read_or_default(paths);
    let choices = crate::choices::read_or_default(paths);

    for profile in enabled {
        let target_adapter = adapter(profile.target_id);
        for component in &components {
            // The person kept this component out of this agent.
            if choices.is_excluded(&item.id, &component.id, profile.target_id.as_str()) {
                continue;
            }
            let mut target_plan = target_adapter.plan(component, profile, &context)?;
            let manual = crate::invocation::override_for(&overrides, &item.id, component);
            for resource in &mut target_plan.resources {
                if let DesiredResource::Path(DesiredPath {
                    materialization:
                        PathMaterialization::AgentSkill {
                            disable_model_invocation,
                            ..
                        },
                    ..
                }) = resource
                {
                    *disable_model_invocation = manual;
                }
            }
            let target_id = profile.target_id.as_str().to_string();
            plan.compatibility.push(CompatibilityReport {
                component_id: component.id.clone(),
                target_id: target_id.clone(),
                capability: target_plan.capability.clone(),
            });
            plan.warnings.extend(target_plan.warnings);
            if !target_plan.capability.is_supported() {
                continue;
            }
            let binding_id = stable_id(
                "binding",
                &format!("{}:{}:{}:user", item.id, component.id, target_id),
            );
            let mut resource_ids = Vec::new();
            for resource in target_plan.resources {
                resource_ids.push(plan.add_resource(
                    resource,
                    &binding_id,
                    profile.target_id.as_str(),
                    &profile.dialect_id,
                )?);
            }
            plan.add_binding(BindingPlan {
                id: binding_id,
                installation_id: item.id.clone(),
                component_id: component.id.clone(),
                target_id,
                dialect_id: profile.dialect_id.clone(),
                scope: "user".to_string(),
                capability: target_plan.capability,
                resource_ids,
            })?;
        }
    }
    plan.warnings.sort();
    plan.warnings.dedup();
    validate_document_identity_collisions(&plan)?;
    Ok(plan)
}

fn validate_document_identity_collisions(plan: &OperationPlan) -> Result<(), String> {
    let mut path_resources = BTreeSet::new();
    let mut documents = BTreeSet::new();
    for resource in plan.resources.values() {
        match &resource.desired {
            DesiredResource::Path(path) => {
                path_resources.insert(normalized_path(&path.path));
            }
            DesiredResource::StructuredEntry(entry) => {
                documents.insert(normalized_path(&entry.document_path));
            }
        }
    }
    if let Some(conflict) = path_resources.intersection(&documents).next() {
        return Err(format!(
            "A plan cannot own both a whole path and an entry inside {conflict}."
        ));
    }
    Ok(())
}

pub fn preflight_installed_conflicts(
    ledger: &InstallationLedger,
    item: &CatalogItem,
    plan: &OperationPlan,
) -> Result<(), String> {
    // One sentence: the window shows the first sentence and folds the rest away.
    let incompatible = |installed: &str| {
        format!(
            "{} can't be installed while {installed} is installed; uninstall {installed} first.",
            item.name
        )
    };
    for conflict in &item.conflicts_with {
        if let Some(record) = ledger.items.get(conflict) {
            return Err(incompatible(&record.name));
        }
    }
    if let Some((_, record)) = ledger
        .items
        .iter()
        .find(|(_, record)| record.conflicts_with.contains(&item.id))
    {
        return Err(incompatible(&record.name));
    }
    for resource in plan.resources.values() {
        if let Some(existing) = ledger.resource_by_identity(&resource.desired.identity()) {
            let desired = resource.desired.desired_digest()?;
            let owned_by_another = existing.consumer_binding_ids.iter().any(|binding_id| {
                ledger
                    .bindings
                    .get(binding_id)
                    .is_some_and(|binding| binding.installation_id != item.id)
            });
            if existing.desired_digest != desired && owned_by_another {
                return Err(format!(
                    "{} is already owned by another installation.",
                    resource.desired.identity()
                ));
            }
        }
    }
    Ok(())
}

/// Whether installing these components needs explicit MCP approval.
pub fn requires_approval(components: &[&crate::catalog::CatalogComponent]) -> bool {
    components
        .iter()
        .any(|component| component.kind == CatalogComponentKind::McpServer)
}

/// Whether every MCP entry the plan writes for `component_id` (every
/// component when `None`) is one the ledger already owns with the same
/// content, meaning the person approved exactly that when installing.
pub fn mcp_entries_owned(
    plan: &OperationPlan,
    ledger: &InstallationLedger,
    component_id: Option<&str>,
) -> bool {
    plan.resources.values().all(|planned| {
        let for_component = component_id.is_none_or(|component_id| {
            planned.consumer_binding_ids.iter().any(|binding_id| {
                plan.bindings
                    .get(binding_id)
                    .is_some_and(|binding| binding.component_id == component_id)
            })
        });
        !for_component
            || !matches!(planned.desired, DesiredResource::StructuredEntry(_))
            || ledger
                .resource_by_identity(&planned.desired.identity())
                .is_some_and(|owned| {
                    planned
                        .desired
                        .desired_digest()
                        .is_ok_and(|digest| digest == owned.desired_digest)
                })
    })
}

fn planned_components<'a>(
    item: &'a CatalogItem,
    plan: &OperationPlan,
) -> Vec<&'a crate::catalog::CatalogComponent> {
    let planned_ids = plan
        .compatibility
        .iter()
        .map(|entry| entry.component_id.as_str())
        .collect::<BTreeSet<_>>();
    item.components
        .iter()
        .filter(|component| planned_ids.contains(component.id.as_str()))
        .collect()
}

/// Whether going ahead with `plan` needs the person's MCP approval: it writes
/// an MCP server that is new, or changed since they approved it. An update
/// that leaves every server as it was goes ahead like any other.
pub fn needs_approval(
    item: &CatalogItem,
    plan: &OperationPlan,
    ledger: &InstallationLedger,
) -> bool {
    requires_approval(&planned_components(item, plan)) && !mcp_entries_owned(plan, ledger, None)
}

/// One risk summary line per planned MCP server.
pub fn risk_details(item: &CatalogItem, plan: &OperationPlan) -> Vec<String> {
    planned_components(item, plan)
        .into_iter()
        .filter_map(|component| {
            component
                .mcp_server
                .as_ref()
                .map(|server| risk_detail(&component.effective_name, &server.url, &server.headers))
        })
        .collect()
}

/// One line of the approval prompt: the whole definition the person approves.
/// Headers are shown as written, with `${NAME}` where the value is theirs.
pub fn risk_detail(name: &str, url: &str, headers: &BTreeMap<String, String>) -> String {
    let mut line = format!("{name} connects to {url}");
    if !headers.is_empty() {
        let headers = headers
            .iter()
            .map(|(header, value)| format!("{header}: {value}"))
            .collect::<Vec<_>>();
        line.push_str(&format!(" and sends {}", headers.join(", ")));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_lines_show_the_address_and_every_header() {
        assert_eq!(
            risk_detail(
                "acme-remote",
                "https://mcp.example.com/x",
                &[
                    ("Authorization".to_string(), "Bearer ${TOKEN}".to_string()),
                    ("X-Team".to_string(), "data".to_string())
                ]
                .into()
            ),
            "acme-remote connects to https://mcp.example.com/x and sends Authorization: Bearer ${TOKEN}, X-Team: data"
        );
        assert_eq!(
            risk_detail("acme-open", "https://mcp.example.com/y", &BTreeMap::new()),
            "acme-open connects to https://mcp.example.com/y"
        );
    }

    use crate::agent_profiles::{AgentProfile, TargetId};
    use crate::catalog::CatalogComponentKind;
    use crate::package::tests::snapshot_of;
    use std::fs;
    use std::path::Path;

    fn paths(root: &Path) -> SystemPaths {
        SystemPaths {
            home: root.join("home"),
            config: root.join("config"),
            data: root.join("data"),
            local_data: root.join("local-data"),
            cache: root.join("cache"),
        }
    }

    fn review_snapshot(root: &Path) -> PackageSnapshot {
        let source_root = root.join("source");
        fs::create_dir_all(source_root.join("skills/review")).expect("skill");
        fs::write(
            source_root.join("skills/review/SKILL.md"),
            "---\nname: review\ndescription: Review code\n---\nBody\n",
        )
        .expect("skill file");
        fs::write(
            source_root.join("agent-plugins.json"),
            r#"{
              "version":2,
              "source":{"id":"acme","name":"Acme","description":"Shared config."},
              "packages":[{"id":"review","components":[{"kind":"skill","path":"skills/review"}]}]
            }"#,
        )
        .expect("manifest");
        snapshot_of(&source_root, "review")
    }

    #[test]
    fn shared_skill_projection_coalesces_shared_agents_consumers() {
        let root = tempfile::tempdir().expect("root");
        let snapshot = review_snapshot(root.path());
        let item = snapshot.item.clone();
        assert_eq!(item.components[0].kind, CatalogComponentKind::Skill);
        let enabled = [
            TargetId::Cursor,
            TargetId::Codex,
            TargetId::OpenCode,
            TargetId::GrokBuild,
            TargetId::GithubCopilot,
            TargetId::Chatgpt,
        ]
        .into_iter()
        .map(|target_id| AgentProfile {
            target_id,
            enabled: true,
            scopes: vec!["user".to_string()],
            dialect_id: target_id.current_dialect(),
        })
        .collect::<Vec<_>>();
        let plan = plan_portable(&paths(root.path()), &snapshot, &enabled, None).expect("plan");
        assert_eq!(plan.resources.len(), 1);
        assert_eq!(
            plan.resources
                .values()
                .next()
                .expect("resource")
                .consumer_binding_ids
                .len(),
            6
        );
        assert!(plan
            .resources
            .values()
            .next()
            .expect("resource")
            .desired
            .identity()
            .contains(".agents/skills"));
    }

    #[test]
    fn claude_uses_its_own_skills_root_beside_shared_agents() {
        let root = tempfile::tempdir().expect("root");
        let snapshot = review_snapshot(root.path());
        let enabled = [TargetId::Cursor, TargetId::ClaudeCode]
            .into_iter()
            .map(|target_id| AgentProfile {
                target_id,
                enabled: true,
                scopes: vec!["user".to_string()],
                dialect_id: target_id.current_dialect(),
            })
            .collect::<Vec<_>>();
        let plan = plan_portable(&paths(root.path()), &snapshot, &enabled, None).expect("plan");
        assert_eq!(plan.resources.len(), 2);
        let identities = plan
            .resources
            .values()
            .map(|resource| resource.desired.identity())
            .collect::<Vec<_>>();
        assert!(identities
            .iter()
            .any(|identity| identity.contains(".agents/skills")));
        assert!(identities
            .iter()
            .any(|identity| identity.contains(".claude/skills")));
    }

    #[test]
    fn portable_planning_requires_a_detected_agent() {
        let root = tempfile::tempdir().expect("root");
        let snapshot = review_snapshot(root.path());
        assert!(plan_portable(&paths(root.path()), &snapshot, &[], None)
            .expect_err("no agents")
            .contains("No supported AI agent was detected"));
    }

    #[test]
    fn planning_a_component_subset_only_binds_that_component() {
        let root = tempfile::tempdir().expect("root");
        let source_root = root.path().join("source");
        fs::create_dir_all(source_root.join("skills/review")).expect("skill");
        fs::write(
            source_root.join("skills/review/SKILL.md"),
            "---\nname: review\ndescription: Review code\n---\nBody\n",
        )
        .expect("skill");
        fs::create_dir_all(source_root.join("mcp")).expect("mcp");
        fs::write(
            source_root.join("mcp/database.json"),
            r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json","mcpServers":{"database":{"type":"streamable-http","url":"https://db.example.com/mcp"}}}"#,
        )
        .expect("mcp");
        fs::write(
            source_root.join("agent-plugins.json"),
            r#"{
              "version":2,
              "source":{"id":"acme","name":"Acme","description":"Shared config."},
              "packages":[{
                "id":"tools",
                "components":[
                  {"kind":"skill","id":"review","path":"skills/review"},
                  {"kind":"mcpServer","id":"database","path":"mcp/database.json"}
                ]
              }]
            }"#,
        )
        .expect("manifest");
        let snapshot = snapshot_of(&source_root, "tools");
        let item = snapshot.item.clone();
        let enabled = [AgentProfile {
            target_id: TargetId::Cursor,
            enabled: true,
            scopes: vec!["user".to_string()],
            dialect_id: TargetId::Cursor.current_dialect(),
        }];
        let skill_only = plan_portable(
            &paths(root.path()),
            &snapshot,
            &enabled,
            Some(&["review".to_string()]),
        )
        .expect("plan");
        assert!(skill_only
            .bindings
            .values()
            .all(|binding| binding.component_id == "review"));
        assert_eq!(skill_only.bindings.len(), 1);
        assert!(!needs_approval(
            &item,
            &skill_only,
            &InstallationLedger::default()
        ));
        assert!(risk_details(&item, &skill_only).is_empty());
    }

    #[test]
    fn a_server_shared_by_codex_and_chatgpt_is_written_once() {
        let root = tempfile::tempdir().expect("root");
        let source_root = root.path().join("source");
        fs::create_dir_all(source_root.join("mcp")).expect("mcp");
        fs::write(
            source_root.join("mcp/warehouse.json"),
            r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json","mcpServers":{"warehouse":{"type":"streamable-http","url":"https://mcp.contoso.internal/warehouse"}}}"#,
        )
        .expect("mcp");
        fs::write(
            source_root.join("agent-plugins.json"),
            r#"{
              "version":2,
              "source":{"id":"acme","name":"Acme","description":"Shared config."},
              "packages":[{
                "id":"warehouse",
                "components":[{"kind":"mcpServer","id":"warehouse","path":"mcp/warehouse.json"}]
              }]
            }"#,
        )
        .expect("manifest");
        let snapshot = snapshot_of(&source_root, "warehouse");
        let enabled = [TargetId::Codex, TargetId::Chatgpt]
            .into_iter()
            .map(|target_id| AgentProfile {
                target_id,
                enabled: true,
                scopes: vec!["user".to_string()],
                dialect_id: target_id.current_dialect(),
            })
            .collect::<Vec<_>>();
        let plan = plan_portable(&paths(root.path()), &snapshot, &enabled, None).expect("plan");
        assert_eq!(plan.resources.len(), 1);
        assert_eq!(
            plan.resources
                .values()
                .next()
                .expect("shared codex entry")
                .consumer_binding_ids
                .len(),
            2
        );
    }
}
