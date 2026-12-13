use crate::{AppState, Error, Result};
use axum::{
    extract::State,
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use subtle::ConstantTimeEq;

struct Aggregates {
    calls: Vec<(String, String, String, String, i64)>,
    errors: Vec<(String, String, i64)>,
    latency: Vec<(String, f64, f64)>,
}
impl Aggregates {
    async fn load(s: &AppState) -> Result<Self> {
        let calls=sqlx::query_as(r#"SELECT "Server","Tool","App","Environment",sum("Calls") FROM "McpUsage" GROUP BY 1,2,3,4 ORDER BY 1,2,3,4"#).fetch_all(&s.db).await?;
        let errors=sqlx::query_as(r#"SELECT "Server",key,sum(value::integer) FROM "McpUsage",jsonb_each_text("ErrorsJson") GROUP BY 1,2 ORDER BY 1,2"#).fetch_all(&s.db).await?;
        let latency = sqlx::query_as(
            r#"SELECT "Server",
            coalesce(sum("P50Ms"::float8*"Calls")/sum("Calls") FILTER(WHERE "P50Ms" IS NOT NULL),0),
            coalesce(sum("P95Ms"::float8*"Calls")/sum("Calls") FILTER(WHERE "P95Ms" IS NOT NULL),0)
            FROM "McpUsage" WHERE "Day">=current_date-7 AND "Calls">0 GROUP BY 1 ORDER BY 1"#,
        )
        .fetch_all(&s.db)
        .await?;
        Ok(Self {
            calls,
            errors,
            latency,
        })
    }
}

fn buckets(map: BTreeMap<&str, i64>) -> Vec<Value> {
    let mut items: Vec<_> = map.into_iter().collect();
    items.sort_by_key(|x| std::cmp::Reverse(x.1));
    items
        .into_iter()
        .map(|(key, count)| json!({"key":key,"count":count}))
        .collect()
}

pub(super) async fn telemetry(State(s): State<AppState>) -> Result<Json<Value>> {
    let data = Aggregates::load(&s).await?;
    let (mut servers, mut apps, mut envs, mut kinds) = (
        BTreeMap::new(),
        BTreeMap::new(),
        BTreeMap::new(),
        BTreeMap::new(),
    );
    let (mut calls, mut errors) = (0, 0);
    for (server, _, app, env, count) in &data.calls {
        let group = match app.as_str() {
            "claude-desktop" | "cowork" | "claude-cowork" => "Claude Desktop / Cowork",
            "cursor" | "grok-build" | "grok" => "Cursor / Grok Build",
            "copilot" | "github-copilot" | "vscode-copilot" => "GitHub Copilot",
            _ => "Other apps",
        };
        *servers.entry(server.as_str()).or_insert(0i64) += count;
        *apps.entry(group).or_insert(0i64) += count;
        *envs.entry(env.as_str()).or_insert(0i64) += count;
        calls += count;
    }
    for (_, kind, count) in &data.errors {
        *kinds.entry(kind.as_str()).or_insert(0i64) += count;
        errors += count;
    }
    let (mut p50, mut p95, mut weight) = (0., 0., 0.);
    for (server, median, tail) in data.latency {
        let n = servers.get(server.as_str()).copied().unwrap_or(1).max(1) as f64;
        p50 += median * n;
        p95 += tail * n;
        weight += n;
    }
    Ok(Json(
        json!({"calls":calls,"errors":errors,"successRate":(calls>0).then(||(1.-errors as f64/calls as f64).max(0.)),
        "p50Ms":(weight>0.).then(||(p50/weight).round_ties_even()),"p95Ms":(weight>0.).then(||(p95/weight).round_ties_even()),
        "servers":buckets(servers),"apps":buckets(apps),"environments":buckets(envs),"errorKinds":buckets(kinds)}),
    ))
}
fn line(text: &mut String, name: &str, labels: &[(&str, &str)], value: impl std::fmt::Display) {
    let labels = labels
        .iter()
        .map(|(key, v)| {
            format!(
                "{key}=\"{}\"",
                v.replace('\\', "\\\\")
                    .replace('\n', "\\n")
                    .replace('"', "\\\"")
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    text.push_str(&format!("agent_plugins_{name}{{{labels}}} {value}\n"));
}

pub async fn metrics(State(s): State<AppState>, headers: HeaderMap) -> Result<Response> {
    if let Some(expected) = s.config.get("Metrics__BearerToken") {
        if !headers.get(header::AUTHORIZATION).is_some_and(|h| {
            bool::from(h.as_bytes().ct_eq(format!("Bearer {expected}").as_bytes()))
        }) {
            return Err(Error::new(401, "Sign in required."));
        }
    }
    let data = Aggregates::load(&s).await?;
    let mut text = String::from("# TYPE agent_plugins_mcp_calls_total counter\n");
    for (server, tool, app, env, n) in data.calls {
        line(
            &mut text,
            "mcp_calls_total",
            &[
                ("server", &server),
                ("tool", &tool),
                ("app", &app),
                ("environment", &env),
            ],
            n,
        );
    }
    text.push_str("# TYPE agent_plugins_mcp_errors_total counter\n");
    for (server, error, n) in data.errors {
        line(
            &mut text,
            "mcp_errors_total",
            &[("server", &server), ("error", &error)],
            n,
        );
    }
    text.push_str("# TYPE agent_plugins_mcp_latency_ms gauge\n");
    for (server, p50, p95) in data.latency {
        for (q, n) in [("0.5", p50), ("0.95", p95)] {
            line(
                &mut text,
                "mcp_latency_ms",
                &[("server", &server), ("quantile", q)],
                n,
            );
        }
    }
    let installs:Vec<(String,String,i64)>=sqlx::query_as(r#"SELECT "PackageId",coalesce(app,'unknown'),count(*) FROM "Events"
        LEFT JOIN LATERAL unnest("Agents") app ON true WHERE "Kind"='install' AND "PackageId" IS NOT NULL GROUP BY 1,2 ORDER BY 1,2"#).fetch_all(&s.db).await?;
    text.push_str("# TYPE agent_plugins_installs_total counter\n");
    for (id, app, n) in installs {
        line(
            &mut text,
            "installs_total",
            &[("package", &id), ("app", &app)],
            n,
        );
    }
    let active:Vec<(String,i64)>=sqlx::query_as(r#"SELECT env,count(*) FROM (
        SELECT coalesce("Environment",'unknown') env,'user:'||"UserId" FROM "Heartbeats" WHERE "OccurredAt">=now()-interval '30 days'
        UNION SELECT "Environment","Subject" FROM "McpUsage" WHERE "Day">=current_date-30) a GROUP BY 1 ORDER BY 1"#).fetch_all(&s.db).await?;
    text.push_str("# TYPE agent_plugins_active_users gauge\n");
    for (env, n) in active {
        line(&mut text, "active_users", &[("environment", &env)], n);
    }
    Ok((
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        text,
    )
        .into_response())
}
