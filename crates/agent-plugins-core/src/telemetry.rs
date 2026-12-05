//! Telemetry waiting to be posted (`events_outbox`) and per-day MCP usage
//! rollups (`mcp_usage`), both in `state.db`.
//!
//! Only counts leave the machine: package and server ids, tool names, the
//! calling app, the environment kind, call and error counts, and latency
//! percentiles. Never prompts, tool arguments, results, or file paths.

use crate::paths::SystemPaths;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// The server accepts at most this many events in one request.
const EVENTS_PER_BATCH: usize = 500;
const OUTBOX_MAX_EVENTS: i64 = 1000;
const OUTBOX_MAX_AGE_SECONDS: u64 = 7 * 86_400;
/// Latency samples kept per server, tool, app and day; enough for p95.
const MAX_LATENCY_SAMPLES: usize = 1000;

fn sql_error(error: rusqlite::Error) -> String {
    format!("The state database refused a telemetry change: {error}")
}

/// Queues `events` (already serialized client events). Only the newest
/// heartbeat is worth keeping, so a new one replaces any queued one; the
/// outbox keeps the newest 1,000 events from the last 7 days.
pub(crate) fn queue(paths: &SystemPaths, events: &[serde_json::Value]) -> Result<(), String> {
    if events.is_empty() {
        return Ok(());
    }
    crate::state::quietly(paths, |transaction| {
        let now = crate::marketplace::epoch_seconds_now();
        if events.iter().any(|event| kind(event) == Some("heartbeat")) {
            transaction
                .execute(
                    "DELETE FROM events_outbox WHERE json_extract(body, '$.event.kind') = 'heartbeat'",
                    [],
                )
                .map_err(sql_error)?;
        }
        for event in events {
            queue_in(transaction, now, event)?;
        }
        trim(transaction, now)
    })
}

fn kind(event: &serde_json::Value) -> Option<&str> {
    event.get("kind").and_then(serde_json::Value::as_str)
}

pub(crate) fn queue_in(
    connection: &Connection,
    queued_at: u64,
    event: &serde_json::Value,
) -> Result<(), String> {
    let body = serde_json::json!({ "queuedAt": queued_at, "event": event });
    connection
        .execute(
            "INSERT INTO events_outbox (body) VALUES (?1)",
            [body.to_string()],
        )
        .map(|_| ())
        .map_err(sql_error)
}

fn trim(connection: &Connection, now: u64) -> Result<(), String> {
    let oldest = now.saturating_sub(OUTBOX_MAX_AGE_SECONDS) as i64;
    connection
        .execute(
            "DELETE FROM events_outbox WHERE json_extract(body, '$.queuedAt') < ?1",
            [oldest],
        )
        .map_err(sql_error)?;
    connection
        .execute(
            "DELETE FROM events_outbox WHERE id NOT IN
             (SELECT id FROM events_outbox ORDER BY id DESC LIMIT ?1)",
            [OUTBOX_MAX_EVENTS],
        )
        .map(|_| ())
        .map_err(sql_error)
}

/// One poster at a time in this process, so a batch is never posted twice
/// by two reporters at once.
static DELIVERING: Mutex<()> = Mutex::new(());

/// Rolls finished days of MCP usage into the outbox, then posts the outbox
/// oldest first in batches the server accepts. What is not delivered stays.
pub(crate) fn deliver(
    paths: &SystemPaths,
    post: impl Fn(&[serde_json::Value]) -> Result<(), String>,
) -> Result<(), String> {
    let _guard = DELIVERING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    roll_up(paths, &today())?;
    let pending = {
        let connection = crate::state::connect(paths)?;
        let mut statement = connection
            .prepare("SELECT id, body FROM events_outbox ORDER BY id")
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(sql_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        rows.into_iter()
            .filter_map(|(id, body)| {
                let body = serde_json::from_str::<serde_json::Value>(&body).ok()?;
                Some((id, body.get("event")?.clone()))
            })
            .collect::<Vec<_>>()
    };
    let mut result = Ok(());
    for batch in pending.chunks(EVENTS_PER_BATCH) {
        let events = batch
            .iter()
            .map(|(_, event)| event.clone())
            .collect::<Vec<_>>();
        if let Err(error) = post(&events) {
            result = Err(error);
            break;
        }
        crate::state::quietly(paths, |transaction| {
            for (id, _) in batch {
                transaction
                    .execute("DELETE FROM events_outbox WHERE id = ?1", [id])
                    .map_err(sql_error)?;
            }
            Ok(())
        })?;
    }
    result
}

/// One MCP tool call, or several already counted together, as `mcp-bridge`
/// reports them.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct McpCall {
    /// The installed package, `ns/pkg`.
    server: String,
    tool: String,
    /// The AI app that made the call, such as `claude-desktop`.
    app: String,
    /// `YYYY-MM-DD` in UTC; today when absent.
    #[serde(default)]
    day: Option<String>,
    #[serde(default = "one")]
    calls: u64,
    /// An error kind such as `auth_401`, for a call that failed.
    #[serde(default)]
    error: Option<String>,
    /// Error kinds with their counts, for several calls at once.
    #[serde(default)]
    errors: BTreeMap<String, u64>,
    #[serde(default)]
    latency_ms: Option<u64>,
    #[serde(default)]
    latencies_ms: Vec<u64>,
}

fn one() -> u64 {
    1
}

/// Records MCP tool calls for the daily `mcp_usage` rollups. Each event is
/// `{ "server": "ns/pkg", "tool": "query", "app": "claude-desktop",
/// "latencyMs": 120, "error": "auth_401" }` (`error` only for a failed call;
/// `calls`, `errors` and `latenciesMs` may carry several calls at once, and
/// `day` defaults to today in UTC). Finished days are appended to the outbox
/// as `mcp_usage` events and posted with the next report. Events that do not
/// parse are skipped.
pub fn record_mcp_usage(events: Vec<serde_json::Value>) -> Result<(), String> {
    let paths = SystemPaths::from_system()?;
    record_mcp_usage_at(&paths, events)
}

pub fn record_mcp_usage_at(
    paths: &SystemPaths,
    events: Vec<serde_json::Value>,
) -> Result<(), String> {
    let today = today();
    let calls = events
        .into_iter()
        .filter_map(|event| serde_json::from_value::<McpCall>(event).ok())
        .collect::<Vec<_>>();
    crate::state::quietly(paths, |transaction| {
        for call in &calls {
            add_call(transaction, call, call.day.as_deref().unwrap_or(&today))?;
        }
        Ok(())
    })?;
    roll_up(paths, &today)
}

fn add_call(connection: &Connection, call: &McpCall, day: &str) -> Result<(), String> {
    let key = params![call.server, call.tool, call.app, day];
    let existing = connection
        .query_row(
            "SELECT calls, errors, latencies FROM mcp_usage
             WHERE server = ?1 AND tool = ?2 AND app = ?3 AND day = ?4",
            key,
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()
        .map_err(sql_error)?;
    let (mut calls, mut errors, mut latencies) = match existing {
        Some((calls, errors, latencies)) => (
            calls as u64,
            serde_json::from_str::<BTreeMap<String, u64>>(&errors).unwrap_or_default(),
            serde_json::from_str::<Vec<u64>>(&latencies).unwrap_or_default(),
        ),
        None => (0, BTreeMap::new(), Vec::new()),
    };
    calls += call.calls;
    if let Some(error) = &call.error {
        *errors.entry(error.clone()).or_default() += 1;
    }
    for (error, count) in &call.errors {
        *errors.entry(error.clone()).or_default() += count;
    }
    for latency in call.latency_ms.iter().chain(&call.latencies_ms) {
        if latencies.len() < MAX_LATENCY_SAMPLES {
            latencies.push(*latency);
        }
    }
    connection
        .execute(
            "INSERT INTO mcp_usage (server, tool, app, day, calls, errors, latencies)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(server, tool, app, day) DO UPDATE SET
               calls = excluded.calls, errors = excluded.errors, latencies = excluded.latencies",
            params![
                call.server,
                call.tool,
                call.app,
                day,
                calls as i64,
                serde_json::to_string(&errors).unwrap_or_default(),
                serde_json::to_string(&latencies).unwrap_or_default()
            ],
        )
        .map(|_| ())
        .map_err(sql_error)
}

/// Moves every day before `today` from `mcp_usage` into the outbox as one
/// `mcp_usage` event per server, tool and app.
fn roll_up(paths: &SystemPaths, today: &str) -> Result<(), String> {
    crate::state::quietly(paths, |transaction| {
        let rows = {
            let mut statement = transaction
                .prepare(
                    "SELECT server, tool, app, day, calls, errors, latencies FROM mcp_usage
                     WHERE day < ?1",
                )
                .map_err(sql_error)?;
            let rows = statement
                .query_map([today], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                    ))
                })
                .map_err(sql_error)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(sql_error)?;
            rows
        };
        if rows.is_empty() {
            return Ok(());
        }
        let now = crate::marketplace::epoch_seconds_now();
        let environment = agent_plugins_env::environment_kind();
        for (server, tool, app, day, calls, errors, latencies) in rows {
            let mut latencies = serde_json::from_str::<Vec<u64>>(&latencies).unwrap_or_default();
            latencies.sort_unstable();
            let event = serde_json::json!({
                "kind": "mcp_usage",
                "server": server,
                "tool": tool,
                "app": app,
                "environment": environment,
                "calls": calls,
                "errors": serde_json::from_str::<serde_json::Value>(&errors)
                    .unwrap_or_else(|_| serde_json::json!({})),
                "p50Ms": percentile(&latencies, 50),
                "p95Ms": percentile(&latencies, 95),
                "day": day,
                "occurredAt": crate::marketplace::rfc3339_now(),
                "clientVersion": crate::marketplace::CLIENT_VERSION,
            });
            queue_in(transaction, now, &event)?;
        }
        transaction
            .execute("DELETE FROM mcp_usage WHERE day < ?1", [today])
            .map_err(sql_error)?;
        trim(transaction, now)
    })
}

fn percentile(sorted: &[u64], percent: usize) -> Option<u64> {
    if sorted.is_empty() {
        return None;
    }
    let index = (sorted.len() * percent).div_ceil(100).saturating_sub(1);
    sorted.get(index.min(sorted.len() - 1)).copied()
}

fn today() -> String {
    crate::marketplace::rfc3339_now()
        .split('T')
        .next()
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
pub(crate) fn queued_count(paths: &SystemPaths) -> usize {
    crate::state::connect(paths)
        .and_then(|connection| {
            connection
                .query_row("SELECT COUNT(*) FROM events_outbox", [], |row| {
                    row.get::<_, i64>(0)
                })
                .map_err(sql_error)
        })
        .unwrap_or(0) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn undelivered_events_wait_and_only_the_newest_heartbeat_is_kept() {
        let root = tempfile::tempdir().expect("root");
        let paths = crate::state::tests::test_paths(root.path());
        queue(
            &paths,
            &[
                json!({"kind": "heartbeat", "n": 1}),
                json!({"kind": "uninstall"}),
            ],
        )
        .expect("queue");
        deliver(&paths, |_| Err("offline".to_string())).expect_err("offline");
        queue(&paths, &[json!({"kind": "heartbeat", "n": 2})]).expect("queue");
        let sent = std::cell::RefCell::new(Vec::new());
        deliver(&paths, |events| {
            sent.borrow_mut().extend(events.iter().cloned());
            Ok(())
        })
        .expect("delivered");
        let sent = sent.into_inner();
        assert_eq!(
            sent.iter().filter_map(kind).collect::<Vec<_>>(),
            ["uninstall", "heartbeat"]
        );
        assert_eq!(sent[1]["n"], 2);
        assert_eq!(queued_count(&paths), 0);
    }

    #[test]
    fn finished_days_of_mcp_usage_become_one_rollup_without_arguments() {
        let root = tempfile::tempdir().expect("root");
        let paths = crate::state::tests::test_paths(root.path());
        let call = |latency: u64, error: Option<&str>| {
            json!({
                "server": "acme/warehouse", "tool": "query", "app": "claude-desktop",
                "day": "2026-01-02", "latencyMs": latency, "error": error,
                "arguments": {"sql": "select secret"}
            })
        };
        record_mcp_usage_at(
            &paths,
            vec![
                call(100, None),
                call(200, None),
                call(900, Some("auth_401")),
                json!({"not": "a call"}),
            ],
        )
        .expect("record");
        let sent = std::cell::RefCell::new(Vec::new());
        deliver(&paths, |events| {
            sent.borrow_mut().extend(events.iter().cloned());
            Ok(())
        })
        .expect("delivered");
        let sent = sent.into_inner();
        assert_eq!(sent.len(), 1);
        let rollup = &sent[0];
        assert_eq!(rollup["kind"], "mcp_usage");
        assert_eq!(rollup["server"], "acme/warehouse");
        assert_eq!(rollup["calls"], 3);
        assert_eq!(rollup["errors"]["auth_401"], 1);
        assert_eq!(rollup["p50Ms"], 200);
        assert_eq!(rollup["p95Ms"], 900);
        assert_eq!(rollup["day"], "2026-01-02");
        assert!(rollup["environment"].is_string());
        assert!(!rollup.to_string().contains("secret"));
    }

    #[test]
    fn today_stays_open_until_it_is_over() {
        let root = tempfile::tempdir().expect("root");
        let paths = crate::state::tests::test_paths(root.path());
        record_mcp_usage_at(
            &paths,
            vec![json!({"server": "acme/w", "tool": "q", "app": "cursor"})],
        )
        .expect("record");
        assert_eq!(queued_count(&paths), 0);
    }
}
