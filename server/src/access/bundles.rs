use std::collections::HashSet;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;

use super::{
    effective, lane, load_publishers, not_owner, publisher_of, split, valid_namespace,
    valid_package_id, PublisherView, View, Visibility, OFFICIAL_NAMESPACE,
};
use crate::{db, AppState, Error, Identity, Result};

const MAX_MEMBERS: usize = 50;
const PRIVATE_TO_ANOTHER_TEAM: &str = "private to another team";
const PRIVATE_TO_THIS_TEAM: &str =
    "private to this team; turn on grantTeamItems to share it through the bundle";

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct BundleRequest {
    name: Option<String>,
    description: Option<String>,
    members: Option<Vec<String>>,
    grant_team_items: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct BundleView {
    id: String,
    namespace: String,
    bundle_id: String,
    name: String,
    description: String,
    members: Vec<String>,
    hidden_members: usize,
    publisher: PublisherView,
    lane: &'static str,
    updated_at: DateTime<Utc>,
    updated_by: String,
    owned: bool,
    visibility: Visibility,
    effective: Visibility,
    grant_team_items: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AccessWarning {
    member: String,
    reason: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AccessCheckView {
    warnings: Vec<AccessWarning>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct AccessCheckQuery {
    with: Option<String>,
}

#[derive(sqlx::FromRow)]
struct BundleRow {
    namespace: String,
    bundle_id: String,
    name: String,
    description: String,
    members: Vec<String>,
    grant_team_items: bool,
    updated_by: String,
    updated_at: DateTime<Utc>,
}

/// `PUT /api/v2/bundles/{ns}/{id}`
pub(super) async fn save(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, id)): Path<(String, String)>,
    Json(req): Json<BundleRequest>,
) -> Result<Json<BundleView>> {
    check_target(&user, &ns, &id)?;

    let name = req.name.as_deref().unwrap_or("").trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(Error::invalid("A bundle's name is 1 to 120 characters."));
    }
    let description = req.description.as_deref().unwrap_or("").trim();
    if description.chars().count() > 1024 {
        return Err(Error::invalid(
            "A bundle's description is at most 1,024 characters.",
        ));
    }

    let mut members = Vec::new();
    let mut seen = HashSet::new();
    for raw in req.members.unwrap_or_default() {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            members.push(trimmed.to_string());
        }
    }
    if members.is_empty() || members.len() > MAX_MEMBERS {
        return Err(Error::invalid(format!(
            "A bundle has 1 to {MAX_MEMBERS} packages."
        )));
    }

    let view = View::load(&state, &user).await?;
    let visible = view.visible_ids().await?;
    let unknown: Vec<&str> = members
        .iter()
        .map(String::as_str)
        .filter(|m| !visible.contains(*m))
        .collect();
    if !unknown.is_empty() {
        let message = if unknown.len() == 1 {
            format!("{} is not a live package you can see.", unknown[0])
        } else {
            format!("{} are not live packages you can see.", unknown.join(", "))
        };
        return Err(Error::invalid(message));
    }

    let mut tx = state.db.begin().await?;
    db::lock(&mut tx, &ns).await?;

    let package_conflict: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(SELECT 1 FROM "Packages" WHERE "Namespace" = $1 AND "PackageId" = $2)"#,
    )
    .bind(&ns)
    .bind(&id)
    .fetch_one(&mut *tx)
    .await?;
    if package_conflict {
        return Err(Error::conflict(format!(
            "{ns} already has a package called {id}. Pick another name."
        )));
    }

    claim_publisher(&mut tx, &ns).await?;

    let existing_grant: Option<bool> = sqlx::query_scalar(
        r#"SELECT "GrantTeamItems" FROM "Bundles" WHERE "Namespace" = $1 AND "BundleId" = $2"#,
    )
    .bind(&ns)
    .bind(&id)
    .fetch_optional(&mut *tx)
    .await?;
    let grant_team_items = req
        .grant_team_items
        .unwrap_or(existing_grant.unwrap_or(false));

    sqlx::query(
        r#"INSERT INTO "Bundles"
               ("Namespace", "BundleId", "Name", "Description", "Members", "GrantTeamItems", "UpdatedBy", "CreatedAt", "UpdatedAt")
           VALUES ($1, $2, $3, $4, $5, $6, $7, now(), now())
           ON CONFLICT ("Namespace", "BundleId") DO UPDATE SET
               "Name" = EXCLUDED."Name",
               "Description" = EXCLUDED."Description",
               "Members" = EXCLUDED."Members",
               "GrantTeamItems" = EXCLUDED."GrantTeamItems",
               "UpdatedBy" = EXCLUDED."UpdatedBy",
               "UpdatedAt" = EXCLUDED."UpdatedAt""#,
    )
    .bind(&ns)
    .bind(&id)
    .bind(name)
    .bind(description)
    .bind(&members)
    .bind(grant_team_items)
    .bind(&user.account)
    .execute(&mut *tx)
    .await?;

    let canonical = format!("{ns}/{id}");
    let detail = format!(
        "{} packages{}",
        members.len(),
        if grant_team_items {
            ", grants team items"
        } else {
            ""
        }
    );
    db::audit(
        &mut tx,
        &user.account,
        "bundle.save",
        &canonical,
        Some(&detail),
    )
    .await?;
    tx.commit().await?;

    Ok(Json(load_bundle_view(&state, &user, &ns, &id).await?))
}

/// `GET /api/v2/bundles/{ns}/{id}`
pub(super) async fn get(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, id)): Path<(String, String)>,
) -> Result<Json<BundleView>> {
    Ok(Json(load_bundle_view(&state, &user, &ns, &id).await?))
}

/// `GET /api/v2/bundles/{ns}/{id}/access-check?with=...`
pub(super) async fn access_check(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, id)): Path<(String, String)>,
    Query(query): Query<AccessCheckQuery>,
) -> Result<Json<AccessCheckView>> {
    let view = View::load(&state, &user).await?;
    let bundle = visible_bundle(&view, &ns, &id).await?;
    if !user.owns(&ns) {
        return Err(not_owner(&user.account, &ns));
    }

    let entries: Vec<&str> = query
        .with
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let broad = entries.is_empty() && !effective(&view.rules, &ns, Some(&id)).0;
    let mut warnings = Vec::new();

    for member in &bundle.members {
        let (member_ns, member_id) = split(member);
        let (is_private, lists) = effective(&view.rules, member_ns, member_id);
        if !is_private {
            continue;
        }
        if member_ns == ns {
            if !bundle.grant_team_items {
                warnings.push(AccessWarning {
                    member: member.clone(),
                    reason: PRIVATE_TO_THIS_TEAM,
                });
            }
            continue;
        }

        let covered = !broad
            && !entries.is_empty()
            && entries.iter().all(|entry| {
                lists.iter().any(|rule| {
                    rule.teams.iter().any(|t| t == entry)
                        || rule.groups.iter().any(|g| g.eq_ignore_ascii_case(entry))
                })
            });
        if !covered {
            warnings.push(AccessWarning {
                member: member.clone(),
                reason: PRIVATE_TO_ANOTHER_TEAM,
            });
        }
    }

    Ok(Json(AccessCheckView { warnings }))
}

/// `DELETE /api/v2/bundles/{ns}/{id}`
pub(super) async fn delete(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, id)): Path<(String, String)>,
) -> Result<StatusCode> {
    if !user.owns(&ns) {
        return Err(not_owner(&user.account, &ns));
    }

    let mut tx = state.db.begin().await?;
    let deleted: Option<String> = sqlx::query_scalar(
        r#"DELETE FROM "Bundles"
           WHERE "Namespace" = $1 AND "BundleId" = $2
           RETURNING "Namespace""#,
    )
    .bind(&ns)
    .bind(&id)
    .fetch_optional(&mut *tx)
    .await?;

    if deleted.is_none() {
        return Err(Error::not_found(&format!("The bundle {ns}/{id}")));
    }

    let target = format!("{ns}/{id}");
    sqlx::query(r#"DELETE FROM "AccessRules" WHERE "Target" = $1"#)
        .bind(&target)
        .execute(&mut *tx)
        .await?;
    db::audit(&mut tx, &user.account, "bundle.delete", &target, None).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn mine_views(view: &View, namespaces: &[String]) -> Result<Vec<BundleView>> {
    if namespaces.is_empty() {
        return Ok(Vec::new());
    }
    let bundles: Vec<BundleRow> = sqlx::query_as(
        r#"SELECT "Namespace" AS namespace, "BundleId" AS bundle_id, "Name" AS name,
                  "Description" AS description, "Members" AS members,
                  "GrantTeamItems" AS grant_team_items, "UpdatedBy" AS updated_by,
                  "UpdatedAt" AS updated_at
           FROM "Bundles"
           WHERE "Namespace" = ANY($1)
           ORDER BY "Namespace", "BundleId""#,
    )
    .bind(namespaces)
    .fetch_all(&view.state.db)
    .await?;
    build_bundle_views(view, bundles).await
}

async fn load_bundle_view(
    state: &AppState,
    user: &Identity,
    ns: &str,
    id: &str,
) -> Result<BundleView> {
    let view = View::load(state, user).await?;
    let bundle = visible_bundle(&view, ns, id).await?;
    let mut views = build_bundle_views(&view, vec![bundle]).await?;
    views
        .pop()
        .ok_or_else(|| Error::not_found(&format!("The bundle {ns}/{id}")))
}

async fn build_bundle_views(view: &View, bundles: Vec<BundleRow>) -> Result<Vec<BundleView>> {
    if bundles.is_empty() {
        return Ok(Vec::new());
    }
    let visible = view.visible_ids().await?;
    let mut namespaces: Vec<String> = bundles.iter().map(|b| b.namespace.clone()).collect();
    namespaces.sort();
    namespaces.dedup();
    let publishers = load_publishers(&view.state.db, Some(&namespaces)).await?;

    Ok(bundles
        .into_iter()
        .map(|bundle| {
            let publisher = publishers.get(&bundle.namespace);
            let total = bundle.members.len();
            let shown: Vec<String> = bundle
                .members
                .into_iter()
                .filter(|m| visible.contains(m))
                .collect();
            let hidden_members = total - shown.len();
            let canonical = format!("{}/{}", bundle.namespace, bundle.bundle_id);
            let is_private = effective(&view.rules, &bundle.namespace, Some(&bundle.bundle_id)).0;
            BundleView {
                id: canonical.clone(),
                namespace: bundle.namespace.clone(),
                bundle_id: bundle.bundle_id,
                name: bundle.name,
                description: bundle.description,
                members: shown,
                hidden_members,
                publisher: publisher_of(&bundle.namespace, publisher),
                lane: lane(&bundle.namespace, publisher),
                updated_at: bundle.updated_at,
                updated_by: bundle.updated_by,
                owned: view.user.owns(&bundle.namespace),
                visibility: view
                    .rules
                    .get(&canonical)
                    .map(|r| r.visibility)
                    .unwrap_or(Visibility::Inherit),
                effective: if is_private {
                    Visibility::Private
                } else {
                    Visibility::Public
                },
                grant_team_items: bundle.grant_team_items,
            }
        })
        .collect())
}

async fn visible_bundle(view: &View, ns: &str, id: &str) -> Result<BundleRow> {
    let row: Option<BundleRow> = sqlx::query_as(
        r#"SELECT "Namespace" AS namespace, "BundleId" AS bundle_id, "Name" AS name,
                  "Description" AS description, "Members" AS members,
                  "GrantTeamItems" AS grant_team_items, "UpdatedBy" AS updated_by,
                  "UpdatedAt" AS updated_at
           FROM "Bundles"
           WHERE "Namespace" = $1 AND "BundleId" = $2"#,
    )
    .bind(ns)
    .bind(id)
    .fetch_optional(&view.state.db)
    .await?;

    match row {
        Some(bundle) if view.can_see_bundle(&bundle.namespace, &bundle.bundle_id) => Ok(bundle),
        _ => Err(Error::not_found(&format!("The bundle {ns}/{id}"))),
    }
}

async fn claim_publisher(conn: &mut PgConnection, ns: &str) -> Result<()> {
    let exists: bool =
        sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "Publishers" WHERE "Namespace" = $1)"#)
            .bind(ns)
            .fetch_one(&mut *conn)
            .await?;
    if !exists {
        if ns != OFFICIAL_NAMESPACE {
            return Err(Error::not_found(&format!("The namespace {ns}")));
        }
        sqlx::query(
            r#"INSERT INTO "Publishers" ("Namespace", "DisplayName", "Kind", "FirstSeenAt", "LastPublishedAt")
               VALUES ($1, 'Official', 'Official', now(), '0001-01-01T00:00:00Z'::timestamptz)"#,
        )
        .bind(ns)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

fn check_target(user: &Identity, ns: &str, id: &str) -> Result<()> {
    if !user.owns(ns) {
        if user.is_machine {
            return Err(Error::forbidden(format!(
                "{} may not publish to {ns}. A team owner creates a publish token for {ns}, or registers this pipeline under the team's CI settings.",
                user.account
            )));
        }
        if user.in_team(ns) {
            return Err(Error::forbidden(format!(
                "{} is a member of {ns}, not a publisher. Ask a team owner to make you a publisher.",
                user.account
            )));
        }
        return Err(not_owner(&user.account, ns));
    }
    if !valid_namespace(ns) {
        return Err(Error::invalid(format!("{ns} is not a valid namespace.")));
    }
    if !valid_package_id(id) {
        return Err(Error::invalid(format!("{id} is not a valid package id.")));
    }
    Ok(())
}
