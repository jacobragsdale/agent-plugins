use super::archive::{
    diff_files, files_equal, index_skills, inspect_archive, prepare_upload, read_zip_entry,
    read_zip_files, UploadData,
};
use super::model::{
    approval_text, blank, check_owner, check_target, clip_opt, clip_str, format_commas,
    is_valid_replacement, merge_tags, normalize_tags, trust_tier, CheckFailure, CheckedArchive,
    CommitResult, DeprecationRequest, DryRunView, McpServerFacts, PublicReview, PublishInput,
    PublishedVersion, ReviewRequest, SemVer, Visibility, APPROVAL_APPROVED, APPROVAL_NOT_REQUIRED,
    APPROVAL_PENDING, APPROVAL_REJECTED, AUTO_APPROVER, MAX_CHANGELOG, MAX_README, MAX_REVIEW_NOTE,
    OFFICIAL_NAMESPACE,
};
use crate::notifications::{fire_webhook, insert_notifications, namespace_owners};
use crate::{AppState, Error, Identity, Result};
use agent_plugins_package::hash::sha256_hex;
use chrono::{DateTime, Duration, Utc};
use sqlx::{PgConnection, PgPool, Row};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, sqlx::FromRow)]
struct PackageRow {
    #[sqlx(rename = "Id")]
    id: i32,
    #[sqlx(rename = "Namespace")]
    namespace: String,
    #[sqlx(rename = "PackageId")]
    package_id: String,
    #[sqlx(rename = "Name")]
    name: String,
    #[sqlx(rename = "Description")]
    description: String,
    #[sqlx(rename = "Tags")]
    tags: Vec<String>,
    #[sqlx(rename = "CreatedAt")]
    created_at: DateTime<Utc>,
    #[sqlx(rename = "RevokedAt")]
    revoked_at: Option<DateTime<Utc>>,
    #[sqlx(rename = "RevokedByAdmin")]
    revoked_by_admin: bool,
    #[sqlx(rename = "ManagedByGit")]
    managed_by_git: bool,
}

#[derive(Clone, Debug, sqlx::FromRow)]
struct VersionRow {
    #[sqlx(rename = "Id")]
    id: i32,
    #[sqlx(rename = "PackageId")]
    package_id: i32,
    #[sqlx(rename = "Version")]
    version: String,
    #[sqlx(rename = "StoragePath")]
    storage_path: String,
    #[sqlx(rename = "ArchiveDigest")]
    archive_digest: String,
    #[sqlx(rename = "SizeBytes")]
    size_bytes: i64,
    #[sqlx(rename = "ManifestJson")]
    manifest_json: sqlx::types::Json<serde_json::Value>,
    #[sqlx(rename = "ComponentKinds")]
    component_kinds: Vec<String>,
    #[sqlx(rename = "Tags")]
    tags: Vec<String>,
    #[sqlx(rename = "PublishedBy")]
    published_by: String,
    #[sqlx(rename = "PublishedAt")]
    published_at: DateTime<Utc>,
    #[sqlx(rename = "Changelog")]
    changelog: Option<String>,
    #[sqlx(rename = "Yanked")]
    yanked: bool,
    #[sqlx(rename = "McpServersJson")]
    mcp_servers_json: Option<sqlx::types::Json<serde_json::Value>>,
    #[sqlx(rename = "McpApproval")]
    mcp_approval: String,
    #[sqlx(rename = "McpReviewedBy")]
    mcp_reviewed_by: Option<String>,
    #[sqlx(rename = "PurgedAt")]
    purged_at: Option<DateTime<Utc>>,
    #[sqlx(rename = "SourceRepoUrl")]
    source_repo_url: Option<String>,
}

/// Ensures the namespace's publisher row exists (creating `official` on first publish).
/// Call inside a transaction holding the namespace lock.
pub async fn claim_publisher(conn: &mut PgConnection, ns: &str, now: DateTime<Utc>) -> Result<()> {
    let exists: bool =
        sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "Publishers" WHERE "Namespace" = $1)"#)
            .bind(ns)
            .fetch_one(&mut *conn)
            .await?;
    if exists {
        return Ok(());
    }
    if ns != OFFICIAL_NAMESPACE {
        return Err(Error::not_found(&format!("The namespace {ns}")));
    }
    sqlx::query(
        r#"INSERT INTO "Publishers" ("Namespace", "DisplayName", "FirstSeenAt", "LastPublishedAt", "Kind")
           VALUES ($1, 'Official', $2, $2, 'Official')
           ON CONFLICT ("Namespace") DO NOTHING"#,
    )
    .bind(ns)
    .bind(now)
    .execute(conn)
    .await?;
    Ok(())
}

/// Suggests the next release version: `1.0.0`, or the patch after the highest version ever used.
pub async fn next_version(db: &PgPool, ns: &str, package_id: &str) -> Result<String> {
    let versions: Vec<String> = sqlx::query_scalar(
        r#"SELECT v."Version"
           FROM "PackageVersions" v
           JOIN "Packages" p ON p."Id" = v."PackageId"
           WHERE p."Namespace" = $1 AND p."PackageId" = $2"#,
    )
    .bind(ns)
    .bind(package_id)
    .fetch_all(db)
    .await?;
    let refs: Vec<&str> = versions.iter().map(String::as_str).collect();
    Ok(SemVer::next_patch_from(refs).to_string())
}

/// The newest non-yanked version of a non-revoked package, or `None`.
pub async fn live_version(db: &PgPool, ns: &str, package_id: &str) -> Result<Option<String>> {
    let mut conn = db.acquire().await?;
    let Some((pkg, versions)) = load_package_with_versions(&mut conn, ns, package_id).await? else {
        return Ok(None);
    };
    Ok(latest_version(&pkg, &versions).map(|v| v.version.clone()))
}

/// Returns the live version of `ns/package_id` when `archive` holds exactly its files, else `None`.
pub async fn unchanged_version(
    state: &AppState,
    ns: &str,
    package_id: &str,
    archive: &[u8],
) -> Result<Option<String>> {
    let mut conn = state.db.acquire().await?;
    let Some((pkg, versions)) = load_package_with_versions(&mut conn, ns, package_id).await? else {
        return Ok(None);
    };
    let Some(live) = latest_version(&pkg, &versions) else {
        return Ok(None);
    };
    let live_version = live.version.clone();
    let live_path = live.storage_path.clone();
    drop(conn);

    let current_bytes = state.store.get(&live_path).await?;
    let proposed_bytes = archive.to_vec();
    let equal = crate::blocking(move || {
        let proposed = read_zip_files(&proposed_bytes)?;
        let current = read_zip_files(&current_bytes)?;
        Ok(files_equal(&proposed, &current))
    })
    .await?;
    Ok(equal.then_some(live_version))
}

/// Publishes a package version, validating/staging outside DB, writing an immutable digest-specific
/// archive outside the transaction, and rechecking all invariants inside a short locked transaction.
pub async fn publish_package(
    state: &AppState,
    user: &Identity,
    input: PublishInput,
    pre_checked: Option<CheckedArchive>,
) -> std::result::Result<CommitResult, CheckFailure> {
    publish_package_inner(state, user, input, pre_checked, None).await
}

async fn publish_package_inner(
    state: &AppState,
    user: &Identity,
    input: PublishInput,
    pre_checked: Option<CheckedArchive>,
    expected_live_id: Option<Option<i32>>,
) -> std::result::Result<CommitResult, CheckFailure> {
    let (semver, tags, checked) = check_request(user, &input, pre_checked).await?;
    let (result, _prev) = commit_core(
        state,
        user,
        &input,
        semver,
        &tags,
        &checked,
        false,
        expected_live_id,
    )
    .await?;
    Ok(result)
}

/// Runs every check a publish would, computes the file diff against the live version, and stores nothing.
pub async fn dry_run_package(
    state: &AppState,
    user: &Identity,
    input: &PublishInput,
    pre_checked: Option<CheckedArchive>,
) -> std::result::Result<DryRunView, CheckFailure> {
    let (semver, tags, checked) = check_request(user, input, pre_checked).await?;
    let (result, previous) =
        commit_core(state, user, input, semver, &tags, &checked, true, None).await?;
    let live_bytes = match previous {
        Some(prev) => Some(state.store.get(&prev.storage_path).await?),
        None => None,
    };
    let proposed_bytes = input.archive.clone();
    let files = crate::blocking(move || {
        let proposed = read_zip_files(&proposed_bytes)?;
        let live = match live_bytes {
            Some(bytes) => read_zip_files(&bytes)?,
            None => BTreeMap::new(),
        };
        Ok(diff_files(&proposed, &live))
    })
    .await?;
    let ver = result.version;
    Ok(DryRunView {
        version: ver.version,
        component_kinds: ver.component_kinds,
        size_bytes: input.archive.len() as i64,
        tags: ver.tags,
        approval: ver.approval,
        trust_tier: ver.trust_tier,
        warnings: ver.warnings,
        files,
    })
}

/// Discovery helper: validates, stages, enforces no-file-removal rule from `DiscoveryActions`,
/// and publishes a single-skill package.
pub async fn publish_skill(
    state: &AppState,
    user: &Identity,
    ns: &str,
    id: &str,
    body: &str,
    visibility: &str,
) -> Result<serde_json::Value> {
    let vis = parse_discovery_visibility(visibility)?;
    check_target(user, ns, id)?;
    let archive = prepare_upload(UploadData {
        namespace: ns.to_string(),
        package_id: id.to_string(),
        files: vec![("SKILL.md".to_string(), body.as_bytes().to_vec())],
        archive: None,
        name: None,
        description: None,
    })
    .await?;
    let checked = inspect_archive(ns, id, archive.clone())
        .await
        .map_err(CheckFailure::into_error)?;
    let checked_live_id = ensure_no_removed_files(state, ns, id, &archive).await?;
    let version = next_version(&state.db, ns, id).await?;
    let input = PublishInput {
        namespace: ns.to_string(),
        package_id: id.to_string(),
        version,
        tags: Vec::new(),
        changelog: None,
        archive,
        visibility: Some(vis),
        provenance: None,
    };
    let result = publish_package_inner(state, user, input, Some(checked), Some(checked_live_id))
        .await
        .map_err(CheckFailure::into_error)?;
    Ok(serde_json::to_value(result.version)?)
}

/// Discovery helper: dry-run preview honoring the exact same rules as `DiscoveryActions.DraftSkill`,
/// including 409 rejection if the edit would remove files from an existing package.
pub async fn preview_skill(
    state: &AppState,
    user: &Identity,
    ns: &str,
    id: &str,
    body: &str,
    visibility: &str,
) -> Result<serde_json::Value> {
    let vis = parse_discovery_visibility(visibility)?;
    check_target(user, ns, id)?;
    let archive = prepare_upload(UploadData {
        namespace: ns.to_string(),
        package_id: id.to_string(),
        files: vec![("SKILL.md".to_string(), body.as_bytes().to_vec())],
        archive: None,
        name: None,
        description: None,
    })
    .await?;
    let checked = inspect_archive(ns, id, archive.clone())
        .await
        .map_err(CheckFailure::into_error)?;
    let version = next_version(&state.db, ns, id).await?;
    let input = PublishInput {
        namespace: ns.to_string(),
        package_id: id.to_string(),
        version,
        tags: Vec::new(),
        changelog: None,
        archive,
        visibility: Some(vis),
        provenance: None,
    };
    let preview = dry_run_package(state, user, &input, Some(checked))
        .await
        .map_err(CheckFailure::into_error)?;
    if preview.files.iter().any(|f| f.status == "removed") {
        return Err(Error::conflict(
            "This edit would remove package files. Edit the full package through its source.",
        ));
    }
    Ok(serde_json::to_value(preview)?)
}

fn parse_discovery_visibility(value: &str) -> Result<Visibility> {
    match value.trim() {
        "" | "private" => Ok(Visibility::Private),
        "inherit" => Ok(Visibility::Inherit),
        "public" => Ok(Visibility::Public),
        _ => Err(Error::invalid(
            "Specify namespace/package and choose private, inherit or public.",
        )),
    }
}

async fn ensure_no_removed_files(
    state: &AppState,
    ns: &str,
    id: &str,
    archive: &[u8],
) -> Result<Option<i32>> {
    let mut conn = state.db.acquire().await?;
    let Some((pkg, versions)) = load_package_with_versions(&mut conn, ns, id).await? else {
        return Ok(None);
    };
    let Some(live) = latest_version(&pkg, &versions) else {
        return Ok(None);
    };
    let live_id = live.id;
    let live_path = live.storage_path.clone();
    drop(conn);

    let live_bytes = state.store.get(&live_path).await?;
    let proposed_bytes = archive.to_vec();
    let has_removed = crate::blocking(move || {
        let proposed = read_zip_files(&proposed_bytes)?;
        let live = read_zip_files(&live_bytes)?;
        Ok(diff_files(&proposed, &live)
            .into_iter()
            .any(|f| f.status == "removed"))
    })
    .await?;
    if has_removed {
        return Err(Error::conflict(
            "This edit would remove package files. Edit the full package through its source.",
        ));
    }
    Ok(Some(live_id))
}

async fn check_request(
    user: &Identity,
    input: &PublishInput,
    pre_checked: Option<CheckedArchive>,
) -> std::result::Result<(SemVer, Vec<String>, CheckedArchive), CheckFailure> {
    check_target(user, &input.namespace, &input.package_id)?;
    let semver = SemVer::parse_problem(&input.version)?;
    let given = normalize_tags(&input.tags)?;
    if let Some(changelog) = &input.changelog {
        let len = changelog.chars().count();
        if len > MAX_CHANGELOG {
            return Err(Error::invalid(format!(
                "The changelog is at most {} characters; this one has {}.",
                format_commas(MAX_CHANGELOG),
                format_commas(len)
            ))
            .into());
        }
    }
    let checked = match pre_checked {
        Some(pre) => pre,
        None => inspect_archive(&input.namespace, &input.package_id, input.archive.clone()).await?,
    };
    let tags = merge_tags(&given, &checked.package.tags);
    Ok((semver, tags, checked))
}

#[allow(clippy::too_many_arguments)]
async fn commit_core(
    state: &AppState,
    user: &Identity,
    input: &PublishInput,
    semver: SemVer,
    tags: &[String],
    checked: &CheckedArchive,
    dry_run: bool,
    expected_live_id: Option<Option<i32>>,
) -> std::result::Result<(CommitResult, Option<VersionRow>), CheckFailure> {
    let ns = &input.namespace;
    let package_id = &input.package_id;
    let canonical_id = format!("{ns}/{package_id}");
    let version_str = semver.to_string();
    let digest = sha256_hex(&input.archive);
    let from_git = input.provenance.is_some();
    let allowed_domains = state.config.list("Mcp__AllowedRemoteDomains");
    let auto_approve = state.config.flag("Mcp__AutoApproveInternalRemote", true);

    // Pre-compute skill fingerprints and readme outside any DB transaction.
    let archive_for_meta = input.archive.clone();
    let raw_skills = checked.package.skills.clone();
    let first_skill_path = raw_skills.first().and_then(|s| s.path.clone());
    let (indexed_skills, readme) = crate::blocking(move || {
        let files = if raw_skills.is_empty() {
            BTreeMap::new()
        } else {
            read_zip_files(&archive_for_meta)?
        };
        let indexed = index_skills(&raw_skills, &files);
        let readme = match first_skill_path {
            Some(path) => {
                let entry_path = format!("{}/SKILL.md", path.trim_end_matches('/'));
                read_zip_entry(&archive_for_meta, &entry_path)?
                    .map(|text| clip_str(&text, MAX_README))
            }
            None => None,
        };
        Ok((indexed, readme))
    })
    .await?;

    // Fast read-only preflight before writing to artifact storage (avoid orphaned blobs on obvious errors).
    if !dry_run {
        let mut conn = state.db.acquire().await.map_err(Error::from)?;
        if let Some(existing_retry) = preflight_check(
            &mut conn,
            ns,
            package_id,
            semver,
            &digest,
            from_git,
            &allowed_domains,
        )
        .await?
        {
            return Ok((existing_retry, None));
        }
    }

    // Upload outside the DB transaction using the original immutable version path.
    // A DB rollback never deletes an uploaded blob.
    let stored_path = if dry_run {
        format!("{ns}/{package_id}/{version_str}.zip")
    } else {
        store_archive(state, ns, package_id, &version_str, &digest, &input.archive).await?
    };

    // Short committing transaction under the namespace advisory lock; recheck every invariant.
    let now = Utc::now();
    let mut tx = state.db.begin().await.map_err(Error::from)?;
    crate::db::lock(&mut tx, ns).await?;

    let existing_pkg = load_package_with_versions(&mut tx, ns, package_id).await?;
    if let Some((pkg, versions)) = &existing_pkg {
        if let Some(published) = versions.iter().find(|v| v.version == version_str) {
            if !dry_run && published.archive_digest == digest && published.purged_at.is_none() {
                tx.rollback().await.map_err(Error::from)?;
                return Ok((
                    CommitResult {
                        version: version_view(pkg, published, false, Vec::new(), &allowed_domains),
                        created: false,
                    },
                    None,
                ));
            }
            return Err(version_conflict(
                &format!(
                    "{canonical_id} {version_str} was already published, and version numbers are never reused (even after a withdrawal)."
                ),
                versions,
            )
            .into());
        }
        if pkg.revoked_at.is_some() {
            return Err(Error::conflict(if pkg.revoked_by_admin {
                "An admin removed this package from every PC. Ask the marketplace admins to restore it before publishing a new version."
            } else {
                "This package was removed from every PC. Restore it before publishing a new version."
            })
            .into());
        }
        if pkg.managed_by_git && !from_git {
            return Err(Error::conflict(format!(
                "{} is published from Git, so it changes there. Edit the repository, or have an owner detach it from Git first.",
                pkg.name
            ))
            .into());
        }
        let previous = latest_version(pkg, versions);
        if let Some(expected_id) = expected_live_id {
            if previous.map(|v| v.id) != expected_id {
                return Err(Error::conflict(
                    "This package changed while publishing. Review and try again.",
                )
                .into());
            }
        }
        if let Some(prev) = previous {
            if let Some(prev_sv) = SemVer::try_parse(&prev.version) {
                if semver < prev_sv {
                    return Err(version_conflict(
                        &format!(
                            "{canonical_id} {version_str} is lower than the live version {}, so no PC would get it.",
                            prev.version
                        ),
                        versions,
                    )
                    .into());
                }
            }
        }
    } else {
        if let Some(expected_id) = expected_live_id {
            if expected_id.is_some() {
                return Err(Error::conflict(
                    "This package changed while publishing. Review and try again.",
                )
                .into());
            }
        }
        let bundle_exists: bool = sqlx::query_scalar(
            r#"SELECT EXISTS(SELECT 1 FROM "Bundles" WHERE "Namespace" = $1 AND "BundleId" = $2)"#,
        )
        .bind(ns)
        .bind(package_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(Error::from)?;
        if bundle_exists {
            return Err(Error::conflict(format!(
                "{ns} already has a bundle called {package_id}. Pick another name."
            ))
            .into());
        }
    }

    claim_publisher(&mut tx, ns, now).await?;

    let is_new = existing_pkg.is_none();
    let (mut pkg, mut versions, previous) = match existing_pkg {
        Some((pkg, versions)) => {
            let previous = latest_version(&pkg, &versions).cloned();
            (pkg, versions, previous)
        }
        None => {
            // A freed id starts over: installs of a package an admin deleted under this id aren't this one's.
            sqlx::query(r#"DELETE FROM "Events" WHERE "PackageId" = $1"#)
                .bind(&canonical_id)
                .execute(&mut *tx)
                .await
                .map_err(Error::from)?;

            let inserted_id: i32 = sqlx::query_scalar(
                r#"INSERT INTO "Packages" (
                       "Namespace", "PackageId", "Name", "Description", "Tags",
                       "CreatedAt", "UpdatedAt", "RevokedByAdmin", "ManagedByGit"
                   ) VALUES ($1, $2, $3, $4, $5, $6, $6, false, $7)
                   RETURNING "Id""#,
            )
            .bind(ns)
            .bind(package_id)
            .bind(package_id)
            .bind(package_id)
            .bind(Vec::<String>::new())
            .bind(now)
            .bind(from_git)
            .fetch_one(&mut *tx)
            .await
            .map_err(Error::from)?;

            (
                PackageRow {
                    id: inserted_id,
                    namespace: ns.to_string(),
                    package_id: package_id.to_string(),
                    name: package_id.to_string(),
                    description: package_id.to_string(),
                    tags: Vec::new(),
                    created_at: now,
                    revoked_at: None,
                    revoked_by_admin: false,
                    managed_by_git: from_git,
                },
                Vec::new(),
                None,
            )
        }
    };

    let facts = &checked.package;
    let component_kinds = facts.component_kinds();
    let changelog = input
        .changelog
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let source_repo_url = clip_opt(
        input
            .provenance
            .as_ref()
            .and_then(|p| p.source_repo_url.as_deref()),
        512,
    );
    let source_branch = clip_opt(
        input
            .provenance
            .as_ref()
            .and_then(|p| p.source_branch.as_deref()),
        256,
    );
    let source_path = clip_opt(
        input
            .provenance
            .as_ref()
            .and_then(|p| p.source_path.as_deref()),
        512,
    );
    let source_commit = clip_opt(
        input
            .provenance
            .as_ref()
            .and_then(|p| p.source_commit.as_deref()),
        64,
    );

    let (approval, reviewed_by, reviewed_at) = decide_approval(
        user,
        &versions,
        &facts.mcp_servers,
        &allowed_domains,
        auto_approve,
        now,
    );

    let mcp_servers_val = serde_json::to_value(&facts.mcp_servers).map_err(Error::from)?;
    let skills_val = serde_json::to_value(&indexed_skills).map_err(Error::from)?;
    let size_bytes = input.archive.len() as i64;

    let inserted_version_id: i32 = sqlx::query_scalar(
        r#"INSERT INTO "PackageVersions" (
               "PackageId", "Version", "StoragePath", "ArchiveDigest", "SizeBytes",
               "ManifestJson", "ComponentKinds", "PublishedBy", "PublishedAt", "Changelog",
               "Yanked", "Tags", "McpServersJson", "PurgedAt", "PurgedBy",
               "ManagedByGit", "McpApproval", "McpReviewNote", "McpReviewedAt", "McpReviewedBy",
               "Readme", "SkillsJson", "SourceBranch", "SourceCommit", "SourcePath", "SourceRepoUrl"
           ) VALUES (
               $1, $2, $3, $4, $5,
               $6, $7, $8, $9, $10,
               false, $11, $12, NULL, NULL,
               $13, $14, NULL, $15, $16,
               $17, $18, $19, $20, $21, $22
           )
           RETURNING "Id""#,
    )
    .bind(pkg.id)
    .bind(&version_str)
    .bind(&stored_path)
    .bind(&digest)
    .bind(size_bytes)
    .bind(sqlx::types::Json(&checked.manifest))
    .bind(&component_kinds)
    .bind(&user.account)
    .bind(now)
    .bind(&changelog)
    .bind(tags)
    .bind(sqlx::types::Json(&mcp_servers_val))
    .bind(from_git)
    .bind(approval)
    .bind(reviewed_at)
    .bind(&reviewed_by)
    .bind(&readme)
    .bind(sqlx::types::Json(&skills_val))
    .bind(&source_branch)
    .bind(&source_commit)
    .bind(&source_path)
    .bind(&source_repo_url)
    .fetch_one(&mut *tx)
    .await
    .map_err(Error::from)?;

    let new_version = VersionRow {
        id: inserted_version_id,
        package_id: pkg.id,
        version: version_str.clone(),
        storage_path: stored_path,
        archive_digest: digest,
        size_bytes,
        manifest_json: sqlx::types::Json(checked.manifest.clone()),
        component_kinds,
        tags: tags.to_vec(),
        published_by: user.account.clone(),
        published_at: now,
        changelog,
        yanked: false,
        mcp_servers_json: Some(sqlx::types::Json(mcp_servers_val)),
        mcp_approval: approval.to_string(),
        mcp_reviewed_by: reviewed_by,
        purged_at: None,
        source_repo_url: source_repo_url.clone(),
    };
    versions.push(new_version.clone());
    pkg.managed_by_git = from_git;

    let is_latest =
        is_new || latest_version(&pkg, &versions).is_some_and(|latest| latest.id == new_version.id);
    if is_latest {
        let (new_name, new_desc, new_tags) = compute_listing(&pkg, &new_version);
        pkg.name = new_name;
        pkg.description = new_desc;
        pkg.tags = new_tags;

        if let Some(dep) = &facts.deprecated {
            let replaced_by = clip_opt(dep.replaced_by.as_deref(), 81);
            let message = clip_opt(dep.message.as_deref(), 1024);
            sqlx::query(
                r#"UPDATE "Packages"
                   SET "Name" = $1, "Description" = $2, "Tags" = $3, "UpdatedAt" = $4,
                       "ManagedByGit" = $5,
                       "DeprecatedAt" = COALESCE("DeprecatedAt", $4),
                       "DeprecatedReplacedBy" = $6,
                       "DeprecationMessage" = $7
                   WHERE "Id" = $8"#,
            )
            .bind(&pkg.name)
            .bind(&pkg.description)
            .bind(&pkg.tags)
            .bind(now)
            .bind(from_git)
            .bind(&replaced_by)
            .bind(&message)
            .bind(pkg.id)
            .execute(&mut *tx)
            .await
            .map_err(Error::from)?;
        } else {
            sqlx::query(
                r#"UPDATE "Packages"
                   SET "Name" = $1, "Description" = $2, "Tags" = $3, "UpdatedAt" = $4,
                       "ManagedByGit" = $5
                   WHERE "Id" = $6"#,
            )
            .bind(&pkg.name)
            .bind(&pkg.description)
            .bind(&pkg.tags)
            .bind(now)
            .bind(from_git)
            .bind(pkg.id)
            .execute(&mut *tx)
            .await
            .map_err(Error::from)?;
        }
    } else {
        sqlx::query(r#"UPDATE "Packages" SET "ManagedByGit" = $1 WHERE "Id" = $2"#)
            .bind(from_git)
            .bind(pkg.id)
            .execute(&mut *tx)
            .await
            .map_err(Error::from)?;
    }

    if let Some(vis) = input.visibility {
        crate::access::apply_visibility(&mut tx, &canonical_id, vis.as_db_str(), &user.account)
            .await?;
    }

    sqlx::query(r#"UPDATE "Publishers" SET "LastPublishedAt" = $1 WHERE "Namespace" = $2"#)
        .bind(now)
        .bind(ns)
        .execute(&mut *tx)
        .await
        .map_err(Error::from)?;

    let audit_detail = if from_git {
        format!(
            "{} from {} {}",
            new_version.version,
            source_repo_url.as_deref().unwrap_or(""),
            source_commit.as_deref().unwrap_or("")
        )
    } else {
        new_version.version.clone()
    };
    crate::db::audit(
        &mut tx,
        &user.account,
        "publish",
        &canonical_id,
        Some(&audit_detail),
    )
    .await?;

    let needs_review = crate::access::needs_review(&mut tx, ns, package_id).await?;
    let waiting = new_version.mcp_approval == APPROVAL_PENDING && needs_review;
    let reviewed = reviewed_version(&pkg, &versions);
    let warnings = if !waiting {
        Vec::new()
    } else if let Some(rev) = reviewed.filter(|v| v.id != new_version.id) {
        vec![format!(
            "Everyone outside the team keeps getting {} {} until an admin approves the MCP servers in {}.",
            pkg.name, rev.version, new_version.version
        )]
    } else {
        vec![format!(
            "Only the team sees {} until an admin approves its MCP servers.",
            pkg.name
        )]
    };

    let view = version_view(&pkg, &new_version, waiting, warnings, &allowed_domains);

    if dry_run {
        tx.rollback().await.map_err(Error::from)?;
        return Ok((
            CommitResult {
                version: view,
                created: true,
            },
            previous,
        ));
    }

    tx.commit().await.map_err(Error::from)?;

    if waiting {
        fire_webhook(
            state.http.clone(),
            state.config.clone(),
            format!(
                "{} {} ({canonical_id}) has MCP servers waiting for an admin.",
                pkg.name, new_version.version
            ),
            Some("/admin".to_string()),
        );
    }

    tracing::info!(
        account = %user.account,
        namespace = %ns,
        package = %package_id,
        version = %semver,
        "Published package version"
    );

    Ok((
        CommitResult {
            version: view,
            created: true,
        },
        previous,
    ))
}

async fn preflight_check(
    conn: &mut PgConnection,
    ns: &str,
    package_id: &str,
    semver: SemVer,
    digest: &str,
    from_git: bool,
    allowed_domains: &[String],
) -> Result<Option<CommitResult>> {
    let canonical_id = format!("{ns}/{package_id}");
    let version_str = semver.to_string();

    if let Some((pkg, versions)) = load_package_with_versions(&mut *conn, ns, package_id).await? {
        if let Some(published) = versions.iter().find(|v| v.version == version_str) {
            if published.archive_digest == digest && published.purged_at.is_none() {
                return Ok(Some(CommitResult {
                    version: version_view(&pkg, published, false, Vec::new(), allowed_domains),
                    created: false,
                }));
            }
            return Err(version_conflict(
                &format!(
                    "{canonical_id} {version_str} was already published, and version numbers are never reused (even after a withdrawal)."
                ),
                &versions,
            ));
        }
        if pkg.revoked_at.is_some() {
            return Err(Error::conflict(if pkg.revoked_by_admin {
                "An admin removed this package from every PC. Ask the marketplace admins to restore it before publishing a new version."
            } else {
                "This package was removed from every PC. Restore it before publishing a new version."
            }));
        }
        if pkg.managed_by_git && !from_git {
            return Err(Error::conflict(format!(
                "{} is published from Git, so it changes there. Edit the repository, or have an owner detach it from Git first.",
                pkg.name
            )));
        }
        if let Some(prev) = latest_version(&pkg, &versions) {
            if let Some(prev_sv) = SemVer::try_parse(&prev.version) {
                if semver < prev_sv {
                    return Err(version_conflict(
                        &format!(
                            "{canonical_id} {version_str} is lower than the live version {}, so no PC would get it.",
                            prev.version
                        ),
                        &versions,
                    ));
                }
            }
        }
    } else {
        let bundle_exists: bool = sqlx::query_scalar(
            r#"SELECT EXISTS(SELECT 1 FROM "Bundles" WHERE "Namespace" = $1 AND "BundleId" = $2)"#,
        )
        .bind(ns)
        .bind(package_id)
        .fetch_one(&mut *conn)
        .await?;
        if bundle_exists {
            return Err(Error::conflict(format!(
                "{ns} already has a bundle called {package_id}. Pick another name."
            )));
        }
    }

    if ns != OFFICIAL_NAMESPACE {
        let pub_exists: bool = sqlx::query_scalar(
            r#"SELECT EXISTS(SELECT 1 FROM "Publishers" WHERE "Namespace" = $1)"#,
        )
        .bind(ns)
        .fetch_one(&mut *conn)
        .await?;
        if !pub_exists {
            return Err(Error::not_found(&format!("The namespace {ns}")));
        }
    }

    Ok(None)
}

/// Uploads an archive to the original immutable version path.
/// On 409 Conflict, confirms existing bytes match before reusing; if Artifact Keeper returns
/// 404 on GET (reserved deleted path), falls back to a content-addressed `.alt.zip` path.
async fn store_archive(
    state: &AppState,
    ns: &str,
    package_id: &str,
    version: &str,
    digest: &str,
    archive: &[u8],
) -> Result<String> {
    let label = format!("{ns}/{package_id} {version}");
    let short = &digest[..digest.len().min(12)];
    let primary = format!("{ns}/{package_id}/{version}.zip");
    match try_put_or_adopt(state, &primary, archive, &label).await? {
        PutOutcome::Stored(path) => Ok(path),
        PutOutcome::ReservedDeleted => {
            let alt = format!("{ns}/{package_id}/{version}.{short}.alt.zip");
            match try_put_or_adopt(state, &alt, archive, &label).await? {
                PutOutcome::Stored(path) => Ok(path),
                PutOutcome::ReservedDeleted => {
                    let nonce = &uuid::Uuid::new_v4().simple().to_string()[..8];
                    let unique = format!("{ns}/{package_id}/{version}.{short}.{nonce}.alt.zip");
                    state.store.put(&unique, archive.to_vec()).await?;
                    Ok(unique)
                }
            }
        }
    }
}

enum PutOutcome {
    Stored(String),
    ReservedDeleted,
}

async fn try_put_or_adopt(
    state: &AppState,
    path: &str,
    archive: &[u8],
    label: &str,
) -> Result<PutOutcome> {
    match state.store.put(path, archive.to_vec()).await {
        Ok(()) => Ok(PutOutcome::Stored(path.to_string())),
        Err(err) if err.status == 409 => match state.store.get(path).await {
            Ok(existing) => {
                if existing == archive {
                    tracing::warn!(
                        path = %path,
                        "Adopted stored archive left by an earlier unfinished publish"
                    );
                    Ok(PutOutcome::Stored(path.to_string()))
                } else {
                    Err(Error::conflict(format!(
                        "{label} is already in the package store with different content, left by an earlier publish that did not finish. Publish a new version number."
                    )))
                }
            }
            Err(get_err) if get_err.status == 404 => Ok(PutOutcome::ReservedDeleted),
            Err(get_err) => Err(get_err),
        },
        Err(err) => Err(err),
    }
}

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

        if revoked && user.is_admin {
            let recipients = namespace_owners(&mut tx, &state.config, ns).await?;
            insert_notifications(
                &mut tx,
                &recipients,
                user.user_id,
                "package.revoked",
                &format!("An admin removed {} from every PC.", pkg.name),
                Some(&format!("/p/{ns}/{package_id}")),
                now,
            )
            .await?;
        }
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

/// Takes a Git-managed package off Git so manual publishes work again and `publish-repo` stops pruning it.
pub async fn detach_git(
    state: &AppState,
    user: &Identity,
    ns: &str,
    package_id: &str,
) -> Result<()> {
    check_manager(&state.db, user, ns).await?;
    let mut tx = state.db.begin().await?;
    crate::db::lock(&mut tx, ns).await?;
    let pkg = load_package(&mut tx, ns, package_id)
        .await?
        .ok_or_else(|| Error::not_found(&format!("The package {ns}/{package_id}")))?;
    if pkg.managed_by_git {
        let now = Utc::now();
        sqlx::query(
            r#"UPDATE "Packages" SET "ManagedByGit" = false, "UpdatedAt" = $1 WHERE "Id" = $2"#,
        )
        .bind(now)
        .bind(pkg.id)
        .execute(&mut *tx)
        .await?;
        crate::db::audit(
            &mut tx,
            &user.account,
            "git.detach",
            &format!("{ns}/{package_id}"),
            None,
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

/// Lists versions whose MCP servers wait for admin approval before audiences that need review get them,
/// oldest first.
pub async fn list_public_reviews(state: &AppState, user: &Identity) -> Result<Vec<PublicReview>> {
    if !user.is_admin {
        return Err(Error::forbidden("Admin access required."));
    }
    let packages: Vec<PackageRow> = sqlx::query_as(
        r#"SELECT p."Id", p."Namespace", p."PackageId", p."Name", p."Description", p."Tags",
                  p."CreatedAt", p."RevokedAt", p."RevokedByAdmin", p."ManagedByGit"
           FROM "Packages" p
           WHERE p."RevokedAt" IS NULL
             AND EXISTS (
                 SELECT 1 FROM "PackageVersions" v
                 WHERE v."PackageId" = p."Id"
                   AND NOT v."Yanked"
                   AND v."McpApproval" = 'Pending'
             )"#,
    )
    .fetch_all(&state.db)
    .await?;

    if packages.is_empty() {
        return Ok(Vec::new());
    }

    let pkg_ids: Vec<i32> = packages.iter().map(|p| p.id).collect();
    let versions: Vec<VersionRow> = sqlx::query_as(
        r#"SELECT "Id", "PackageId", "Version", "StoragePath", "ArchiveDigest", "SizeBytes",
                  "ManifestJson", "ComponentKinds", "Tags", "PublishedBy", "PublishedAt",
                  "Changelog", "Yanked", "McpServersJson", "McpApproval", "McpReviewedBy",
                  "PurgedAt", "SourceRepoUrl"
           FROM "PackageVersions"
           WHERE "PackageId" = ANY($1) AND NOT "Yanked""#,
    )
    .bind(&pkg_ids)
    .fetch_all(&state.db)
    .await?;

    let mut versions_by_pkg: HashMap<i32, Vec<VersionRow>> = HashMap::new();
    for ver in versions {
        versions_by_pkg.entry(ver.package_id).or_default().push(ver);
    }

    let mut conn = state.db.acquire().await?;
    let rules = load_access_rules(&mut conn).await?;
    let active_counts = load_active_user_counts(&mut conn, Utc::now() - Duration::days(30)).await?;
    let allowed_domains = state.config.list("Mcp__AllowedRemoteDomains");

    let mut reviews = Vec::new();
    for pkg in &packages {
        if !crate::access::needs_review(&mut conn, &pkg.namespace, &pkg.package_id).await? {
            continue;
        }
        let pkg_versions = versions_by_pkg
            .get(&pkg.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let live_ver = reviewed_version(pkg, pkg_versions).map(|v| v.version.clone());
        let canonical = format!("{}/{}", pkg.namespace, pkg.package_id);
        let audience = format_audience(&rules, &pkg.namespace, &pkg.package_id);
        let installed_base = *active_counts.get(&canonical).unwrap_or(&0);

        for ver in pkg_versions
            .iter()
            .filter(|v| v.mcp_approval == APPROVAL_PENDING)
        {
            let servers = McpServerFacts::from_json(ver.mcp_servers_json.as_ref().map(|j| &j.0));
            let tier = trust_tier(&servers, &allowed_domains);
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
            });
        }
    }

    reviews.sort_by_key(|r| r.published_at);
    Ok(reviews)
}

/// Admin approves or rejects one version's MCP servers, recording audit and notifying namespace owners.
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

    let recipients = namespace_owners(&mut tx, &state.config, ns).await?;
    let notification_text = if approve {
        format!(
            "An admin approved the MCP servers in {} {}. Everyone who can see the package gets it now.",
            pkg.name, ver.version
        )
    } else {
        format!(
            "An admin kept {} {} from the public: {}",
            pkg.name,
            ver.version,
            note.as_deref().unwrap_or("")
        )
    };
    insert_notifications(
        &mut tx,
        &recipients,
        user.user_id,
        "review.decided",
        &notification_text,
        Some(&format!("/p/{ns}/{package_id}")),
        now,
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

/// Lists Git-managed non-revoked packages in `ns` whose newest non-yanked version came from `repo_url`.
pub async fn managed_packages_for_repo(
    db: &PgPool,
    ns: &str,
    repo_url: &str,
) -> Result<Vec<String>> {
    let packages: Vec<PackageRow> = sqlx::query_as(
        r#"SELECT "Id", "Namespace", "PackageId", "Name", "Description", "Tags",
                  "CreatedAt", "RevokedAt", "RevokedByAdmin", "ManagedByGit"
           FROM "Packages"
           WHERE "Namespace" = $1 AND "ManagedByGit" = true AND "RevokedAt" IS NULL"#,
    )
    .bind(ns)
    .fetch_all(db)
    .await?;
    if packages.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<i32> = packages.iter().map(|p| p.id).collect();
    let versions: Vec<VersionRow> = sqlx::query_as(
        r#"SELECT "Id", "PackageId", "Version", "StoragePath", "ArchiveDigest", "SizeBytes",
                  "ManifestJson", "ComponentKinds", "Tags", "PublishedBy", "PublishedAt",
                  "Changelog", "Yanked", "McpServersJson", "McpApproval", "McpReviewedBy",
                  "PurgedAt", "SourceRepoUrl"
           FROM "PackageVersions"
           WHERE "PackageId" = ANY($1) AND NOT "Yanked""#,
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;
    let mut by_pkg: HashMap<i32, Vec<VersionRow>> = HashMap::new();
    for v in versions {
        by_pkg.entry(v.package_id).or_default().push(v);
    }

    let mut out = Vec::new();
    for pkg in &packages {
        let pkg_versions = by_pkg.get(&pkg.id).map(Vec::as_slice).unwrap_or(&[]);
        if latest_version(pkg, pkg_versions).and_then(|v| v.source_repo_url.as_deref())
            == Some(repo_url)
        {
            out.push(pkg.package_id.clone());
        }
    }
    Ok(out)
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

async fn load_package(
    conn: &mut PgConnection,
    ns: &str,
    package_id: &str,
) -> Result<Option<PackageRow>> {
    let row: Option<PackageRow> = sqlx::query_as(
        r#"SELECT "Id", "Namespace", "PackageId", "Name", "Description", "Tags",
                  "CreatedAt", "RevokedAt", "RevokedByAdmin", "ManagedByGit"
           FROM "Packages"
           WHERE "Namespace" = $1 AND "PackageId" = $2"#,
    )
    .bind(ns)
    .bind(package_id)
    .fetch_optional(conn)
    .await?;
    Ok(row)
}

async fn load_package_with_versions(
    conn: &mut PgConnection,
    ns: &str,
    package_id: &str,
) -> Result<Option<(PackageRow, Vec<VersionRow>)>> {
    let Some(pkg) = load_package(&mut *conn, ns, package_id).await? else {
        return Ok(None);
    };
    let versions: Vec<VersionRow> = sqlx::query_as(
        r#"SELECT "Id", "PackageId", "Version", "StoragePath", "ArchiveDigest", "SizeBytes",
                  "ManifestJson", "ComponentKinds", "Tags", "PublishedBy", "PublishedAt",
                  "Changelog", "Yanked", "McpServersJson", "McpApproval", "McpReviewedBy",
                  "PurgedAt", "SourceRepoUrl"
           FROM "PackageVersions"
           WHERE "PackageId" = $1"#,
    )
    .bind(pkg.id)
    .fetch_all(conn)
    .await?;
    Ok(Some((pkg, versions)))
}

async fn find_version(
    conn: &mut PgConnection,
    ns: &str,
    package_id: &str,
    version_text: &str,
) -> Result<(PackageRow, Vec<VersionRow>, usize)> {
    let Some((pkg, versions)) = load_package_with_versions(conn, ns, package_id).await? else {
        return Err(Error::not_found(&format!(
            "{ns}/{package_id} {version_text}"
        )));
    };
    let Some(idx) = versions.iter().position(|v| v.version == version_text) else {
        return Err(Error::not_found(&format!(
            "{ns}/{package_id} {version_text}"
        )));
    };
    Ok((pkg, versions, idx))
}

fn latest_version<'a>(pkg: &PackageRow, versions: &'a [VersionRow]) -> Option<&'a VersionRow> {
    if pkg.revoked_at.is_some() {
        return None;
    }
    versions
        .iter()
        .filter(|v| !v.yanked)
        .max_by_key(|v| SemVer::try_parse(&v.version))
}

fn reviewed_version<'a>(pkg: &PackageRow, versions: &'a [VersionRow]) -> Option<&'a VersionRow> {
    if pkg.revoked_at.is_some() {
        return None;
    }
    versions
        .iter()
        .filter(|v| {
            !v.yanked
                && (v.mcp_approval == APPROVAL_NOT_REQUIRED || v.mcp_approval == APPROVAL_APPROVED)
        })
        .max_by_key(|v| SemVer::try_parse(&v.version))
}

fn decide_approval(
    user: &Identity,
    earlier_versions: &[VersionRow],
    servers: &[McpServerFacts],
    allowed_domains: &[String],
    auto_approve_internal_remote: bool,
    now: DateTime<Utc>,
) -> (&'static str, Option<String>, Option<DateTime<Utc>>) {
    if servers.is_empty() {
        return (APPROVAL_NOT_REQUIRED, None, None);
    }
    let spec = McpServerFacts::launch_spec(servers);
    let carried = earlier_versions
        .iter()
        .filter(|v| {
            v.mcp_approval == APPROVAL_APPROVED
                && McpServerFacts::launch_spec(&McpServerFacts::from_json(
                    v.mcp_servers_json.as_ref().map(|j| &j.0),
                )) == spec
        })
        .max_by_key(|v| SemVer::try_parse(&v.version));

    if user.is_admin {
        (APPROVAL_APPROVED, Some(user.account.clone()), Some(now))
    } else if auto_approve_internal_remote
        && trust_tier(servers, allowed_domains).as_deref() == Some("internal-remote")
    {
        (
            APPROVAL_APPROVED,
            Some(AUTO_APPROVER.to_string()),
            Some(now),
        )
    } else if let Some(prev) = carried {
        (APPROVAL_APPROVED, prev.mcp_reviewed_by.clone(), Some(now))
    } else {
        (APPROVAL_PENDING, None, None)
    }
}

fn compute_listing(pkg: &PackageRow, ver: &VersionRow) -> (String, String, Vec<String>) {
    let manifest = ver.manifest_json.0.as_object();
    let name = manifest
        .and_then(|m| m.get("name"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or(&pkg.package_id)
        .to_string();
    let description = manifest
        .and_then(|m| m.get("description"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            (!ver.component_kinds.is_empty())
                .then(|| format!("{} package.", ver.component_kinds.join(", ")))
        })
        .unwrap_or_else(|| name.clone());
    let tags = if !ver.tags.is_empty() {
        ver.tags.clone()
    } else {
        pkg.tags.clone()
    };
    (clip_str(&name, 120), clip_str(&description, 1024), tags)
}

fn version_view(
    pkg: &PackageRow,
    ver: &VersionRow,
    waiting: bool,
    warnings: Vec<String>,
    allowed_domains: &[String],
) -> PublishedVersion {
    let servers = McpServerFacts::from_json(ver.mcp_servers_json.as_ref().map(|j| &j.0));
    PublishedVersion {
        id: format!("{}/{}", pkg.namespace, pkg.package_id),
        namespace: pkg.namespace.clone(),
        package_id: pkg.package_id.clone(),
        version: ver.version.clone(),
        archive_digest: ver.archive_digest.clone(),
        size_bytes: ver.size_bytes,
        published_by: ver.published_by.clone(),
        published_at: ver.published_at,
        component_kinds: ver.component_kinds.clone(),
        tags: ver.tags.clone(),
        approval: approval_text(&ver.mcp_approval).to_string(),
        trust_tier: trust_tier(&servers, allowed_domains),
        waiting_for_public_review: waiting,
        warnings,
    }
}

fn version_conflict(message: &str, versions: &[VersionRow]) -> Error {
    let next = SemVer::next_patch_from(versions.iter().map(|v| v.version.as_str())).to_string();
    Error::conflict(format!("{message} Publish {next} or later.")).with("suggestedVersion", next)
}

#[derive(Clone, Debug)]
struct AccessRuleInfo {
    visibility: String,
    user_ids: Vec<i32>,
    teams: Vec<String>,
    groups: Vec<String>,
}

async fn load_access_rules(conn: &mut PgConnection) -> Result<HashMap<String, AccessRuleInfo>> {
    let rows: Vec<(String, String, Vec<String>, Vec<String>)> =
        sqlx::query_as(r#"SELECT "Target", "Visibility", "Teams", "Groups" FROM "AccessRules""#)
            .fetch_all(&mut *conn)
            .await?;
    let user_rows: Vec<(String, i32)> =
        sqlx::query_as(r#"SELECT "Target", "UserId" FROM "AccessRuleUsers""#)
            .fetch_all(&mut *conn)
            .await?;
    let mut users_by_target: HashMap<String, Vec<i32>> = HashMap::new();
    for (target, uid) in user_rows {
        users_by_target.entry(target).or_default().push(uid);
    }

    let mut rules: HashMap<String, AccessRuleInfo> = rows
        .into_iter()
        .map(|(target, visibility, teams, groups)| {
            let user_ids = users_by_target.remove(&target).unwrap_or_default();
            (
                target,
                AccessRuleInfo {
                    visibility,
                    user_ids,
                    teams,
                    groups,
                },
            )
        })
        .collect();

    // Blocked people's personal namespaces read as private to them alone.
    let hidden: Vec<String> = sqlx::query_scalar(
        r#"SELECT p."Namespace"
           FROM "Publishers" p
           WHERE p."Kind" = 'Personal'
             AND EXISTS (SELECT 1 FROM "Blocks" b WHERE b."UserId" = p."OwnerUserId")"#,
    )
    .fetch_all(&mut *conn)
    .await?;
    for ns in hidden {
        let prefix = format!("{ns}/");
        let keys: Vec<String> = rules
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .chain(std::iter::once(ns))
            .collect();
        for key in keys {
            rules.insert(
                key,
                AccessRuleInfo {
                    visibility: "Private".to_string(),
                    user_ids: Vec::new(),
                    teams: Vec::new(),
                    groups: Vec::new(),
                },
            );
        }
    }
    Ok(rules)
}

fn format_audience(rules: &HashMap<String, AccessRuleInfo>, ns: &str, id: &str) -> String {
    let space = rules.get(ns);
    let own = rules.get(&format!("{ns}/{id}"));
    let (is_private, lists): (bool, Vec<&AccessRuleInfo>) = match own {
        Some(rule) if rule.visibility == "Public" || rule.visibility == "Private" => {
            (rule.visibility == "Private", vec![rule])
        }
        _ => (
            space.is_some_and(|s| s.visibility == "Private"),
            space.into_iter().chain(own).collect(),
        ),
    };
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

async fn load_active_user_counts(
    conn: &mut PgConnection,
    since: DateTime<Utc>,
) -> Result<HashMap<String, i32>> {
    let rows = sqlx::query(
        r#"SELECT pkg_id, COUNT(DISTINCT "UserId")::int4 AS active_users
           FROM "Heartbeats", unnest("Installed") AS pkg_id
           WHERE "OccurredAt" >= $1
           GROUP BY pkg_id"#,
    )
    .bind(since)
    .fetch_all(&mut *conn)
    .await?;
    let mut counts = HashMap::with_capacity(rows.len());
    for row in rows {
        let pkg_id: String = row.try_get("pkg_id")?;
        let active: i32 = row.try_get("active_users")?;
        counts.insert(pkg_id, active);
    }
    Ok(counts)
}
