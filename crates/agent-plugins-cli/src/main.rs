//! `agent-plugins`: the headless command line for people, agents, CI, and
//! containers. Every command prints words for a person, or with `--json`
//! one envelope for a program, and exits with a status that says what went
//! wrong (see `error.rs`).

mod cli;
mod commands;
mod error;
mod output;
mod terminal;

use clap::error::ErrorKind;
use clap::Parser as _;
use cli::{Cli, Command};
use error::CliError;

fn main() {
    std::process::exit(run(std::env::args_os().collect()));
}

fn run(args: Vec<std::ffi::OsString>) -> i32 {
    let cli = match Cli::try_parse_from(&args) {
        Ok(cli) => cli,
        Err(error) => return usage_error(&error, wants_json(&args)),
    };
    // The bridge speaks JSON-RPC on stdout to the AI app that started it,
    // so nothing else may print there.
    if let Command::DiscoveryBridge = &cli.command {
        return commands::guidance::bridge();
    }
    if let Command::McpBridge(bridge) = &cli.command {
        return agent_plugins_core::mcp_bridge::run_installed(&bridge.server, &bridge.app);
    }
    // Also when an argument that refuses values (`mcp env set`) took it in.
    let json = cli.json || wants_json(&args);
    let session = terminal::Session::new(json);
    let result = commands::dispatch(cli.command, &session);
    agent_plugins_core::marketplace::flush_events();
    output::finish(result, json)
}

/// `--json` appears before any `--`, so a usage error gets the envelope too.
fn wants_json(args: &[std::ffi::OsString]) -> bool {
    args.iter()
        .skip(1)
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--json")
}

/// Help and `--version` exit 0; anything clap refuses is a usage error (2).
fn usage_error(error: &clap::Error, json: bool) -> i32 {
    if matches!(
        error.kind(),
        ErrorKind::DisplayHelp
            | ErrorKind::DisplayVersion
            | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
    ) {
        let _ = error.print();
        return if error.kind() == ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand {
            2
        } else {
            0
        };
    }
    if !json {
        let _ = error.print();
        return 2;
    }
    // clap's message up to its usage block, on one line.
    let message = error
        .render()
        .to_string()
        .lines()
        .take_while(|line| !line.trim().is_empty())
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
        .trim_start_matches("error: ")
        .to_string();
    output::finish(
        Err(CliError::usage(message).with_hint("Run `agent-plugins <command> --help`.")),
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<std::ffi::OsString> {
        list.iter().map(Into::into).collect()
    }

    #[test]
    fn json_is_wanted_only_before_a_double_dash() {
        assert!(wants_json(&args(&["agent-plugins", "install", "--json"])));
        assert!(!wants_json(&args(&[
            "agent-plugins",
            "feedback",
            "a/b",
            "--",
            "--json"
        ])));
    }
}
