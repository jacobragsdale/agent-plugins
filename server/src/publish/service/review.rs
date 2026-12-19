use super::{find_version, package_cols, reviewed_version, version_cols, PackageRow, VersionRow};
use crate::publish::model::{
    blank, format_commas, trust_tier, McpServerFacts, PublicReview, ReviewRequest,
    APPROVAL_APPROVED, APPROVAL_NOT_REQUIRED, APPROVAL_PENDING, APPROVAL_REJECTED, MAX_REVIEW_NOTE,
};
use crate::{AppState, Error, Identity, Result};
use chrono::Utc;
use std::collections::HashMap;

/// Lists versions whose MCP servers wait for admin approval before audiences that need review get them,
/// oldest first.
pub async fn list_public_reviews(state: &AppState, user: &Identity) -> Result<Vec<PublicReview>> {
    if !user.is_admin {
        return Err(Error::forbidden("Admin access required."));
    }
    let packages: Vec<PackageRow> = sqlx::query_as(concat!(
        r#"SELECT "#,
        package_cols!(),
        r#" FROM "Packages"
           WHERE "RevokedAt" IS NULL
             AND EXISTS (
                 SELECT 1 FROM "PackageVersions" v
                 WHERE v."PackageId" = "Packages"."Id"
                   AND NOT v."Yanked"
                   AND v."McpApproval" = 'Pending'
             )"#
    ))
    .fetch_all(&state.db)
    .await?;

    if packages.is_empty() {
        return Ok(Vec::new());
    }

    let pkg_ids: Vec<i32> = packages.iter().map(|p| p.id).collect();
    let versions: Vec<VersionRow> = sqlx::query_as(concat!(
        r#"SELECT "#,
        version_cols!(),
        r#" FROM "PackageVersions"
           WHERE "PackageId" = ANY($1) AND NOT "Yanked""#
    ))
    .bind(&pkg_ids)
    .fetch_all(&state.db)
    .await?;

    let mut versions_by_pkg: HashMap<i32, Vec<VersionRow>> = HashMap::new();
    for ver in versions {
        versions_by_pkg.entry(ver.package_id).or_default().push(ver);
    }

    let rules = crate::access::load_rules(&state.db).await?;
    let active_counts: HashMap<_, _> = crate::access::active_counts(&state.db)
        .await?
        .into_iter()
        .collect();
    let allowed_domains = state.config.list("Mcp__AllowedRemoteDomains");

    let mut reviews = Vec::new();
    for pkg in &packages {
        if !crate::access::rule_needs_review(&rules, &pkg.namespace, Some(&pkg.package_id)) {
            continue;
        }
        let pkg_versions = versions_by_pkg
            .get(&pkg.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let live_ver = reviewed_version(pkg, pkg_versions).map(|v| v.version.clone());
        let canonical = format!("{}/{}", pkg.namespace, pkg.package_id);
        let audience = format_audience(&rules, &pkg.namespace, &pkg.package_id);
        let installed_base = i32::try_from(*active_counts.get(&canonical).unwrap_or(&0))
            .map_err(|_| Error::internal("Active user count exceeds the review contract."))?;

        for ver in pkg_versions
            .iter()
            .filter(|v| v.mcp_approval == APPROVAL_PENDING)
        {
            let servers = McpServerFacts::from_json(ver.mcp_servers_json.as_ref().map(|j| &j.0));
            let tier = trust_tier(&servers, &allowed_domains);
            let listing_val = ver
                .listing_json
                .as_ref()
                .or(pkg.listing_json.as_ref())
                .map(|j| &j.0);
            let side_effects = listing_val
                .and_then(|v| v.get("sideEffects"))
                .and_then(serde_json::Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let contradictions = servers
                .iter()
                .filter_map(|s| s.review.as_ref())
                .flat_map(|r| r.contradictions.iter().cloned())
                .collect();
            reviews.push(PublicReview {
                id: canonical.clone(),
                namespace: pkg.namespace.clone(),
                package_id: pkg.package_id.clone(),
                name: pkg.name.clone(),
                version: ver.version.clone(),
                live_version: live_ver.clone(),
                published_by: ver.published_by.clone(),
                published_at: ver.published_at,
                changelog: ver.changelog.clone(),
                component_kinds: ver.component_kinds.clone(),
                mcp_servers: servers,
                trust_tier: tier,
                audience: audience.clone(),
                installed_base,
                side_effects,
                contradictions,
            });
        }
    }

    reviews.sort_by_key(|r| r.published_at);
    Ok(reviews)
}

/// Admin approves or rejects one version's MCP servers, recording the decision in the audit log.
pub async fn decide_review(
    state: &AppState,
    user: &Identity,
    ns: &str,
    package_id: &str,
    request: ReviewRequest,
) -> Result<()> {
    if !user.is_admin {
        return Err(Error::forbidden("Admin access required."));
    }
    let approve = match request.decision.as_str() {
        "approve" => true,
        "reject" | "decline" => false,
        _ => return Err(Error::invalid("The decision is approve or reject.")),
    };
    let version_text = match request.version.as_deref() {
        Some(v) if !v.is_empty() => v,
        _ => {
            return Err(Error::invalid(
                "Name the version you reviewed; an approval covers that version only.",
            ))
        }
    };
    let note = blank(request.note.as_deref());
    if !approve && note.is_none() {
        return Err(Error::invalid(
            "Say why the MCP servers may not reach everyone yet; the publishers see the note.",
        ));
    }
    if let Some(ref text) = note {
        let len = text.chars().count();
        if len > MAX_REVIEW_NOTE {
            return Err(Error::invalid(format!(
                "A review note is at most {} characters; this one has {}.",
                format_commas(MAX_REVIEW_NOTE),
                format_commas(len)
            )));
        }
    }

    let mut tx = state.db.begin().await?;
    crate::db::lock(&mut tx, ns).await?;
    let (pkg, versions, target_idx) = find_version(&mut tx, ns, package_id, version_text).await?;
    let ver = &versions[target_idx];
    if ver.mcp_approval == APPROVAL_NOT_REQUIRED {
        return Err(Error::not_found(&format!(
            "An MCP server in {ns}/{package_id} {version_text}"
        )));
    }

    let now = Utc::now();
    let new_approval = if approve {
        APPROVAL_APPROVED
    } else {
        APPROVAL_REJECTED
    };
    sqlx::query(
        r#"UPDATE "PackageVersions"
           SET "McpApproval" = $1, "McpReviewedBy" = $2, "McpReviewedAt" = $3, "McpReviewNote" = $4
           WHERE "Id" = $5"#,
    )
    .bind(new_approval)
    .bind(&user.account)
    .bind(now)
    .bind(&note)
    .bind(ver.id)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r#"INSERT INTO "ApprovalRecords" ("PackageId", "Version", "ListingRevision", "Scope", "Decision", "Reviewer", "Evidence", "CreatedAt")
           VALUES ($1, $2, $3, 'mcp', $4, $5, $6, $7)"#,
    )
    .bind(pkg.id)
    .bind(&ver.version)
    .bind(ver.listing_revision)
    .bind(if approve { "approved" } else { "rejected" })
    .bind(&user.account)
    .bind(&note)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let canonical_id = format!("{ns}/{package_id}");
    let audit_detail = match &note {
        Some(n) => format!("{}: {n}", ver.version),
        None => ver.version.clone(),
    };
    crate::db::audit(
        &mut tx,
        &user.account,
        if approve {
            "review.approve"
        } else {
            "review.reject"
        },
        &canonical_id,
        Some(&audit_detail),
    )
    .await?;

    tx.commit().await?;
    tracing::info!(
        account = %user.account,
        decision = if approve { "approved" } else { "rejected" },
        package = %canonical_id,
        version = %ver.version,
        "Recorded MCP review decision"
    );
    Ok(())
}

fn format_audience(rules: &HashMap<String, crate::access::Rule>, ns: &str, id: &str) -> String {
    let (is_private, lists) = crate::access::effective(rules, ns, Some(id));
    if !is_private {
        return "Everyone".to_string();
    }
    let people: usize = lists.iter().map(|r| r.user_ids.len()).sum();
    let teams: usize = lists.iter().map(|r| r.teams.len()).sum();
    let groups: usize = lists.iter().map(|r| r.groups.len()).sum();
    let mut parts = Vec::new();
    if people > 0 {
        parts.push(if people == 1 {
            "1 person".to_string()
        } else {
            format!("{people} people")
        });
    }
    if teams > 0 {
        parts.push(if teams == 1 {
            "1 team".to_string()
        } else {
            format!("{teams} teams")
        });
    }
    if groups > 0 {
        parts.push(if groups == 1 {
            "1 AD group".to_string()
        } else {
            format!("{groups} AD groups")
        });
    }
    if parts.is_empty() {
        "Private: its team only".to_string()
    } else {
        format!("Private: {}", parts.join(", "))
    }
}
