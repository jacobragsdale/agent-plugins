use std::collections::{HashMap, HashSet};

use axum::extract::{Path, State};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;

use super::{
    effective, load_rules, not_owner, valid_namespace, valid_package_id, PersonView, Rule, TeamRef,
    Visibility, MAX_ENTRIES, MAX_ENTRY_LENGTH,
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
    Ok(super::rule_needs_review(&rules, ns, item_id))
}

/// Checks whether `user` is allowed to modify access rules or group grants for `ns`.
pub async fn check_may_set_groups(state: &AppState, user: &Identity, ns: &str) -> Result<()> {
    check_may_set(state, user, ns).await
}

/// Validates and deduplicates a list of security group names.
pub fn clean_groups(groups: Vec<String>) -> Result<Vec<String>> {
    clean_entries(Some(groups), "groups")
}

/// Sets a package's visibility and/or merges security group grants as part of a publish;
/// runs on the caller's transaction connection.
pub async fn apply_publish_access(
    conn: &mut PgConnection,
    target: &str,
    visibility: Option<&str>,
    add_groups: &[String],
    account: &str,
) -> Result<()> {
    if visibility.is_none() && add_groups.is_empty() {
        return Ok(());
    }
    let parsed_vis = match visibility {
        Some(v) => Some(Visibility::parse_input(v)?),
        None => None,
    };
    let existing: Option<(String, Vec<String>)> =
        sqlx::query_as(r#"SELECT "Visibility", "Groups" FROM "AccessRules" WHERE "Target" = $1"#)
            .bind(target)
            .fetch_optional(&mut *conn)
            .await?;

    let mut merged_groups: Vec<String> = existing
        .as_ref()
        .map(|(_, g)| g.clone())
        .unwrap_or_default();
    for g in add_groups {
        if !merged_groups.iter().any(|cur| cur.eq_ignore_ascii_case(g)) {
            merged_groups.push(g.clone());
        }
    }
    if merged_groups.len() > MAX_ENTRIES {
        return Err(Error::invalid(format!(
            "List at most {MAX_ENTRIES} entries in groups."
        )));
    }

    let detail_suffix = if add_groups.is_empty() {
        ""
    } else {
        " with groups"
    };
    match existing {
        None => {
            let vis = parsed_vis.unwrap_or(if !merged_groups.is_empty() {
                Visibility::Private
            } else {
                Visibility::Inherit
            });
            if vis == Visibility::Inherit && merged_groups.is_empty() {
                return Ok(());
            }
            sqlx::query(
                r#"INSERT INTO "AccessRules" ("Target", "Visibility", "Teams", "Groups", "UpdatedBy", "UpdatedAt")
                   VALUES ($1, $2, ARRAY[]::text[], $3, $4, now())"#,
            )
            .bind(target)
            .bind(vis.as_db())
            .bind(&merged_groups)
            .bind(account)
            .execute(&mut *conn)
            .await?;
            db::audit(
                conn,
                account,
                "access.set",
                target,
                Some(&format!(
                    "visibility {} on publish{detail_suffix}",
                    vis.as_wire()
                )),
            )
            .await?;
        }
        Some((cur_vis, _)) => {
            let vis = parsed_vis.unwrap_or_else(|| Visibility::from_db(&cur_vis));
            sqlx::query(
                r#"UPDATE "AccessRules"
                   SET "Visibility" = $2, "Groups" = $3, "UpdatedBy" = $4, "UpdatedAt" = now()
                   WHERE "Target" = $1"#,
            )
            .bind(target)
            .bind(vis.as_db())
            .bind(&merged_groups)
            .bind(account)
            .execute(&mut *conn)
            .await?;
            db::audit(
                conn,
                account,
                "access.set",
                target,
                Some(&format!(
                    "visibility {} on publish{detail_suffix}",
                    vis.as_wire()
                )),
            )
            .await?;
        }
    }
    Ok(())
}

/// Sets a package's own visibility as part of a publish; runs on the caller's transaction connection.
pub async fn apply_visibility(
    conn: &mut PgConnection,
    target: &str,
    visibility: &str,
    account: &str,
) -> Result<()> {
    apply_publish_access(conn, target, Some(visibility), &[], account).await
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

    // Enforce the shared listing metadata floor whenever an access change widens
    // a personal-only package's reach (e.g. sharing a personal item with another
    // user, team, group, or making it public).
    let publisher_kind: Option<String> =
        sqlx::query_scalar(r#"SELECT "Kind" FROM "Publishers" WHERE "Namespace" = $1"#)
            .bind(ns)
            .fetch_optional(&mut *tx)
            .await?;
    if publisher_kind.as_deref() == Some("Personal") {
        let current_rules = load_rules(&state.db).await?;
        if let Some(item_id) = id {
            let was_personal_only = is_personal_only(&current_rules, ns, item_id);
            let will_be_shared = match visibility {
                Visibility::Public => true,
                Visibility::Private => {
                    !user_ids.is_empty() || !teams.is_empty() || !groups.is_empty()
                }
                Visibility::Inherit => {
                    !is_space_private_only(&current_rules, ns)
                        || !user_ids.is_empty()
                        || !teams.is_empty()
                        || !groups.is_empty()
                }
            };
            if was_personal_only && will_be_shared {
                check_package_shared_floor(&mut tx, ns, item_id).await?;
            }
        } else {
            let was_space_private_only = is_space_private_only(&current_rules, ns);
            let will_space_be_shared = visibility == Visibility::Public
                || !user_ids.is_empty()
                || !teams.is_empty()
                || !groups.is_empty();
            if was_space_private_only && will_space_be_shared {
                let pkg_ids: Vec<String> = sqlx::query_scalar(
                    r#"SELECT "PackageId" FROM "Packages" WHERE "Namespace" = $1 AND "RevokedAt" IS NULL"#,
                )
                .bind(ns)
                .fetch_all(&mut *tx)
                .await?;
                for pkg_id in pkg_ids {
                    let has_explicit_private = current_rules
                        .get(&format!("{ns}/{pkg_id}"))
                        .is_some_and(|r| r.visibility == Visibility::Private);
                    if !has_explicit_private {
                        check_package_shared_floor(&mut tx, ns, &pkg_id).await?;
                    }
                }
            }
        }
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

    // Invalidate pending publish plans bound to this target's prior access rules.
    if let Some(item_id) = id {
        crate::publish::plans::invalidate_for_package(&mut tx, ns, item_id).await?;
    } else {
        sqlx::query(
            r#"UPDATE "PublishPlans" SET "Status" = 'invalidated'
               WHERE "Namespace" = $1 AND "Status" = 'pending'"#,
        )
        .bind(ns)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    get_share_view(state, user, ns, id).await
}

fn is_space_private_only(rules: &HashMap<String, Rule>, ns: &str) -> bool {
    rules.get(ns).is_some_and(|r| {
        r.visibility == Visibility::Private
            && r.user_ids.is_empty()
            && r.teams.is_empty()
            && r.groups.is_empty()
    })
}

fn is_personal_only(rules: &HashMap<String, Rule>, ns: &str, item_id: &str) -> bool {
    let (is_private, lists) = effective(rules, ns, Some(item_id));
    is_private
        && lists
            .iter()
            .all(|r| r.user_ids.is_empty() && r.teams.is_empty() && r.groups.is_empty())
}

async fn check_package_shared_floor(
    conn: &mut PgConnection,
    ns: &str,
    package_id: &str,
) -> Result<()> {
    let row: Option<(i32, Option<serde_json::Value>)> = sqlx::query_as(
        r#"SELECT "Id", "ListingJson" FROM "Packages" WHERE "Namespace" = $1 AND "PackageId" = $2"#,
    )
    .bind(ns)
    .bind(package_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((pkg_row_id, pkg_listing)) = row else {
        // Bundles don't carry component discovery.yaml files.
        return Ok(());
    };
    let ver_row: Option<(
        Option<serde_json::Value>,
        Option<serde_json::Value>,
        Option<serde_json::Value>,
    )> = sqlx::query_as(
        r#"SELECT "SkillsJson", "McpServersJson", "ListingJson"
               FROM "PackageVersions"
               WHERE "PackageId" = $1 AND NOT "Yanked" AND "PurgedAt" IS NULL
               ORDER BY "PublishedAt" DESC
               LIMIT 1"#,
    )
    .bind(pkg_row_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((skills_json, mcp_json, ver_listing)) = ver_row else {
        return Ok(());
    };
    let issues = validate_stored_listing_for_shared(
        ns,
        package_id,
        skills_json.as_ref(),
        mcp_json.as_ref(),
        ver_listing.as_ref().or(pkg_listing.as_ref()),
    );
    if !issues.is_empty() {
        let first_msg = issues[0].message.clone();
        return Err(Error::invalid(format!(
            "Cannot widen access for {ns}/{package_id} until shared listing metadata is complete: {first_msg}"
        ))
        .with("errors", issues));
    }
    Ok(())
}

/// Evaluates stored listing facts against `AudienceFloor::Shared`, returning every missing field.
pub(crate) fn validate_stored_listing_for_shared(
    ns: &str,
    package_id: &str,
    skills_json: Option<&serde_json::Value>,
    mcp_json: Option<&serde_json::Value>,
    _pkg_listing: Option<&serde_json::Value>,
) -> Vec<agent_plugins_package::listing::ListingIssue> {
    use agent_plugins_package::listing::{
        normalize_and_validate_mcp_server, normalize_and_validate_skill, AudienceFloor,
        ComponentListingFile, IssueSeverity, ListingAudience, ListingBehavior, ListingDependencies,
        ListingDiscovery, NormalizedListing, ServerListingEntry, SkillFrontmatterDefaults,
        LISTING_SCHEMA_VERSION,
    };

    let target_label = format!("{ns}/{package_id}");
    let to_sidecar = |norm: &NormalizedListing| ComponentListingFile {
        version: LISTING_SCHEMA_VERSION,
        summary: norm.summary.clone(),
        category: norm.category.clone(),
        capabilities: (!norm.capabilities.is_empty()).then(|| norm.capabilities.clone()),
        systems: (!norm.systems.is_empty()).then(|| norm.systems.clone()),
        audience: (!norm.roles.is_empty()).then(|| ListingAudience {
            roles: norm.roles.clone(),
        }),
        discovery: Some(ListingDiscovery {
            aliases: Some(norm.aliases.clone()),
            examples: Some(norm.examples.clone()),
            negative_examples: Some(norm.negative_examples.clone()),
            prerequisites: norm
                .prerequisites_explicit
                .then(|| norm.prerequisites.clone()),
        }),
        dependencies: Some(ListingDependencies {
            required: norm
                .required_dependencies_explicit
                .then(|| norm.required_dependencies.clone()),
            optional: norm
                .optional_dependencies_explicit
                .then(|| norm.optional_dependencies.clone()),
        }),
        behavior: Some(ListingBehavior {
            side_effects: (!norm.declared_side_effects.is_empty())
                .then(|| norm.declared_side_effects.clone()),
            invocation: norm.declared_invocation,
        }),
    };

    let mut errors = Vec::new();
    let skills: Vec<crate::facts::SkillFacts> = skills_json
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    for skill in &skills {
        let listing_path = skill
            .listing
            .as_ref()
            .and_then(|l| l.source_file.clone())
            .unwrap_or_else(|| {
                format!(
                    "{}/discovery.yaml",
                    skill
                        .path
                        .as_deref()
                        .unwrap_or("skills")
                        .trim_end_matches('/')
                )
            });
        let sidecar = skill
            .listing
            .as_ref()
            .filter(|l| l.has_sidecar)
            .map(to_sidecar);
        let defaults = SkillFrontmatterDefaults {
            aliases: skill.aliases.clone().unwrap_or_default(),
            examples: skill.examples.clone().unwrap_or_default(),
            negative_examples: skill.negative_examples.clone().unwrap_or_default(),
            depends_on_mcp: skill.depends_on_mcp.clone().unwrap_or_default(),
            manual: skill.manual,
            has_scripts: skill.has_scripts,
        };
        let (_, _, issues) = normalize_and_validate_skill(
            &listing_path,
            &target_label,
            sidecar.as_ref(),
            &defaults,
            AudienceFloor::Shared,
            None,
        );
        errors.extend(
            issues
                .into_iter()
                .filter(|i| i.severity == IssueSeverity::Error),
        );
    }

    let servers = crate::facts::McpServerFacts::from_json(mcp_json);
    for server in &servers {
        let listing_path = server
            .listing
            .as_ref()
            .and_then(|l| l.source_file.clone())
            .unwrap_or_else(|| {
                agent_plugins_package::listing::mcp_listing_path(
                    server.path.as_deref().unwrap_or("mcp/server.json"),
                )
                .unwrap_or_else(|| format!("mcp/{}.discovery.yaml", server.name))
            });
        let sidecar = server
            .listing
            .as_ref()
            .filter(|l| l.has_sidecar)
            .map(|norm| {
                let mut entry: ServerListingEntry = to_sidecar(norm).into();
                if let Some(beh) = &mut entry.behavior {
                    beh.invocation = None;
                }
                entry
            });
        let env_names: Vec<String> = server.env.iter().map(|e| e.name.clone()).collect();
        let (_, _, issues) = normalize_and_validate_mcp_server(
            &listing_path,
            &target_label,
            &server.name,
            sidecar.as_ref(),
            &server.transport,
            server.url.as_deref(),
            server.auth.as_deref(),
            &env_names,
            AudienceFloor::Shared,
            None,
        );
        errors.extend(
            issues
                .into_iter()
                .filter(|i| i.severity == IssueSeverity::Error),
        );
    }
    errors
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
