mod metrics;
mod record;
use crate::{access::View, AppState, Identity, Result};
use axum::{
    extract::{OriginalUri, Path, Query, State},
    http::header,
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
pub use metrics::metrics;
use serde::Deserialize;
use serde_json::{json, Value};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/events", post(record::record))
        .route("/stats/packages/{ns}/{packageId}", get(stats))
        .route("/admin/summary", get(summary))
        .route("/admin/telemetry", get(metrics::telemetry))
        .route("/admin/audit", get(audit))
        .route("/admin/audit/csv", get(audit))
        .route("/admin/packages/{ns}/{packageId}/installs", get(installs))
        .route(
            "/admin/packages/{ns}/{packageId}/installs/csv",
            get(installs),
        )
}

async fn stats(
    State(s): State<AppState>,
    Extension(u): Extension<Identity>,
    Path((ns, id)): Path<(String, String)>,
) -> Result<Json<Value>> {
    View::load(&s, &u).await?.detail(&ns, &id).await?;
    let target = format!("{ns}/{id}");
    let (installs, active) = crate::access::counts(&s.db)
        .await?
        .get(&target)
        .copied()
        .unwrap_or_default();
    let days:Vec<Value>=sqlx::query_scalar(r#"SELECT jsonb_build_object('day',("OccurredAt" AT TIME ZONE 'UTC')::date,'count',count(distinct "UserId"))
        FROM "Events" WHERE "Kind"='install' AND "PackageId"=$1 AND "OccurredAt">=now()-interval '90 days' GROUP BY ("OccurredAt" AT TIME ZONE 'UTC')::date ORDER BY ("OccurredAt" AT TIME ZONE 'UTC')::date"#).bind(&target).fetch_all(&s.db).await?;
    let mix:Value=sqlx::query_scalar(r#"SELECT coalesce(jsonb_object_agg(agent,n),'{}') FROM (
        SELECT agent,count(*) n FROM "Events",unnest("Agents") agent WHERE "Kind"='install' AND "PackageId"=$1 AND "OccurredAt">=now()-interval '90 days' GROUP BY agent) a"#).bind(&target).fetch_one(&s.db).await?;
    Ok(Json(
        json!({"id":target,"installs":installs,"activeUsers":active,"installsByDay":days,"agentMix":mix}),
    ))
}
async fn summary(State(s): State<AppState>) -> Result<Json<Value>> {
    let summary = sqlx::query_scalar(include_str!("summary.sql"))
        .fetch_one(&s.db)
        .await?;
    Ok(Json(summary))
}

#[derive(Deserialize)]
struct Output {
    before: Option<i64>,
    limit: Option<i64>,
    format: Option<String>,
}
impl Output {
    fn csv(&self, uri: &OriginalUri) -> bool {
        self.format.as_deref() == Some("csv") || uri.path().ends_with("/csv")
    }
}
async fn audit(
    State(s): State<AppState>,
    uri: OriginalUri,
    Query(q): Query<Output>,
) -> Result<Response> {
    let rows:Vec<Value>=sqlx::query_scalar(r#"SELECT jsonb_build_object('id',"Id",'at',"At",'actor',"Actor",'action',"Action",'target',"Target",'detail',"Detail")
        FROM "AuditEvents" WHERE $1::bigint IS NULL OR "Id"<$1 ORDER BY "Id" DESC LIMIT $2"#)
        .bind(q.before).bind(q.limit.unwrap_or(100).clamp(1,1000)).fetch_all(&s.db).await?;
    if q.csv(&uri) {
        return Ok(csv(
            "audit.csv",
            &["id", "at", "actor", "action", "target", "detail"],
            rows,
        ));
    }
    Ok(Json(rows).into_response())
}
async fn installs(
    State(s): State<AppState>,
    uri: OriginalUri,
    Path((ns, id)): Path<(String, String)>,
    Query(q): Query<Output>,
) -> Result<Response> {
    let rows:Vec<Value>=sqlx::query_scalar(r#"SELECT jsonb_build_object('account',u."Account",'device',h."Device",'version',h."InstalledVersionsJson"->>$1::text,
        'clientVersion',h."ClientVersion",'environment',h."Environment",'lastSeenAt',h."OccurredAt")
        FROM "Heartbeats" h JOIN "Users" u ON u."Id"=h."UserId" JOIN "Packages" p ON p."Namespace"=$2 AND p."PackageId"=$3
        WHERE $1=ANY(h."Installed") AND h."ReceivedAt">=p."CreatedAt" ORDER BY h."OccurredAt" DESC"#)
        .bind(format!("{ns}/{id}")).bind(&ns).bind(&id).fetch_all(&s.db).await?;
    if q.csv(&uri) {
        return Ok(csv(
            &format!("{ns}-{id}-installs.csv"),
            &[
                "account",
                "device",
                "version",
                "clientVersion",
                "environment",
                "lastSeenAt",
            ],
            rows,
        ));
    }
    Ok(Json(rows).into_response())
}

fn csv(filename: &str, keys: &[&str], rows: Vec<Value>) -> Response {
    let mut data = keys.join(",") + "\r\n";
    for row in rows {
        for (index, key) in keys.iter().enumerate() {
            if index != 0 {
                data.push(',')
            }
            let value = &row[key];
            if value.is_null() {
                continue;
            }
            let mut cell = value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string());
            if cell.starts_with(['=', '+', '-', '@', '\t', '\r']) {
                cell.insert(0, '\'');
            }
            if cell.contains([',', '"', '\n', '\r']) {
                data.push('"');
                data.push_str(&cell.replace('"', "\"\""));
                data.push('"')
            } else {
                data.push_str(&cell)
            }
        }
        data.push_str("\r\n");
    }
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\""),
            ),
        ],
        data,
    )
        .into_response()
}
