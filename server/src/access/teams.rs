use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use super::{
    account_username, effective, load_rules, split, valid_namespace, PersonView, Rule, TeamRef,
    View, Visibility, MAX_ENTRY_LENGTH, OFFICIAL_NAMESPACE,
};
use crate::auth::{self, canonical, Team};
use crate::{db, AppState, Error, Identity, Result};

const MAX_DIRECTORY_RESULTS: i64 = 10;
const MAX_GROUPS: usize = 50;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TeamMemberView {
    account: String,
    display_name: String,
    role: String,
    joined_at: DateTime<Utc>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TeamGroupView {
    group: String,
    role: String,
    added_by: String,
    added_at: DateTime<Utc>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OidcPublisherView {
    subject: String,
    added_by: String,
    added_at: DateTime<Utc>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TeamView {
    namespace: String,
    display_name: String,
    visibility: Visibility,
    role: String,
    directory_linked: bool,
    verified: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    verified_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    verified_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    verification_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    verification_expires_at: Option<DateTime<Utc>>,
    members: Vec<TeamMemberView>,
    groups: Vec<TeamGroupView>,
    oidc_publishers: Vec<OidcPublisherView>,
    starter_kit: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TeamSummary {
    namespace: String,
    display_name: String,
    visibility: Visibility,
    role: String,
    member_count: i64,
    directory_linked: bool,
    verified: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DirectoryView {
    people: Vec<PersonView>,
    teams: Vec<TeamRef>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct CreateTeamRequest {
    namespace: Option<String>,
    display_name: Option<String>,
    visibility: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct RenameTeamRequest {
    display_name: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct MemberRequest {
    account: Option<String>,
    role: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct GroupRequest {
    group: Option<String>,
    role: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct StarterKitRequest {
    bundle: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct OidcPublisherRequest {
    subject: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct AccountQuery {
    account: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct SubjectQuery {
    subject: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct DirectoryQuery {
    q: Option<String>,
}

struct TeamRow {
    display_name: String,
    starter_kit_namespace: Option<String>,
    starter_kit_bundle_id: Option<String>,
    admin_verified_at: Option<DateTime<Utc>>,
    admin_verified_by: Option<String>,
    admin_verification_note: Option<String>,
    admin_verification_expires_at: Option<DateTime<Utc>>,
}

/// `POST /api/v2/teams`
pub(super) async fn create(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Json(req): Json<CreateTeamRequest>,
) -> Result<(
    StatusCode,
    [(header::HeaderName, String); 1],
    Json<TeamView>,
)> {
    let ns = req.namespace.as_deref().unwrap_or("").trim();
    if !valid_namespace(ns) || ns == OFFICIAL_NAMESPACE {
        return Err(Error::invalid(format!(
            "\"{ns}\" can't be a team name. Use 2 to 16 lowercase letters, digits, and single hyphens, starting with a letter."
        )));
    }
    let Some(user_id) = user.user_id else {
        return Err(Error::forbidden("Only a person can create a team."));
    };
    let display_name = validate_display_name(req.display_name.as_deref())?;
    let visibility = match req.visibility {
        Some(raw) => Visibility::parse_input(&raw)?,
        None => Visibility::Private,
    };
    if visibility == Visibility::Inherit {
        return Err(Error::invalid("A team is public or private."));
    }

    let mut tx = state.db.begin().await?;
    db::lock(&mut tx, ns).await?;
    let taken: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(SELECT 1 FROM "Publishers" WHERE "Namespace" = $1)
               OR EXISTS(SELECT 1 FROM "Users" WHERE "Namespace" = $1)"#,
    )
    .bind(ns)
    .fetch_one(&mut *tx)
    .await?;
    if taken {
        return Err(Error::conflict(format!(
            "The name {ns} is taken. Pick another."
        )));
    }

    sqlx::query(
        r#"INSERT INTO "Publishers" ("Namespace", "DisplayName", "Kind", "FirstSeenAt", "LastPublishedAt")
           VALUES ($1, $2, 'Team', now(), '0001-01-01T00:00:00Z'::timestamptz)"#,
    )
    .bind(ns)
    .bind(display_name)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r#"INSERT INTO "TeamMembers" ("Namespace", "UserId", "Role", "JoinedAt")
           VALUES ($1, $2, 'Owner', now())"#,
    )
    .bind(ns)
    .bind(user_id)
    .execute(&mut *tx)
    .await?;

    if visibility == Visibility::Private {
        sqlx::query(
            r#"INSERT INTO "AccessRules" ("Target", "Visibility", "Teams", "Groups", "UpdatedBy", "UpdatedAt")
               VALUES ($1, 'Private', ARRAY[]::text[], ARRAY[]::text[], $2, now())"#,
        )
        .bind(ns)
        .bind(&user.account)
        .execute(&mut *tx)
        .await?;
    }

    db::audit(
        &mut tx,
        &user.account,
        "team.create",
        ns,
        Some(display_name),
    )
    .await?;
    tx.commit().await?;

    let mut created_user = user.clone();
    created_user.teams.push(Team {
        namespace: ns.to_string(),
        display_name: display_name.to_string(),
        role: "Owner".to_string(),
        owner: true,
    });
    let view = load_team_view(&state, &created_user, ns).await?;
    Ok((
        StatusCode::CREATED,
        [(header::LOCATION, format!("/api/v2/teams/{ns}"))],
        Json(view),
    ))
}

/// `GET /api/v2/teams`
pub(super) async fn list(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
) -> Result<Json<Vec<TeamSummary>>> {
    let namespaces: Vec<String> = user.teams.iter().map(|t| t.namespace.clone()).collect();
    let counts: HashMap<String, i64> = if namespaces.is_empty() {
        HashMap::new()
    } else {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            r#"SELECT "Namespace", COUNT(*)::bigint
               FROM "TeamMembers"
               WHERE "Namespace" = ANY($1)
               GROUP BY "Namespace""#,
        )
        .bind(&namespaces)
        .fetch_all(&state.db)
        .await?;
        rows.into_iter().collect()
    };

    let rules = load_rules(&state.db).await?;
    let linked_teams = super::load_directory_linked_teams(&state.db).await?;
    let verified_teams = super::load_verified_teams(&state.db).await?;
    let summaries = user
        .teams
        .iter()
        .map(|team| TeamSummary {
            namespace: team.namespace.clone(),
            display_name: team.display_name.clone(),
            visibility: visibility_of(&rules, &team.namespace),
            role: team.role.to_ascii_lowercase(),
            member_count: counts.get(&team.namespace).copied().unwrap_or(0),
            directory_linked: linked_teams.contains(&team.namespace),
            verified: verified_teams.contains(&team.namespace),
        })
        .collect();
    Ok(Json(summaries))
}

/// `GET /api/v2/teams/{ns}`
pub(super) async fn get(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(ns): Path<String>,
) -> Result<Json<TeamView>> {
    if !user.in_team(&ns) && !user.is_admin {
        return Err(Error::not_found(&format!("The team {ns}")));
    }
    Ok(Json(load_team_view(&state, &user, &ns).await?))
}

/// `PUT /api/v2/teams/{ns}`
pub(super) async fn rename(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(ns): Path<String>,
    Json(req): Json<RenameTeamRequest>,
) -> Result<Json<TeamView>> {
    owned_team(&state.db, &user, &ns).await?;
    let display_name = validate_display_name(req.display_name.as_deref())?;
    let mut tx = state.db.begin().await?;
    sqlx::query(r#"UPDATE "Publishers" SET "DisplayName" = $1 WHERE "Namespace" = $2"#)
        .bind(display_name)
        .bind(&ns)
        .execute(&mut *tx)
        .await?;
    db::audit(
        &mut tx,
        &user.account,
        "team.rename",
        &ns,
        Some(display_name),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(load_team_view(&state, &user, &ns).await?))
}

/// `PUT /api/v2/teams/{ns}/members`
pub(super) async fn set_member(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(ns): Path<String>,
    Json(req): Json<MemberRequest>,
) -> Result<Json<TeamView>> {
    let _team = owned_team(&state.db, &user, &ns).await?;
    let account = req.account.as_deref().unwrap_or("").trim();
    if account.is_empty() || account.chars().count() > MAX_ENTRY_LENGTH {
        return Err(Error::invalid(format!(
            "Name the person by their Windows account, up to {MAX_ENTRY_LENGTH} characters."
        )));
    }
    let role = parse_role(req.role.as_deref(), "Publisher")?;

    let mut tx = state.db.begin().await?;
    db::lock(&mut tx, &ns).await?;
    let target_uid = auth::user_id(&mut tx, account).await?;
    let target_account: String =
        sqlx::query_scalar(r#"SELECT "Account" FROM "Users" WHERE "Id" = $1"#)
            .bind(target_uid)
            .fetch_one(&mut *tx)
            .await?;

    let mut members: Vec<(i32, String)> =
        sqlx::query_as(r#"SELECT "UserId", "Role" FROM "TeamMembers" WHERE "Namespace" = $1"#)
            .bind(&ns)
            .fetch_all(&mut *tx)
            .await?;

    if let Some(existing) = members.iter_mut().find(|(uid, _)| *uid == target_uid) {
        existing.1 = role.to_string();
        require_an_owner(&members)?;
        sqlx::query(
            r#"UPDATE "TeamMembers" SET "Role" = $1 WHERE "Namespace" = $2 AND "UserId" = $3"#,
        )
        .bind(role)
        .bind(&ns)
        .bind(target_uid)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query(
            r#"INSERT INTO "TeamMembers" ("Namespace", "UserId", "Role", "JoinedAt")
               VALUES ($1, $2, $3, now())"#,
        )
        .bind(&ns)
        .bind(target_uid)
        .bind(role)
        .execute(&mut *tx)
        .await?;
    }

    let detail = format!("{target_account} ({})", role.to_ascii_lowercase());
    db::audit(
        &mut tx,
        &user.account,
        "team.member.set",
        &ns,
        Some(&detail),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(load_team_view(&state, &user, &ns).await?))
}

/// `DELETE /api/v2/teams/{ns}/members?account=...`
pub(super) async fn remove_member(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(ns): Path<String>,
    Query(query): Query<AccountQuery>,
) -> Result<StatusCode> {
    let account = query.account.as_deref().unwrap_or("").trim();
    let key = canonical(account);
    let leaving = !account.is_empty() && user.user_id.is_some() && key == canonical(&user.account);
    if !leaving {
        owned_team(&state.db, &user, &ns).await?;
    } else if !user.in_team(&ns) {
        return Err(Error::not_found(&format!("The team {ns}")));
    }

    let mut tx = state.db.begin().await?;
    db::lock(&mut tx, &ns).await?;

    #[derive(sqlx::FromRow)]
    struct MemberRow {
        user_id: i32,
        role: String,
        key: String,
        account: String,
    }

    let members: Vec<MemberRow> = sqlx::query_as(
        r#"SELECT m."UserId" AS user_id, m."Role" AS role, u."Key" AS key, u."Account" AS account
           FROM "TeamMembers" m
           JOIN "Users" u ON u."Id" = m."UserId"
           WHERE m."Namespace" = $1"#,
    )
    .bind(&ns)
    .fetch_all(&mut *tx)
    .await?;

    let has_domain = key.contains('\\');
    let removed: Vec<&MemberRow> = members
        .iter()
        .filter(|m| {
            if leaving {
                Some(m.user_id) == user.user_id
            } else {
                m.key == key || (!has_domain && account_username(&m.key) == key)
            }
        })
        .collect();

    if removed.is_empty() {
        return Err(Error::not_found(&format!("{account} in the team {ns}")));
    }
    if removed.len() > 1 {
        return Err(Error::conflict(format!(
            "More than one member is called {account}. Name them with their domain, like CONTOSO\\{account}."
        )));
    }

    let victim = removed[0];
    let remaining: Vec<(i32, String)> = members
        .iter()
        .filter(|m| m.user_id != victim.user_id)
        .map(|m| (m.user_id, m.role.clone()))
        .collect();
    require_an_owner(&remaining)?;

    sqlx::query(r#"DELETE FROM "TeamMembers" WHERE "Namespace" = $1 AND "UserId" = $2"#)
        .bind(&ns)
        .bind(victim.user_id)
        .execute(&mut *tx)
        .await?;
    db::audit(
        &mut tx,
        &user.account,
        "team.member.remove",
        &ns,
        Some(&victim.account),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `PUT /api/v2/teams/{ns}/groups`
pub(super) async fn set_group(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(ns): Path<String>,
    Json(req): Json<GroupRequest>,
) -> Result<Json<TeamView>> {
    owned_team(&state.db, &user, &ns).await?;
    let group = req.group.as_deref().unwrap_or("").trim();
    if group.is_empty() || group.chars().count() > MAX_ENTRY_LENGTH {
        return Err(Error::invalid(format!(
            "Name the AD group (its CN), up to {MAX_ENTRY_LENGTH} characters."
        )));
    }
    let role = parse_role(req.role.as_deref(), "Member")?;

    let mut tx = state.db.begin().await?;
    db::lock(&mut tx, &ns).await?;
    let bindings: Vec<(String, String)> =
        sqlx::query_as(r#"SELECT "Group", "Role" FROM "TeamGroupBindings" WHERE "Namespace" = $1"#)
            .bind(&ns)
            .fetch_all(&mut *tx)
            .await?;

    let lowered = group.to_lowercase();
    if let Some((stored_group, _)) = bindings
        .iter()
        .find(|(existing, _)| existing.to_lowercase() == lowered)
    {
        sqlx::query(
            r#"UPDATE "TeamGroupBindings" SET "Role" = $1 WHERE "Namespace" = $2 AND "Group" = $3"#,
        )
        .bind(role)
        .bind(&ns)
        .bind(stored_group)
        .execute(&mut *tx)
        .await?;
    } else {
        if bindings.len() >= MAX_GROUPS {
            return Err(Error::invalid(format!(
                "A team binds at most {MAX_GROUPS} groups."
            )));
        }
        sqlx::query(
            r#"INSERT INTO "TeamGroupBindings" ("Namespace", "Group", "Role", "AddedBy", "AddedAt")
               VALUES ($1, $2, $3, $4, now())"#,
        )
        .bind(&ns)
        .bind(group)
        .bind(role)
        .bind(&user.account)
        .execute(&mut *tx)
        .await?;
    }

    let detail = format!("{group} ({})", role.to_ascii_lowercase());
    db::audit(&mut tx, &user.account, "team.group.set", &ns, Some(&detail)).await?;
    tx.commit().await?;
    Ok(Json(load_team_view(&state, &user, &ns).await?))
}

/// `DELETE /api/v2/teams/{ns}/groups/{group}`
pub(super) async fn remove_group(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, group)): Path<(String, String)>,
) -> Result<StatusCode> {
    owned_team(&state.db, &user, &ns).await?;
    let lowered = group.trim().to_lowercase();
    let mut tx = state.db.begin().await?;
    let removed: Vec<String> = sqlx::query_scalar(
        r#"DELETE FROM "TeamGroupBindings"
           WHERE "Namespace" = $1 AND lower("Group") = $2
           RETURNING "Group""#,
    )
    .bind(&ns)
    .bind(&lowered)
    .fetch_all(&mut *tx)
    .await?;

    if removed.is_empty() {
        return Err(Error::not_found(&format!(
            "The group {group} in the team {ns}"
        )));
    }
    db::audit(
        &mut tx,
        &user.account,
        "team.group.remove",
        &ns,
        Some(&removed[0]),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `PUT /api/v2/teams/{ns}/starter-kit`
pub(super) async fn set_starter_kit(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(ns): Path<String>,
    Json(req): Json<StarterKitRequest>,
) -> Result<Json<TeamView>> {
    owned_team(&state.db, &user, &ns).await?;
    let (kit_ns, kit_id) = if let Some(bundle) = req.bundle.as_deref().filter(|b| !b.is_empty()) {
        let (b_ns, b_id) = split(bundle.trim());
        let Some(b_id) = b_id else {
            return Err(Error::invalid(format!(
                "There is no bundle {bundle}. A starter kit is a bundle, named like {ns}/starter."
            )));
        };
        let exists: bool = sqlx::query_scalar(
            r#"SELECT EXISTS(SELECT 1 FROM "Bundles" WHERE "Namespace" = $1 AND "BundleId" = $2)"#,
        )
        .bind(b_ns)
        .bind(b_id)
        .fetch_one(&state.db)
        .await?;
        let view = View::load(&state, &user).await?;
        if !exists || !view.can_see(b_ns, Some(b_id)) {
            return Err(Error::invalid(format!(
                "There is no bundle {bundle}. A starter kit is a bundle, named like {ns}/starter."
            )));
        }
        (Some(b_ns.to_string()), Some(b_id.to_string()))
    } else {
        (None, None)
    };

    let mut tx = state.db.begin().await?;
    sqlx::query(
        r#"UPDATE "Publishers"
           SET "StarterKitNamespace" = $1, "StarterKitBundleId" = $2
           WHERE "Namespace" = $3"#,
    )
    .bind(kit_ns.as_deref())
    .bind(kit_id.as_deref())
    .bind(&ns)
    .execute(&mut *tx)
    .await?;
    db::audit(
        &mut tx,
        &user.account,
        "team.starter-kit",
        &ns,
        req.bundle.as_deref(),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(load_team_view(&state, &user, &ns).await?))
}

/// `PUT /api/v2/teams/{ns}/oidc-publishers`
pub(super) async fn add_oidc_publisher(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(ns): Path<String>,
    Json(req): Json<OidcPublisherRequest>,
) -> Result<Json<TeamView>> {
    owned_team(&state.db, &user, &ns).await?;
    let subject = req.subject.as_deref().unwrap_or("").trim();
    if subject.is_empty() || subject.chars().count() > MAX_ENTRY_LENGTH || !subject.contains(':') {
        return Err(Error::invalid(
            "Name the pipeline by its subject, such as github:contoso/skills or app:<object id>.",
        ));
    }

    let mut tx = state.db.begin().await?;
    let exists: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(
               SELECT 1 FROM "NamespacePublishers"
               WHERE "Namespace" = $1 AND lower("Subject") = lower($2)
           )"#,
    )
    .bind(&ns)
    .bind(subject)
    .fetch_one(&mut *tx)
    .await?;

    if !exists {
        sqlx::query(
            r#"INSERT INTO "NamespacePublishers" ("Namespace", "Subject", "AddedBy", "AddedAt")
               VALUES ($1, $2, $3, now())"#,
        )
        .bind(&ns)
        .bind(subject)
        .bind(&user.account)
        .execute(&mut *tx)
        .await?;
        db::audit(&mut tx, &user.account, "team.oidc.add", &ns, Some(subject)).await?;
    }
    tx.commit().await?;
    Ok(Json(load_team_view(&state, &user, &ns).await?))
}

/// `DELETE /api/v2/teams/{ns}/oidc-publishers?subject=...`
pub(super) async fn remove_oidc_publisher(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(ns): Path<String>,
    Query(query): Query<SubjectQuery>,
) -> Result<StatusCode> {
    let Some(subject) = query.subject else {
        return Err(Error::new(
            400,
            "Missing required query parameter: subject.",
        ));
    };
    owned_team(&state.db, &user, &ns).await?;
    let lowered = subject.trim().to_lowercase();
    let mut tx = state.db.begin().await?;
    let removed: Vec<String> = sqlx::query_scalar(
        r#"DELETE FROM "NamespacePublishers"
           WHERE "Namespace" = $1 AND lower("Subject") = $2
           RETURNING "Subject""#,
    )
    .bind(&ns)
    .bind(&lowered)
    .fetch_all(&mut *tx)
    .await?;

    if removed.is_empty() {
        return Err(Error::not_found(&format!(
            "The pipeline {subject} in the team {ns}"
        )));
    }
    db::audit(
        &mut tx,
        &user.account,
        "team.oidc.remove",
        &ns,
        Some(&removed[0]),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/v2/teams/{ns}`
pub(super) async fn delete(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(ns): Path<String>,
) -> Result<StatusCode> {
    let team = owned_team(&state.db, &user, &ns).await?;
    let mut tx = state.db.begin().await?;
    db::lock(&mut tx, &ns).await?;

    let package_count: i64 =
        sqlx::query_scalar(r#"SELECT COUNT(*)::bigint FROM "Packages" WHERE "Namespace" = $1"#)
            .bind(&ns)
            .fetch_one(&mut *tx)
            .await?;
    let has_bundles: bool =
        sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "Bundles" WHERE "Namespace" = $1)"#)
            .bind(&ns)
            .fetch_one(&mut *tx)
            .await?;

    let used = package_count > 0 || has_bundles;
    if used && !user.is_admin {
        return Err(Error::conflict(format!(
            "{} has packages or bundles, so it can't be deleted.",
            team.display_name
        )));
    }

    sqlx::query(
        r#"UPDATE "Packages"
           SET "RevokedAt" = now(), "RevokedBy" = $1, "RevokedByAdmin" = true
           WHERE "Namespace" = $2 AND "RevokedAt" IS NULL"#,
    )
    .bind(&user.account)
    .bind(&ns)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r#"UPDATE "Publishers"
           SET "StarterKitNamespace" = NULL, "StarterKitBundleId" = NULL
           WHERE "Namespace" = $1 OR "StarterKitNamespace" = $1"#,
    )
    .bind(&ns)
    .execute(&mut *tx)
    .await?;

    sqlx::query(r#"DELETE FROM "Bundles" WHERE "Namespace" = $1"#)
        .bind(&ns)
        .execute(&mut *tx)
        .await?;
    sqlx::query(r#"DELETE FROM "TeamMembers" WHERE "Namespace" = $1"#)
        .bind(&ns)
        .execute(&mut *tx)
        .await?;
    sqlx::query(r#"DELETE FROM "TeamGroupBindings" WHERE "Namespace" = $1"#)
        .bind(&ns)
        .execute(&mut *tx)
        .await?;
    sqlx::query(r#"DELETE FROM "NamespacePublishers" WHERE "Namespace" = $1"#)
        .bind(&ns)
        .execute(&mut *tx)
        .await?;
    sqlx::query(r#"DELETE FROM "ApiTokens" WHERE "Namespace" = $1"#)
        .bind(&ns)
        .execute(&mut *tx)
        .await?;

    let prefix = format!("{ns}/");
    sqlx::query(
        r#"DELETE FROM "AccessRules"
           WHERE "Target" = $1 OR left("Target", length($2)) = $2"#,
    )
    .bind(&ns)
    .bind(&prefix)
    .execute(&mut *tx)
    .await?;

    if !used {
        sqlx::query(r#"DELETE FROM "Publishers" WHERE "Namespace" = $1"#)
            .bind(&ns)
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query(
            r#"INSERT INTO "AccessRules" ("Target", "Visibility", "Teams", "Groups", "UpdatedBy", "UpdatedAt")
               VALUES ($1, 'Private', ARRAY[]::text[], ARRAY[]::text[], $2, now())"#,
        )
        .bind(&ns)
        .bind(&user.account)
        .execute(&mut *tx)
        .await?;
    }

    let detail = if used {
        Some(format!("revoked {package_count} packages"))
    } else {
        None
    };
    db::audit(
        &mut tx,
        &user.account,
        "team.delete",
        &ns,
        detail.as_deref(),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v2/directory?q=...`
pub(super) async fn directory(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Query(query): Query<DirectoryQuery>,
) -> Result<Json<DirectoryView>> {
    let text = query.q.as_deref().unwrap_or("").trim();
    if text.is_empty() {
        return Ok(Json(DirectoryView {
            people: Vec::new(),
            teams: Vec::new(),
        }));
    }

    let escaped = text
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    let pattern = format!("%{escaped}%");

    let people_rows: Vec<(String, String)> = sqlx::query_as(
        r#"SELECT "Account", "DisplayName"
           FROM "Users"
           WHERE "LastSeenAt" IS NOT NULL
             AND ("Account" ILIKE $1 ESCAPE '\' OR "DisplayName" ILIKE $1 ESCAPE '\')
           ORDER BY "DisplayName"
           LIMIT $2"#,
    )
    .bind(&pattern)
    .bind(MAX_DIRECTORY_RESULTS)
    .fetch_all(&state.db)
    .await?;

    let people = people_rows
        .into_iter()
        .map(|(account, display_name)| PersonView {
            account,
            display_name,
        })
        .collect();

    let team_rows: Vec<(String, String)> = sqlx::query_as(
        r#"SELECT p."Namespace", p."DisplayName"
           FROM "Publishers" p
           WHERE p."Kind" = 'Team'
             AND EXISTS (SELECT 1 FROM "TeamMembers" m WHERE m."Namespace" = p."Namespace")
             AND (p."Namespace" ILIKE $1 ESCAPE '\' OR p."DisplayName" ILIKE $1 ESCAPE '\')
           ORDER BY p."Namespace""#,
    )
    .bind(&pattern)
    .fetch_all(&state.db)
    .await?;

    let view = View::load(&state, &user).await?;
    let teams = team_rows
        .into_iter()
        .filter(|(ns, _)| view.can_see(ns, None))
        .take(MAX_DIRECTORY_RESULTS as usize)
        .map(|(namespace, display_name)| TeamRef {
            namespace,
            display_name,
        })
        .collect();

    Ok(Json(DirectoryView { people, teams }))
}

async fn load_team_view(state: &AppState, user: &Identity, ns: &str) -> Result<TeamView> {
    let team = find_team(&state.db, ns).await?;
    let member_rows: Vec<(String, String, String, DateTime<Utc>)> = sqlx::query_as(
        r#"SELECT u."Account", u."DisplayName", m."Role", m."JoinedAt"
           FROM "TeamMembers" m
           JOIN "Users" u ON u."Id" = m."UserId"
           WHERE m."Namespace" = $1
           ORDER BY m."JoinedAt""#,
    )
    .bind(ns)
    .fetch_all(&state.db)
    .await?;

    let group_rows: Vec<(String, String, String, DateTime<Utc>)> = sqlx::query_as(
        r#"SELECT "Group", "Role", "AddedBy", "AddedAt"
           FROM "TeamGroupBindings"
           WHERE "Namespace" = $1
           ORDER BY "Group""#,
    )
    .bind(ns)
    .fetch_all(&state.db)
    .await?;

    let oidc_publishers = if user.is_team_owner(ns) {
        let rows: Vec<(String, String, DateTime<Utc>)> = sqlx::query_as(
            r#"SELECT "Subject", "AddedBy", "AddedAt"
               FROM "NamespacePublishers"
               WHERE "Namespace" = $1
               ORDER BY "Subject""#,
        )
        .bind(ns)
        .fetch_all(&state.db)
        .await?;
        rows.into_iter()
            .map(|(subject, added_by, added_at)| OidcPublisherView {
                subject,
                added_by,
                added_at,
            })
            .collect()
    } else {
        Vec::new()
    };

    let rules = load_rules(&state.db).await?;
    let role = user
        .teams
        .iter()
        .find(|t| t.namespace == ns)
        .map(|t| t.role.to_ascii_lowercase())
        .unwrap_or_else(|| "admin".to_string());
    let starter_kit = team
        .starter_kit_namespace
        .zip(team.starter_kit_bundle_id)
        .map(|(kns, kid)| format!("{kns}/{kid}"));

    let directory_linked = !group_rows.is_empty();
    let verified = team.admin_verified_at.is_some()
        && team
            .admin_verification_expires_at
            .is_none_or(|exp| exp > Utc::now());

    Ok(TeamView {
        namespace: ns.to_string(),
        display_name: team.display_name,
        visibility: visibility_of(&rules, ns),
        role,
        directory_linked,
        verified,
        verified_by: team.admin_verified_by,
        verified_at: team.admin_verified_at,
        verification_note: team.admin_verification_note,
        verification_expires_at: team.admin_verification_expires_at,
        members: member_rows
            .into_iter()
            .map(|(account, display_name, role, joined_at)| TeamMemberView {
                account,
                display_name,
                role: role.to_ascii_lowercase(),
                joined_at,
            })
            .collect(),
        groups: group_rows
            .into_iter()
            .map(|(group, role, added_by, added_at)| TeamGroupView {
                group,
                role: role.to_ascii_lowercase(),
                added_by,
                added_at,
            })
            .collect(),
        oidc_publishers,
        starter_kit,
    })
}

async fn find_team(db: &PgPool, ns: &str) -> Result<TeamRow> {
    #[derive(sqlx::FromRow)]
    struct Row {
        display_name: String,
        starter_kit_namespace: Option<String>,
        starter_kit_bundle_id: Option<String>,
        admin_verified_at: Option<DateTime<Utc>>,
        admin_verified_by: Option<String>,
        admin_verification_note: Option<String>,
        admin_verification_expires_at: Option<DateTime<Utc>>,
    }

    let row: Option<Row> = sqlx::query_as(
        r#"SELECT "DisplayName" AS display_name,
                  "StarterKitNamespace" AS starter_kit_namespace,
                  "StarterKitBundleId" AS starter_kit_bundle_id,
                  "AdminVerifiedAt" AS admin_verified_at,
                  "AdminVerifiedBy" AS admin_verified_by,
                  "AdminVerificationNote" AS admin_verification_note,
                  "AdminVerificationExpiresAt" AS admin_verification_expires_at
           FROM "Publishers"
           WHERE "Namespace" = $1 AND "Kind" = 'Team'"#,
    )
    .bind(ns)
    .fetch_optional(db)
    .await?;

    row.map(|r| TeamRow {
        display_name: r.display_name,
        starter_kit_namespace: r.starter_kit_namespace,
        starter_kit_bundle_id: r.starter_kit_bundle_id,
        admin_verified_at: r.admin_verified_at,
        admin_verified_by: r.admin_verified_by,
        admin_verification_note: r.admin_verification_note,
        admin_verification_expires_at: r.admin_verification_expires_at,
    })
    .ok_or_else(|| Error::not_found(&format!("The team {ns}")))
}

async fn owned_team(db: &PgPool, user: &Identity, ns: &str) -> Result<TeamRow> {
    if !user.in_team(ns) && !user.is_admin {
        return Err(Error::not_found(&format!("The team {ns}")));
    }
    let team = find_team(db, ns).await?;
    if !user.is_team_owner(ns) {
        return Err(Error::forbidden(format!(
            "Only the owners of {} can do that.",
            team.display_name
        )));
    }
    Ok(team)
}

fn parse_role(role: Option<&str>, fallback: &'static str) -> Result<&'static str> {
    let trimmed = role.unwrap_or("").trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "" => Ok(fallback),
        "owner" => Ok("Owner"),
        "publisher" => Ok("Publisher"),
        "member" => Ok("Member"),
        other => Err(Error::invalid(format!(
            "A role is owner, publisher, or member, not {other}."
        ))),
    }
}

fn require_an_owner(members: &[(i32, String)]) -> Result<()> {
    if !members.iter().any(|(_, role)| role == "Owner") {
        return Err(Error::conflict(
            "A team needs an owner. Make someone else an owner first.",
        ));
    }
    Ok(())
}

fn visibility_of(rules: &HashMap<String, Rule>, ns: &str) -> Visibility {
    if effective(rules, ns, None).0 {
        Visibility::Private
    } else {
        Visibility::Public
    }
}

fn validate_display_name(requested: Option<&str>) -> Result<&str> {
    let name = requested.unwrap_or("").trim();
    let len = name.chars().count();
    if len == 0 || len > 120 {
        return Err(Error::invalid("A team's name is 1 to 120 characters."));
    }
    Ok(name)
}
