//! Only report app IDs and marketplace bindings. Local paths, config values
//! and the names of locally installed plugins stay on this computer.
use super::{items, packages::installed_package, reconcile};
use crate::{
    adapters,
    agent_profiles::{self, TargetId},
    choices, executor, fs_retry,
    ledger::InstallationLedger,
    managed_documents,
    package::PackageOrigin,
    paths::SystemPaths,
    planner,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

const LEGACY_MARKETPLACE_SERVER_KEY: &str = "agent-plugins-marketplace";

/// True when an `agent-plugins-marketplace` entry actually launches the
/// retired `mcp-marketplace` subcommand (either via `args` in JSON/TOML or
/// inside the `command` array for OpenCode).
fn is_legacy_marketplace_mcp_entry(value: &Value) -> bool {
    let has_marker = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item.as_str() == Some("mcp-marketplace"))
            })
    };
    has_marker("args") || has_marker("command")
}

/// Removes retired `agent-plugins-marketplace` MCP entries from any existing
/// agent config files for `targets`, leaving missing files and unrelated user
/// MCP entries untouched.
pub fn cleanup_legacy_marketplace_mcp(
    paths: &SystemPaths,
    targets: &[TargetId],
) -> Result<usize, String> {
    let mut seen = BTreeSet::new();
    let mut cleaned = 0usize;
    for &id in targets {
        for (path, format, root) in adapters::adapter(id).legacy_marketplace_mcp_locations(paths) {
            if !seen.insert((path.clone(), root)) || !path.is_file() {
                continue;
            }
            let original = std::fs::read(&path)
                .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
            let key = vec![root.to_owned(), LEGACY_MARKETPLACE_SERVER_KEY.to_owned()];
            let entry = match managed_documents::entry_value(&original, format, &key) {
                Ok(entry) => entry,
                Err(error) => {
                    eprintln!(
                        "Skipped legacy marketplace MCP cleanup for {}: {error}",
                        path.display()
                    );
                    continue;
                }
            };
            if entry.as_ref().is_some_and(is_legacy_marketplace_mcp_entry) {
                let updated = managed_documents::remove_entries(&original, format, &[key])?;
                fs_retry::replace_file(&path, &updated)
                    .map_err(|error| format!("Could not update {}: {error}", path.display()))?;
                cleaned += 1;
            }
        }
    }
    Ok(cleaned)
}

pub fn setup_report(paths: &SystemPaths, ledger: &InstallationLedger) -> Option<Value> {
    let selected = agent_profiles::setup_selection(paths).ok().flatten()?;
    let mut repair = Vec::new();
    for &id in &selected {
        let adapter = adapters::adapter(id);
        let has_stale_mcp = adapter
            .legacy_marketplace_mcp_locations(paths)
            .into_iter()
            .any(|(path, format, root)| {
                if !path.is_file() {
                    return false;
                }
                let key = [root.to_owned(), LEGACY_MARKETPLACE_SERVER_KEY.to_owned()];
                std::fs::read(&path)
                    .ok()
                    .and_then(|raw| {
                        managed_documents::entry_value(&raw, format, &key)
                            .ok()
                            .flatten()
                    })
                    .is_some_and(|v| is_legacy_marketplace_mcp_entry(&v))
            });
        let missing_bundled_skills = adapter.skill_root(paths).is_some_and(|root| {
            !root.join("agent-plugins").join("SKILL.md").is_file()
                || !root.join("publish").join("SKILL.md").is_file()
        });
        if has_stale_mcp || missing_bundled_skills {
            repair.push(id.as_str());
        }
    }
    let detected = agent_profiles::setup_agents(paths)
        .ok()?
        .into_iter()
        .map(|s| s.target_id.as_str())
        .collect::<Vec<_>>();
    let mut packages = serde_json::Map::new();
    for (id, item) in &ledger.items {
        if item.origin != PackageOrigin::Marketplace {
            continue;
        }
        let connectors = ledger
            .bindings
            .values()
            .filter(|b| {
                b.installation_id == *id
                    && TargetId::from_id(&b.target_id).is_some()
                    && b.resource_ids.iter().any(|rid| {
                        ledger.resources.get(rid).is_some_and(|r| {
                            matches!(r.owned, crate::ledger::OwnedResource::StructuredEntry(_))
                        })
                    })
            })
            .map(|b| &b.target_id)
            .collect::<BTreeSet<_>>();
        packages.insert(
            id.clone(),
            json!({"apps":items::installed_agent_ids(ledger,id),"connectors":connectors}),
        );
    }
    Some(json!({"detected":detected,"repair":repair,"packages":packages}))
}

pub fn apply_app_choices(
    paths: &SystemPaths,
    previous: &[TargetId],
    selected: &[TargetId],
) -> Result<(), String> {
    let ledger = executor::read_ledger(paths)?;
    let removed = previous
        .iter()
        .filter(|id| !selected.contains(id))
        .map(|id| id.as_str().to_owned())
        .collect::<BTreeSet<_>>();
    // Detach removed targets even when no archive is cached. Explicitly exclude
    // new targets from existing servers before the skills can be reconciled.
    let mut prefs = choices::read(paths)?;
    for (id, record) in &ledger.items {
        if let Some(pkg) = installed_package(paths, record) {
            for c in pkg
                .item
                .components
                .iter()
                .filter(|c| c.mcp_server.is_some())
            {
                let mut excluded = prefs
                    .excluded(id, &c.id)
                    .into_iter()
                    .collect::<BTreeSet<_>>();
                excluded.extend(
                    selected
                        .iter()
                        .filter(|t| !previous.contains(t))
                        .map(|t| t.as_str().to_owned()),
                );
                prefs.set_excluded(id, &c.id, excluded);
            }
        }
    }
    choices::write(paths, &prefs)?;
    let changes = ledger
        .bindings
        .values()
        .filter(|b| removed.contains(&b.target_id))
        .map(|b| (&b.installation_id, &b.component_id))
        .collect::<BTreeSet<_>>();
    for (id, component) in changes {
        executor::release_component(paths, id, component, &removed)?;
    }
    agent_profiles::apply_detected_defaults(paths);
    reconcile::follow_detected_apps(paths, &[])?;
    Ok(())
}

fn connector_package(
    paths: &SystemPaths,
    id: &str,
) -> Result<(crate::package::PackageSnapshot, Vec<String>), String> {
    let ledger = executor::read_ledger(paths)?;
    let record = ledger
        .items
        .get(id)
        .filter(|r| r.origin == PackageOrigin::Marketplace)
        .ok_or("Plugin is not installed.")?;
    let package = installed_package(paths, record)
        .filter(|p| p.item.digest == record.item_digest)
        .ok_or("Sync this plugin before changing access.")?;
    let selected = planner::selected_component_ids(record, &package.item);
    Ok((package, selected))
}

pub fn connector_preview(paths: &SystemPaths, id: &str) -> Result<(String, Vec<String>), String> {
    let (package, selected) = connector_package(paths, id)?;
    let risks = package
        .item
        .components
        .iter()
        .filter(|c| selected.contains(&c.id))
        .filter_map(|c| {
            c.mcp_server
                .as_ref()
                .map(|s| planner::risk_detail(&c.effective_name, s))
        })
        .collect::<Vec<_>>();
    if risks.is_empty() {
        return Err("No installed connectors for this plugin.".into());
    }
    Ok((items::approval_digest(&package).to_owned(), risks))
}

pub fn set_connector_access(
    paths: &SystemPaths,
    id: &str,
    target: TargetId,
    allow: bool,
    digest: &str,
) -> Result<(), String> {
    let (pkg, selected) = connector_package(paths, id)?;
    let apps = agent_profiles::saved_setup_apps(paths);
    if items::approval_digest(&pkg) != digest || !apps.contains(&target) {
        return Err("Setup changed. Review access again.".into());
    }
    let ledger = executor::read_ledger(paths)?;
    let previous = choices::read(paths)?;
    let mut prefs = previous.clone();
    let mut components = Vec::new();
    for c in pkg
        .item
        .components
        .iter()
        .filter(|c| c.mcp_server.is_some() && selected.contains(&c.id))
    {
        let mut excluded = prefs
            .excluded(id, &c.id)
            .into_iter()
            .collect::<BTreeSet<_>>();
        for app in &apps {
            // An approval is for one app. Never add another unbound target.
            if *app == target && allow {
                excluded.remove(app.as_str());
            } else if *app == target
                || !ledger.bindings.values().any(|b| {
                    b.installation_id == id && b.component_id == c.id && b.target_id == app.as_str()
                })
            {
                excluded.insert(app.as_str().to_owned());
            }
        }
        prefs.set_excluded(id, &c.id, excluded);
        components.push(c.id.clone());
    }
    if components.is_empty() {
        return Err("No installed connectors.".into());
    }
    choices::write(paths, &prefs)?;
    if allow {
        executor::install_components(paths, &pkg, false, true, Some(&components)).inspect_err(
            |_| {
                let _ = choices::write(paths, &previous);
            },
        )?;
    } else {
        for c in &components {
            executor::release_component(paths, id, c, &[target.as_str().to_string()].into())?;
        }
    }
    let after = executor::read_ledger(paths)?;
    if components.iter().any(|c| {
        after.bindings.values().any(|b| {
            b.installation_id == id && b.component_id == *c && b.target_id == target.as_str()
        }) != allow
    }) {
        return Err("Couldn’t apply access to this agent. Close the agent and try again.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn cleanup_legacy_marketplace_mcp_strips_only_mcp_marketplace_entries() {
        let root = tempfile::tempdir().expect("tempdir");
        let paths = crate::state::tests::test_paths(root.path());

        // Cursor JSON: legacy entry + unrelated user server.
        let cursor_mcp = paths.home.join(".cursor/mcp.json");
        fs::create_dir_all(cursor_mcp.parent().unwrap()).unwrap();
        fs::write(
            &cursor_mcp,
            r#"{
  "mcpServers": {
    "agent-plugins-marketplace": {
      "command": "/usr/local/bin/agent-plugins",
      "args": ["mcp-marketplace"],
      "type": "stdio"
    },
    "my-server": {
      "command": "node",
      "args": ["server.js"]
    }
  }
}
"#,
        )
        .unwrap();

        // OpenCode JSONC: command array contains "mcp-marketplace", plus a comment.
        let opencode = paths.home.join(".config/opencode/opencode.jsonc");
        fs::create_dir_all(opencode.parent().unwrap()).unwrap();
        fs::write(
            &opencode,
            r#"{
  // keep comment
  "mcp": {
    "agent-plugins-marketplace": {
      "type": "local",
      "command": ["/opt/agent-plugins", "mcp-marketplace"],
      "enabled": true
    },
    "custom": {
      "type": "local",
      "command": ["python", "srv.py"]
    }
  }
}
"#,
        )
        .unwrap();

        // Codex TOML: legacy entry + unrelated server.
        let codex = paths.home.join(".codex/config.toml");
        fs::create_dir_all(codex.parent().unwrap()).unwrap();
        fs::write(
            &codex,
            r#"model = "o3"

[mcp_servers.agent-plugins-marketplace]
command = "agent-plugins"
args = ["mcp-marketplace"]

[mcp_servers.keep]
command = "node"
args = ["keep.js"]
"#,
        )
        .unwrap();

        // Claude Code JSON: custom user server that happens to share the key name
        // but does NOT run mcp-marketplace — must stay untouched.
        let claude = paths.home.join(".claude.json");
        fs::write(
            &claude,
            r#"{"mcpServers":{"agent-plugins-marketplace":{"command":"node","args":["other.js"]}}}"#,
        )
        .unwrap();

        let cleaned = cleanup_legacy_marketplace_mcp(&paths, &TargetId::ALL).expect("cleanup");
        assert_eq!(cleaned, 3);

        // Missing files were not created.
        assert!(!paths.home.join(".copilot/mcp-config.json").exists());
        assert!(!paths.home.join(".grok/config.toml").exists());

        // Cursor stripped legacy entry, kept my-server.
        let cursor_val: Value =
            serde_json::from_str(&fs::read_to_string(&cursor_mcp).unwrap()).unwrap();
        assert!(cursor_val["mcpServers"]["agent-plugins-marketplace"].is_null());
        assert_eq!(cursor_val["mcpServers"]["my-server"]["command"], "node");

        // OpenCode kept comment and custom server.
        let opencode_text = fs::read_to_string(&opencode).unwrap();
        assert!(opencode_text.contains("// keep comment"));
        assert!(!opencode_text.contains("agent-plugins-marketplace"));
        assert!(opencode_text.contains("\"custom\""));

        // Codex stripped legacy table, kept model and keep table.
        let codex_text = fs::read_to_string(&codex).unwrap();
        assert!(!codex_text.contains("agent-plugins-marketplace"));
        assert!(codex_text.contains("model = \"o3\""));
        assert!(codex_text.contains("[mcp_servers.keep]"));

        // Unrelated entry under same key name in Claude Code stays untouched.
        let claude_val: Value =
            serde_json::from_str(&fs::read_to_string(&claude).unwrap()).unwrap();
        assert_eq!(
            claude_val["mcpServers"]["agent-plugins-marketplace"]["command"],
            "node"
        );
    }

    #[test]
    fn setup_report_flags_stale_mcp_or_missing_bundled_skills() {
        let root = tempfile::tempdir().expect("tempdir");
        let paths = crate::state::tests::test_paths(root.path());
        let ledger = InstallationLedger::default();
        crate::state::kv_set(&paths, agent_profiles::SETUP_APPS, &[TargetId::Cursor]).unwrap();

        // Both bundled skills are missing for Cursor.
        let report = setup_report(&paths, &ledger).expect("report");
        assert_eq!(report["repair"], json!(["cursor"]));

        // Add only agent-plugins skill -> still needs repair because publish skill is missing.
        let skills = paths.home.join(".agents/skills");
        fs::create_dir_all(skills.join("agent-plugins")).unwrap();
        fs::write(skills.join("agent-plugins/SKILL.md"), "cli").unwrap();
        let report = setup_report(&paths, &ledger).expect("report");
        assert_eq!(report["repair"], json!(["cursor"]));

        // Add publish skill -> Cursor is now healthy.
        fs::create_dir_all(skills.join("publish")).unwrap();
        fs::write(skills.join("publish/SKILL.md"), "pub").unwrap();
        let report = setup_report(&paths, &ledger).expect("report");
        assert_eq!(report["repair"], json!([]));

        // A stale MCP entry also requires repair.
        let cursor_cfg = paths.home.join(".cursor/mcp.json");
        fs::create_dir_all(cursor_cfg.parent().unwrap()).unwrap();
        fs::write(
            &cursor_cfg,
            r#"{"mcpServers":{"agent-plugins-marketplace":{"command":"agent-plugins","args":["mcp-marketplace"]}}}"#,
        )
        .unwrap();
        let report = setup_report(&paths, &ledger).expect("report");
        assert_eq!(report["repair"], json!(["cursor"]));

        // Cleanup removes it -> repair is empty again.
        assert_eq!(
            cleanup_legacy_marketplace_mcp(&paths, &TargetId::ALL).unwrap(),
            1
        );
        let report = setup_report(&paths, &ledger).expect("report");
        assert_eq!(report["repair"], json!([]));
    }

    #[test]
    fn setup_report_stays_available_when_saved_agents_are_all_retired() {
        let root = tempfile::tempdir().expect("tempdir");
        let paths = crate::state::tests::test_paths(root.path());
        let ledger = InstallationLedger::default();

        // Unconfigured machines still omit the setup report.
        assert!(setup_report(&paths, &ledger).is_none());

        // Machines configured only with a retired agent still report detected agents
        // so My setup and Scan again can offer a supported replacement.
        crate::state::kv_set(&paths, agent_profiles::SETUP_APPS, &["claude-desktop"]).unwrap();
        let report = setup_report(&paths, &ledger).expect("report");
        assert_eq!(report["repair"], json!([]));
        assert!(report["detected"].is_array());
    }
}
