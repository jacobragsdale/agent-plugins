//! Lean admin dashboard API: adoption overview, catalog governance, official promotion, and audit log.

use agent_plugins_package::search::PEER_PRIVACY_FLOOR;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::access::{
    self, effective, is_team_verified, lane, latest_version, load_catalog_packages,
    load_publishers, load_rules, load_verified_teams, parse_mcp_servers, parse_semver,
    parse_skills, quality_tier, rule_needs_review, PackageRow, Visibility,
};
use crate::{db, AppState, Error, Identity, Result};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/overview", get(overview))
        .route("/admin/packages", get(list_packages))
        .route(
            "/admin/packages/{ns}/{packageId}/official",
            put(promote_official).delete(demote_official),
        )
        .route("/admin/audit", get(list_audit))
}

fn require_admin(user: &Identity) -> Result<()> {
    if !user.is_admin {
        return Err(Error::forbidden("Administrator access required."));
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct AgentMixItem {
    agent: String,
    users: i64,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct DepartmentStat {
    department: String,
    users: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TopPackageStat {
    id: String,
    namespace: String,
    package_id: String,
    name: String,
    quality_tier: &'static str,
    active_users: u64,
    installs: u64,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct TopMcpServerStat {
    server: String,
    #[serde(rename = "calls30d")]
    calls_30d: i64,
    #[serde(rename = "errors30d")]
    errors_30d: i64,
    #[serde(rename = "p95Ms")]
    p95_ms: Option<i32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Overview {
    #[serde(rename = "activeUsers7d")]
    active_users_7d: i64,
    #[serde(rename = "activeUsers30d")]
    active_users_30d: i64,
    total_packages: i64,
    official_packages: i64,
    revoked_packages: i64,
    total_teams: i64,
    pending_reviews: i64,
    agent_mix: BTreeMap<String, i64>,
    departments: Vec<DepartmentStat>,
    top_packages: Vec<TopPackageStat>,
    top_mcp_servers: Vec<TopMcpServerStat>,
}

/// `GET /api/v2/admin/overview`
async fn overview(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
) -> Result<Json<Overview>> {
    require_admin(&user)?;

    let (active_users_7d, active_users_30d): (i64, i64) = sqlx::query_as(
        r#"SELECT
               COUNT(DISTINCT "UserId") FILTER (WHERE "OccurredAt" >= now() - interval '7 days')::bigint,
               COUNT(DISTINCT "UserId")::bigint
           FROM "Heartbeats"
           WHERE "OccurredAt" >= now() - interval '30 days'"#,
    )
    .fetch_one(&state.db)
    .await?;

    let (total_packages, official_packages, revoked_packages): (i64, i64, i64) = sqlx::query_as(
        r#"SELECT
               COUNT(*)::bigint,
               COUNT(*) FILTER (WHERE "RevokedAt" IS NULL AND ("Namespace" = 'official' OR "OfficialOverride"))::bigint,
               COUNT(*) FILTER (WHERE "RevokedAt" IS NOT NULL)::bigint
           FROM "Packages""#,
    )
    .fetch_one(&state.db)
    .await?;

    let total_teams: i64 =
        sqlx::query_scalar(r#"SELECT COUNT(*)::bigint FROM "Publishers" WHERE "Kind" = 'Team'"#)
            .fetch_one(&state.db)
            .await?;

    let rules = load_rules(&state.db).await?;
    let pending_rows: Vec<(String, String)> = sqlx::query_as(
        r#"SELECT p."Namespace", p."PackageId"
           FROM "Packages" p
           JOIN "PackageVersions" v ON v."PackageId" = p."Id"
           WHERE p."RevokedAt" IS NULL
             AND NOT v."Yanked"
             AND v."McpApproval" = 'Pending'"#,
    )
    .fetch_all(&state.db)
    .await?;
    let pending_reviews = pending_rows
        .iter()
        .filter(|(ns, pkg_id)| rule_needs_review(&rules, ns, Some(pkg_id)))
        .count() as i64;

    let agent_mix_rows: Vec<AgentMixItem> = sqlx::query_as(
        r#"SELECT agent, COUNT(DISTINCT "UserId")::bigint AS users
           FROM "Heartbeats" CROSS JOIN LATERAL unnest("Agents") AS agent
           WHERE "OccurredAt" >= now() - interval '30 days'
           GROUP BY agent
           ORDER BY users DESC, agent ASC"#,
    )
    .fetch_all(&state.db)
    .await?;
    let agent_mix: BTreeMap<String, i64> = agent_mix_rows
        .into_iter()
        .map(|row| (row.agent, row.users))
        .collect();

    let departments: Vec<DepartmentStat> = sqlx::query_as(
        r#"SELECT min(btrim(u."Department")) AS department, COUNT(DISTINCT h."UserId")::bigint AS users
           FROM "Heartbeats" h
           JOIN "Users" u ON u."Id" = h."UserId"
           WHERE h."OccurredAt" >= now() - interval '30 days'
             AND u."Department" IS NOT NULL
             AND btrim(u."Department") <> ''
           GROUP BY lower(btrim(u."Department"))
           HAVING COUNT(DISTINCT h."UserId") >= $1
           ORDER BY users DESC, department ASC"#,
    )
    .bind(PEER_PRIVACY_FLOOR as i64)
    .fetch_all(&state.db)
    .await?;

    let packages = load_catalog_packages(&state.db).await?;
    let publishers = load_publishers(&state.db, None).await?;
    let counts = access::counts(&state.db).await?;

    let mut top_packages: Vec<TopPackageStat> = packages
        .iter()
        .filter(|p| p.revoked_at.is_none())
        .map(|p| {
            let id = p.canonical_id();
            let (installs, active_users) = counts.get(&id).copied().unwrap_or((0, 0));
            let tier = quality_tier(
                &p.namespace,
                p.official_override,
                publishers.get(&p.namespace),
            );
            TopPackageStat {
                id,
                namespace: p.namespace.clone(),
                package_id: p.package_id.clone(),
                name: p.name.clone(),
                quality_tier: tier,
                active_users,
                installs,
            }
        })
        .collect();
    top_packages.sort_by(|a, b| {
        b.active_users
            .cmp(&a.active_users)
            .then_with(|| b.installs.cmp(&a.installs))
            .then_with(|| a.name.cmp(&b.name))
    });
    top_packages.truncate(20);

    let top_mcp_servers: Vec<TopMcpServerStat> = sqlx::query_as(
        r#"SELECT m."Server" AS server,
                  COALESCE(SUM(m."Calls"), 0)::bigint AS calls_30d,
                  COALESCE(SUM((
                      SELECT COALESCE(SUM(v::bigint), 0)
                      FROM jsonb_each_text(m."ErrorsJson") AS e(k, v)
                      WHERE v ~ '^[0-9]+$'
                  )), 0)::bigint AS errors_30d,
                  MAX(m."P95Ms") AS p95_ms
           FROM "McpUsage" m
           WHERE m."Day" >= CURRENT_DATE - interval '30 days'
           GROUP BY m."Server"
           ORDER BY calls_30d DESC, m."Server" ASC
           LIMIT 20"#,
    )
    .fetch_all(&state.db)
    .await?;

    Ok(Json(Overview {
        active_users_7d,
        active_users_30d,
        total_packages,
        official_packages,
        revoked_packages,
        total_teams,
        pending_reviews,
        agent_mix,
        departments,
        top_packages,
        top_mcp_servers,
    }))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PackageQuery {
    q: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AdminPackageView {
    id: String,
    namespace: String,
    package_id: String,
    name: String,
    description: String,
    kind: &'static str,
    lane: &'static str,
    quality_tier: &'static str,
    official_override: bool,
    team_verified: bool,
    effective_visibility: Visibility,
    live_version: Option<String>,
    active_users: u64,
    installs: u64,
    revoked: bool,
    updated_at: DateTime<Utc>,
}

fn package_kind(package: &PackageRow) -> &'static str {
    let ver = latest_version(package).or_else(|| {
        package
            .versions
            .iter()
            .max_by_key(|v| parse_semver(&v.version))
    });
    let Some(ver) = ver else {
        return "skill";
    };
    let skills = parse_skills(ver.skills_json.as_ref());
    let servers = parse_mcp_servers(ver.mcp_servers_json.as_ref());
    let has_skills = !skills.is_empty()
        || (servers.is_empty() && ver.component_kinds.iter().any(|k| k == "skill"));
    let has_servers = !servers.is_empty();
    match (has_skills, has_servers) {
        (true, true) => "mixed",
        (false, true) => "mcp",
        _ => "skill",
    }
}

/// `GET /api/v2/admin/packages?q=...`
async fn list_packages(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Query(query): Query<PackageQuery>,
) -> Result<Json<Vec<AdminPackageView>>> {
    require_admin(&user)?;

    let packages = load_catalog_packages(&state.db).await?;
    let publishers = load_publishers(&state.db, None).await?;
    let rules = load_rules(&state.db).await?;
    let counts = access::counts(&state.db).await?;
    let verified_teams = load_verified_teams(&state.db).await?;

    let needle = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let items: Vec<AdminPackageView> = packages
        .into_iter()
        .filter(|p| {
            let Some(q) = &needle else {
                return true;
            };
            let id = p.canonical_id().to_ascii_lowercase();
            id.contains(q)
                || p.namespace.to_ascii_lowercase().contains(q)
                || p.name.to_ascii_lowercase().contains(q)
                || p.description.to_ascii_lowercase().contains(q)
        })
        .map(|p| {
            let id = p.canonical_id();
            let pub_info = publishers.get(&p.namespace);
            let pkg_lane = lane(&p.namespace, pub_info);
            let q_tier = quality_tier(&p.namespace, p.official_override, pub_info);
            let verified = is_team_verified(q_tier, &p.namespace, &verified_teams);
            let is_private = effective(&rules, &p.namespace, Some(&p.package_id)).0;
            let live_version = latest_version(&p).map(|v| v.version.clone());
            let (installs, active_users) = counts.get(&id).copied().unwrap_or((0, 0));
            let kind = package_kind(&p);
            AdminPackageView {
                id,
                namespace: p.namespace,
                package_id: p.package_id,
                name: p.name,
                description: p.description,
                kind,
                lane: pkg_lane,
                quality_tier: q_tier,
                official_override: p.official_override,
                team_verified: verified,
                effective_visibility: if is_private {
                    Visibility::Private
                } else {
                    Visibility::Public
                },
                live_version,
                active_users,
                installs,
                revoked: p.revoked_at.is_some(),
                updated_at: p.updated_at,
            }
        })
        .collect();

    Ok(Json(items))
}

/// `PUT /api/v2/admin/packages/{ns}/{packageId}/official`
async fn promote_official(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id)): Path<(String, String)>,
) -> Result<StatusCode> {
    set_official(&state, &user, &ns, &package_id, true).await
}

/// `DELETE /api/v2/admin/packages/{ns}/{packageId}/official`
async fn demote_official(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id)): Path<(String, String)>,
) -> Result<StatusCode> {
    set_official(&state, &user, &ns, &package_id, false).await
}

async fn set_official(
    state: &AppState,
    user: &Identity,
    ns: &str,
    package_id: &str,
    official: bool,
) -> Result<StatusCode> {
    require_admin(user)?;

    let mut tx = state.db.begin().await?;
    db::lock(&mut tx, ns).await?;
    let updated: Option<i32> = sqlx::query_scalar(
        r#"UPDATE "Packages"
           SET "OfficialOverride" = $1, "UpdatedAt" = now()
           WHERE "Namespace" = $2 AND "PackageId" = $3
           RETURNING "Id""#,
    )
    .bind(official)
    .bind(ns)
    .bind(package_id)
    .fetch_optional(&mut *tx)
    .await?;

    if updated.is_none() {
        return Err(Error::not_found(&format!("The package {ns}/{package_id}")));
    }

    let target = format!("{ns}/{package_id}");
    let action = if official {
        "promote-official"
    } else {
        "demote-official"
    };
    db::audit(&mut tx, &user.account, action, &target, None).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct AuditQuery {
    limit: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct AuditEventView {
    id: i64,
    at: DateTime<Utc>,
    actor: String,
    action: String,
    target: String,
    detail: Option<String>,
}

/// `GET /api/v2/admin/audit?limit=100`
async fn list_audit(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Query(query): Query<AuditQuery>,
) -> Result<Json<Vec<AuditEventView>>> {
    require_admin(&user)?;

    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let rows: Vec<AuditEventView> = sqlx::query_as(
        r#"SELECT "Id" AS id, "At" AS at, "Actor" AS actor, "Action" AS action,
                  "Target" AS target, "Detail" AS detail
           FROM "AuditEvents"
           ORDER BY "At" DESC, "Id" DESC
           LIMIT $1"#,
    )
    .bind(limit)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(rows))
}
