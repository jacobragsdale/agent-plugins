//! Only report app IDs and marketplace bindings. Local paths, config values
//! and the names of locally installed plugins stay on this computer.
use super::{items, packages::installed_package, reconcile};
use crate::{
    adapters,
    agent_profiles::{self, TargetId},
    choices, executor,
    ledger::InstallationLedger,
    package::PackageOrigin,
    paths::SystemPaths,
    planner,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub fn setup_report(paths: &SystemPaths, ledger: &InstallationLedger) -> Option<Value> {
    let selected = agent_profiles::setup_selection(paths).ok().flatten()?;
    let mut repair = Vec::new();
    for &id in &selected {
        let adapter = adapters::adapter(id);
        let missing_bundled_skills = adapter.skill_root(paths).is_some_and(|root| {
            !root.join("agent-plugins").join("SKILL.md").is_file()
                || !root.join("publish").join("SKILL.md").is_file()
        });
        if missing_bundled_skills {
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
                .map(|s| planner::risk_detail(&c.effective_name, &s.url, &s.headers))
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
    fn setup_report_flags_missing_bundled_skills() {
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
