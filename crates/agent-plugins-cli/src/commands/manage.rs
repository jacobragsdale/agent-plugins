//! Changes from My setup are limited to known targets. All mutations run
//! only after the tab approves the exact device, action and preview.
use super::{
    remove_helper,
    setup::{self, WizardInput},
};
use agent_plugins_core::{
    agent_profiles::{self, TargetId},
    application, executor, marketplace,
    package::PackageOrigin,
    paths::SystemPaths,
};
use serde_json::{json, Value};

fn app(id: &str) -> Result<TargetId, String> {
    TargetId::ALL
        .into_iter()
        .find(|t| *t != TargetId::Pi && t.as_str() == id)
        .ok_or_else(|| "Unknown AI agent.".into())
}
fn same_product(a: TargetId, b: TargetId) -> bool {
    a == b
        || matches!(
            (a, b),
            (TargetId::Cursor, TargetId::GrokBuild) | (TargetId::GrokBuild, TargetId::Cursor)
        )
}
fn selection_with_detected(
    action: &str,
    id: &str,
    apps: &[TargetId],
    detected: Option<&[TargetId]>,
) -> Result<Vec<TargetId>, String> {
    let mut next = apps.to_vec();
    match action {
        "enable" if !next.contains(&app(id)?) => {
            let target = app(id)?;
            next.retain(|a| !same_product(*a, target));
            next.push(target);
        }
        "disable" if next.len() > 1 && next.contains(&app(id)?) => {
            let target = app(id)?;
            next.retain(|a| !same_product(*a, target));
            if next.is_empty() {
                return Err("Keep at least one agent connected.".into());
            }
        }
        "switch" if !next.is_empty() && !next.contains(&app(id)?) => {
            let active: Vec<TargetId> = match detected {
                Some(found) => next.iter().copied().filter(|a| found.contains(a)).collect(),
                None => next.clone(),
            };
            if !active.is_empty() && !active.iter().all(|a| same_product(*a, active[0])) {
                return Err("Your agent selection changed. Reopen My setup and try again.".into());
            }
            next = vec![app(id)?];
        }
        "repair" if next.contains(&app(id)?) => {}
        "scan" | "reconnect" if id == "agent-plugins" => {}
        _ => return Err("Your agent selection changed. Reopen My setup and try again.".into()),
    }
    Ok(next)
}

#[cfg(test)]
fn selection(action: &str, id: &str, apps: &[TargetId]) -> Result<Vec<TargetId>, String> {
    selection_with_detected(action, id, apps, None)
}
pub(super) fn preview(
    paths: &SystemPaths,
    target: &Value,
    apps: &[TargetId],
) -> Result<Value, String> {
    let mut out = target.clone();
    let id = target["id"].as_str().ok_or("Invalid setup target.")?;
    let action = target["action"].as_str().ok_or("Invalid setup action.")?;
    let detected = if matches!(action, "enable" | "switch" | "repair") {
        let found: Vec<TargetId> = agent_profiles::setup_agents(paths)?
            .into_iter()
            .map(|a| a.target_id)
            .collect();
        if !found.iter().any(|a| a.as_str() == id) {
            return Err("This agent wasn’t detected. Scan again in My setup.".into());
        }
        Some(found)
    } else {
        None
    };
    out["selected"] = json!(apps);
    match action {
        "remove" if id == "agent-plugins" => {
            remove_helper::installed(paths)?;
            let ledger = executor::read_ledger(paths)?;
            if ledger.read_only {
                return Err("Update Agent Plugins before uninstalling.".into());
            }
            out["count"] = json!(ledger.items.len());
            out["revision"] = json!(agent_plugins_core::state::state_revision(paths));
        }
        "allow" | "revoke" => {
            let (pkg, name) = id.rsplit_once('@').ok_or("Missing agent.")?;
            if !apps.contains(&app(name)?) {
                return Err("Turn this agent on first.".into());
            }
            let (digest, risks) = application::connector_preview(paths, pkg)?;
            out["digest"] = json!(digest);
            if action == "allow" {
                out["risks"] = json!(risks);
            }
        }
        _ => {
            out["next"] = json!(selection_with_detected(
                action,
                id,
                apps,
                detected.as_deref()
            )?);
        }
    }
    Ok(out)
}

pub(super) fn report(paths: &SystemPaths) -> Result<Option<Value>, String> {
    let ledger = executor::read_ledger(paths)?;
    let apps = agent_profiles::saved_setup_apps(paths)
        .into_iter()
        .map(|t| t.as_str().to_string())
        .collect();
    let versions = ledger
        .items
        .iter()
        .filter(|(_, r)| r.origin == PackageOrigin::Marketplace)
        .map(|(id, r)| (id.clone(), r.version.clone()))
        .collect::<std::collections::BTreeMap<_, _>>();
    let event = marketplace::ClientEvent::heartbeat(
        apps,
        versions.keys().cloned().collect(),
        versions,
        Default::default(),
    )
    .with_setup(paths, &ledger);
    marketplace::post_events(&[json!(event)])?;
    Ok(event.setup)
}

pub(super) fn apply(
    paths: &SystemPaths,
    target: &Value,
    apps: &[TargetId],
    reviewed: &Value,
    input: WizardInput,
) -> Result<Value, String> {
    let id = target["id"].as_str().ok_or("Invalid setup target.")?;
    let action = target["action"].as_str().ok_or("Invalid setup action.")?;
    let guard = executor::TransactionLock::acquire(paths)?;
    if agent_profiles::saved_setup_apps(paths) != apps
        || input.settings.get("confirm").map(String::as_str) != Some(action)
    {
        return Err("Setup changed or was not confirmed. Review it again.".into());
    }
    let mut warnings = Vec::<String>::new();
    match action {
        "remove" => {
            if reviewed["revision"] != agent_plugins_core::state::state_revision(paths) {
                return Err(
                    "Your installation changed. Review it again before uninstalling.".into(),
                );
            }
            return remove_helper::remove(paths, guard);
        }
        "allow" | "revoke" => {
            let (pkg, name) = id.rsplit_once('@').ok_or("Missing agent.")?;
            let result = application::set_connector_access(
                paths,
                pkg,
                app(name)?,
                action == "allow",
                reviewed["digest"].as_str().ok_or("Missing digest.")?,
            );
            if result.is_err() {
                let _ = report(paths);
                return Err(
                    "Couldn’t update connector access. Close the agent and check its settings."
                        .into(),
                );
            }
        }
        _ => {
            let detected = if action == "switch" {
                Some(
                    agent_profiles::setup_agents(paths)?
                        .into_iter()
                        .map(|a| a.target_id)
                        .collect::<Vec<_>>(),
                )
            } else {
                None
            };
            let selected = selection_with_detected(action, id, apps, detected.as_deref())?;
            if action == "scan" {
                agent_profiles::clear_detection_cache();
            } else {
                let exe = setup::configure_apps(paths, &selected, false).map_err(|_| {
                    "Couldn’t save agent settings. Check the agent’s configuration file and try again."
                })?;
                if action == "reconnect"
                    && agent_plugins_core::qa_paths::root()?.is_none()
                    && agent_plugins_core::env::scheduled_sync::register(&exe).is_err()
                {
                    warnings.push("Reconnected, but automatic sync couldn’t be scheduled. Reopen the installer to repair it.".into());
                }
                if application::apply_app_choices(paths, apps, &selected).is_err() {
                    let _ = setup::configure_apps(paths, apps, false);
                    agent_profiles::apply_detected_defaults(paths);
                    let _ = report(paths);
                    return Err(
                        "Couldn’t update all plugins. Close your AI agents and try again.".into(),
                    );
                }
            }
        }
    }
    let setup = report(paths).map_err(|_| if action=="scan" {
        "Couldn’t send the scan results to My setup. Check your connection and scan again."
    } else {
        "The change was applied locally. My setup couldn’t refresh. Check your connection before trying again."
    })?;
    let mut result = json!({"warnings":warnings});
    if action == "scan" {
        result["detected"] = setup
            .and_then(|s| s.get("detected").cloned())
            .ok_or("The scan returned no report. Scan again.")?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn app_changes_are_explicit_and_never_empty() {
        let both = [TargetId::Cursor, TargetId::GrokBuild];
        assert!(selection("disable", "cursor", &both).is_err());
        assert_eq!(
            selection("switch", "opencode", &both).unwrap(),
            [TargetId::OpenCode]
        );
        let apps = [TargetId::Cursor];
        assert!(selection("disable", "cursor", &apps).is_err());
        assert!(selection("enable", "unknown", &apps).is_err());
        assert!(selection("enable", "cursor", &apps).is_err());
        assert_eq!(
            selection("switch", "opencode", &apps).unwrap(),
            [TargetId::OpenCode]
        );
        assert_eq!(
            selection(
                "disable",
                "opencode",
                &[TargetId::Cursor, TargetId::OpenCode]
            )
            .unwrap(),
            apps
        );
        assert!(selection("remove", "agent-plugins", &apps).is_err());

        // Switching away from the sole detected agent succeeds even when an undetected
        // agent remains saved, and switching when all saved agents are undetected prunes them.
        assert_eq!(
            selection_with_detected(
                "switch",
                "claude-code",
                &[TargetId::Cursor, TargetId::OpenCode],
                Some(&[TargetId::Cursor, TargetId::ClaudeCode]),
            )
            .unwrap(),
            [TargetId::ClaudeCode]
        );
        assert_eq!(
            selection_with_detected(
                "switch",
                "claude-code",
                &[TargetId::Cursor, TargetId::OpenCode],
                Some(&[TargetId::ClaudeCode]),
            )
            .unwrap(),
            [TargetId::ClaudeCode]
        );
        assert!(selection_with_detected(
            "switch",
            "claude-code",
            &[TargetId::Cursor, TargetId::OpenCode],
            Some(&[TargetId::Cursor, TargetId::OpenCode, TargetId::ClaudeCode]),
        )
        .is_err());
    }
}
