mod commit;
mod lifecycle;
mod review;

use commit::Intent;
pub(super) use lifecycle::{
    archive_package, delete_package, detach_git, purge_version, set_deprecation, set_revoked,
    set_yanked,
};
pub(super) use review::{decide_review, list_public_reviews};

use crate::publish::archive::{
    diff_files, files_equal, inspect_archive, prepare_upload, read_zip_files, UploadData,
};
use crate::publish::model::{
    check_target, clip_str, CheckFailure, CheckedArchive, CommitResult, DryRunFile, DryRunView,
    PublishInput, SemVer, Visibility, APPROVAL_APPROVED, APPROVAL_NOT_REQUIRED, OFFICIAL_NAMESPACE,
};
use crate::{AppState, Error, Identity, Result};
use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, sqlx::FromRow)]
#[sqlx(rename_all = "PascalCase")]
struct PackageRow {
    id: i32,
    namespace: String,
    package_id: String,
    name: String,
    description: String,
    tags: Vec<String>,
    created_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
    revoked_by_admin: bool,
    managed_by_git: bool,
}

#[derive(Clone, Debug, sqlx::FromRow)]
#[sqlx(rename_all = "PascalCase")]
struct VersionRow {
    id: i32,
    package_id: i32,
    version: String,
    storage_path: String,
    archive_digest: String,
    size_bytes: i64,
    manifest_json: sqlx::types::Json<serde_json::Value>,
    component_kinds: Vec<String>,
    tags: Vec<String>,
    published_by: String,
    published_at: DateTime<Utc>,
    changelog: Option<String>,
    yanked: bool,
    mcp_servers_json: Option<sqlx::types::Json<serde_json::Value>>,
    mcp_approval: String,
    mcp_reviewed_by: Option<String>,
    purged_at: Option<DateTime<Utc>>,
    source_repo_url: Option<String>,
}

async fn publisher_exists(conn: &mut PgConnection, ns: &str) -> Result<bool> {
    Ok(
        sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "Publishers" WHERE "Namespace" = $1)"#)
            .bind(ns)
            .fetch_one(conn)
            .await?,
    )
}

/// Ensures the namespace's publisher row exists (creating `official` on first publish).
/// Call inside a transaction holding the namespace lock.
pub async fn claim_publisher(conn: &mut PgConnection, ns: &str, now: DateTime<Utc>) -> Result<()> {
    if publisher_exists(conn, ns).await? {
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

/// Publish only after validating the request and inspecting the archive.
pub async fn publish_package(
    state: &AppState,
    user: &Identity,
    input: PublishInput,
    pre_checked: Option<CheckedArchive>,
) -> std::result::Result<CommitResult, CheckFailure> {
    let (result, _) = commit::execute(state, user, &input, pre_checked, Intent::Publish).await?;
    Ok(result)
}

/// Runs every check a publish would, computes the file diff against the live version, and stores nothing.
pub async fn dry_run_package(
    state: &AppState,
    user: &Identity,
    input: &PublishInput,
    pre_checked: Option<CheckedArchive>,
) -> std::result::Result<DryRunView, CheckFailure> {
    let (result, previous) =
        commit::execute(state, user, input, pre_checked, Intent::Preview).await?;
    let files = compare_files(state, &input.archive, previous.as_deref()).await?;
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

async fn compare_files(
    state: &AppState,
    archive: &[u8],
    previous: Option<&str>,
) -> Result<Vec<DryRunFile>> {
    let live_bytes = match previous {
        Some(prev) => Some(state.store.get(prev).await?),
        None => None,
    };
    let proposed_bytes = archive.to_vec();
    crate::blocking(move || {
        let proposed = read_zip_files(&proposed_bytes)?;
        let live = match live_bytes {
            Some(bytes) => read_zip_files(&bytes)?,
            None => BTreeMap::new(),
        };
        Ok(diff_files(&proposed, &live))
    })
    .await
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
    skill(state, user, ns, id, body, visibility, SkillAction::Publish).await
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
    skill(state, user, ns, id, body, visibility, SkillAction::Preview).await
}

enum SkillAction {
    Preview,
    Publish,
}

async fn skill(
    state: &AppState,
    user: &Identity,
    ns: &str,
    id: &str,
    body: &str,
    visibility: &str,
    action: SkillAction,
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
    let intent = match action {
        SkillAction::Preview => Intent::Preview,
        SkillAction::Publish => {
            Intent::SkillEdit(ensure_no_removed_files(state, ns, id, &archive).await?)
        }
    };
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
    if intent == Intent::Preview {
        let preview = dry_run_package(state, user, &input, Some(checked))
            .await
            .map_err(CheckFailure::into_error)?;
        reject_removals(&preview.files)?;
        Ok(serde_json::to_value(preview)?)
    } else {
        let (result, _) = commit::execute(state, user, &input, Some(checked), intent)
            .await
            .map_err(CheckFailure::into_error)?;
        Ok(serde_json::to_value(result.version)?)
    }
}

fn reject_removals(files: &[DryRunFile]) -> Result<()> {
    if files.iter().any(|f| f.status == "removed") {
        return Err(Error::conflict(
            "This edit would remove package files. Edit the full package through its source.",
        ));
    }
    Ok(())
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

    let files = compare_files(state, archive, Some(&live_path)).await?;
    reject_removals(&files)?;
    Ok(Some(live_id))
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
