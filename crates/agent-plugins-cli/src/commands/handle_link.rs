//! A browser link names a proposed change. Only approval in the helper
//! applies it, using the digest the user reviewed.

use super::setup::WizardInput;
use crate::cli::{HandleLinkArgs, SetupArgs};
use crate::error::CliError;
use crate::output::Report;
use agent_plugins_core::app_state::{BulkAction, CatalogItemState};
use agent_plugins_core::application::{self, RuntimeState, Shown};
use agent_plugins_core::env::user_env;
use agent_plugins_core::{
    app_state::{BulkFailure, BulkResult},
    ledger::InstallationLedger,
    marketplace,
};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum PendingInstallKind {
    Package,
    Bundle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PendingInstall {
    pub id: String,
    pub kind: Option<PendingInstallKind>,
}

#[derive(Debug, PartialEq, Eq)]
enum ParsedLink {
    Setup {
        pending_install: Option<PendingInstall>,
    },
    Action {
        action: &'static str,
        id: String,
    },
}

fn parse_link(raw_url: &str) -> Result<ParsedLink, CliError> {
    let link = raw_url
        .strip_prefix("agent-plugins://")
        .ok_or_else(|| CliError::usage("Unsupported Agent Plugins link."))?;
    let (path_part, query_part) = match link.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (link, None),
    };
    let path_part = path_part.trim_end_matches('/');
    if path_part == "setup" {
        let pending_install = match query_part {
            Some(query) => parse_setup_install_query(query)?,
            None => None,
        };
        return Ok(ParsedLink::Setup { pending_install });
    }
    if query_part.is_some() {
        return Err(CliError::usage("Unsupported Agent Plugins link."));
    }
    let (action, raw_id) = match path_part.split_once('/') {
        Some(("install", id)) => ("install", id),
        Some(("uninstall", id)) => ("uninstall", id),
        Some(("configure", id)) => ("configure", id),
        _ => return Err(CliError::usage("Unsupported Agent Plugins link.")),
    };
    let id = super::Target::parse(raw_id)?.plain("plugin")?.package_id();
    Ok(ParsedLink::Action { action, id })
}

fn parse_setup_install_query(query: &str) -> Result<Option<PendingInstall>, CliError> {
    let (mut id, mut kind) = (None, None);
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "install" if !value.trim().is_empty() => {
                id = Some(
                    super::Target::parse(value.trim())?
                        .plain("plugin")?
                        .package_id(),
                );
            }
            "kind" => {
                kind = Some(match value.as_ref() {
                    "package" => PendingInstallKind::Package,
                    "bundle" => PendingInstallKind::Bundle,
                    _ => return Err(CliError::usage("Expected kind=package or kind=bundle.")),
                })
            }
            _ => {}
        }
    }
    Ok(id.map(|id| PendingInstall { id, kind }))
}

fn uninstall_name<'a>(ledger: &'a InstallationLedger, id: &'a str) -> &'a str {
    ledger
        .items
        .get(id)
        .map(|item| item.name.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(id)
}

fn bundle_summary(
    members: &[String],
    mut bulk: BulkResult,
    installed: &std::collections::BTreeMap<String, String>,
) -> Value {
    let mut ready = Vec::new();
    for id in members {
        if bulk.failures.iter().any(|f| &f.id == id) {
            continue;
        }
        if installed.contains_key(id) {
            ready.push(id);
        } else {
            bulk.failures.push(BulkFailure {
                id: id.clone(),
                message: "Plugin is missing after installation.".into(),
            });
        }
    }
    let present: Vec<_> = ready
        .iter()
        .copied()
        .filter(|id| !bulk.completed.contains(id))
        .collect();
    json!({"isBundle":true,"completed":ready,"alreadyInstalled":present,"newlyInstalled":bulk.completed,"failed":bulk.failures})
}

pub fn run(args: &HandleLinkArgs) -> Result<Report, CliError> {
    if let Some(pair) = args.url.strip_prefix("agent-plugins://review/") {
        return super::review::run(pair);
    }
    let parsed = parse_link(&args.url)?;
    let (action, id) = match parsed {
        ParsedLink::Setup { pending_install } => {
            return super::setup::run_with_pending_install(
                &SetupArgs {
                    non_interactive: false,
                    apps: Vec::new(),
                    port: 0,
                },
                pending_install,
            );
        }
        ParsedLink::Action { action, id } => (action, id),
    };

    super::setup::wizard(0, approval(action, id, None), None)
}

/// The required variables `item` still needs: those the page asks for and
/// saves, or, where nothing can be saved, what to export for each.
fn missing_settings(
    item: &CatalogItemState,
) -> (
    std::collections::BTreeMap<String, Option<String>>,
    Vec<String>,
) {
    let missing = item
        .connectors
        .iter()
        .flat_map(|server| &server.environment)
        .filter(|var| var.required && !var.is_set);
    if user_env::CAN_SAVE {
        let ask = missing
            .map(|var| (var.name.clone(), var.description.clone()))
            .collect();
        (ask, Vec::new())
    } else {
        let export = missing
            .map(|var| user_env::export_hint(&var.name))
            .collect();
        (Default::default(), export)
    }
}

pub(super) fn approval(
    action: &'static str,
    id: String,
    kind: Option<PendingInstallKind>,
) -> impl FnMut(Option<WizardInput>) -> Result<Value, String> {
    let runtime = RuntimeState::new();
    let mut shown = Shown::new();
    let mut reviewed = false;
    let mut required = std::collections::BTreeMap::new();
    let mut bundle_members: Option<Vec<String>> = None;
    move |request| {
        let Some(input) = request else {
            reviewed = false;
            shown.clear();
            required.clear();
            bundle_members = None;
            if action == "uninstall" {
                let paths = agent_plugins_core::paths::SystemPaths::from_system()?;
                let ledger = agent_plugins_core::executor::read_ledger(&paths)?;
                reviewed = true;
                return Ok(json!({"action":action,"name":uninstall_name(&ledger,&id),"id":id}));
            }
            let state = super::block_on(application::sync_app_state(&runtime))
                .map_err(|_| "Couldn’t load this plugin. Check your connection and try again.")?;
            if let Some(item) = state
                .items
                .iter()
                .find(|item| item.id == id && kind != Some(PendingInstallKind::Bundle))
            {
                if item.requires_approval && item.risk_details.is_empty() {
                    return Err("Can’t verify this server’s details. Contact its publisher.".into());
                }
                if action == "configure" && item.installed_version.is_none() {
                    return Err("Install the plugin on this computer first.".into());
                }
                let (ask, notes) = missing_settings(item);
                required = ask;
                shown.insert(id.clone(), item.digest.clone());
                reviewed = true;
                return Ok(json!({
                    "action": action,
                    "id": id,
                    "name": item.name,
                    "hasSkills": item.components.iter().any(|c| c.kind == "skill"),
                    "risks": item.risk_details,
                    "notes": notes,
                    "required": required,
                }));
            }
            if action == "install" && kind != Some(PendingInstallKind::Package) {
                if let Some(bundle) = state.bundles.iter().find(|bundle| bundle.id == id) {
                    let members: Vec<_> = bundle
                        .members
                        .iter()
                        .filter_map(|member| state.items.iter().find(|item| item.id == *member))
                        .collect();
                    if members.is_empty() {
                        return Err("This bundle has no available plugins for your account.".into());
                    }
                    let mut risks = vec![format!(
                        "Includes {} {}: {}",
                        members.len(),
                        if members.len() == 1 {
                            "plugin"
                        } else {
                            "plugins"
                        },
                        members
                            .iter()
                            .map(|item| item.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )];
                    let mut notes = Vec::new();
                    for item in &members {
                        if item.requires_approval && item.risk_details.is_empty() {
                            return Err(
                                "Can’t verify this server’s details. Contact its publisher.".into(),
                            );
                        }
                        risks.extend(item.risk_details.iter().cloned());
                        let (ask, export) = missing_settings(item);
                        required.extend(ask);
                        notes.extend(export);
                        shown.insert(item.id.clone(), item.digest.clone());
                    }
                    reviewed = true;
                    bundle_members = Some(members.iter().map(|item| item.id.clone()).collect());
                    return Ok(json!({
                        "action": action,
                        "id": id,
                        "name": bundle.name,
                        "hasSkills": members.iter().any(|item| item.components.iter().any(|c| c.kind == "skill")),
                        "risks": risks,
                        "notes": notes,
                        "required": required,
                    }));
                }
            }
            return Err("This plugin is unavailable. Check your network and access.".into());
        };
        if !reviewed {
            return Err("Review the plugin first.".into());
        }
        // Accept only the missing settings this package actually declared.
        if input.settings.keys().ne(required.keys())
            || input.settings.values().any(|v| v.trim().is_empty())
        {
            return Err("Fill in each required field.".into());
        }
        let mut warnings: Vec<String> = Vec::new();
        let mut result = json!({});
        if action == "install" {
            if let Some(members) = &bundle_members {
                let bulk = super::block_on(application::run_items(
                    &runtime,
                    members,
                    BulkAction::Install,
                    true,
                    Some(&shown),
                ))
                .map_err(|err| {
                    eprintln!("{}", err.problem().message);
                    "Couldn’t finish installing this bundle. Check your connection and agent settings, then try again."
                })?;
                let paths = agent_plugins_core::paths::SystemPaths::from_system()?;
                let ledger = agent_plugins_core::executor::read_ledger(&paths)?;
                let installed: std::collections::BTreeMap<_, _> = ledger
                    .items
                    .iter()
                    .filter(|(_, item)| {
                        item.origin == agent_plugins_core::package::PackageOrigin::Marketplace
                    })
                    .map(|(id, item)| (id.clone(), item.version.clone()))
                    .collect();
                result = bundle_summary(members, bulk, &installed);
                marketplace::flush_events();
                let agents = agent_plugins_core::agent_profiles::read(&paths)
                    .into_iter()
                    .filter(|app| app.enabled)
                    .map(|app| app.target_id.as_str().to_string())
                    .collect();
                if super::post_heartbeat(&paths, &ledger, agents).is_err() {
                    warnings.push("The marketplace couldn’t refresh your installed list. Run sync when online.".into());
                }
            } else {
                let outcome = super::block_on(application::install_item(
                    &runtime,
                    &id,
                    true,
                    Some(&shown),
                    None,
                ))
                .map_err(|err| {
                    eprintln!("{}", err.problem().message);
                    "Couldn’t finish this change. Check your connection and agent settings, then try again."
                })?;
                if !outcome.warnings.is_empty() {
                    warnings
                        .push("Some agents couldn’t be updated. Check their settings.".to_string());
                }
            }
        } else if action == "uninstall" {
            let outcome = super::block_on(application::uninstall_item(&runtime, &id, None))
                .map_err(|err| {
                    eprintln!("{}", err.problem().message);
                    "Couldn’t finish this change. Check your connection and agent settings, then try again."
                })?;
            if !outcome.warnings.is_empty() {
                warnings.push("Some agents couldn’t be updated. Check their settings.".to_string());
            }
        }
        if !input.settings.is_empty() {
            super::block_on(application::save_connector_settings(input.settings))
                .map_err(|_|"Plugin installed, but the settings couldn’t be saved. Open the plugin page and choose Check local settings.")?;
        }
        agent_plugins_core::marketplace::flush_events();
        if let Ok(paths) = agent_plugins_core::paths::SystemPaths::from_system() {
            let apps = agent_plugins_core::agent_profiles::saved_setup_apps(&paths);
            result["apps"] = json!(apps
                .into_iter()
                .map(|id| id.display_name())
                .collect::<Vec<_>>());
        }
        result["action"] = json!(action);
        result["target"] = json!(id);
        if !warnings.is_empty() {
            result["warnings"] = json!(warnings);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_setup_and_optional_install_intent() {
        assert_eq!(
            parse_link("agent-plugins://setup").expect("setup"),
            ParsedLink::Setup {
                pending_install: None
            }
        );
        assert_eq!(
            parse_link("agent-plugins://setup?install=official/sql-migration-review")
                .expect("setup with install"),
            ParsedLink::Setup {
                pending_install: Some(PendingInstall {
                    id: "official/sql-migration-review".into(),
                    kind: None
                })
            }
        );
        assert_eq!(
            parse_link("agent-plugins://setup?install=official%2Fsql-migration-review")
                .expect("encoded install"),
            ParsedLink::Setup {
                pending_install: Some(PendingInstall {
                    id: "official/sql-migration-review".into(),
                    kind: None
                })
            }
        );
        assert!(parse_link("agent-plugins://setup?install=../bad/path").is_err());
        assert!(parse_link("agent-plugins://setup?install=official/pkg@1.0.0").is_err());
    }

    #[test]
    fn parses_setup_kinds() {
        for (key, kind) in [
            ("bundle", PendingInstallKind::Bundle),
            ("package", PendingInstallKind::Package),
        ] {
            assert_eq!(
                parse_link(&format!(
                    "agent-plugins://setup?install=contoso%2Ftool&kind={key}"
                ))
                .unwrap(),
                ParsedLink::Setup {
                    pending_install: Some(PendingInstall {
                        id: "contoso/tool".into(),
                        kind: Some(kind)
                    })
                }
            );
        }
        assert_eq!(
            parse_link("agent-plugins://setup?install=contoso/tool&kind=other")
                .unwrap_err()
                .code(),
            "usage"
        );
    }

    #[test]
    fn bundle_reports_present_new_and_failed_members() {
        let members = ["a".into(), "b".into()];
        for failed in [false, true] {
            let mut installed = std::collections::BTreeMap::from([("a".into(), "1".into())]);
            let mut bulk = BulkResult {
                completed: vec![],
                failures: vec![],
                backup_paths: vec![],
            };
            if failed {
                bulk.failures.push(BulkFailure {
                    id: "b".into(),
                    message: "Unavailable".into(),
                });
            } else {
                installed.insert("b".into(), "1".into());
                bulk.completed.push("b".into());
            }
            let result = bundle_summary(&members, bulk, &installed);
            assert_eq!(result["alreadyInstalled"], json!(["a"]));
            assert_eq!(
                result["completed"],
                if failed {
                    json!(["a"])
                } else {
                    json!(["a", "b"])
                }
            );
            assert_eq!(
                result["failed"].as_array().unwrap().len(),
                usize::from(failed)
            );
        }
    }

    #[test]
    fn uninstall_uses_ledger_name() {
        let mut ledger = InstallationLedger::default();
        ledger.items.insert(
            "contoso/tool".into(),
            serde_json::from_value(json!({
                "sourceId":"contoso","localId":"tool","origin":{"kind":"marketplace"},
                "name":"Contoso Tool","description":"","itemDigest":"1"
            }))
            .unwrap(),
        );
        assert_eq!(uninstall_name(&ledger, "contoso/tool"), "Contoso Tool");
        assert_eq!(uninstall_name(&ledger, "contoso/other"), "contoso/other");
    }

    #[test]
    fn parses_install_action_and_rejects_malformed_links() {
        assert_eq!(
            parse_link("agent-plugins://install/official/onboarding").expect("bundle link"),
            ParsedLink::Action {
                action: "install",
                id: "official/onboarding".to_string(),
            }
        );
        assert!(parse_link("agent-plugins://install/official/onboarding?extra=1").is_err());
        assert!(parse_link("agent-plugins://unknown/official/onboarding").is_err());
        assert!(parse_link("https://marketplace.contoso.internal/setup").is_err());
    }
}
