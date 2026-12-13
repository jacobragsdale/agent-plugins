use std::collections::{HashMap, HashSet};

use axum::extract::{Path, State};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;

use super::{
    effective, load_rules, not_owner, notify, valid_namespace, valid_package_id, PersonView, Rule,
    TeamRef, Visibility, MAX_ENTRIES, MAX_ENTRY_LENGTH,
};
use crate::{auth, db, AppState, Error, Identity, Result};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ShareView {
    target: String,
    visibility: Visibility,
    effective: Visibility,
    users: Vec<PersonView>,
    teams: Vec<TeamRef>,
    groups: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct ShareRequest {
    visibility: Option<String>,
    users: Option<Vec<String>>,
    teams: Option<Vec<String>>,
    groups: Option<Vec<String>>,
}

/// Whether MCP review applies to `ns/id` (reads live state on `conn`, including uncommitted transaction writes).
pub async fn needs_review(conn: &mut PgConnection, ns: &str, id: &str) -> Result<bool> {
    let blocked_personal: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(
               SELECT 1
               FROM "Publishers" p
               JOIN "Blocks" b ON b."UserId" = p."OwnerUserId"
               WHERE p."Namespace" = $1 AND p."Kind" = 'Personal'
           )"#,
    )
    .bind(ns)
    .fetch_one(&mut *conn)
    .await?;

    if blocked_personal {
        return Ok(false);
    }

    let item_id = if id.is_empty() { None } else { Some(id) };
    let targets: Vec<String> = match item_id {
        Some(item) => vec![ns.to_string(), format!("{ns}/{item}")],
        None => vec![ns.to_string()],
    };

    let rows: Vec<(String, String, Vec<String>)> = sqlx::query_as(
        r#"SELECT "Target", "Visibility", "Groups"
           FROM "AccessRules"
           WHERE "Target" = ANY($1)"#,
    )
    .bind(&targets)
    .fetch_all(&mut *conn)
    .await?;

    let mut rules: HashMap<String, Rule> = HashMap::new();
    for (target, vis, groups) in rows {
        rules.insert(
            target,
            Rule {
                visibility: Visibility::from_db(&vis),
                user_ids: Vec::new(),
                teams: Vec::new(),
                groups,
            },
        );
    }
    let (is_private, lists) = effective(&rules, ns, item_id);
    Ok(!is_private || lists.iter().any(|r| !r.groups.is_empty()))
}

/// Sets a package's own visibility as part of a publish; runs on the caller's transaction connection.
pub async fn apply_visibility(
    conn: &mut PgConnection,
    target: &str,
    visibility: &str,
    account: &str,
) -> Result<()> {
    let vis = Visibility::parse_input(visibility)?;
    let exists: bool =
        sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "AccessRules" WHERE "Target" = $1)"#)
            .bind(target)
            .fetch_one(&mut *conn)
            .await?;

    if !exists {
        if vis == Visibility::Inherit {
            return Ok(());
        }
        sqlx::query(
            r#"INSERT INTO "AccessRules" ("Target", "Visibility", "Teams", "Groups", "UpdatedBy", "UpdatedAt")
               VALUES ($1, $2, ARRAY[]::text[], ARRAY[]::text[], $3, now())"#,
        )
        .bind(target)
        .bind(vis.as_db())
        .bind(account)
        .execute(&mut *conn)
        .await?;
    } else {
        sqlx::query(
            r#"UPDATE "AccessRules"
               SET "Visibility" = $2, "UpdatedBy" = $3, "UpdatedAt" = now()
               WHERE "Target" = $1"#,
        )
        .bind(target)
        .bind(vis.as_db())
        .bind(account)
        .execute(&mut *conn)
        .await?;
    }

    db::audit(
        conn,
        account,
        "access.set",
        target,
        Some(&format!("visibility {} on publish", vis.as_wire())),
    )
    .await?;
    Ok(())
}

/// `GET /api/v2/access/{ns}`
pub(super) async fn get_space(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(ns): Path<String>,
) -> Result<Json<ShareView>> {
    Ok(Json(get_share_view(&state, &user, &ns, None).await?))
}

/// `GET /api/v2/access/{ns}/{id}`
pub(super) async fn get_item(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, id)): Path<(String, String)>,
) -> Result<Json<ShareView>> {
    Ok(Json(get_share_view(&state, &user, &ns, Some(&id)).await?))
}

/// `PUT /api/v2/access/{ns}`
pub(super) async fn set_space(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path(ns): Path<String>,
    Json(req): Json<ShareRequest>,
) -> Result<Json<ShareView>> {
    Ok(Json(set_share(&state, &user, &ns, None, req).await?))
}

/// `PUT /api/v2/access/{ns}/{id}`
pub(super) async fn set_item(
    State(state): State<AppState>,
    Extension(user): Extension<Identity>,
    Path((ns, id)): Path<(String, String)>,
    Json(req): Json<ShareRequest>,
) -> Result<Json<ShareView>> {
    Ok(Json(set_share(&state, &user, &ns, Some(&id), req).await?))
}

async fn get_share_view(
    state: &AppState,
    user: &Identity,
    ns: &str,
    id: Option<&str>,
) -> Result<ShareView> {
    let target = validate_target(user, ns, id)?;
    let rules = load_rules(&state.db).await?;
    let rule = rules.get(&target);

    let user_ids = rule.map(|r| r.user_ids.as_slice()).unwrap_or(&[]);
    let people: Vec<PersonView> = if user_ids.is_empty() {
        Vec::new()
    } else {
        let rows: Vec<(String, String)> = sqlx::query_as(
            r#"SELECT "Account", "DisplayName"
               FROM "Users"
               WHERE "Id" = ANY($1)
               ORDER BY "DisplayName""#,
        )
        .bind(user_ids)
        .fetch_all(&state.db)
        .await?;
        rows.into_iter()
            .map(|(account, display_name)| PersonView {
                account,
                display_name,
            })
            .collect()
    };

    let team_ids = rule.map(|r| r.teams.as_slice()).unwrap_or(&[]);
    let teams: Vec<TeamRef> = if team_ids.is_empty() {
        Vec::new()
    } else {
        let rows: Vec<(String, String)> = sqlx::query_as(
            r#"SELECT "Namespace", "DisplayName"
               FROM "Publishers"
               WHERE "Namespace" = ANY($1)"#,
        )
        .bind(team_ids)
        .fetch_all(&state.db)
        .await?;
        let names: HashMap<String, String> = rows.into_iter().collect();
        team_ids
            .iter()
            .map(|team| TeamRef {
                namespace: team.clone(),
                display_name: names.get(team).cloned().unwrap_or_else(|| team.clone()),
            })
            .collect()
    };

    let default_vis = if id.is_none() {
        Visibility::Public
    } else {
        Visibility::Inherit
    };
    let is_private = effective(&rules, ns, id).0;

    Ok(ShareView {
        target,
        visibility: rule.map(|r| r.visibility).unwrap_or(default_vis),
        effective: if is_private {
            Visibility::Private
        } else {
            Visibility::Public
        },
        users: people,
        teams,
        groups: rule.map(|r| r.groups.clone()).unwrap_or_default(),
    })
}

async fn set_share(
    state: &AppState,
    user: &Identity,
    ns: &str,
    id: Option<&str>,
    req: ShareRequest,
) -> Result<ShareView> {
    let target = validate_target(user, ns, id)?;
    check_may_set(state, user, ns).await?;
    if let Some(item_id) = id {
        let exists: bool = sqlx::query_scalar(
            r#"SELECT EXISTS(SELECT 1 FROM "Packages" WHERE "Namespace" = $1 AND "PackageId" = $2)
                   OR EXISTS(SELECT 1 FROM "Bundles" WHERE "Namespace" = $1 AND "BundleId" = $2)"#,
        )
        .bind(ns)
        .bind(item_id)
        .fetch_one(&state.db)
        .await?;
        if !exists {
            return Err(Error::not_found(&target));
        }
    }

    let accounts = clean_entries(req.users, "users")?;
    let teams = clean_entries(req.teams, "teams")?;
    let groups = clean_entries(req.groups, "groups")?;
    if accounts.len() + teams.len() + groups.len() > MAX_ENTRIES {
        return Err(Error::invalid(format!(
            "A share list holds at most {MAX_ENTRIES} entries."
        )));
    }

    if !teams.is_empty() {
        let known: Vec<String> = sqlx::query_scalar(
            r#"SELECT "Namespace"
               FROM "Publishers"
               WHERE "Namespace" = ANY($1) AND "Kind" = 'Team'"#,
        )
        .bind(&teams)
        .fetch_all(&state.db)
        .await?;
        let known_set: HashSet<&str> = known.iter().map(String::as_str).collect();
        let unknown: Vec<&str> = teams
            .iter()
            .map(String::as_str)
            .filter(|t| !known_set.contains(t))
            .collect();
        if !unknown.is_empty() {
            return Err(Error::invalid(format!(
                "There is no team called {}.",
                unknown.join(", ")
            )));
        }
    }

    let requested_vis = match req.visibility {
        Some(raw) => Some(Visibility::parse_input(&raw)?),
        None => None,
    };

    let mut tx = state.db.begin().await?;
    let mut user_ids = Vec::with_capacity(accounts.len());
    let mut seen_uids = HashSet::new();
    for account in &accounts {
        let uid = auth::user_id(&mut tx, account).await?;
        if seen_uids.insert(uid) {
            user_ids.push(uid);
        }
    }

    let empty = user_ids.is_empty() && teams.is_empty() && groups.is_empty();
    let default_vis = if id.is_none() {
        Visibility::Public
    } else {
        Visibility::Inherit
    };
    let visibility = requested_vis.unwrap_or(if !empty {
        Visibility::Private
    } else {
        default_vis
    });
    if id.is_none() && visibility == Visibility::Inherit {
        return Err(Error::invalid("A namespace is public or private."));
    }

    let before: Vec<i32> =
        sqlx::query_scalar(r#"SELECT "UserId" FROM "AccessRuleUsers" WHERE "Target" = $1"#)
            .bind(&target)
            .fetch_all(&mut *tx)
            .await?;
    let before_set: HashSet<i32> = before.iter().copied().collect();

    if empty && visibility == default_vis {
        sqlx::query(r#"DELETE FROM "AccessRules" WHERE "Target" = $1"#)
            .bind(&target)
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query(
            r#"INSERT INTO "AccessRules" ("Target", "Visibility", "Teams", "Groups", "UpdatedBy", "UpdatedAt")
               VALUES ($1, $2, $3, $4, $5, now())
               ON CONFLICT ("Target") DO UPDATE SET
                   "Visibility" = EXCLUDED."Visibility",
                   "Teams" = EXCLUDED."Teams",
                   "Groups" = EXCLUDED."Groups",
                   "UpdatedBy" = EXCLUDED."UpdatedBy",
                   "UpdatedAt" = EXCLUDED."UpdatedAt""#,
        )
        .bind(&target)
        .bind(visibility.as_db())
        .bind(&teams)
        .bind(&groups)
        .bind(&user.account)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            r#"DELETE FROM "AccessRuleUsers"
               WHERE "Target" = $1 AND NOT ("UserId" = ANY($2))"#,
        )
        .bind(&target)
        .bind(&user_ids)
        .execute(&mut *tx)
        .await?;

        for &uid in &user_ids {
            if !before_set.contains(&uid) {
                sqlx::query(
                    r#"INSERT INTO "AccessRuleUsers" ("Target", "UserId")
                       VALUES ($1, $2)
                       ON CONFLICT DO NOTHING"#,
                )
                .bind(&target)
                .bind(uid)
                .execute(&mut *tx)
                .await?;
            }
        }
    }

    let detail = format!(
        "{}; {} people, {} teams, {} groups",
        visibility.as_wire(),
        user_ids.len(),
        teams.len(),
        groups.len()
    );
    db::audit(&mut tx, &user.account, "access.set", &target, Some(&detail)).await?;

    let added: Vec<i32> = user_ids
        .iter()
        .copied()
        .filter(|uid| !before_set.contains(uid))
        .collect();
    if !added.is_empty() && visibility != Visibility::Public {
        let (name, link) = describe_target(&mut tx, ns, id).await?;
        let text = format!("{} shared {} with you.", user.display_name, name);
        notify(
            &mut tx,
            &added,
            user.user_id,
            "share.added",
            &text,
            link.as_deref(),
        )
        .await?;
    }

    tx.commit().await?;
    get_share_view(state, user, ns, id).await
}

async fn check_may_set(state: &AppState, user: &Identity, ns: &str) -> Result<()> {
    let publisher: Option<(String, String)> =
        sqlx::query_as(r#"SELECT "Kind", "DisplayName" FROM "Publishers" WHERE "Namespace" = $1"#)
            .bind(ns)
            .fetch_optional(&state.db)
            .await?;

    if let Some((kind, display_name)) = publisher {
        if kind == "Team" && !user.is_team_owner(ns) {
            return Err(Error::forbidden(format!(
                "Only the team's owners can change who sees {display_name}."
            )));
        }
    }
    Ok(())
}

async fn describe_target(
    conn: &mut PgConnection,
    ns: &str,
    id: Option<&str>,
) -> Result<(String, Option<String>)> {
    let Some(item_id) = id else {
        let space: Option<String> =
            sqlx::query_scalar(r#"SELECT "DisplayName" FROM "Publishers" WHERE "Namespace" = $1"#)
                .bind(ns)
                .fetch_optional(&mut *conn)
                .await?;
        let name = space
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| ns.to_string());
        return Ok((name, None));
    };

    let package: Option<String> = sqlx::query_scalar(
        r#"SELECT "Name" FROM "Packages" WHERE "Namespace" = $1 AND "PackageId" = $2"#,
    )
    .bind(ns)
    .bind(item_id)
    .fetch_optional(&mut *conn)
    .await?;

    if let Some(pkg_name) = package {
        return Ok((pkg_name, Some(format!("/p/{ns}/{item_id}"))));
    }

    let bundle: Option<String> = sqlx::query_scalar(
        r#"SELECT "Name" FROM "Bundles" WHERE "Namespace" = $1 AND "BundleId" = $2"#,
    )
    .bind(ns)
    .bind(item_id)
    .fetch_optional(&mut *conn)
    .await?;

    Ok((
        bundle.unwrap_or_else(|| item_id.to_string()),
        Some(format!("/b/{ns}/{item_id}")),
    ))
}

fn validate_target(user: &Identity, ns: &str, id: Option<&str>) -> Result<String> {
    if !valid_namespace(ns) {
        return Err(Error::invalid(format!("{ns} is not a valid namespace.")));
    }
    if let Some(item_id) = id {
        if !valid_package_id(item_id) {
            return Err(Error::invalid(format!(
                "{item_id} is not a valid package or bundle id."
            )));
        }
    }
    if !user.owns(ns) {
        return Err(not_owner(&user.account, ns));
    }
    Ok(match id {
        Some(item_id) => format!("{ns}/{item_id}"),
        None => ns.to_string(),
    })
}

fn clean_entries(entries: Option<Vec<String>>, field: &str) -> Result<Vec<String>> {
    let mut cleaned = Vec::new();
    let mut seen = HashSet::new();
    for entry in entries.unwrap_or_default() {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_lowercase();
        if seen.insert(lower) {
            if trimmed.chars().count() > MAX_ENTRY_LENGTH {
                return Err(Error::invalid(format!(
                    "Each entry in {field} is at most {MAX_ENTRY_LENGTH} characters."
                )));
            }
            cleaned.push(trimmed.to_string());
        }
    }
    Ok(cleaned)
}
