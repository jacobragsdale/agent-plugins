//! Server-issued publish plans (`planId`) binding previews to exact actor,
//! destination, access, source, input digests, live revisions, removal lists,
//! and policy so `--if-plan` can enforce approval integrity and idempotent replay.

use crate::{AppState, Error, Identity, Result};
use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Extension, Json, Router};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

pub const PLAN_TTL_MINUTES: i64 = 30;
pub const KIND_PACKAGE: &str = "package";
pub const KIND_REPO: &str = "repo";

pub fn routes() -> Router<AppState> {
    Router::new().route("/publish-plans/{planId}", get(get_plan))
}

#[derive(Clone, Debug, sqlx::FromRow)]
pub struct PlanRecord {
    pub plan_id: Uuid,
    pub kind: String,
    pub actor: String,
    pub namespace: String,
    pub package_id: Option<String>,
    pub binding_id: Option<i32>,
    pub target_visibility: Option<String>,
    pub archive_digest: String,
    pub content_digest: Option<String>,
    pub listing_digest: Option<String>,
    pub live_revisions_json: sqlx::types::Json<Value>,
    pub policy_digest: String,
    pub removal_list: Vec<String>,
    pub source_repo_url: Option<String>,
    pub source_branch: Option<String>,
    pub source_commit: Option<String>,
    pub source_root: Option<String>,
    pub preview_json: sqlx::types::Json<Value>,
    pub result_json: Option<sqlx::types::Json<Value>>,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub applied_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug)]
pub struct NewPlan {
    pub kind: &'static str,
    pub actor: String,
    pub namespace: String,
    pub package_id: Option<String>,
    pub binding_id: Option<i32>,
    pub target_visibility: Option<String>,
    pub archive_digest: String,
    pub content_digest: Option<String>,
    pub listing_digest: Option<String>,
    pub live_revisions: Value,
    pub policy_digest: String,
    pub removal_list: Vec<String>,
    pub source_repo_url: Option<String>,
    pub source_branch: Option<String>,
    pub source_commit: Option<String>,
    pub source_root: Option<String>,
    pub preview: Value,
}

pub async fn create_plan(db: &PgPool, new_plan: NewPlan) -> Result<(Uuid, DateTime<Utc>)> {
    let plan_id = Uuid::new_v4();
    let expires_at = Utc::now() + Duration::minutes(PLAN_TTL_MINUTES);
    sqlx::query(
        r#"INSERT INTO "PublishPlans" (
               "PlanId", "Kind", "Actor", "Namespace", "PackageId", "BindingId",
               "TargetVisibility", "ArchiveDigest", "ContentDigest", "ListingDigest",
               "LiveRevisionsJson", "PolicyDigest", "RemovalList",
               "SourceRepoUrl", "SourceBranch", "SourceCommit", "SourceRoot",
               "PreviewJson", "Status", "CreatedAt", "ExpiresAt"
           ) VALUES (
               $1, $2, $3, $4, $5, $6,
               $7, $8, $9, $10,
               $11, $12, $13,
               $14, $15, $16, $17,
               $18, 'pending', now(), $19
           )"#,
    )
    .bind(plan_id)
    .bind(new_plan.kind)
    .bind(&new_plan.actor)
    .bind(&new_plan.namespace)
    .bind(&new_plan.package_id)
    .bind(new_plan.binding_id)
    .bind(&new_plan.target_visibility)
    .bind(&new_plan.archive_digest)
    .bind(&new_plan.content_digest)
    .bind(&new_plan.listing_digest)
    .bind(sqlx::types::Json(&new_plan.live_revisions))
    .bind(&new_plan.policy_digest)
    .bind(&new_plan.removal_list)
    .bind(&new_plan.source_repo_url)
    .bind(&new_plan.source_branch)
    .bind(&new_plan.source_commit)
    .bind(&new_plan.source_root)
    .bind(sqlx::types::Json(&new_plan.preview))
    .bind(expires_at)
    .execute(db)
    .await?;
    Ok((plan_id, expires_at))
}

pub async fn load_plan(conn: &mut PgConnection, plan_id: Uuid) -> Result<Option<PlanRecord>> {
    Ok(sqlx::query_as(
        r#"SELECT "PlanId" AS plan_id, "Kind" AS kind, "Actor" AS actor,
                  "Namespace" AS namespace, "PackageId" AS package_id, "BindingId" AS binding_id,
                  "TargetVisibility" AS target_visibility, "ArchiveDigest" AS archive_digest,
                  "ContentDigest" AS content_digest, "ListingDigest" AS listing_digest,
                  "LiveRevisionsJson" AS live_revisions_json, "PolicyDigest" AS policy_digest,
                  "RemovalList" AS removal_list, "SourceRepoUrl" AS source_repo_url,
                  "SourceBranch" AS source_branch, "SourceCommit" AS source_commit,
                  "SourceRoot" AS source_root, "PreviewJson" AS preview_json,
                  "ResultJson" AS result_json, "Status" AS status,
                  "CreatedAt" AS created_at, "ExpiresAt" AS expires_at, "AppliedAt" AS applied_at
           FROM "PublishPlans"
           WHERE "PlanId" = $1"#,
    )
    .bind(plan_id)
    .fetch_optional(conn)
    .await?)
}

pub async fn mark_applied(
    conn: &mut PgConnection,
    plan_id: Uuid,
    status: &str,
    result: &Value,
) -> Result<()> {
    sqlx::query(
        r#"UPDATE "PublishPlans"
           SET "Status" = $2, "ResultJson" = $3, "AppliedAt" = now()
           WHERE "PlanId" = $1"#,
    )
    .bind(plan_id)
    .bind(status)
    .bind(sqlx::types::Json(result))
    .execute(conn)
    .await?;
    Ok(())
}

/// Invalidates all outstanding pending plans for a package (and any repo plans in its namespace).
pub async fn invalidate_for_package(
    conn: &mut PgConnection,
    ns: &str,
    package_id: &str,
) -> Result<()> {
    sqlx::query(
        r#"UPDATE "PublishPlans"
           SET "Status" = 'invalidated'
           WHERE "Namespace" = $1
             AND "Status" = 'pending'
             AND ("PackageId" = $2 OR "Kind" = 'repo')"#,
    )
    .bind(ns)
    .bind(package_id)
    .execute(conn)
    .await?;
    Ok(())
}

/// Invalidates all other pending repo plans for a namespace/binding when a newer release commits.
pub async fn supersede_older_repo_plans(
    conn: &mut PgConnection,
    ns: &str,
    binding_id: Option<i32>,
    source_repo_url: Option<&str>,
    source_root: Option<&str>,
    except_plan: Option<Uuid>,
) -> Result<()> {
    sqlx::query(
        r#"UPDATE "PublishPlans"
           SET "Status" = 'invalidated'
           WHERE "Namespace" = $1
             AND "Kind" = 'repo'
             AND "Status" = 'pending'
             AND ($2::uuid IS NULL OR "PlanId" <> $2)
             AND (
                 ($3::int IS NOT NULL AND "BindingId" = $3)
                 OR ($4::text IS NOT NULL AND lower(coalesce("SourceRepoUrl", '')) = lower($4)
                     AND lower(coalesce("SourceRoot", '.')) = lower(coalesce($5, '.')))
             )"#,
    )
    .bind(ns)
    .bind(except_plan)
    .bind(binding_id)
    .bind(source_repo_url)
    .bind(source_root)
    .execute(conn)
    .await?;
    Ok(())
}

pub fn parse_plan_id(raw: &str) -> Result<Uuid> {
    Uuid::parse_str(raw.trim()).map_err(|_| {
        Error::invalid(format!(
            "{raw:?} is not a valid plan ID. Pass the planId returned by --dry-run."
        ))
    })
}

pub fn plan_drift(reason: impl Into<String>) -> Error {
    Error::conflict(reason.into()).with("planInvalidated", true)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PlanStatusView {
    plan_id: String,
    kind: String,
    status: String,
    actor: String,
    namespace: String,
    package_id: Option<String>,
    binding_id: Option<i32>,
    target_visibility: Option<String>,
    archive_digest: String,
    content_digest: Option<String>,
    listing_digest: Option<String>,
    source_repo_url: Option<String>,
    source_branch: Option<String>,
    source_commit: Option<String>,
    source_root: Option<String>,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    applied_at: Option<DateTime<Utc>>,
    expired: bool,
    preview: Value,
    result: Option<Value>,
}

/// `GET /api/v2/publish-plans/{planId}` — read-only plan status & replay inspection.
async fn get_plan(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(plan_id_raw): Path<String>,
) -> Result<Json<PlanStatusView>> {
    let plan_id = parse_plan_id(&plan_id_raw)?;
    let mut conn = state.db.acquire().await?;
    let Some(plan) = load_plan(&mut conn, plan_id).await? else {
        return Err(Error::not_found(&format!("Publish plan {plan_id}")));
    };
    let allowed = user.is_admin
        || plan.actor.eq_ignore_ascii_case(&user.account)
        || user.owns(&plan.namespace);
    if !allowed {
        return Err(Error::not_found(&format!("Publish plan {plan_id}")));
    }
    let expired = plan.status == "pending" && plan.expires_at <= Utc::now();
    let effective_status = if expired {
        "expired".to_string()
    } else {
        plan.status
    };
    Ok(Json(PlanStatusView {
        plan_id: plan.plan_id.to_string(),
        kind: plan.kind,
        status: effective_status,
        actor: plan.actor,
        namespace: plan.namespace,
        package_id: plan.package_id,
        binding_id: plan.binding_id,
        target_visibility: plan.target_visibility,
        archive_digest: plan.archive_digest,
        content_digest: plan.content_digest,
        listing_digest: plan.listing_digest,
        source_repo_url: plan.source_repo_url,
        source_branch: plan.source_branch,
        source_commit: plan.source_commit,
        source_root: plan.source_root,
        created_at: plan.created_at,
        expires_at: plan.expires_at,
        applied_at: plan.applied_at,
        expired,
        preview: plan.preview_json.0,
        result: plan.result_json.map(|j| j.0),
    }))
}
