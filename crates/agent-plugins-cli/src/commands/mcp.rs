//! `mcp env`, `mcp env set`, `mcp test`, and the stdio bridge AI apps start.
//!
//! Nothing here ever prints a variable's value: `mcp env` says only whether
//! each is set, and `mcp env set` takes the value from standard input or the
//! terminal, never from the command line.

use super::discover::is_installed;
use super::{block_on, cached_state, paths, Target};
use crate::cli::{EnvCommand, McpCommand};
use crate::error::CliError;
use crate::output::{Report, Text};
use crate::terminal;
use agent_plugins_core::app_state::CatalogItemState;
use agent_plugins_core::application;
use agent_plugins_core::mcp_bridge::{self, McpTestReport};
use serde_json::{json, Value};

pub fn mcp(command: McpCommand) -> Result<Report, CliError> {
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
        McpCommand::Test { target, app } => test(&target, &app),
    }
}

/// The installed (or catalog) package `text` names.
fn package(text: &str) -> Result<(Target, CatalogItemState), CliError> {
    let target = Target::parse(text)?;
    if target.version.is_some() {
        return Err(CliError::usage("Name the package without a version."));
    }
    let id = target.package_id();
    let item = cached_state()?
        .items
        .into_iter()
        .find(|item| item.id == id)
        .ok_or_else(|| {
            CliError::not_found(format!(
                "{id} is neither installed nor in the catalog saved at the last sync."
            ))
            .with_hint("Run `agent-plugins sync`, or check the name with `agent-plugins search`.")
        })?;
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
                    "isSet": agent_plugins_core::env::user_env::is_set(&variable.name),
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
    for name in &missing {
        text.line(format!(
            "Set {name} with: agent-plugins mcp env set {name} --prompt"
        ));
    }
    Report::new(
        json!({ "id": target.package_id(), "servers": servers, "missing": missing }),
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
    agent_plugins_core::env::user_env::check_name(name).map_err(CliError::usage)?;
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
        format!("Saved {name}. AI apps started from now on see it; restart one that is running.\n"),
    )
}

fn test(text: &str, app: &str) -> Result<Report, CliError> {
    let (target, item) = package(text)?;
    if !is_installed(item.status) {
        return Err(
            CliError::not_found(format!("{} is not installed.", item.id)).with_hint(format!(
                "Install it first: agent-plugins install {}",
                item.id
            )),
        );
    }
    let server = match &target.component {
        Some(component) => format!("{}/{component}", item.id),
        None => item.id.clone(),
    };
    let paths = paths()?;
    let report = block_on(mcp_bridge::test_installed(&paths, &server, app))?;
    let data =
        serde_json::to_value(&report).map_err(|error| CliError::internal(error.to_string()))?;
    if report.ok {
        let mut text = Text::default();
        text.line(format!(
            "{server}: connected ({}), {} tool(s)",
            report.transport,
            report.tool_count.unwrap_or(0)
        ));
        return Report::new(data, text.into_string());
    }
    Err(test_failure(&server, &report, data))
}

/// A failed connection check, by what failed: the network (5), a sign-in
/// (7), or the server's setup (8, a failed check, as for `doctor`).
fn test_failure(server: &str, report: &McpTestReport, data: Value) -> CliError {
    let message = format!("{server}: {}", report.message);
    let error = match report.error_kind.as_deref() {
        Some("timeout" | "http_5xx" | "proxy_error" | "no_response") => CliError::offline(message),
        Some("auth_401" | "forbidden_403" | "auth_policy") => CliError::auth(message),
        Some("missing_env") => CliError::validation(message).with_hint(format!(
            "Set {} with `agent-plugins mcp env set <NAME> --prompt`.",
            report.missing_env.join(", ")
        )),
        Some("missing_runtime") => CliError::validation(message).with_hint(format!(
            "Install {} first; `agent-plugins doctor` checks uv.",
            report.missing_runtime.as_deref().unwrap_or("its runtime")
        )),
        _ => CliError::validation(message),
    };
    error.with_details(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_connection_checks_map_to_what_failed() {
        let report = |kind: &str| McpTestReport {
            error_kind: Some(kind.to_string()),
            message: "failed".to_string(),
            ..McpTestReport::default()
        };
        let code = |kind: &str| test_failure("acme/tools", &report(kind), Value::Null).exit_code();
        assert_eq!(code("timeout"), 5);
        assert_eq!(code("auth_401"), 7);
        assert_eq!(code("missing_env"), 8);
        assert_eq!(code("rpc_error"), 8);
    }
}
