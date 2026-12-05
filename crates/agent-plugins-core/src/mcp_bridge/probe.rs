//! `agent-plugins mcp test`: `initialize`, `notifications/initialized`, and
//! `tools/list` through the same bridge the AI app uses.

use super::{
    run, BridgePolicy, BridgeTarget, Context, EnvSource, Options, Summary, TokenProvider,
    UsageRollup,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};

/// The MCP revision the probe asks for; servers answer with theirs.
const PROTOCOL_VERSION: &str = "2025-06-18";
const PIPE_BYTES: usize = 64 * 1024;

/// What `mcp test` found. Never holds a secret: messages name variables and
/// the URL as the manifest writes it, never their values.
///
/// `errorKind` is an [`super::ErrorClass`] name (`auth_401`, `forbidden_403`,
/// `timeout`, `http_5xx`, `rpc_error`, `proxy_error`), a refusal
/// (`missing_env`, `missing_runtime`, `auth_policy`, `spawn`), `no_response`,
/// or `bridge_error` (the server could not be bridged at all, such as an
/// undeclared variable).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpTestReport {
    pub ok: bool,
    pub transport: String,
    pub http_status: Option<u16>,
    pub error_kind: Option<String>,
    pub missing_env: Vec<String>,
    pub missing_runtime: Option<String>,
    pub server_name: Option<String>,
    pub tool_count: Option<usize>,
    pub message: String,
}

/// Connects, lists the tools, and disconnects within `timeout`. A stdio
/// server's command is looked up on PATH first.
pub async fn test_connection(
    target: &BridgeTarget,
    policy: &BridgePolicy,
    env: &dyn EnvSource,
    tokens: &dyn TokenProvider,
    timeout: Duration,
) -> McpTestReport {
    let options = Options {
        listen: false,
        drain: Duration::from_secs(1),
        kill_grace: Duration::from_secs(1),
        ..Options::default()
    };
    probe(target, policy, env, tokens, timeout, &options).await
}

#[derive(Default)]
struct Answers {
    initialize: Option<Value>,
    tools: Option<Value>,
}

pub(super) async fn probe(
    target: &BridgeTarget,
    policy: &BridgePolicy,
    env: &dyn EnvSource,
    tokens: &dyn TokenProvider,
    timeout: Duration,
    options: &Options,
) -> McpTestReport {
    let context = Context {
        target,
        policy,
        env,
        tokens,
        options,
        sink: None,
    };
    let (mut to_bridge, bridge_input) = tokio::io::duplex(PIPE_BYTES);
    let (bridge_output, from_bridge) = tokio::io::duplex(PIPE_BYTES);
    let mut usage = UsageRollup::for_target(target);
    let bridge = run(
        &context,
        BufReader::new(bridge_input),
        bridge_output,
        &mut usage,
    );
    let client = async move {
        let mut lines = BufReader::new(from_bridge).lines();
        let mut answers = Answers::default();
        let initialize = request(
            1,
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {
                    "name": "agent-plugins",
                    "version": crate::marketplace::CLIENT_VERSION,
                },
            }),
        );
        if send(&mut to_bridge, &initialize).await {
            answers.initialize = answer(&mut lines, 1).await;
            let accepted = answers
                .initialize
                .as_ref()
                .is_some_and(|answer| answer.get("result").is_some());
            let initialized = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
            if accepted
                && send(&mut to_bridge, &initialized).await
                && send(&mut to_bridge, &request(2, "tools/list", json!({}))).await
            {
                answers.tools = answer(&mut lines, 2).await;
            }
        }
        drop(to_bridge);
        while let Ok(Some(_)) = lines.next_line().await {}
        answers
    };
    let report = McpTestReport {
        transport: target.spec.transport().to_string(),
        ..McpTestReport::default()
    };
    match tokio::time::timeout(timeout, async { tokio::join!(bridge, client) }).await {
        Ok((result, answers)) => interpret(report, target, result, answers),
        Err(_) => McpTestReport {
            error_kind: Some("timeout".to_string()),
            message: format!(
                "{} did not answer within {:.1} seconds.",
                target.server_name,
                timeout.as_secs_f64()
            ),
            ..report
        },
    }
}

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

async fn send(pipe: &mut DuplexStream, message: &Value) -> bool {
    let line = format!("{message}\n");
    pipe.write_all(line.as_bytes()).await.is_ok()
}

/// The response to `id`, skipping anything else the server says first.
async fn answer(lines: &mut Lines<BufReader<DuplexStream>>, id: u64) -> Option<Value> {
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if message.get("id") == Some(&json!(id)) && message.get("method").is_none() {
            return Some(message);
        }
    }
    None
}

fn interpret(
    mut report: McpTestReport,
    target: &BridgeTarget,
    result: Result<Summary, String>,
    answers: Answers,
) -> McpTestReport {
    let summary = match result {
        Ok(summary) => summary,
        Err(message) if answers.initialize.is_none() => {
            return McpTestReport {
                error_kind: Some("bridge_error".to_string()),
                message,
                ..report
            };
        }
        // It failed on the way out; the answers decide.
        Err(_) => Summary::default(),
    };
    report.http_status = summary.last_status;
    if let Some(refusal) = summary.refusal {
        return McpTestReport {
            error_kind: Some(refusal.kind.to_string()),
            message: refusal.message,
            missing_env: refusal.missing_env,
            missing_runtime: refusal.missing_runtime,
            ..report
        };
    }
    let Some(initialize) = answers.initialize else {
        return no_response(report, target, "initialize");
    };
    if let Some(error) = initialize.get("error") {
        return failed(report, error);
    }
    report.server_name = initialize
        .pointer("/result/serverInfo/name")
        .and_then(Value::as_str)
        .map(str::to_string);
    let Some(tools) = answers.tools else {
        return no_response(report, target, "tools/list");
    };
    if let Some(error) = tools.get("error") {
        return failed(report, error);
    }
    let count = tools
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let name = report
        .server_name
        .clone()
        .unwrap_or_else(|| target.server_name.clone());
    McpTestReport {
        ok: true,
        tool_count: Some(count),
        message: format!(
            "Connected to {name}: {count} tool{}.",
            if count == 1 { "" } else { "s" }
        ),
        ..report
    }
}

fn no_response(report: McpTestReport, target: &BridgeTarget, method: &str) -> McpTestReport {
    McpTestReport {
        error_kind: Some("no_response".to_string()),
        message: format!("{} did not answer {method}.", target.server_name),
        ..report
    }
}

fn failed(report: McpTestReport, error: &Value) -> McpTestReport {
    let http_status = error
        .pointer("/data/httpStatus")
        .and_then(Value::as_u64)
        .and_then(|status| u16::try_from(status).ok())
        .or(report.http_status);
    McpTestReport {
        http_status,
        error_kind: Some(
            error
                .pointer("/data/errorKind")
                .and_then(Value::as_str)
                .unwrap_or("rpc_error")
                .to_string(),
        ),
        message: error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("The server answered with an error.")
            .to_string(),
        ..report
    }
}
