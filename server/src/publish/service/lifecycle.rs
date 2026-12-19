use super::{
    compute_listing, find_version, latest_version, load_package, load_package_with_versions,
};
use crate::publish::bindings::{
    load_active_binding_by_id, normalize_ref, normalize_repo_url, normalize_source_root,
};
use crate::publish::model::{
    blank, check_owner, is_valid_replacement, AdoptGitRequest, DeprecationRequest,
};
use crate::publish::plans;
use crate::{AppState, Error, Identity, Result};
use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool};

/// Withdraws or restores a version.
pub async fn set_yanked(
    state: &AppState,
    user: &Identity,
    ns: &str,
    package_id: &str,
    version_text: &str,
    yanked: bool,
) -> Result<()> {
    check_owner(user, ns)?;
    let mut tx = state.db.begin().await?;
    crate::db::lock(&mut tx, ns).await?;
    let (pkg, mut versions, target_idx) =
        find_version(&mut tx, ns, package_id, version_text).await?;
    if !yanked && versions[target_idx].purged_at.is_some() {
        return Err(Error::conflict(format!(
            "{ns}/{package_id} {} was purged, so it can't come back. Publish a new version.",
            versions[target_idx].version
        )));
    }
    if versions[target_idx].yanked != yanked {
        let now = Utc::now();
        let target_id = versions[target_idx].id;
        let target_ver = versions[target_idx].version.clone();
        versions[target_idx].yanked = yanked;

        sqlx::query(r#"UPDATE "PackageVersions" SET "Yanked" = $1 WHERE "Id" = $2"#)
            .bind(yanked)
            .bind(target_id)
            .execute(&mut *tx)
            .await?;

        if let Some(live) = latest_version(&pkg, &versions) {
            let (name, desc, tags) = compute_listing(&pkg, live);
            sqlx::query(
                r#"UPDATE "Packages" SET "Name" = $1, "Description" = $2, "Tags" = $3, "UpdatedAt" = $4 WHERE "Id" = $5"#,
            )
            .bind(&name)
            .bind(&desc)
            .bind(&tags)
            .bind(now)
            .bind(pkg.id)
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query(r#"UPDATE "Packages" SET "UpdatedAt" = $1 WHERE "Id" = $2"#)
                .bind(now)
                .bind(pkg.id)
                .execute(&mut *tx)
                .await?;
        }

        let canonical_id = format!("{ns}/{package_id}");
        crate::db::audit(
            &mut tx,
            &user.account,
            if yanked { "yank" } else { "unyank" },
            &canonical_id,
            Some(&target_ver),
        )
        .await?;
        tracing::info!(
            account = %user.account,
            action = if yanked { "withdrew" } else { "restored" },
            package = %canonical_id,
            version = %target_ver,
            "Updated yanked state"
        );
    }
    tx.commit().await?;
    Ok(())
}

/// Withdraws every version of a package removed from its repository (`publish-repo --prune`).
pub async fn archive_package(
    state: &AppState,
    user: &Identity,
    ns: &str,
    package_id: &str,
) -> Result<()> {
    let mut tx = state.db.begin().await?;
    crate::db::lock(&mut tx, ns).await?;
    let pkg_id: i32 = sqlx::query_scalar(
        r#"SELECT "Id" FROM "Packages" WHERE "Namespace" = $1 AND "PackageId" = $2"#,
    )
    .bind(ns)
    .bind(package_id)
    .fetch_one(&mut *tx)
    .await?;
    let now = Utc::now();
    sqlx::query(r#"UPDATE "PackageVersions" SET "Yanked" = true WHERE "PackageId" = $1"#)
        .bind(pkg_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(r#"UPDATE "Packages" SET "UpdatedAt" = $1 WHERE "Id" = $2"#)
        .bind(now)
        .bind(pkg_id)
        .execute(&mut *tx)
        .await?;
    crate::db::audit(
        &mut tx,
        &user.account,
        "archive",
        &format!("{ns}/{package_id}"),
        Some("removed from its repository"),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Pulls a package from every PC, or puts it back. Team owners (or namespace owner) and admins only.
pub async fn set_revoked(
    state: &AppState,
    user: &Identity,
    ns: &str,
    package_id: &str,
    revoked: bool,
) -> Result<()> {
    check_manager(&state.db, user, ns).await?;
    let mut tx = state.db.begin().await?;
    crate::db::lock(&mut tx, ns).await?;
    let pkg = load_package(&mut tx, ns, package_id)
        .await?
        .ok_or_else(|| Error::not_found(&format!("The package {ns}/{package_id}")))?;
    if !revoked && pkg.revoked_by_admin && !user.is_admin {
        return Err(Error::forbidden(
            "An admin removed this package from every PC, so only an admin can restore it.",
        ));
    }

    let admin_takes_over =
        revoked && user.is_admin && pkg.revoked_at.is_some() && !pkg.revoked_by_admin;
    if (pkg.revoked_at.is_some() != revoked) || admin_takes_over {
        let now = Utc::now();
        let revoked_at = revoked.then_some(now);
        let revoked_by = revoked.then_some(user.account.as_str());
        let revoked_by_admin = revoked && user.is_admin;
        sqlx::query(
            r#"UPDATE "Packages"
               SET "RevokedAt" = $1, "RevokedBy" = $2, "RevokedByAdmin" = $3, "UpdatedAt" = $4
               WHERE "Id" = $5"#,
        )
        .bind(revoked_at)
        .bind(revoked_by)
        .bind(revoked_by_admin)
        .bind(now)
        .bind(pkg.id)
        .execute(&mut *tx)
        .await?;

        let canonical_id = format!("{ns}/{package_id}");
        crate::db::audit(
            &mut tx,
            &user.account,
            if revoked { "revoke" } else { "restore" },
            &canonical_id,
            None,
        )
        .await?;

        tracing::info!(
            account = %user.account,
            action = if revoked { "revoked" } else { "restored" },
            package = %canonical_id,
            "Updated revoked state"
        );
    }

    tx.commit().await?;
    Ok(())
}

/// Marks a package deprecated with optional replacement/message, or clears deprecation when `None`.
pub async fn set_deprecation(
    state: &AppState,
    user: &Identity,
    ns: &str,
    package_id: &str,
    request: Option<DeprecationRequest>,
) -> Result<()> {
    check_owner(user, ns)?;
    let (deprecating, replaced_by, message) = match request {
        Some(req) => {
            let replaced = blank(req.replaced_by.as_deref());
            let msg = blank(req.message.as_deref());
            if let Some(ref replacement) = replaced {
                if !is_valid_replacement(replacement) {
                    return Err(Error::invalid(format!(
                        "The replacement is a package id like data-team/warehouse, not {replacement}."
                    )));
                }
            }
            if let Some(ref m) = msg {
                if m.chars().count() > 1024 {
                    return Err(Error::invalid(
                        "A deprecation message is at most 1,024 characters.",
                    ));
                }
            }
            (true, replaced, msg)
        }
        None => (false, None, None),
    };

    let mut tx = state.db.begin().await?;
    crate::db::lock(&mut tx, ns).await?;
    let pkg = load_package(&mut tx, ns, package_id)
        .await?
        .ok_or_else(|| Error::not_found(&format!("The package {ns}/{package_id}")))?;
    let now = Utc::now();
    if deprecating {
        sqlx::query(
            r#"UPDATE "Packages"
               SET "DeprecatedAt" = COALESCE("DeprecatedAt", $1),
                   "DeprecatedReplacedBy" = $2,
                   "DeprecationMessage" = $3,
                   "UpdatedAt" = $1
               WHERE "Id" = $4"#,
        )
        .bind(now)
        .bind(&replaced_by)
        .bind(&message)
        .bind(pkg.id)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query(
            r#"UPDATE "Packages"
               SET "DeprecatedAt" = NULL,
                   "DeprecatedReplacedBy" = NULL,
                   "DeprecationMessage" = NULL,
                   "UpdatedAt" = $1
               WHERE "Id" = $2"#,
        )
        .bind(now)
        .bind(pkg.id)
        .execute(&mut *tx)
        .await?;
    }

    crate::db::audit(
        &mut tx,
        &user.account,
        if deprecating {
            "deprecate"
        } else {
            "undeprecate"
        },
        &format!("{ns}/{package_id}"),
        replaced_by.as_deref(),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Owner-approved adoption: binds a direct or detached package to a Git repository/binding
/// while preserving version history, access rules, and installs.
pub async fn adopt_git(
    state: &AppState,
    user: &Identity,
    ns: &str,
    package_id: &str,
    request: AdoptGitRequest,
) -> Result<()> {
    user.person()?;
    check_manager(&state.db, user, ns).await?;
    let (binding_id, repo_url, branch, source_root) = if let Some(bid) = request.binding_id {
        let binding = load_active_binding_by_id(&state.db, bid)
            .await?
            .filter(|b| b.namespace == ns)
            .ok_or_else(|| Error::not_found(&format!("Repository binding {bid} in {ns}")))?;
        (
            Some(binding.id),
            normalize_repo_url(&binding.repo_url),
            normalize_ref(&binding.protected_ref),
            binding.source_root,
        )
    } else {
        let raw_url = request
            .source_repo_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                Error::invalid("Provide either `bindingId` or `sourceRepoUrl` to adopt into Git.")
            })?;
        let repo_url = normalize_repo_url(raw_url);
        let branch = request
            .source_branch
            .as_deref()
            .map(normalize_ref)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "main".to_string());
        let source_root = normalize_source_root(request.source_root.as_deref())?;
        (None, repo_url, branch, source_root)
    };

    let mut tx = state.db.begin().await?;
    crate::db::lock(&mut tx, ns).await?;
    let (pkg, versions) = load_package_with_versions(&mut tx, ns, package_id)
        .await?
        .ok_or_else(|| Error::not_found(&format!("The package {ns}/{package_id}")))?;
    let now = Utc::now();
    sqlx::query(
        r#"UPDATE "Packages"
           SET "ManagedByGit" = true,
               "SourceBindingId" = $1,
               "DetachedAt" = NULL,
               "DetachedFromRepoUrl" = NULL,
               "UpdatedAt" = $2
           WHERE "Id" = $3"#,
    )
    .bind(binding_id)
    .bind(now)
    .bind(pkg.id)
    .execute(&mut *tx)
    .await?;

    // Record the adopted source on the newest version so provenance collision checks match immediately.
    if let Some(live) = latest_version(&pkg, &versions) {
        sqlx::query(
            r#"UPDATE "PackageVersions"
               SET "SourceRepoUrl" = $1, "SourceBranch" = $2, "SourceRoot" = $3, "ManagedByGit" = true
               WHERE "Id" = $4"#,
        )
        .bind(&repo_url)
        .bind(&branch)
        .bind(&source_root)
        .bind(live.id)
        .execute(&mut *tx)
        .await?;
    }

    plans::invalidate_for_package(&mut tx, ns, package_id).await?;
    crate::db::audit(
        &mut tx,
        &user.account,
        "git.adopt",
        &format!("{ns}/{package_id}"),
        Some(&format!("{repo_url} ({branch}:{source_root})")),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Takes a Git-managed package off Git so manual publishes work again, invalidates outstanding
/// previews, and prevents the old pipeline from silently reclaiming it without fresh adoption.
pub async fn detach_git(
    state: &AppState,
    user: &Identity,
    ns: &str,
    package_id: &str,
) -> Result<()> {
    check_manager(&state.db, user, ns).await?;
    let mut tx = state.db.begin().await?;
    crate::db::lock(&mut tx, ns).await?;
    let (pkg, versions) = load_package_with_versions(&mut tx, ns, package_id)
        .await?
        .ok_or_else(|| Error::not_found(&format!("The package {ns}/{package_id}")))?;
    if pkg.managed_by_git {
        let now = Utc::now();
        let prev_repo = latest_version(&pkg, &versions).and_then(|v| v.source_repo_url.clone());
        sqlx::query(
            r#"UPDATE "Packages"
               SET "ManagedByGit" = false,
                   "SourceBindingId" = NULL,
                   "DetachedAt" = $1,
                   "DetachedFromRepoUrl" = $2,
                   "UpdatedAt" = $1
               WHERE "Id" = $3"#,
        )
        .bind(now)
        .bind(&prev_repo)
        .bind(pkg.id)
        .execute(&mut *tx)
        .await?;
        plans::invalidate_for_package(&mut tx, ns, package_id).await?;
        crate::db::audit(
            &mut tx,
            &user.account,
            "git.detach",
            &format!("{ns}/{package_id}"),
            prev_repo.as_deref(),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Deletes a package and frees its ID. Managers may while nobody ever installed it and no report is open; admins always.
pub async fn delete_package(
    state: &AppState,
    user: &Identity,
    ns: &str,
    package_id: &str,
) -> Result<()> {
    check_manager(&state.db, user, ns).await?;
    let target = format!("{ns}/{package_id}");
    let mut tx = state.db.begin().await?;
    crate::db::lock(&mut tx, ns).await?;
    let (pkg, versions) = load_package_with_versions(&mut tx, ns, package_id)
        .await?
        .ok_or_else(|| Error::not_found(&format!("The package {ns}/{package_id}")))?;

    if pkg.revoked_by_admin && !user.is_admin {
        return Err(Error::forbidden(format!(
            "An admin removed {} from every PC. Ask the marketplace admins to delete it.",
            pkg.name
        )));
    }
    if !user.is_admin && ever_installed(&mut tx, &target, pkg.created_at).await? {
        return Err(Error::conflict(format!(
            "People have installed {}, so it can't be deleted. Use Remove from every PC instead.",
            pkg.name
        )));
    }
    if !user.is_admin {
        let open_report: bool = sqlx::query_scalar(
            r#"SELECT EXISTS(SELECT 1 FROM "Reports" WHERE "PackageId" = $1 AND "ResolvedAt" IS NULL)"#,
        )
        .bind(pkg.id)
        .fetch_one(&mut *tx)
        .await?;
        if open_report {
            return Err(Error::conflict(format!(
                "Someone reported a problem with {} that the marketplace admins haven't closed yet, so it can't be deleted. Ask the admins to look at the report.",
                pkg.name
            )));
        }
    }

    let paths: Vec<String> = versions
        .iter()
        .filter(|v| v.purged_at.is_none())
        .map(|v| v.storage_path.clone())
        .collect();
    let version_count = versions.len();

    sqlx::query(r#"DELETE FROM "Packages" WHERE "Id" = $1"#)
        .bind(pkg.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(r#"DELETE FROM "AccessRules" WHERE "Target" = $1"#)
        .bind(&target)
        .execute(&mut *tx)
        .await?;

    let bundles: Vec<(String, String, Vec<String>)> = sqlx::query_as(
        r#"SELECT "Namespace", "BundleId", "Members" FROM "Bundles" WHERE $1 = ANY("Members")"#,
    )
    .bind(&target)
    .fetch_all(&mut *tx)
    .await?;

    for (bundle_ns, bundle_id, members) in bundles {
        let remaining: Vec<String> = members.into_iter().filter(|m| m != &target).collect();
        if remaining.is_empty() {
            let bundle_canonical = format!("{bundle_ns}/{bundle_id}");
            sqlx::query(r#"DELETE FROM "Bundles" WHERE "Namespace" = $1 AND "BundleId" = $2"#)
                .bind(&bundle_ns)
                .bind(&bundle_id)
                .execute(&mut *tx)
                .await?;
            sqlx::query(r#"DELETE FROM "AccessRules" WHERE "Target" = $1"#)
                .bind(&bundle_canonical)
                .execute(&mut *tx)
                .await?;
            crate::db::audit(
                &mut tx,
                &user.account,
                "bundle.delete",
                &bundle_canonical,
                Some(&format!("its last package, {target}, was deleted")),
            )
            .await?;
        } else {
            sqlx::query(
                r#"UPDATE "Bundles" SET "Members" = $1 WHERE "Namespace" = $2 AND "BundleId" = $3"#,
            )
            .bind(&remaining)
            .bind(&bundle_ns)
            .bind(&bundle_id)
            .execute(&mut *tx)
            .await?;
        }
    }

    crate::db::audit(
        &mut tx,
        &user.account,
        "delete",
        &target,
        Some(&format!("{version_count} versions")),
    )
    .await?;
    tx.commit().await?;

    // Committed: run best-effort blob deletion in an uncancellable task so client disconnect
    // does not leave deleted package archives behind.
    let store = state.store.clone();
    let target_log = target.clone();
    let handle = tokio::spawn(async move {
        for path in paths {
            if let Err(err) = store.delete(&path).await {
                tracing::warn!(
                    package = %target_log,
                    path = %path,
                    problem = %err.title,
                    "Deleted package but left archive in package store"
                );
            }
        }
    });
    let _ = handle.await;
    Ok(())
}

/// Admin purges a version's stored archive permanently (e.g. leaked secret).
/// Marks purged in DB first, commits, then deletes from storage in an uncancellable task.
pub async fn purge_version(
    state: &AppState,
    user: &Identity,
    ns: &str,
    package_id: &str,
    version_text: &str,
) -> Result<()> {
    if !user.is_admin {
        return Err(Error::forbidden("Admin access required."));
    }
    let mut tx = state.db.begin().await?;
    crate::db::lock(&mut tx, ns).await?;
    let (pkg, mut versions, target_idx) =
        find_version(&mut tx, ns, package_id, version_text).await?;
    let storage_path = versions[target_idx].storage_path.clone();
    let target_ver = versions[target_idx].version.clone();
    let canonical_id = format!("{ns}/{package_id}");

    if versions[target_idx].purged_at.is_none() {
        let now = Utc::now();
        let target_id = versions[target_idx].id;
        versions[target_idx].yanked = true;
        versions[target_idx].purged_at = Some(now);

        sqlx::query(
            r#"UPDATE "PackageVersions"
               SET "Yanked" = true, "PurgedAt" = $1, "PurgedBy" = $2
               WHERE "Id" = $3"#,
        )
        .bind(now)
        .bind(&user.account)
        .bind(target_id)
        .execute(&mut *tx)
        .await?;

        if let Some(live) = latest_version(&pkg, &versions) {
            let (name, desc, tags) = compute_listing(&pkg, live);
            sqlx::query(
                r#"UPDATE "Packages" SET "Name" = $1, "Description" = $2, "Tags" = $3, "UpdatedAt" = $4 WHERE "Id" = $5"#,
            )
            .bind(&name)
            .bind(&desc)
            .bind(&tags)
            .bind(now)
            .bind(pkg.id)
            .execute(&mut *tx)
            .await?;
        }

        crate::db::audit(
            &mut tx,
            &user.account,
            "purge",
            &canonical_id,
            Some(&target_ver),
        )
        .await?;
    }

    tx.commit().await?;

    // Committed: run store deletion on an uncancellable task so a disconnected client cannot
    // abort secret erasure, then surface any store refusal as 502 Bad Gateway.
    let store = state.store.clone();
    let path_for_delete = storage_path.clone();
    let delete_result = tokio::spawn(async move { store.delete(&path_for_delete).await })
        .await
        .map_err(|_| Error::internal("Archive purge task aborted."))?;
    if let Err(err) = delete_result {
        tracing::error!(
            path = %storage_path,
            error = %err,
            "Package store refused to delete purged archive"
        );
        return Err(Error::new(
            502,
            format!(
                "The package store refused to delete {storage_path} ({}). Try again, or delete it in Artifact Keeper.",
                err.title
            ),
        ));
    }

    tracing::warn!(
        account = %user.account,
        package = %canonical_id,
        version = %target_ver,
        "Purged package version archive"
    );
    Ok(())
}

async fn check_manager(db: &PgPool, user: &Identity, ns: &str) -> Result<()> {
    check_owner(user, ns)?;
    let kind: Option<String> =
        sqlx::query_scalar(r#"SELECT "Kind" FROM "Publishers" WHERE "Namespace" = $1"#)
            .bind(ns)
            .fetch_optional(db)
            .await?;
    if kind.as_deref() == Some("Team") && !user.is_team_owner(ns) {
        return Err(Error::forbidden(format!(
            "Only the owners of {ns} can do that."
        )));
    }
    Ok(())
}

async fn ever_installed(
    conn: &mut PgConnection,
    canonical_id: &str,
    created_at: DateTime<Utc>,
) -> Result<bool> {
    let installed: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(SELECT 1 FROM "Events" WHERE "Kind" = 'install' AND "PackageId" = $1)
               OR EXISTS(SELECT 1 FROM "Heartbeats" WHERE $1 = ANY("Installed") AND "ReceivedAt" >= $2)"#,
    )
    .bind(canonical_id)
    .bind(created_at)
    .fetch_one(conn)
    .await?;
    Ok(installed)
}
