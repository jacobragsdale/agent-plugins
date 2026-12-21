//! Registered Git repository bindings for team CI/CD publishing.
//!
//! One namespace per binding; teams can share a repository by registering disjoint
//! source roots so a credential for one root can never publish or prune another.

use crate::publish::model::Visibility;
use crate::{db, AppState, Error, Identity, Result};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get};
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/teams/{ns}/bindings", get(list).post(create))
        .route("/teams/{ns}/bindings/{id}", delete(revoke))
}

#[derive(Clone, Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct RepoBinding {
    pub id: i32,
    pub namespace: String,
    pub repo_url: String,
    pub protected_ref: String,
    pub source_root: String,
    pub pipeline_subject: Option<String>,
    pub default_visibility: String,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CreateBindingRequest {
    repo_url: String,
    protected_ref: String,
    source_root: Option<String>,
    pipeline_subject: Option<String>,
    default_visibility: Option<String>,
}

/// Normalizes a repository URL for stable binding comparisons (drops credentials, trailing slash & `.git`).
pub fn normalize_repo_url(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_creds = match url::Url::parse(trimmed) {
        Ok(mut parsed) if !parsed.username().is_empty() || parsed.password().is_some() => {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.to_string()
        }
        _ => trimmed.to_string(),
    };
    let no_slash = without_creds.trim_end_matches('/');
    no_slash
        .strip_suffix(".git")
        .unwrap_or(no_slash)
        .to_ascii_lowercase()
}

/// Normalizes a source root inside a repository (`.` for root, or clean forward-slash relative path).
pub fn normalize_source_root(raw: Option<&str>) -> Result<String> {
    let trimmed = raw.unwrap_or(".").trim().replace('\\', "/");
    let stripped = trimmed.trim_start_matches("./").trim_matches('/');
    if stripped.is_empty() || stripped == "." {
        return Ok(".".to_string());
    }
    if stripped.starts_with('/')
        || stripped
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(Error::invalid(format!(
            "Invalid sourceRoot `{trimmed}`; use `.` or a relative folder like `plugins`."
        )));
    }
    Ok(stripped.to_string())
}

/// Normalizes a Git ref (`refs/heads/main` -> `main`).
pub fn normalize_ref(raw: &str) -> String {
    raw.trim()
        .trim_start_matches("refs/heads/")
        .trim_start_matches("origin/")
        .to_string()
}

/// Whether two source roots in the same repository overlap (`.` overlaps everything;
/// `plugins` overlaps `plugins/team-a`).
pub fn roots_overlap(a: &str, b: &str) -> bool {
    let a = a.to_ascii_lowercase();
    let b = b.to_ascii_lowercase();
    if a == "." || b == "." || a == b {
        return true;
    }
    a.starts_with(&format!("{b}/")) || b.starts_with(&format!("{a}/"))
}

pub async fn load_active_binding_by_id(db: &PgPool, id: i32) -> Result<Option<RepoBinding>> {
    Ok(sqlx::query_as(
        r#"SELECT "Id" AS id, "Namespace" AS namespace, "RepoUrl" AS repo_url,
                  "ProtectedRef" AS protected_ref, "SourceRoot" AS source_root,
                  "PipelineSubject" AS pipeline_subject, LOWER("DefaultVisibility") AS default_visibility,
                  "CreatedBy" AS created_by, "CreatedAt" AS created_at, "RevokedAt" AS revoked_at
           FROM "RepoBindings"
           WHERE "Id" = $1 AND "RevokedAt" IS NULL"#,
    )
    .bind(id)
    .fetch_optional(db)
    .await?)
}

pub async fn load_active_bindings(db: &PgPool, ns: &str) -> Result<Vec<RepoBinding>> {
    Ok(sqlx::query_as(
        r#"SELECT "Id" AS id, "Namespace" AS namespace, "RepoUrl" AS repo_url,
                  "ProtectedRef" AS protected_ref, "SourceRoot" AS source_root,
                  "PipelineSubject" AS pipeline_subject, LOWER("DefaultVisibility") AS default_visibility,
                  "CreatedBy" AS created_by, "CreatedAt" AS created_at, "RevokedAt" AS revoked_at
           FROM "RepoBindings"
           WHERE "Namespace" = $1 AND "RevokedAt" IS NULL
           ORDER BY "Id" ASC"#,
    )
    .bind(ns)
    .fetch_all(db)
    .await?)
}

/// Checks if a matching binding exists for `(ns, repo_url, branch, source_root)`.
/// Also verifies token-pinned binding restrictions and namespace binding rules when bindings exist.
pub async fn resolve_binding_for_repo(
    db: &PgPool,
    user: &Identity,
    ns: &str,
    repo_url: Option<&str>,
    branch: Option<&str>,
    source_root: &str,
) -> Result<Option<RepoBinding>> {
    // If the caller uses a token bound to a specific RepoBinding, enforce it strictly.
    if let Some(binding_id) = user.token.as_ref().and_then(|t| t.binding_id) {
        let binding = load_active_binding_by_id(db, binding_id)
            .await?
            .ok_or_else(|| {
                Error::forbidden(
                    "The repository binding attached to this publish token was revoked.",
                )
            })?;
        if binding.namespace != ns {
            return Err(Error::forbidden(format!(
                "This publish token is bound to namespace {}, not {ns}.",
                binding.namespace
            )));
        }
        verify_request_matches_binding(&binding, repo_url, branch, source_root)?;
        return Ok(Some(binding));
    }

    let bindings = load_active_bindings(db, ns).await?;
    if bindings.is_empty() {
        return Ok(None);
    }

    let req_url = repo_url.map(normalize_repo_url);
    let req_ref = branch.map(normalize_ref);
    let matched = bindings.into_iter().find(|b| {
        req_url
            .as_deref()
            .is_some_and(|u| normalize_repo_url(&b.repo_url) == u)
            && req_ref
                .as_deref()
                .is_some_and(|r| normalize_ref(&b.protected_ref) == r)
            && b.source_root.eq_ignore_ascii_case(source_root)
            && b.pipeline_subject
                .as_deref()
                .is_none_or(|sub| !user.is_machine || sub.eq_ignore_ascii_case(&user.account))
    });

    if let Some(binding) = matched {
        return Ok(Some(binding));
    }

    // Namespace has registered bindings, so an unregistered repo/root/ref is refused.
    Err(Error::forbidden(format!(
        "No registered CI binding in {ns} matches repo={} ref={} root={source_root}. Register this source under the team's CI settings first.",
        repo_url.unwrap_or("(none)"),
        branch.unwrap_or("(none)"),
    )))
}

fn verify_request_matches_binding(
    binding: &RepoBinding,
    repo_url: Option<&str>,
    branch: Option<&str>,
    source_root: &str,
) -> Result<()> {
    let expected_url = normalize_repo_url(&binding.repo_url);
    if repo_url.map(normalize_repo_url).as_deref() != Some(expected_url.as_str()) {
        return Err(Error::forbidden(format!(
            "This credential is bound to repository {}, not {}.",
            binding.repo_url,
            repo_url.unwrap_or("(unspecified)")
        )));
    }
    let expected_ref = normalize_ref(&binding.protected_ref);
    if branch.map(normalize_ref).as_deref() != Some(expected_ref.as_str()) {
        return Err(Error::forbidden(format!(
            "This credential is bound to protected ref `{expected_ref}`, not {}.",
            branch.map_or("(unspecified)".to_string(), |b| format!("`{b}`"))
        )));
    }
    if !binding.source_root.eq_ignore_ascii_case(source_root) {
        return Err(Error::forbidden(format!(
            "This credential is bound to source root `{}`, not `{source_root}`.",
            binding.source_root
        )));
    }
    Ok(())
}

async fn require_team_owner(db: &PgPool, user: &Identity, ns: &str) -> Result<()> {
    user.person()?;
    let kind: Option<String> =
        sqlx::query_scalar(r#"SELECT "Kind" FROM "Publishers" WHERE "Namespace" = $1"#)
            .bind(ns)
            .fetch_optional(db)
            .await?;
    if kind.as_deref() != Some("Team") {
        return Err(Error::not_found(&format!("The team {ns}")));
    }
    if !user.is_team_owner(ns) {
        return Err(Error::forbidden(format!(
            "Only the owners of {ns} can manage its Git repository bindings."
        )));
    }
    Ok(())
}

/// `GET /api/v2/teams/{ns}/bindings`
async fn list(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(ns): Path<String>,
) -> Result<Json<Vec<RepoBinding>>> {
    if !user.in_team(&ns) && !user.is_admin {
        return Err(Error::not_found(&format!("The team {ns}")));
    }
    Ok(Json(load_active_bindings(&state.db, &ns).await?))
}

/// `POST /api/v2/teams/{ns}/bindings`
async fn create(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(ns): Path<String>,
    Json(req): Json<CreateBindingRequest>,
) -> Result<(StatusCode, Json<RepoBinding>)> {
    require_team_owner(&state.db, &user, &ns).await?;

    let raw_url = req.repo_url.trim();
    if raw_url.is_empty() || raw_url.chars().count() > 512 || url::Url::parse(raw_url).is_err() {
        return Err(Error::invalid(
            "Provide a valid repository URL (up to 512 characters).",
        ));
    }
    let repo_url = normalize_repo_url(raw_url);
    let protected_ref = normalize_ref(&req.protected_ref);
    if protected_ref.is_empty() || protected_ref.chars().count() > 256 {
        return Err(Error::invalid(
            "Provide the protected branch or ref (for example `main`).",
        ));
    }
    let source_root = normalize_source_root(req.source_root.as_deref())?;
    let pipeline_subject = req
        .pipeline_subject
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let default_vis = match req.default_visibility.as_deref() {
        None | Some("") => Visibility::Private,
        Some(v) => {
            let parsed = Visibility::parse_wire(v)?;
            if parsed == Visibility::Inherit {
                return Err(Error::invalid(
                    "Binding defaultVisibility must be `private` or `public`.",
                ));
            }
            parsed
        }
    };

    let mut tx = state.db.begin().await?;
    db::lock(&mut tx, &format!("repo:{repo_url}")).await?;

    // Ensure no active binding on the same repository overlaps this source root (even across teams!).
    let existing: Vec<(i32, String, String, String)> = sqlx::query_as(
        r#"SELECT "Id", "Namespace", "RepoUrl", "SourceRoot"
           FROM "RepoBindings"
           WHERE "RevokedAt" IS NULL"#,
    )
    .fetch_all(&mut *tx)
    .await?;
    for (_, existing_ns, existing_url, existing_root) in existing {
        if normalize_repo_url(&existing_url) == repo_url
            && roots_overlap(&existing_root, &source_root)
        {
            return Err(Error::conflict(format!(
                "Source root `{source_root}` overlaps existing binding `{existing_root}` owned by namespace `{existing_ns}` in {repo_url}. Register disjoint roots."
            )));
        }
    }

    let created: RepoBinding = sqlx::query_as(
        r#"INSERT INTO "RepoBindings" (
               "Namespace", "RepoUrl", "ProtectedRef", "SourceRoot",
               "PipelineSubject", "DefaultVisibility", "CreatedBy", "CreatedAt"
           ) VALUES ($1, $2, $3, $4, $5, $6, $7, now())
           RETURNING "Id" AS id, "Namespace" AS namespace, "RepoUrl" AS repo_url,
                     "ProtectedRef" AS protected_ref, "SourceRoot" AS source_root,
                     "PipelineSubject" AS pipeline_subject, LOWER("DefaultVisibility") AS default_visibility,
                     "CreatedBy" AS created_by, "CreatedAt" AS created_at, "RevokedAt" AS revoked_at"#,
    )
    .bind(&ns)
    .bind(&repo_url)
    .bind(&protected_ref)
    .bind(&source_root)
    .bind(&pipeline_subject)
    .bind(default_vis.as_db())
    .bind(&user.account)
    .fetch_one(&mut *tx)
    .await?;

    db::audit(
        &mut tx,
        &user.account,
        "team.binding.create",
        &ns,
        Some(&format!("{repo_url} ({protected_ref}:{source_root})")),
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// `DELETE /api/v2/teams/{ns}/bindings/{id}`
async fn revoke(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, id)): Path<(String, i32)>,
) -> Result<StatusCode> {
    require_team_owner(&state.db, &user, &ns).await?;
    let mut tx = state.db.begin().await?;
    db::lock(&mut tx, &ns).await?;
    let res = sqlx::query(
        r#"UPDATE "RepoBindings" SET "RevokedAt" = now()
           WHERE "Id" = $1 AND "Namespace" = $2 AND "RevokedAt" IS NULL"#,
    )
    .bind(id)
    .bind(&ns)
    .execute(&mut *tx)
    .await?;
    if res.rows_affected() == 0 {
        return Err(Error::not_found(&format!("Binding {id} in {ns}")));
    }
    sqlx::query(
        r#"UPDATE "PublishPlans" SET "Status" = 'invalidated'
           WHERE "BindingId" = $1 AND "Status" = 'pending'"#,
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    db::audit(
        &mut tx,
        &user.account,
        "team.binding.revoke",
        &ns,
        Some(&format!("binding:{id}")),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
