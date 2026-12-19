mod commit;
mod lifecycle;
mod review;

use commit::Intent;
pub(super) use lifecycle::{
    adopt_git, archive_package, delete_package, detach_git, purge_version, set_deprecation,
    set_revoked, set_yanked,
};
pub(super) use review::{decide_review, list_public_reviews};

use crate::publish::archive::{diff_files, read_zip_files};
use crate::publish::bindings::{normalize_repo_url, normalize_source_root};
use crate::publish::model::{
    clip_str, CheckFailure, CheckedArchive, CommitResult, DryRunFile, DryRunView, Provenance,
    PublishInput, PublishedVersion, SemVer, APPROVAL_APPROVED, APPROVAL_NOT_REQUIRED,
    OFFICIAL_NAMESPACE,
};
use crate::publish::plans;
use crate::{AppState, Error, Identity, Result};
use agent_plugins_package::hash::sha256_hex;
use agent_plugins_package::listing::content_digest_files;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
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
    official_override: bool,
    source_binding_id: Option<i32>,
    detached_at: Option<DateTime<Utc>>,
    #[allow(dead_code)]
    detached_from_repo_url: Option<String>,
    listing_revision: i32,
    listing_digest: Option<String>,
    listing_json: Option<sqlx::types::Json<Value>>,
    content_digest: Option<String>,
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
    manifest_json: sqlx::types::Json<Value>,
    component_kinds: Vec<String>,
    tags: Vec<String>,
    published_by: String,
    published_at: DateTime<Utc>,
    changelog: Option<String>,
    yanked: bool,
    mcp_servers_json: Option<sqlx::types::Json<Value>>,
    mcp_approval: String,
    mcp_reviewed_by: Option<String>,
    purged_at: Option<DateTime<Utc>>,
    source_repo_url: Option<String>,
    source_branch: Option<String>,
    source_path: Option<String>,
    source_commit: Option<String>,
    source_root: Option<String>,
    content_digest: Option<String>,
    listing_digest: Option<String>,
    listing_json: Option<sqlx::types::Json<Value>>,
    listing_revision: i32,
}

macro_rules! package_cols {
    () => {
        r#""Id", "Namespace", "PackageId", "Name", "Description", "Tags",
    "CreatedAt", "RevokedAt", "RevokedByAdmin", "ManagedByGit", "OfficialOverride",
    "SourceBindingId", "DetachedAt", "DetachedFromRepoUrl",
    "ListingRevision", "ListingDigest", "ListingJson", "ContentDigest""#
    };
}

macro_rules! version_cols {
    () => {
        r#""Id", "PackageId", "Version", "StoragePath", "ArchiveDigest", "SizeBytes",
    "ManifestJson", "ComponentKinds", "Tags", "PublishedBy", "PublishedAt",
    "Changelog", "Yanked", "McpServersJson", "McpApproval", "McpReviewedBy",
    "PurgedAt", "SourceRepoUrl", "SourceBranch", "SourcePath", "SourceCommit",
    "SourceRoot", "ContentDigest", "ListingDigest", "ListingJson", "ListingRevision""#
    };
}

pub(super) use {package_cols, version_cols};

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

/// Deterministic digest of active publishing policy so plans detect policy drift.
pub fn policy_digest(state: &AppState) -> String {
    let payload = json!({
        "allowedRemoteDomains": state.config.list("Mcp__AllowedRemoteDomains"),
        "autoApproveInternalRemote": state.config.flag("Mcp__AutoApproveInternalRemote", true),
        "enforceMetadataFloor": state.config.flag("Publishing__EnforceMetadataFloor", false),
    });
    sha256_hex(&serde_json::to_vec(&payload).unwrap_or_default())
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

/// Snapshot of a package's live version and listing revision for drift checks.
pub async fn live_revision_snapshot(db: &PgPool, ns: &str, package_id: &str) -> Result<Value> {
    let mut conn = db.acquire().await?;
    let Some((pkg, versions)) = load_package_with_versions(&mut conn, ns, package_id).await? else {
        return Ok(json!({ "version": null, "listingRevision": 0, "managedByGit": false }));
    };
    let live = latest_version(&pkg, &versions).map(|v| v.version.clone());
    Ok(json!({
        "version": live,
        "listingRevision": pkg.listing_revision,
        "managedByGit": pkg.managed_by_git,
    }))
}

/// Result of comparing proposed content & listing digests against the live version.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DigestComparison {
    Changed,
    MetadataOnly {
        live_version: String,
        listing_revision: i32,
    },
    Unchanged {
        live_version: String,
        listing_revision: i32,
    },
}

/// Compares installed content digest and normalized listing digest separately
/// against the live version of `ns/package_id`.
pub async fn compare_digests(
    state: &AppState,
    ns: &str,
    package_id: &str,
    checked: &CheckedArchive,
) -> Result<DigestComparison> {
    let mut conn = state.db.acquire().await?;
    let Some((pkg, versions)) = load_package_with_versions(&mut conn, ns, package_id).await? else {
        return Ok(DigestComparison::Changed);
    };
    let Some(live) = latest_version(&pkg, &versions) else {
        return Ok(DigestComparison::Changed);
    };
    let live_ver = live.version.clone();
    let live_path = live.storage_path.clone();
    let stored_content_digest = live
        .content_digest
        .clone()
        .or_else(|| pkg.content_digest.clone());
    let stored_listing_digest = pkg
        .listing_digest
        .clone()
        .or_else(|| live.listing_digest.clone());
    let listing_rev = pkg.listing_revision;
    drop(conn);

    let live_content_digest = match stored_content_digest {
        Some(d) if !d.is_empty() => d,
        _ => {
            let current_bytes = state.store.get(&live_path).await?;
            crate::blocking(move || {
                let current = read_zip_files(&current_bytes)?;
                Ok(content_digest_files(&current))
            })
            .await?
        }
    };

    if live_content_digest != checked.content_digest {
        return Ok(DigestComparison::Changed);
    }

    let listing_matches = match stored_listing_digest {
        Some(ref existing) if !existing.is_empty() => existing == &checked.listing_digest,
        // Legacy package published before listing digests existed: unchanged if no sidecar added.
        _ => !checked.has_sidecar,
    };

    if listing_matches {
        Ok(DigestComparison::Unchanged {
            live_version: live_ver,
            listing_revision: listing_rev,
        })
    } else {
        Ok(DigestComparison::MetadataOnly {
            live_version: live_ver,
            listing_revision: listing_rev,
        })
    }
}

/// Applies an audited listing-only revision update (without bumping runtime version or reinstalling).
pub async fn apply_listing_update(
    state: &AppState,
    user: &Identity,
    ns: &str,
    package_id: &str,
    checked: &CheckedArchive,
    provenance: Option<&Provenance>,
    dry_run: bool,
) -> std::result::Result<(PublishedVersion, i32), CheckFailure> {
    commit::apply_listing_only(state, user, ns, package_id, checked, provenance, dry_run).await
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

/// Runs every check a publish would, computes the file diff against the live version,
/// persists a bound `planId`, and stores no package archive.
pub async fn dry_run_package(
    state: &AppState,
    user: &Identity,
    input: &PublishInput,
    pre_checked: Option<CheckedArchive>,
) -> std::result::Result<DryRunView, CheckFailure> {
    let (result, previous) =
        commit::execute(state, user, input, pre_checked.clone(), Intent::Preview).await?;
    let files = compare_files(state, &input.archive, previous.as_deref()).await?;
    let ver = result.version;
    let checked = match pre_checked {
        Some(c) => c,
        None => {
            crate::publish::archive::inspect_archive(
                &input.namespace,
                &input.package_id,
                input.archive.clone(),
            )
            .await?
        }
    };
    let digest_cmp = compare_digests(state, &input.namespace, &input.package_id, &checked).await?;
    let (metadata_only, display_version) = match digest_cmp {
        DigestComparison::MetadataOnly { live_version, .. } => (true, live_version),
        _ => (false, ver.version),
    };
    let side_effects: Vec<String> = checked
        .package
        .rolled_up_side_effects
        .iter()
        .map(|e| e.as_str().to_string())
        .collect();
    let effective_readers =
        describe_effective_readers(state, &input.namespace, &input.package_id, input.visibility)
            .await?;
    let next_edit_control = if input.provenance.is_some() {
        "git".to_string()
    } else {
        "direct".to_string()
    };
    let live_rev = live_revision_snapshot(&state.db, &input.namespace, &input.package_id).await?;
    let archive_digest = sha256_hex(&input.archive);

    let mut view = DryRunView {
        version: display_version,
        component_kinds: ver.component_kinds,
        size_bytes: input.archive.len() as i64,
        tags: ver.tags,
        approval: ver.approval,
        trust_tier: ver.trust_tier,
        warnings: ver.warnings,
        files,
        plan_id: None,
        expires_at: None,
        destination: Some(format!("{}/{}", input.namespace, input.package_id)),
        effective_readers: Some(effective_readers),
        next_edit_control: Some(next_edit_control),
        content_digest: Some(checked.content_digest.clone()),
        listing_digest: Some(checked.listing_digest.clone()),
        listing_revision: ver.listing_revision,
        side_effects,
        contradictions: checked.package.contradictions.clone(),
        metadata_only,
    };

    // Persist bound plan for direct publish previews (repo previews persist one repo-wide plan).
    if input.provenance.is_none() {
        let preview_json = serde_json::to_value(&view).unwrap_or(Value::Null);
        let (plan_id, expires_at) = plans::create_plan(
            &state.db,
            plans::NewPlan {
                kind: plans::KIND_PACKAGE,
                actor: user.account.clone(),
                namespace: input.namespace.clone(),
                package_id: Some(input.package_id.clone()),
                binding_id: None,
                target_visibility: input.visibility.map(|v| v.as_db_str().to_string()),
                archive_digest,
                content_digest: Some(checked.content_digest),
                listing_digest: Some(checked.listing_digest),
                live_revisions: live_rev,
                policy_digest: policy_digest(state),
                removal_list: Vec::new(),
                source_repo_url: None,
                source_branch: None,
                source_commit: None,
                source_root: None,
                preview: preview_json,
            },
        )
        .await?;
        view.plan_id = Some(plan_id.to_string());
        view.expires_at = Some(expires_at);
    }

    Ok(view)
}

async fn describe_effective_readers(
    state: &AppState,
    ns: &str,
    package_id: &str,
    requested_visibility: Option<crate::publish::model::Visibility>,
) -> Result<String> {
    let kind: Option<String> =
        sqlx::query_scalar(r#"SELECT "Kind" FROM "Publishers" WHERE "Namespace" = $1"#)
            .bind(ns)
            .fetch_optional(&state.db)
            .await?;
    let mut rules = crate::access::load_rules(&state.db).await?;
    if let Some(vis) = requested_visibility {
        let target = format!("{ns}/{package_id}");
        let mapped = match vis {
            crate::publish::model::Visibility::Inherit => crate::access::Visibility::Inherit,
            crate::publish::model::Visibility::Public => crate::access::Visibility::Public,
            crate::publish::model::Visibility::Private => crate::access::Visibility::Private,
        };
        rules
            .entry(target)
            .and_modify(|r| r.visibility = mapped)
            .or_insert(crate::access::Rule {
                visibility: mapped,
                user_ids: Vec::new(),
                teams: Vec::new(),
                groups: Vec::new(),
            });
    }
    let (is_private, lists) = crate::access::effective(&rules, ns, Some(package_id));
    if !is_private {
        return Ok("Everyone in the marketplace (public)".to_string());
    }
    let users: usize = lists.iter().map(|r| r.user_ids.len()).sum();
    let teams: usize = lists.iter().map(|r| r.teams.len()).sum();
    let groups: usize = lists.iter().map(|r| r.groups.len()).sum();
    if kind.as_deref() == Some("Personal") && users == 0 && teams == 0 && groups == 0 {
        return Ok(format!("Only you ({ns}, personal private)"));
    }
    let mut extra = Vec::new();
    if users > 0 {
        extra.push(format!("{users} user(s)"));
    }
    if teams > 0 {
        extra.push(format!("{teams} team(s)"));
    }
    if groups > 0 {
        extra.push(format!("{groups} AD group(s)"));
    }
    if extra.is_empty() {
        Ok(format!("Team members of {ns} (team-private)"))
    } else {
        Ok(format!("Private ({ns} + {})", extra.join(", ")))
    }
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

/// Lists Git-managed non-revoked packages in `ns` whose newest non-yanked version came from
/// `(repo_url, source_root)` so disjoint roots in the same repository never prune each other.
pub async fn managed_packages_for_repo(
    db: &PgPool,
    ns: &str,
    repo_url: &str,
    source_root: &str,
) -> Result<Vec<String>> {
    let norm_url = normalize_repo_url(repo_url);
    let norm_root = normalize_source_root(Some(source_root))?;
    let packages: Vec<PackageRow> = sqlx::query_as(concat!(
        r#"SELECT "#,
        package_cols!(),
        r#" FROM "Packages"
           WHERE "Namespace" = $1 AND "ManagedByGit" = true AND "RevokedAt" IS NULL"#
    ))
    .bind(ns)
    .fetch_all(db)
    .await?;
    if packages.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<i32> = packages.iter().map(|p| p.id).collect();
    let versions: Vec<VersionRow> = sqlx::query_as(concat!(
        r#"SELECT "#,
        version_cols!(),
        r#" FROM "PackageVersions"
           WHERE "PackageId" = ANY($1) AND NOT "Yanked""#
    ))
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
        if let Some(live) = latest_version(pkg, pkg_versions) {
            let ver_url = live.source_repo_url.as_deref().map(normalize_repo_url);
            let ver_root = normalize_source_root(live.source_root.as_deref())
                .unwrap_or_else(|_| ".".to_string());
            if ver_url.as_deref() == Some(norm_url.as_str())
                && ver_root.eq_ignore_ascii_case(&norm_root)
            {
                out.push(pkg.package_id.clone());
            }
        }
    }
    Ok(out)
}

async fn load_package(
    conn: &mut PgConnection,
    ns: &str,
    package_id: &str,
) -> Result<Option<PackageRow>> {
    let row: Option<PackageRow> = sqlx::query_as(concat!(
        r#"SELECT "#,
        package_cols!(),
        r#" FROM "Packages"
           WHERE "Namespace" = $1 AND "PackageId" = $2"#
    ))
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
    let versions: Vec<VersionRow> = sqlx::query_as(concat!(
        r#"SELECT "#,
        version_cols!(),
        r#" FROM "PackageVersions"
           WHERE "PackageId" = $1"#
    ))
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
        .and_then(Value::as_str)
        .unwrap_or(&pkg.package_id)
        .to_string();
    let description = manifest
        .and_then(|m| m.get("description"))
        .and_then(Value::as_str)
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
