mod record;
use crate::{access::View, AppState, Identity, Result};
use axum::{
    extract::{Path, State},
    routing::{get, post},
    Extension, Json, Router,
};
use serde_json::{json, Value};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/events", post(record::record))
        .route("/stats/packages/{ns}/{packageId}", get(stats))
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
    let days: Vec<Value> = sqlx::query_scalar(
        r#"SELECT jsonb_build_object('day',("OccurredAt" AT TIME ZONE 'UTC')::date,'count',count(distinct "UserId"))
        FROM "Events" WHERE "Kind"='install' AND "PackageId"=$1 AND "OccurredAt">=now()-interval '90 days' GROUP BY ("OccurredAt" AT TIME ZONE 'UTC')::date ORDER BY ("OccurredAt" AT TIME ZONE 'UTC')::date"#,
    )
    .bind(&target)
    .fetch_all(&s.db)
    .await?;
    let mix: Value = sqlx::query_scalar(
        r#"SELECT coalesce(jsonb_object_agg(agent,n),'{}') FROM (
        SELECT agent,count(*) n FROM "Events",unnest("Agents") agent WHERE "Kind"='install' AND "PackageId"=$1 AND "OccurredAt">=now()-interval '90 days' GROUP BY agent) a"#,
    )
    .bind(&target)
    .fetch_one(&s.db)
    .await?;
    Ok(Json(json!({
        "id": target,
        "installs": installs,
        "activeUsers": active,
        "installsByDay": days,
        "agentMix": mix,
    })))
}
