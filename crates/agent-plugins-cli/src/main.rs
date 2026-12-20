//! `agent-plugins`: the headless command line for people, agents, CI, and
//! containers. Every command prints words for a person, or with `--json`
//! one envelope for a program, and exits with a status that says what went
//! wrong (see `error.rs`).

mod cli;
mod cli_meta;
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

fn run(mut args: Vec<std::ffi::OsString>) -> i32 {
    // Double-clicking a downloaded helper passes no arguments. Preserve clap's
    // usage response for unattended Linux servers without a desktop.
    if args.len() == 1
        && (cfg!(windows)
            || std::env::var_os("DISPLAY").is_some()
            || std::env::var_os("WAYLAND_DISPLAY").is_some())
    {
        args.push("setup".into());
    }
    // Older Windows registrations pass the URL directly.
    if args.len() == 2 && args[1].to_str().is_some_and(looks_like_link) {
        args.insert(1, "handle-link".into());
    }
    let cli = match Cli::try_parse_from(&args) {
        Ok(cli) => cli,
        Err(error) => return usage_error(&error, &args, wants_json(&args)),
    };
    // MCP stdio servers speak JSON-RPC on stdout to the AI app that started them,
    // so nothing else may print there.
    if let Command::McpBridge(bridge) = &cli.command {
        return agent_plugins_core::mcp_bridge::run_installed(&bridge.server, &bridge.app);
    }
    // Also when an argument that refuses values (`mcp env set`) took it in.
    let json = cli.json || wants_json(&args);
    let session = terminal::Session::new(json, cli.timeout);
    let result = commands::dispatch(cli.command, &session);
    agent_plugins_core::marketplace::flush_events();
    output::finish(result, json, &cli.fields)
}

fn looks_like_link(arg: &str) -> bool {
    const PREFIX: &str = "agent-plugins:";
    arg.get(..PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(PREFIX))
}

/// `--json` appears before any `--`, so a usage error gets the envelope too.
fn wants_json(args: &[std::ffi::OsString]) -> bool {
    args.iter()
        .skip(1)
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--json")
}

/// Suggests a safe read or local check on ambiguous/unknown commands — never a
/// forced publish or mutating action.
fn safe_recovery_hint(args: &[std::ffi::OsString]) -> String {
    let first = args.get(1).and_then(|s| s.to_str()).unwrap_or_default();
    if first.contains('/') && !first.starts_with('-') {
        let candidate = std::path::Path::new(first);
        if candidate.exists() {
            return format!(
                "Check this folder locally first: `agent-plugins validate {first} --audience shared --json`."
            );
        }
        return format!(
            "Inspect this package with `agent-plugins show {first} --json`, or check a local path with `agent-plugins validate {first} --json`."
        );
    }
    match first {
        "check" | "lint" | "inspect" => {
            "Run `agent-plugins validate <path> --audience shared --json` for offline validation."
                .to_string()
        }
        "init" | "scaffold" | "new" => {
            "Run `agent-plugins author init --kind skill <path> --json` to create starter files locally."
                .to_string()
        }
        "schema" => "Run `agent-plugins author schema --json` for the offline discovery.yaml schema."
            .to_string(),
        "taxonomy" => "Run `agent-plugins author taxonomy --json` to list approved systems, categories, and roles."
            .to_string(),
        "status" | "plan" => {
            "Run `agent-plugins publish-status <plan-id> --json` to inspect a publish plan."
                .to_string()
        }
        "withdraw" | "deprecate" | "share" | "detach" => {
            "Manage package access, deprecation, version withdrawal, and Git detachment in the marketplace web portal (`agent-plugins show <ns>/<id> --json` prints its URL)."
                .to_string()
        }
        "publish" | "publish-repo" => {
            "Run `agent-plugins validate <path> --audience shared --json` offline first, then `agent-plugins <command> --help`."
                .to_string()
        }
        _ => "Run `agent-plugins --help` for the task index, or `agent-plugins validate <path> --json` / `agent-plugins search <query> --json`."
            .to_string(),
    }
}

/// Help and `--version` exit 0; anything clap refuses is a usage error (2).
fn usage_error(error: &clap::Error, args: &[std::ffi::OsString], json: bool) -> i32 {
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
    let hint = safe_recovery_hint(args);
    if !json {
        let _ = error.print();
        eprintln!("hint: {hint}");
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
    output::finish(Err(CliError::usage(message).with_hint(hint)), true, &[])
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
            "show",
            "a/b",
            "--",
            "--json"
        ])));
    }

    #[test]
    fn recovery_hints_prefer_reads_and_never_suggest_forced_publish() {
        for bad in [
            vec!["agent-plugins", "official/sql-migration-review"],
            vec!["agent-plugins", "check"],
            vec!["agent-plugins", "withdraw"],
            vec!["agent-plugins", "publish"],
            vec!["agent-plugins", "unknown-verb"],
        ] {
            let hint = safe_recovery_hint(&args(&bad));
            assert!(
                !hint.contains("--yes"),
                "hint must not suggest --yes: {hint}"
            );
            assert!(
                !hint.contains("--force"),
                "hint must not suggest --force: {hint}"
            );
        }
    }
}
