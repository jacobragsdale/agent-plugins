//! A browser link names a proposed change. Only approval in the helper
//! applies it, using the digest the user reviewed.

use crate::cli::{HandleLinkArgs, SetupArgs};
use crate::error::CliError;
use crate::output::Report;
use agent_plugins_core::application::{self, RuntimeState, Shown};
use serde_json::json;

pub fn run(args: &HandleLinkArgs) -> Result<Report, CliError> {
    let link = args
        .url
        .strip_prefix("agent-plugins://")
        .unwrap_or_default()
        .trim_end_matches('/');
    if link == "setup" {
        return super::setup::run(&SetupArgs {
            non_interactive: false,
            apps: Vec::new(),
            port: 0,
        });
    }
    let (action @ ("install" | "uninstall" | "configure"), id) =
        link.split_once('/').unwrap_or_default()
    else {
        return Err(CliError::usage("Unsupported Agent Plugins link."));
    };
    let id = super::Target::parse(id)?.plain("plugin")?.package_id();
    let runtime = RuntimeState::new();
    let mut shown = Shown::new();
    let mut required = std::collections::BTreeMap::new();
    super::setup::wizard(0, |request| {
        let Some(input) = request else {
            if action == "uninstall" {
                return Ok(json!({"action":action,"name":id,"id":id}));
            }
            let state = super::block_on(application::sync_app_state(&runtime))
                .map_err(|_| "Couldn’t load this plugin. Check your connection and try again.")?;
            let item = state
                .items
                .iter()
                .find(|item| item.id == id)
                .ok_or("This plugin is unavailable. Check your network and access.")?;
            if item.requires_approval && item.risk_details.is_empty() {
                return Err("Can’t verify this server’s details. Contact its publisher.".into());
            }
            if action == "configure" && item.installed_version.is_none() {
                return Err("Install the plugin on this computer first.".into());
            }
            required = item
                .connectors
                .iter()
                .flat_map(|server| &server.environment)
                .filter(|var| var.required && !var.is_set)
                .map(|var| (var.name.clone(), var.description.clone()))
                .collect();
            shown.insert(id.clone(), item.digest.clone());
            return Ok(json!({
                "action":action, "id":id, "name":item.name,
                "risks":item.risk_details, "required":required
            }));
        };
        if action != "uninstall" && shown.is_empty() {
            return Err("Review the plugin first.".into());
        }
        // Accept only the missing settings this package actually declared.
        if input.settings.keys().ne(required.keys())
            || input.settings.values().any(|v| v.trim().is_empty())
        {
            return Err("Fill in each required field.".into());
        }
        let outcome = if action == "configure" {
            Ok(Default::default())
        } else if action == "install" {
            super::block_on(application::install_item(
                &runtime,
                &id,
                true,
                Some(&shown),
                None,
            ))
        } else {
            super::block_on(application::uninstall_item(&runtime, &id, None))
        }
        .map_err(|err| {
            eprintln!("{}", err.problem().message);
            "Couldn’t finish this change. Check your connection and app settings, then try again."
        })?;
        if !input.settings.is_empty() {
            super::block_on(application::save_connector_settings(input.settings))
                .map_err(|_|"Plugin installed, but the settings couldn’t be saved. Open the plugin page and choose Finish setup.")?;
        }
        agent_plugins_core::marketplace::flush_events();
        let mut result = json!({"action":action,"target":id});
        if !outcome.warnings.is_empty() {
            result["warnings"] = json!(["Some apps couldn’t be updated. Check their settings."]);
        }
        Ok(result)
    })
}
