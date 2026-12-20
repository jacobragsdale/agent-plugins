//! Curated system taxonomy directory and per-user discovery preferences.
//!
//! Raw AD/Entra group IDs in `TaxonomySystems.ApprovedGroups` are kept strictly
//! server-side (admin view only) and never exposed on `/api/v2/taxonomy`, in
//! packages, prompts, or CI reports.

use agent_plugins_package::listing::{is_slug, TaxonomySnapshot, TaxonomySystem};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::BTreeSet;
use uuid::Uuid;

use crate::{db, AppState, Error, Identity, Result};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/taxonomy", get(get_taxonomy))
        .route("/admin/taxonomy", get(get_admin_taxonomy))
        .route(
            "/admin/taxonomy/systems/{id}",
            put(upsert_system).delete(delete_system),
        )
        .route("/preferences", get(get_preferences))
        .route("/preferences/decline", post(decline_package))
        .route(
            "/preferences/decline/{ns}/{packageId}",
            delete(restore_package),
        )
}

#[derive(sqlx::FromRow)]
struct MetaRow {
    revision: i32,
    categories: Vec<String>,
    capabilities: Vec<String>,
    roles: Vec<String>,
}

#[derive(sqlx::FromRow)]
struct SystemRow {
    id: String,
    display_name: String,
    aliases: Vec<String>,
    owning_team: Option<String>,
    approved_groups: Vec<String>,
    updated_by: String,
    updated_at: DateTime<Utc>,
}

async fn load_taxonomy_rows(db: &PgPool) -> Result<(MetaRow, Vec<SystemRow>)> {
    let meta: MetaRow = sqlx::query_as(
        r#"SELECT "Revision" AS revision, "Categories" AS categories,
                  "Capabilities" AS capabilities, "Roles" AS roles
           FROM "TaxonomyMeta"
           WHERE "Id" = 1"#,
    )
    .fetch_one(db)
    .await?;
    let systems: Vec<SystemRow> = sqlx::query_as(
        r#"SELECT "Id" AS id, "DisplayName" AS display_name, "Aliases" AS aliases,
                  "OwningTeam" AS owning_team, "ApprovedGroups" AS approved_groups,
                  "UpdatedBy" AS updated_by, "UpdatedAt" AS updated_at
           FROM "TaxonomySystems"
           ORDER BY "Id""#,
    )
    .fetch_all(db)
    .await?;
    Ok((meta, systems))
}

/// Loads the public (group-free) taxonomy snapshot for validation and CLI export.
pub async fn load_snapshot(db: &PgPool) -> Result<TaxonomySnapshot> {
    let (meta, systems) = load_taxonomy_rows(db).await?;
    Ok(TaxonomySnapshot {
        revision: format!("rev-{}", meta.revision),
        categories: meta.categories,
        capabilities: meta.capabilities,
        roles: meta.roles,
        systems: systems
            .into_iter()
            .map(|row| TaxonomySystem {
                id: row.id,
                name: row.display_name,
                aliases: row.aliases,
                owning_team: row.owning_team,
            })
            .collect(),
    })
}

/// `GET /api/v2/taxonomy` — public curated taxonomy without AD group IDs.
async fn get_taxonomy(State(state): State<AppState>) -> Result<Json<TaxonomySnapshot>> {
    Ok(Json(load_snapshot(&state.db).await?))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AdminTaxonomySystem {
    id: String,
    name: String,
    aliases: Vec<String>,
    owning_team: Option<String>,
    approved_groups: Vec<String>,
    updated_by: String,
    updated_at: DateTime<Utc>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AdminTaxonomyView {
    revision: String,
    categories: Vec<String>,
    capabilities: Vec<String>,
    roles: Vec<String>,
    systems: Vec<AdminTaxonomySystem>,
}

/// `GET /api/v2/admin/taxonomy` — admin-only full directory including approved AD/Entra groups.
async fn get_admin_taxonomy(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
) -> Result<Json<AdminTaxonomyView>> {
    if !user.is_admin {
        return Err(Error::forbidden("Administrator access required."));
    }
    let (meta, systems) = load_taxonomy_rows(&state.db).await?;
    Ok(Json(AdminTaxonomyView {
        revision: format!("rev-{}", meta.revision),
        categories: meta.categories,
        capabilities: meta.capabilities,
        roles: meta.roles,
        systems: systems
            .into_iter()
            .map(|row| AdminTaxonomySystem {
                id: row.id,
                name: row.display_name,
                aliases: row.aliases,
                owning_team: row.owning_team,
                approved_groups: row.approved_groups,
                updated_by: row.updated_by,
                updated_at: row.updated_at,
            })
            .collect(),
    }))
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct UpsertSystemRequest {
    name: String,
    aliases: Vec<String>,
    owning_team: Option<String>,
    approved_groups: Vec<String>,
}

/// `PUT /api/v2/admin/taxonomy/systems/{id}`
async fn upsert_system(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(id): Path<String>,
    Json(req): Json<UpsertSystemRequest>,
) -> Result<Json<AdminTaxonomyView>> {
    if !user.is_admin {
        return Err(Error::forbidden("Administrator access required."));
    }
    let id = id.trim().to_ascii_lowercase();
    if !is_slug(&id) {
        return Err(Error::invalid(format!(
            "System ID `{id}` must use lowercase letters, digits, and single hyphens."
        )));
    }
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(Error::invalid(
            "Provide a system display name (1–120 characters).",
        ));
    }
    let aliases = clean_terms(&req.aliases);
    let groups = clean_terms(&req.approved_groups);
    let owning = req
        .owning_team
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let mut tx = state.db.begin().await?;
    sqlx::query(
        r#"INSERT INTO "TaxonomySystems" ("Id", "DisplayName", "Aliases", "OwningTeam", "ApprovedGroups", "UpdatedBy", "UpdatedAt")
           VALUES ($1, $2, $3, $4, $5, $6, now())
           ON CONFLICT ("Id") DO UPDATE SET
               "DisplayName" = EXCLUDED."DisplayName",
               "Aliases" = EXCLUDED."Aliases",
               "OwningTeam" = EXCLUDED."OwningTeam",
               "ApprovedGroups" = EXCLUDED."ApprovedGroups",
               "UpdatedBy" = EXCLUDED."UpdatedBy",
               "UpdatedAt" = now()"#,
    )
    .bind(&id)
    .bind(name)
    .bind(&aliases)
    .bind(&owning)
    .bind(&groups)
    .bind(&user.account)
    .execute(&mut *tx)
    .await?;

    sqlx::query(r#"UPDATE "TaxonomyMeta" SET "Revision" = "Revision" + 1, "UpdatedAt" = now() WHERE "Id" = 1"#)
        .execute(&mut *tx)
        .await?;
    db::audit(
        &mut tx,
        &user.account,
        "taxonomy.system.set",
        &id,
        Some(name),
    )
    .await?;
    tx.commit().await?;

    get_admin_taxonomy(State(state), Extension(user)).await
}

/// `DELETE /api/v2/admin/taxonomy/systems/{id}`
async fn delete_system(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    if !user.is_admin {
        return Err(Error::forbidden("Administrator access required."));
    }
    let id = id.trim().to_ascii_lowercase();
    let mut tx = state.db.begin().await?;
    let res = sqlx::query(r#"DELETE FROM "TaxonomySystems" WHERE "Id" = $1"#)
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    if res.rows_affected() == 0 {
        return Err(Error::not_found(&format!("System {id}")));
    }
    sqlx::query(r#"UPDATE "TaxonomyMeta" SET "Revision" = "Revision" + 1, "UpdatedAt" = now() WHERE "Id" = 1"#)
        .execute(&mut *tx)
        .await?;
    db::audit(&mut tx, &user.account, "taxonomy.system.delete", &id, None).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

// =========================================================================
// User discovery preferences (backed by DiscoveryProfiles)
// =========================================================================

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserPreferencesView {
    pub automatic: bool,
    pub official_only: bool,
    pub exclusions: Vec<String>,
    pub revision: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeclineRequest {
    package_id: String,
}

pub async fn load_user_exclusions(db: &PgPool, user_id: Option<i32>) -> Result<Vec<String>> {
    let Some(uid) = user_id else {
        return Ok(Vec::new());
    };
    let row: Option<Vec<String>> =
        sqlx::query_scalar(r#"SELECT "Exclusions" FROM "DiscoveryProfiles" WHERE "UserId" = $1"#)
            .bind(uid)
            .fetch_optional(db)
            .await?;
    Ok(row.unwrap_or_default())
}

async fn load_preferences<'e, E>(executor: E, user_id: i32) -> Result<UserPreferencesView>
where
    E: sqlx::Executor<'e, Database = sqlx::Postgres>,
{
    let row: Option<(bool, bool, Vec<String>, Uuid)> = sqlx::query_as(
        r#"SELECT "Automatic", "OfficialOnly", "Exclusions", "Revision"
           FROM "DiscoveryProfiles"
           WHERE "UserId" = $1"#,
    )
    .bind(user_id)
    .fetch_optional(executor)
    .await?;
    Ok(match row {
        Some((automatic, official_only, exclusions, revision)) => UserPreferencesView {
            automatic,
            official_only,
            exclusions,
            revision: revision.to_string(),
        },
        None => UserPreferencesView {
            automatic: false,
            official_only: false,
            exclusions: Vec::new(),
            revision: Uuid::nil().to_string(),
        },
    })
}

/// `GET /api/v2/preferences`
async fn get_preferences(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
) -> Result<Json<UserPreferencesView>> {
    let uid = user.person()?;
    Ok(Json(load_preferences(&state.db, uid).await?))
}

async fn update_exclusions(
    db: &PgPool,
    uid: i32,
    mutate: impl FnOnce(Vec<String>) -> Vec<String>,
) -> Result<UserPreferencesView> {
    let mut tx = db.begin().await?;
    db::lock(&mut tx, &format!("prefs:{uid}")).await?;
    let current = load_preferences(&mut *tx, uid).await?;
    let exclusions = mutate(current.exclusions);
    let revision = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO "DiscoveryProfiles" ("UserId", "Automatic", "OfficialOnly", "Exclusions", "Revision")
           VALUES ($1, $2, $3, $4, $5)
           ON CONFLICT ("UserId") DO UPDATE SET
               "Exclusions" = EXCLUDED."Exclusions",
               "Revision" = EXCLUDED."Revision""#,
    )
    .bind(uid)
    .bind(current.automatic)
    .bind(current.official_only)
    .bind(&exclusions)
    .bind(revision)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(UserPreferencesView {
        automatic: current.automatic,
        official_only: current.official_only,
        exclusions,
        revision: revision.to_string(),
    })
}

/// `POST /api/v2/preferences/decline`
async fn decline_package(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Json(req): Json<DeclineRequest>,
) -> Result<Json<UserPreferencesView>> {
    let uid = user.person()?;
    let id = req.package_id.trim().to_ascii_lowercase();
    let cleaned = clean_package_ids(&[id])?;
    let updated = update_exclusions(&state.db, uid, |current| {
        let mut set: BTreeSet<String> = current.into_iter().collect();
        set.extend(cleaned);
        set.into_iter().collect()
    })
    .await?;
    Ok(Json(updated))
}

/// `DELETE /api/v2/preferences/decline/{ns}/{packageId}`
async fn restore_package(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, package_id)): Path<(String, String)>,
) -> Result<Json<UserPreferencesView>> {
    let uid = user.person()?;
    let target = format!("{ns}/{package_id}").to_ascii_lowercase();
    let updated = update_exclusions(&state.db, uid, |current| {
        current.into_iter().filter(|item| item != &target).collect()
    })
    .await?;
    Ok(Json(updated))
}

fn clean_terms(values: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in values {
        let t = raw.trim();
        if t.is_empty() {
            continue;
        }
        if seen.insert(t.to_ascii_lowercase()) {
            out.push(t.to_string());
        }
    }
    out
}

fn clean_package_ids(values: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in values {
        let trimmed = raw.trim().to_ascii_lowercase();
        if trimmed.is_empty() {
            continue;
        }
        let Some((ns, pkg)) = trimmed.split_once('/') else {
            return Err(Error::invalid(format!(
                "Invalid package ID `{trimmed}`; expected namespace/package."
            )));
        };
        if !crate::publish::model::is_valid_source_id(ns)
            || !crate::publish::model::is_valid_package_id(pkg)
        {
            return Err(Error::invalid(format!(
                "Invalid package ID `{trimmed}`; expected namespace/package."
            )));
        }
        if seen.insert(trimmed.clone()) {
            out.push(trimmed);
        }
    }
    Ok(out)
}
