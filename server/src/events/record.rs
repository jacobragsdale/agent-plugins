use crate::{access::View, AppState, Error, Identity, Result};
use axum::{extract::State, http::StatusCode, Extension, Json};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgConnection;
use std::collections::HashSet;

#[derive(Deserialize)]
pub(super) struct Batch {
    events: Option<Vec<Option<Event>>>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Event {
    kind: Option<String>,
    occurred_at: Option<DateTime<Utc>>,
    client_version: Option<String>,
    os_build: Option<String>,
    agents: Option<Vec<String>>,
    installed: Option<Vec<String>>,
    setup: Value,
    checks: Value,
    installed_versions: Value,
    device: Option<String>,
    environment: Option<String>,
    package_id: Option<String>,
    version: Option<String>,
    to_version: Option<String>,
    from_version: Option<String>,
    server: Option<String>,
    tool: Option<String>,
    app: Option<String>,
    calls: Option<i32>,
    errors: Value,
    p50_ms: Option<i32>,
    p95_ms: Option<i32>,
    day: Option<NaiveDate>,
}
fn normalize_device(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if trimmed.len() > 12
        && trimmed
            .get(trimmed.len() - 12..)
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(":windows-vdi"))
    {
        format!("{}:windows", &trimmed[..trimmed.len() - 12])
    } else {
        trimmed.to_owned()
    };
    Some(normalized.chars().take(120).collect())
}

fn clean(values: Option<Vec<String>>, count: usize, len: usize) -> Vec<String> {
    let mut seen = HashSet::new();
    values
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty() && s.chars().count() <= len && seen.insert(s.clone()))
        .take(count)
        .collect()
}
fn filtered(value: &Value, limit: usize, keep: impl Fn(&str, &Value) -> bool) -> Value {
    Value::Object(
        value
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, v)| keep(k, v))
            .take(limit)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}

impl Event {
    fn environment(&self) -> Option<String> {
        self.environment
            .as_deref()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| {
                matches!(
                    s.as_str(),
                    "windows-vdi" | "wsl" | "linux-container" | "linux" | "windows"
                )
            })
    }
    async fn usage(&self, db: &mut PgConnection, u: &Identity, today: NaiveDate) -> Result<bool> {
        let day = self
            .day
            .or_else(|| self.occurred_at.map(|d| d.date_naive()));
        let (Some(day), Some(server), Some(tool), Some(app), Some(calls)) =
            (day, &self.server, &self.tool, &self.app, self.calls)
        else {
            return Ok(false);
        };
        if !(today - Duration::days(30)..=today + Duration::days(1)).contains(&day)
            || !server.contains('/')
            || !(3..=81).contains(&server.len())
            || !(1..=128).contains(&tool.len())
            || !(1..=64).contains(&app.len())
            || calls < 0
        {
            return Ok(false);
        }
        let errors = filtered(&self.errors, 32, |k, v| {
            (1..=32).contains(&k.len())
                && k.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
                && v.as_i64().is_some_and(|n| n > 0 && n <= i32::MAX.into())
        });
        sqlx::query(r#"INSERT INTO "McpUsage" ("Day","Server","Tool","App","Environment","Subject","Calls","ErrorsJson","P50Ms","P95Ms","ReceivedAt")
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,now())
            ON CONFLICT ("Day","Server","Tool","App","Environment","Subject") DO UPDATE SET
            "Calls"=$7,"ErrorsJson"=$8,"P50Ms"=$9,"P95Ms"=$10,"ReceivedAt"=now()"#)
            .bind(day).bind(server).bind(tool).bind(app).bind(self.environment().as_deref().unwrap_or("unknown"))
            .bind(u.subject()).bind(calls).bind(errors).bind(self.p50_ms.filter(|n|*n>=0)).bind(self.p95_ms.filter(|n|*n>=0))
            .execute(db).await?;
        Ok(true)
    }
    async fn heartbeat(self, db: &mut PgConnection, id: i32) -> Result<bool> {
        let env = self.environment();
        let device = normalize_device(self.device.as_deref()).unwrap_or_default();
        let installed = clean(self.installed, 2000, 81);
        let apps = |v: &Value| clean(serde_json::from_value(v.clone()).ok(), 16, 32);
        let setup = self.setup.as_object().map(|_| {
            let mut packages = serde_json::Map::new();
            for id in &installed {
                let info = &self.setup["packages"][id];
                if info.is_object() {
                    packages.insert(id.clone(),json!({"apps":apps(&info["apps"]), "connectors":apps(&info["connectors"])}));
                }
            }
            json!({"detected":apps(&self.setup["detected"]), "repair":apps(&self.setup["repair"]), "packages":packages})
        });
        let checks = filtered(&self.checks, 200, |k, v| {
            (1..=64).contains(&k.len())
                && matches!(v.as_str(), Some("ok" | "warn" | "fail" | "skipped"))
        });
        let versions = filtered(&self.installed_versions, 2000, |k, v| {
            v.as_str().is_some_and(|s| (1..=64).contains(&s.len()))
                && installed.iter().any(|p| p == k)
        });
        sqlx::query(r#"INSERT INTO "Heartbeats" ("UserId","Device","OccurredAt","ClientVersion","OsBuild","Environment","Agents","Installed","ChecksJson","InstalledVersionsJson","SetupJson","ReceivedAt")
            VALUES ($1,$2,$3,$4,left($5,120),$6,$7,$8,$9,$10,$11,now())
            ON CONFLICT ("UserId","Device") DO UPDATE SET "OccurredAt"=$3,"ClientVersion"=$4,"OsBuild"=excluded."OsBuild",
            "Environment"=coalesce($6,"Heartbeats"."Environment"),"Agents"=$7,"Installed"=$8,"ChecksJson"=$9,"InstalledVersionsJson"=$10,"SetupJson"=$11,"ReceivedAt"=now()
            WHERE "Heartbeats"."OccurredAt"<=$3"#)
            .bind(id).bind(&device).bind(self.occurred_at).bind(self.client_version).bind(self.os_build.unwrap_or_default())
            .bind(env).bind(clean(self.agents,16,32)).bind(installed).bind(checks).bind(versions).bind(setup).execute(db).await?;
        Ok(!device.is_empty())
    }
}

pub(super) async fn record(
    State(s): State<AppState>,
    Extension(user): Extension<Identity>,
    Json(batch): Json<Batch>,
) -> Result<(StatusCode, Json<Value>)> {
    let events = batch
        .events
        .ok_or_else(|| Error::invalid("The body has no events array."))?;
    if events.len() > 500 {
        return Err(Error::invalid("A batch holds at most 500 events."));
    }
    let now = Utc::now();
    let mut problems = vec![];
    let mut duplicates = 0;
    let total = events.len();
    let mut has_device = false;
    let visible = if events
        .iter()
        .flatten()
        .any(|e| matches!(e.kind.as_deref(), Some("install" | "update")))
    {
        View::load(&s, &user)
            .await?
            .catalog()
            .await?
            .packages
            .into_iter()
            .map(|p| p.id)
            .collect::<HashSet<_>>()
    } else {
        HashSet::new()
    };
    let mut tx = s.db.begin().await?;
    crate::db::lock(&mut tx, &format!("events:{}", user.subject())).await?;
    for item in events {
        let Some(mut event) = item else {
            problems.push("An event is null.".to_string());
            continue;
        };
        let kind = event.kind.take().unwrap_or_default();
        match kind.as_str() {
            "mcp_usage" => {
                if !event.usage(&mut tx, &user, now.date_naive()).await? {
                    problems.push("mcp_usage needs server (ns/pkg), tool, app, calls, and a day in the last 30.".into());
                }
                continue;
            }
            "disconnect" | "heartbeat" | "install" | "update" | "uninstall" => {}
            _ => {
                problems.push(format!("Unknown event kind {kind}."));
                continue;
            }
        }
        let Some(id) = user.user_id else {
            problems.push(format!(
                "{kind} comes from a person's app. A pipeline or token reports mcp_usage only."
            ));
            continue;
        };
        if !event
            .occurred_at
            .is_some_and(|d| d <= now + Duration::minutes(10) && d >= now - Duration::days(30))
        {
            problems.push(format!("{kind} is outside the accepted window."));
            continue;
        }
        if !event
            .client_version
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty() && v.len() <= 64)
        {
            problems.push(format!("{kind} has no client version."));
            continue;
        }
        if kind == "disconnect" {
            if let Some(device) = normalize_device(event.device.as_deref()) {
                sqlx::query(r#"DELETE FROM "Heartbeats" WHERE "UserId"=$1 AND "Device"=$2 AND "OccurredAt" <= $3"#)
                    .bind(id).bind(device).bind(event.occurred_at).execute(&mut *tx).await?;
            } else {
                problems.push("Disconnect needs a device.".into());
            }
            continue;
        }
        if kind == "heartbeat" {
            has_device |= event.heartbeat(&mut tx, id).await?;
            continue;
        }
        let package = event.package_id.unwrap_or_default();
        if package.len() > 81 || !package.contains('/') {
            problems.push(format!("{kind} has no canonical package id."));
            continue;
        }
        if !visible.contains(&package) && (kind!="uninstall" || !sqlx::query_scalar::<_,bool>(r#"SELECT EXISTS(SELECT FROM "Packages" WHERE "Namespace"||'/'||"PackageId"=$1)"#).bind(&package).fetch_one(&mut *tx).await?){
            problems.push(format!("{kind} names {package}, which the marketplace has never had."));continue
        }
        let version = if kind == "update" {
            event.to_version.or(event.version)
        } else {
            event.version
        };
        let device = normalize_device(event.device.as_deref());
        if sqlx::query(r#"INSERT INTO "Events" ("UserId","Kind","OccurredAt","ClientVersion","PackageId","Version","FromVersion","Agents","Device","ReceivedAt")
            VALUES($1,$2,$3,$4,$5,left($6,64),left($7,64),$8,$9,now()) ON CONFLICT DO NOTHING"#)
            .bind(id)
            .bind(kind)
            .bind(event.occurred_at)
            .bind(event.client_version)
            .bind(package)
            .bind(version)
            .bind(event.from_version)
            .bind(clean(event.agents, 16, 32))
            .bind(device)
            .execute(&mut *tx)
            .await?
            .rows_affected()
            == 0
        {
            duplicates += 1;
        }
    }
    if has_device {
        sqlx::query(r#"DELETE FROM "Heartbeats" WHERE "UserId"=$1 AND "Device"=''"#)
            .bind(user.user_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(
            json!({"accepted":total-problems.len()-duplicates,"duplicates":duplicates,"rejected":problems.len(),"problems":problems}),
        ),
    ))
}
