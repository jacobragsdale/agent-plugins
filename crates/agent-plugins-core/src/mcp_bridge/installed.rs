//! The bridge for a server installed on this computer: resolved from the
//! ledger, reading the user's saved variables, signing in as the user, and
//! keeping usage in the local telemetry outbox. The CLI's `mcp-bridge` and
//! `mcp test` both start here.

use super::{
    run_stdio, test_connection, BridgePolicy, BridgeSpec, BridgeTarget, EnvSource, McpTestReport,
    SystemTokens, UsageSink,
};
use crate::paths::SystemPaths;
use serde_json::Value;
use std::time::Duration;

/// How long Test connection waits for `initialize` and `tools/list`.
pub const TEST_TIMEOUT: Duration = Duration::from_secs(20);

/// A declared variable from this process's environment, else the value the
/// user saved with `agent-plugins mcp env set` (the Windows user environment,
/// or the env file on Linux).
pub struct UserEnv;

impl EnvSource for UserEnv {
    fn get(&self, name: &str) -> Option<String> {
        crate::env::user_env::read_declared(&[name])
            .into_iter()
            .next()
            .and_then(|(_, value)| value)
    }
}

/// Adds usage to the local outbox the next sync uploads.
pub struct OutboxSink;

impl UsageSink for OutboxSink {
    fn save(&self, events: Vec<Value>) {
        if let Err(error) = crate::telemetry::record_mcp_usage(events) {
            eprintln!("mcp-bridge: could not keep usage: {error}");
        }
    }

    fn save_rollup(&self, rollup: &super::UsageRollup) {
        if rollup.is_empty() {
            return;
        }
        let events = rollup
            .entries()
            .into_iter()
            .map(|entry| {
                serde_json::json!({
                    "server": entry.server,
                    "tool": entry.tool,
                    "app": entry.app,
                    "day": entry.day,
                    "calls": entry.calls,
                    "errors": entry.errors,
                    "latenciesMs": entry.latencies_ms,
                })
            })
            .collect();
        self.save(events);
    }
}

/// The bridge target for `server` (`ns/pkg`, or `ns/pkg/<component>` for a
/// package with several MCP servers), called from `app`.
pub fn installed_target(
    paths: &SystemPaths,
    server: &str,
    app: &str,
) -> Result<BridgeTarget, String> {
    // Old managed entries can outlive an upgrade. Do not open a connection
    // for an adapter this helper no longer supports.
    if crate::agent_profiles::TargetId::from_id(app).is_none() {
        return Err("Unsupported AI agent. Run setup to review the connected agents.".into());
    }
    let resolved = crate::application::resolve_mcp_server(paths, server)?;
    Ok(BridgeTarget {
        spec: BridgeSpec::from_server(&resolved.server)?,
        server_id: resolved.installation_id,
        server_name: resolved.name,
        declared_env: resolved.environment,
        app: app.to_string(),
        environment: crate::env::environment_kind().to_string(),
    })
}

/// Runs the bridge for an installed server on this process's stdin and
/// stdout until the AI app closes it; the process exit code.
pub fn run_installed(server: &str, app: &str) -> i32 {
    let target =
        match SystemPaths::from_system().and_then(|paths| installed_target(&paths, server, app)) {
            Ok(target) => target,
            Err(error) => {
                eprintln!("mcp-bridge: {error}");
                return 1;
            }
        };
    run_stdio(&target, &UserEnv, &OutboxSink)
}

/// Connects to an installed server, lists its tools, and disconnects within
/// `timeout`. The report carries no secret values.
pub async fn test_installed_with_timeout(
    paths: &SystemPaths,
    server: &str,
    app: &str,
    timeout: Duration,
) -> Result<McpTestReport, String> {
    let target = installed_target(paths, server, app)?;
    Ok(test_connection(
        &target,
        &BridgePolicy::from_system(),
        &UserEnv,
        &SystemTokens,
        timeout,
    )
    .await)
}
