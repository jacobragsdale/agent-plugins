//! `mcp env` and `mcp env set`: the variables MCP servers read.
//!
//! Nothing here ever prints a variable's value: `mcp env` says only whether
//! each is set, and `mcp env set` takes the value from standard input or the
//! terminal, never from the command line.

use super::{block_on, Target};
use crate::cli::{EnvCommand, McpCommand};
use crate::error::CliError;
use crate::output::{Report, Text};
use crate::terminal::{self, Session};
use agent_plugins_core::app_state::CatalogItemState;
use agent_plugins_core::application;
use agent_plugins_core::env::user_env;
use serde_json::json;

pub fn mcp(command: McpCommand, _session: &Session) -> Result<Report, CliError> {
    match command {
        McpCommand::Env(args) => match args.command {
            Some(EnvCommand::Set {
                name,
                from_stdin,
                prompt,
                rejected,
                rejected_flag,
            }) => set(
                &name,
                from_stdin,
                prompt,
                !rejected.is_empty() || rejected_flag.is_some(),
            ),
            None => match args.target {
                Some(target) => env(&target),
                None => Err(CliError::usage(
                    "Name the package: agent-plugins mcp env <ns>/<package>.",
                )
                .with_hint("Or save a variable with `agent-plugins mcp env set <NAME> --prompt`.")),
            },
        },
    }
}

/// The installed (or catalog) package `text` names.
fn package(text: &str) -> Result<(Target, CatalogItemState), CliError> {
    let target = Target::parse(text)?;
    if target.version.is_some() {
        return Err(CliError::usage("Name the package without a version."));
    }
    let item = super::known_item(&target.package_id())?;
    Ok((target, item))
}

fn env(text: &str) -> Result<Report, CliError> {
    let (target, item) = package(text)?;
    let servers = item
        .connectors
        .iter()
        .filter(|connector| {
            target
                .component
                .as_ref()
                .is_none_or(|component| *component == connector.component_id)
        })
        .map(|connector| {
            json!({
                "name": connector.name,
                "component": connector.component_id,
                "variables": connector.environment.iter().map(|variable| json!({
                    "name": variable.name,
                    "isSet": user_env::is_set(&variable.name),
                    "required": variable.required,
                    "secret": variable.secret,
                    "description": variable.description,
                    "helpUrl": variable.help_url,
                })).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    if servers.is_empty() {
        return Err(CliError::not_found(format!(
            "{} has no MCP server.",
            target.package_id()
        )));
    }
    let missing = servers
        .iter()
        .flat_map(|server| server["variables"].as_array().cloned().unwrap_or_default())
        .filter(|variable| variable["isSet"] == false && variable["required"] == true)
        .filter_map(|variable| variable["name"].as_str().map(str::to_string))
        .collect::<Vec<_>>();
    let mut text = Text::default();
    for server in &servers {
        text.line(server["name"].as_str().unwrap_or_default());
        let variables = server["variables"].as_array().cloned().unwrap_or_default();
        if variables.is_empty() {
            text.line("  reads no variables");
        }
        for variable in variables {
            text.line(format!(
                "  {:<28} {}{}",
                variable["name"].as_str().unwrap_or_default(),
                if variable["isSet"] == true {
                    "set"
                } else {
                    "not set"
                },
                if variable["required"] == false {
                    " (optional)"
                } else {
                    ""
                }
            ));
        }
    }
    let how_to_set = missing
        .iter()
        .map(|name| {
            if user_env::CAN_SAVE {
                format!("Set {name} with: agent-plugins mcp env set {name} --prompt")
            } else {
                user_env::export_hint(name)
            }
        })
        .collect::<Vec<_>>();
    for line in &how_to_set {
        text.line(line);
    }
    Report::new(
        json!({ "id": target.package_id(), "servers": servers, "missing": missing, "howToSet": how_to_set }),
        text.into_string(),
    )
}

fn set(
    name: &str,
    from_stdin: bool,
    prompt: bool,
    value_in_argv: bool,
) -> Result<Report, CliError> {
    // Never echo what was given: it may be the secret itself.
    if value_in_argv || name.contains('=') {
        return Err(CliError::usage(
            "mcp env set never takes a value on the command line, where shell history and agent logs keep it.",
        )
        .with_hint("Pipe the value with --from-stdin, or let the user type it with --prompt."));
    }
    if !from_stdin && !prompt {
        return Err(CliError::usage("Say where the value comes from.")
            .with_hint("Pipe it with --from-stdin, or let the user type it with --prompt."));
    }
    user_env::check_name(name).map_err(CliError::usage)?;
    if !user_env::CAN_SAVE {
        return Err(CliError::usage(format!(
            "{name} can only be saved for you on Windows. Here your agents read what your shell exports."
        ))
        .with_hint(user_env::export_hint(name)));
    }
    let value = if from_stdin {
        terminal::read_stdin_value()?
    } else {
        terminal::read_secret(&format!("{name}: "))?
    };
    if value.trim().is_empty() {
        return Err(CliError::usage(format!("No value was given for {name}.")));
    }
    block_on(application::save_connector_settings(
        [(name.to_string(), value)].into_iter().collect(),
    ))
    .map_err(|error| match error {
        CliError::Internal(problem) => CliError::Usage(problem),
        other => other,
    })?;
    Report::new(
        json!({ "name": name, "isSet": true }),
        format!("Saved {name}. Reopen any running AI agents to use it.\n"),
    )
}
