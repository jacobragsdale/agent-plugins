//! Per-tool usage rollups: call counts, error classes, and latency, never
//! arguments or results.

use super::BridgeTarget;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Latency samples kept per tool and day; later calls overwrite earlier
/// samples round-robin, so a busy day still has a spread to take
/// percentiles from.
const MAX_SAMPLES: usize = 10_000;

/// Why a tool call failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ErrorClass {
    /// `401`, or no sign-in token could be produced.
    #[serde(rename = "auth_401")]
    Auth401,
    #[serde(rename = "forbidden_403")]
    Forbidden403,
    #[serde(rename = "timeout")]
    Timeout,
    #[serde(rename = "http_5xx")]
    Http5xx,
    /// A JSON-RPC error from the server, or an HTTP answer that is neither
    /// an auth failure nor a 5xx (such as an expired session).
    #[serde(rename = "rpc_error")]
    RpcError,
    /// The server was not reached, or the connection broke mid-answer.
    #[serde(rename = "proxy_error")]
    ProxyError,
}

impl ErrorClass {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorClass::Auth401 => "auth_401",
            ErrorClass::Forbidden403 => "forbidden_403",
            ErrorClass::Timeout => "timeout",
            ErrorClass::Http5xx => "http_5xx",
            ErrorClass::RpcError => "rpc_error",
            ErrorClass::ProxyError => "proxy_error",
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Tally {
    calls: u64,
    errors: BTreeMap<ErrorClass, u64>,
    latencies: Vec<u64>,
}

/// Tool calls for one server, app, and environment, grouped by tool and UTC
/// day.
#[derive(Clone, Debug)]
pub struct UsageRollup {
    server_id: String,
    app: String,
    environment: String,
    tallies: BTreeMap<(String, String), Tally>,
}

/// One tool's day, with its raw latency samples, for a sink that merges
/// sessions before taking percentiles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageEntry {
    pub server: String,
    pub tool: String,
    pub app: String,
    pub environment: String,
    pub day: String,
    pub calls: u64,
    pub errors: BTreeMap<String, u64>,
    pub latencies_ms: Vec<u64>,
}

impl UsageRollup {
    pub fn new(
        server_id: impl Into<String>,
        app: impl Into<String>,
        environment: impl Into<String>,
    ) -> Self {
        Self {
            server_id: server_id.into(),
            app: app.into(),
            environment: environment.into(),
            tallies: BTreeMap::new(),
        }
    }

    pub fn for_target(target: &BridgeTarget) -> Self {
        Self::new(&target.server_id, &target.app, &target.environment)
    }

    /// Records one call today (UTC).
    pub fn record(&mut self, tool: &str, latency_ms: u64, error: Option<ErrorClass>) {
        let today = crate::marketplace::rfc3339_now();
        self.record_on(&today[..10], tool, latency_ms, error);
    }

    /// Records one call on `day` (`YYYY-MM-DD`).
    pub fn record_on(&mut self, day: &str, tool: &str, latency_ms: u64, error: Option<ErrorClass>) {
        let tally = self
            .tallies
            .entry((tool.to_string(), day.to_string()))
            .or_default();
        if tally.latencies.len() < MAX_SAMPLES {
            tally.latencies.push(latency_ms);
        } else {
            let slot = usize::try_from(tally.calls).unwrap_or(0) % MAX_SAMPLES;
            tally.latencies[slot] = latency_ms;
        }
        tally.calls += 1;
        if let Some(error) = error {
            *tally.errors.entry(error).or_default() += 1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tallies.is_empty()
    }

    pub fn clear(&mut self) {
        self.tallies.clear();
    }

    pub fn entries(&self) -> Vec<UsageEntry> {
        self.tallies
            .iter()
            .map(|((tool, day), tally)| UsageEntry {
                server: self.server_id.clone(),
                tool: tool.clone(),
                app: self.app.clone(),
                environment: self.environment.clone(),
                day: day.clone(),
                calls: tally.calls,
                errors: tally
                    .errors
                    .iter()
                    .map(|(class, count)| (class.as_str().to_string(), *count))
                    .collect(),
                latencies_ms: tally.latencies.clone(),
            })
            .collect()
    }

    /// `mcp_usage` events for `POST /api/v2/events`, one per tool and day.
    pub fn to_events(&self) -> Vec<Value> {
        self.entries()
            .into_iter()
            .map(|entry| {
                json!({
                    "kind": "mcp_usage",
                    "server": entry.server,
                    "tool": entry.tool,
                    "app": entry.app,
                    "environment": entry.environment,
                    "calls": entry.calls,
                    "errors": entry.errors,
                    "p50Ms": percentile(&entry.latencies_ms, 50.0),
                    "p95Ms": percentile(&entry.latencies_ms, 95.0),
                    "day": entry.day,
                })
            })
            .collect()
    }
}

/// The nearest-rank percentile (`0 < p <= 100`) of `samples`; 0 for none.
pub fn percentile(samples: &[u64], p: f64) -> u64 {
    if samples.is_empty() {
        return 0;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    let rank = (p / 100.0 * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_use_the_nearest_rank() {
        let samples: Vec<u64> = (1..=100).rev().collect();
        assert_eq!(percentile(&samples, 50.0), 50);
        assert_eq!(percentile(&samples, 95.0), 95);
        assert_eq!(percentile(&[7], 95.0), 7);
        assert_eq!(percentile(&[10, 20, 30], 50.0), 20);
        assert_eq!(percentile(&[], 50.0), 0);
    }

    #[test]
    fn rollups_count_calls_errors_and_latency_per_tool_and_day() {
        let mut rollup = UsageRollup::new("data-team/warehouse", "claude-desktop", "windows-vdi");
        for latency in 1..=20 {
            let error = match latency {
                3 | 4 => Some(ErrorClass::Auth401),
                5 => Some(ErrorClass::RpcError),
                _ => None,
            };
            rollup.record_on("2026-12-05", "query", latency * 10, error);
        }
        rollup.record_on("2026-12-05", "schema", 40, Some(ErrorClass::Http5xx));
        rollup.record_on("2026-12-06", "query", 5, None);

        let events = rollup.to_events();
        assert_eq!(events.len(), 3);
        assert_eq!(
            events[0],
            json!({
                "kind": "mcp_usage",
                "server": "data-team/warehouse",
                "tool": "query",
                "app": "claude-desktop",
                "environment": "windows-vdi",
                "calls": 20,
                "errors": { "auth_401": 2, "rpc_error": 1 },
                "p50Ms": 100,
                "p95Ms": 190,
                "day": "2026-12-05",
            })
        );
        assert_eq!(events[1]["day"], "2026-12-06");
        assert_eq!(events[1]["errors"], json!({}));
        assert_eq!(events[2]["tool"], "schema");
        assert_eq!(events[2]["errors"], json!({ "http_5xx": 1 }));

        let entries = rollup.entries();
        assert_eq!(entries[0].latencies_ms.len(), 20);
        rollup.clear();
        assert!(rollup.is_empty() && rollup.to_events().is_empty());
    }

    #[test]
    fn error_classes_serialize_as_the_contract_names() {
        let names: Vec<String> = [
            ErrorClass::Auth401,
            ErrorClass::Forbidden403,
            ErrorClass::Timeout,
            ErrorClass::Http5xx,
            ErrorClass::RpcError,
            ErrorClass::ProxyError,
        ]
        .into_iter()
        .map(|class| {
            let json = serde_json::to_value(class).expect("serialize");
            assert_eq!(json, class.as_str());
            class.as_str().to_string()
        })
        .collect();
        assert_eq!(
            names,
            [
                "auth_401",
                "forbidden_403",
                "timeout",
                "http_5xx",
                "rpc_error",
                "proxy_error"
            ]
        );
    }

    #[test]
    fn samples_stay_bounded_on_a_busy_day() {
        let mut rollup = UsageRollup::new("ns/pkg", "cursor", "linux");
        for _ in 0..MAX_SAMPLES + 5 {
            rollup.record_on("2026-12-05", "t", 1, None);
        }
        let entry = &rollup.entries()[0];
        assert_eq!(entry.calls, (MAX_SAMPLES + 5) as u64);
        assert_eq!(entry.latencies_ms.len(), MAX_SAMPLES);
    }
}
