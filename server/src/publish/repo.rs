use super::archive::{
    extract_zip_to, inspect_archive, stage_path_to_zip, strip_temp_root, survey_zip,
};
use super::bindings::{normalize_repo_url, normalize_source_root, resolve_binding_for_repo};
use super::model::{
    blank, check_owner, format_commas, is_valid_package_id, merge_tags, ordinal_cmp, CheckFailure,
    CheckedArchive, Provenance, PublishInput, RemovedPackage, RepositoryPackage, RepositoryPublish,
    ValidationError, MAX_CHANGELOG,
};
use super::plans;
use super::service::{
    apply_listing_update, archive_package, compare_digests, dry_run_package,
    live_revision_snapshot, live_version, managed_packages_for_repo, next_version, policy_digest,
    publish_package, DigestComparison,
};
use crate::{AppState, Error, Identity, Result};
use agent_plugins_package::hash::sha256_hex;
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const ACTION_FAILED: &str = "failed";
pub const ACTION_PUBLISHED: &str = "published";
pub const ACTION_METADATA_ONLY: &str = "metadata-only";
pub const ACTION_UNCHANGED: &str = "unchanged";
pub const ACTION_WOULD_PUBLISH: &str = "would-publish";
pub const ACTION_SKIPPED: &str = "skipped";

#[derive(Clone, Debug)]
pub struct RepositoryInput {
    pub namespace: String,
    pub archive: Vec<u8>,
    pub dry_run: bool,
    pub prune: bool,
    pub source_repo_url: Option<String>,
    pub source_branch: Option<String>,
    pub source_commit: Option<String>,
    pub source_root: Option<String>,
    pub run_url: Option<String>,
    pub changelog: Option<String>,
    pub if_plan: Option<Uuid>,
}

struct DiscoveredEntry {
    path: String,
    package_id: String,
    stage: PathBuf,
}

struct ExtractedRepo {
    found: Vec<DiscoveredEntry>,
    initial_results: Vec<RepositoryPackage>,
    has_manifest: bool,
}

pub async fn publish_repository(
    state: &AppState,
    user: &Identity,
    request: RepositoryInput,
) -> Result<RepositoryPublish> {
    let ns = request.namespace.clone();
    check_owner(user, &ns)?;

    if let Some(changelog) = &request.changelog {
        let len = changelog.chars().count();
        if len > MAX_CHANGELOG {
            return Err(Error::invalid(format!(
                "The changelog is at most {} characters; this one has {}.",
                format_commas(MAX_CHANGELOG),
                format_commas(len)
            )));
        }
    }
    if request
        .source_repo_url
        .as_deref()
        .is_some_and(|s| s.chars().count() > 512)
        || request
            .source_branch
            .as_deref()
            .is_some_and(|s| s.chars().count() > 256)
        || request
            .source_commit
            .as_deref()
            .is_some_and(|s| s.chars().count() > 64)
        || request
            .run_url
            .as_deref()
            .is_some_and(|s| s.chars().count() > 512)
    {
        return Err(Error::invalid(
            "sourceRepoUrl/runUrl are at most 512 characters, sourceBranch 256, and sourceCommit 64.",
        ));
    }

    let source_root = normalize_source_root(request.source_root.as_deref())?;
    let archive_digest = sha256_hex(&request.archive);

    // If replaying an already-applied repo plan after a timeout, return its recorded result.
    if !request.dry_run {
        if let Some(plan_id) = request.if_plan {
            let mut conn = state.db.acquire().await?;
            if let Some(plan) = plans::load_plan(&mut conn, plan_id).await? {
                if matches!(plan.status.as_str(), "applied" | "failed")
                    && plan.kind == plans::KIND_REPO
                    && plan.actor.eq_ignore_ascii_case(&user.account)
                    && plan.namespace == ns
                    && plan.archive_digest == archive_digest
                {
                    if let Some(recorded) = plan.result_json {
                        if let Ok(report) = serde_json::from_value::<RepositoryPublish>(recorded.0)
                        {
                            return Ok(report);
                        }
                    }
                }
            }
        }
    }

    // Resolve registered CI binding (and enforce token-pinned binding restrictions).
    let binding = resolve_binding_for_repo(
        &state.db,
        user,
        &ns,
        request.source_repo_url.as_deref(),
        request.source_branch.as_deref(),
        &source_root,
    )
    .await?;

    let provenance_mode = infer_provenance_mode(user, request.source_repo_url.as_deref());

    let temp = tempfile::tempdir()?;
    let input_dir = temp.path().join("repository");
    let input_for_blocking = input_dir.clone();
    let archive_bytes = request.archive.clone();
    let ns_for_blocking = ns.clone();

    let ExtractedRepo {
        found,
        initial_results,
        has_manifest,
    } = crate::blocking(move || {
        extract_and_discover(&archive_bytes, &input_for_blocking, &ns_for_blocking)
    })
    .await?;

    if request.prune && !has_manifest {
        return Err(Error::invalid(
            "Pruning requires an explicit `agent-plugins.json` manifest listing every package for this source root.",
        ));
    }

    let mut results = initial_results;
    let provenance_base = Provenance {
        source_repo_url: blank(request.source_repo_url.as_deref()),
        source_branch: blank(request.source_branch.as_deref()),
        source_path: None,
        source_commit: blank(request.source_commit.as_deref()),
        source_root: Some(source_root.clone()),
        run_url: blank(request.run_url.as_deref()),
        binding_id: binding.as_ref().map(|b| b.id),
        provenance_mode: Some(provenance_mode.to_string()),
    };

    // Capture live revisions for every discovered package (bound into plans).
    let mut live_revisions: BTreeMap<String, Value> = BTreeMap::new();
    for entry in &found {
        live_revisions.insert(
            entry.package_id.clone(),
            live_revision_snapshot(&state.db, &ns, &entry.package_id).await?,
        );
    }

    // Plan every package first: stage, inspect, compare both digests, and dry-run.
    let mut planned: Vec<PlannedWork> = Vec::new();
    for entry in found {
        match plan_one(
            state,
            user,
            &ns,
            &entry,
            &input_dir,
            request.changelog.as_deref(),
            &provenance_base,
        )
        .await
        {
            Ok(PlanOutcome::Unchanged(pkg)) => results.push(pkg),
            Ok(PlanOutcome::MetadataOnly {
                pkg,
                checked,
                provenance,
            }) => {
                let idx = results.len();
                planned.push(PlannedWork::MetadataOnly {
                    idx,
                    package_id: entry.package_id,
                    checked,
                    provenance,
                });
                results.push(pkg);
            }
            Ok(PlanOutcome::WouldPublish {
                pkg,
                publish_input,
                checked,
            }) => {
                let idx = results.len();
                planned.push(PlannedWork::Publish {
                    idx,
                    publish_input,
                    checked,
                });
                results.push(pkg);
            }
            Err(failure) => {
                results.push(fail(
                    Some(entry.package_id),
                    entry.path,
                    failure.into_validation_errors(),
                ));
            }
        }
    }

    let present: HashSet<String> = results
        .iter()
        .filter_map(|r| r.package_id.clone())
        .collect();
    let candidate_removed = list_removed_packages(
        &state.db,
        &ns,
        provenance_base.source_repo_url.as_deref(),
        &source_root,
        &present,
    )
    .await?;

    let preflight_failed = results.iter().any(|r| r.action == ACTION_FAILED);

    // Verify bound plan before applying any writes.
    if !request.dry_run {
        if let Some(plan_id) = request.if_plan {
            let mut conn = state.db.acquire().await?;
            verify_repo_plan(
                &mut conn,
                state,
                user,
                plan_id,
                &ns,
                binding.as_ref().map(|b| b.id),
                &archive_digest,
                provenance_base.source_commit.as_deref(),
                &live_revisions,
                request.prune,
                &candidate_removed,
            )
            .await?;
        }
    }

    // All-or-nothing preflight: apply only when every discovered package passed.
    let mut apply_failed = false;
    let mut any_committed = false;
    if !request.dry_run && !preflight_failed {
        for work in planned {
            match work {
                PlannedWork::MetadataOnly {
                    idx,
                    package_id,
                    checked,
                    provenance,
                } => {
                    match apply_listing_update(
                        state,
                        user,
                        &ns,
                        &package_id,
                        &checked,
                        Some(&provenance),
                        false,
                    )
                    .await
                    {
                        Ok((ver, rev)) => {
                            any_committed = true;
                            results[idx].action = ACTION_METADATA_ONLY.to_string();
                            results[idx].version = Some(ver.version);
                            results[idx].listing_revision = Some(rev);
                            results[idx].tags = ver.tags;
                            results[idx].warnings = ver.warnings;
                        }
                        Err(failure) => {
                            apply_failed = true;
                            results[idx].action = ACTION_FAILED.to_string();
                            results[idx].errors = failure.into_validation_errors();
                        }
                    }
                }
                PlannedWork::Publish {
                    idx,
                    publish_input,
                    checked,
                } => match publish_package(state, user, *publish_input, Some(*checked)).await {
                    Ok(committed) => {
                        any_committed = true;
                        results[idx].action = ACTION_PUBLISHED.to_string();
                        results[idx].version = Some(committed.version.version);
                        results[idx].listing_revision = Some(committed.version.listing_revision);
                        results[idx].tags = committed.version.tags;
                        results[idx].warnings = committed.version.warnings;
                    }
                    Err(failure) => {
                        apply_failed = true;
                        results[idx].action = ACTION_FAILED.to_string();
                        results[idx].errors = failure.into_validation_errors();
                    }
                },
            }
        }
    }

    drop(temp);

    // Skip archival on empty discovery, partial runs, conflicts, preflight failure, or ANY apply failure!
    let should_prune = request.prune
        && !request.dry_run
        && !preflight_failed
        && !apply_failed
        && !present.is_empty()
        && has_manifest;
    let mut removed = Vec::with_capacity(candidate_removed.len());
    for package_id in &candidate_removed {
        if should_prune {
            archive_package(state, user, &ns, package_id).await?;
            any_committed = true;
        }
        removed.push(RemovedPackage {
            package_id: package_id.clone(),
            action: if should_prune { "archived" } else { "reported" }.to_string(),
        });
    }

    results.sort_by(|a, b| {
        let ka = a.package_id.as_deref().unwrap_or(&a.path);
        let kb = b.package_id.as_deref().unwrap_or(&b.path);
        ordinal_cmp(ka, kb)
    });
    let failed = results.iter().any(|r| r.action == ACTION_FAILED);

    let mut report = RepositoryPublish {
        namespace: ns.clone(),
        dry_run: request.dry_run,
        packages: results,
        removed,
        failed,
        plan_id: None,
        expires_at: None,
        source_root: Some(source_root.clone()),
        provenance_mode: Some(provenance_mode.to_string()),
    };

    if request.dry_run && !failed {
        let preview_json = serde_json::to_value(&report).unwrap_or(Value::Null);
        let (plan_id, expires_at) = plans::create_plan(
            &state.db,
            plans::NewPlan {
                kind: plans::KIND_REPO,
                actor: user.account.clone(),
                namespace: ns.clone(),
                package_id: None,
                binding_id: binding.as_ref().map(|b| b.id),
                target_visibility: None,
                archive_digest,
                content_digest: None,
                listing_digest: None,
                live_revisions: json!(live_revisions),
                policy_digest: policy_digest(state),
                removal_list: candidate_removed,
                source_repo_url: provenance_base.source_repo_url.clone(),
                source_branch: provenance_base.source_branch.clone(),
                source_commit: provenance_base.source_commit.clone(),
                source_root: Some(source_root.clone()),
                preview: preview_json,
            },
        )
        .await?;
        report.plan_id = Some(plan_id.to_string());
        report.expires_at = Some(expires_at);
    } else if !request.dry_run {
        let mut tx = state.db.begin().await?;
        crate::db::lock(&mut tx, &ns).await?;
        if let Some(plan_id) = request.if_plan {
            let recorded = serde_json::to_value(&report).unwrap_or(Value::Null);
            plans::mark_applied(
                &mut tx,
                plan_id,
                if failed { "failed" } else { "applied" },
                &recorded,
            )
            .await?;
        }
        if any_committed {
            plans::supersede_older_repo_plans(
                &mut tx,
                &ns,
                binding.as_ref().map(|b| b.id),
                provenance_base.source_repo_url.as_deref(),
                Some(&source_root),
                request.if_plan,
            )
            .await?;
        }
        tx.commit().await?;
    }

    Ok(report)
}

#[allow(clippy::too_many_arguments)]
async fn verify_repo_plan(
    conn: &mut sqlx::PgConnection,
    state: &AppState,
    user: &Identity,
    plan_id: Uuid,
    ns: &str,
    binding_id: Option<i32>,
    archive_digest: &str,
    source_commit: Option<&str>,
    live_revisions: &BTreeMap<String, Value>,
    prune: bool,
    candidate_removed: &[String],
) -> Result<()> {
    let Some(plan) = plans::load_plan(conn, plan_id).await? else {
        return Err(plans::plan_drift(format!(
            "Repository plan {plan_id} was not found. Run publish-repo --dry-run again."
        )));
    };
    if plan.kind != plans::KIND_REPO {
        return Err(plans::plan_drift(
            "This plan ID belongs to a single-package publish, not publish-repo.",
        ));
    }
    if plan.status != "pending" {
        return Err(plans::plan_drift(format!(
            "Repository plan {plan_id} is no longer pending (status: {}). A newer run may have won; generate a fresh plan.",
            plan.status
        )));
    }
    if plan.expires_at <= Utc::now() {
        return Err(plans::plan_drift(format!(
            "Repository plan {plan_id} expired. Generate a fresh preview plan."
        )));
    }
    if !plan.actor.eq_ignore_ascii_case(&user.account) || plan.namespace != ns {
        return Err(plans::plan_drift(
            "Repository plan actor or namespace does not match this request.",
        ));
    }
    if plan.binding_id != binding_id {
        return Err(plans::plan_drift(
            "Repository plan binding does not match the active binding.",
        ));
    }
    if plan.archive_digest != archive_digest {
        return Err(plans::plan_drift(
            "Repository archive bytes differ from the previewed plan.",
        ));
    }
    if plan.source_commit.as_deref() != source_commit {
        return Err(plans::plan_drift(
            "Repository commit differs from the previewed plan.",
        ));
    }
    if plan.policy_digest != policy_digest(state) {
        return Err(plans::plan_drift(
            "Marketplace publishing policy changed since the plan was created.",
        ));
    }
    if plan.live_revisions_json.0 != json!(live_revisions) {
        return Err(plans::plan_drift(
            "Catalog revisions changed since the plan was created (stale merge or concurrent release). Re-run preview.",
        ));
    }
    if prune && plan.removal_list != candidate_removed {
        return Err(plans::plan_drift(
            "The packages to prune do not match the approved removal list in the plan.",
        ));
    }
    Ok(())
}

fn infer_provenance_mode(user: &Identity, repo_url: Option<&str>) -> &'static str {
    if let Some(repo_slug) = user.account.strip_prefix("github:") {
        if let Some(url) = repo_url {
            let norm = normalize_repo_url(url);
            if norm.ends_with(&format!("/{}", repo_slug.to_ascii_lowercase())) {
                return "verified";
            }
        }
    }
    "claimed"
}

enum PlannedWork {
    Publish {
        idx: usize,
        publish_input: Box<PublishInput>,
        checked: Box<CheckedArchive>,
    },
    MetadataOnly {
        idx: usize,
        package_id: String,
        checked: Box<CheckedArchive>,
        provenance: Provenance,
    },
}

enum PlanOutcome {
    Unchanged(RepositoryPackage),
    MetadataOnly {
        pkg: RepositoryPackage,
        checked: Box<CheckedArchive>,
        provenance: Provenance,
    },
    WouldPublish {
        pkg: RepositoryPackage,
        publish_input: Box<PublishInput>,
        checked: Box<CheckedArchive>,
    },
}

async fn plan_one(
    state: &AppState,
    user: &Identity,
    ns: &str,
    entry: &DiscoveredEntry,
    repo_root: &Path,
    changelog: Option<&str>,
    provenance_base: &Provenance,
) -> std::result::Result<PlanOutcome, CheckFailure> {
    let bytes = stage_path_to_zip(
        entry.stage.clone(),
        ns.to_string(),
        entry.package_id.clone(),
        repo_root.to_path_buf(),
    )
    .await?;
    let checked = inspect_archive(ns, &entry.package_id, bytes.clone()).await?;
    let tags = merge_tags(&[], &checked.package.tags);
    let provenance = Provenance {
        source_path: Some(entry.path.clone()),
        ..provenance_base.clone()
    };

    match compare_digests(state, ns, &entry.package_id, &checked).await? {
        DigestComparison::Unchanged {
            live_version: live,
            listing_revision,
        } => {
            // Still verify Git ownership/adoption/collision even when bytes match.
            let _ = apply_listing_update(
                state,
                user,
                ns,
                &entry.package_id,
                &checked,
                Some(&provenance),
                true,
            )
            .await?;
            return Ok(PlanOutcome::Unchanged(RepositoryPackage {
                package_id: Some(entry.package_id.clone()),
                path: entry.path.clone(),
                action: ACTION_UNCHANGED.to_string(),
                version: Some(live.clone()),
                live_version: Some(live),
                tags,
                errors: Vec::new(),
                files: Vec::new(),
                warnings: Vec::new(),
                listing_revision: Some(listing_revision),
                content_digest: Some(checked.content_digest),
                listing_digest: Some(checked.listing_digest),
            }));
        }
        DigestComparison::MetadataOnly {
            live_version: live,
            listing_revision,
        } => {
            let (preview_ver, next_rev) = apply_listing_update(
                state,
                user,
                ns,
                &entry.package_id,
                &checked,
                Some(&provenance),
                true,
            )
            .await?;
            let pkg = RepositoryPackage {
                package_id: Some(entry.package_id.clone()),
                path: entry.path.clone(),
                action: ACTION_METADATA_ONLY.to_string(),
                version: Some(live.clone()),
                live_version: Some(live),
                tags: preview_ver.tags,
                errors: Vec::new(),
                files: Vec::new(),
                warnings: preview_ver.warnings,
                listing_revision: Some(next_rev.max(listing_revision + 1)),
                content_digest: Some(checked.content_digest.clone()),
                listing_digest: Some(checked.listing_digest.clone()),
            };
            return Ok(PlanOutcome::MetadataOnly {
                pkg,
                checked: Box::new(checked),
                provenance,
            });
        }
        DigestComparison::Changed => {}
    }

    let next_ver = next_version(&state.db, ns, &entry.package_id).await?;
    let publish_input = PublishInput {
        namespace: ns.to_string(),
        package_id: entry.package_id.clone(),
        version: next_ver,
        tags: Vec::new(),
        changelog: changelog.map(str::to_string),
        archive: bytes,
        visibility: None,
        groups: Vec::new(),
        provenance: Some(provenance),
        if_plan: None,
    };
    let dry = dry_run_package(state, user, &publish_input, Some(checked.clone())).await?;
    let live = live_version(&state.db, ns, &entry.package_id).await?;
    let pkg = RepositoryPackage {
        package_id: Some(entry.package_id.clone()),
        path: entry.path.clone(),
        action: ACTION_WOULD_PUBLISH.to_string(),
        version: Some(dry.version),
        live_version: live,
        tags: dry.tags,
        errors: Vec::new(),
        files: dry.files,
        warnings: dry.warnings,
        listing_revision: Some(dry.listing_revision),
        content_digest: Some(checked.content_digest.clone()),
        listing_digest: Some(checked.listing_digest.clone()),
    };
    Ok(PlanOutcome::WouldPublish {
        pkg,
        publish_input: Box::new(publish_input),
        checked: Box::new(checked),
    })
}

fn extract_and_discover(archive: &[u8], input_dir: &Path, ns: &str) -> Result<ExtractedRepo> {
    let survey = survey_zip(archive)?;
    extract_zip_to(archive, &survey.prefix, input_dir)?;
    let canonical_input = input_dir
        .canonicalize()
        .unwrap_or_else(|_| input_dir.to_path_buf());

    let (mut found, mut results, fatal) =
        match agent_plugins_package::staging::discover(&canonical_input, ns) {
            Ok(discovery) => {
                let found = discovery
                    .packages
                    .into_iter()
                    .map(|pkg| {
                        let stage = if pkg.path.is_empty() {
                            canonical_input.clone()
                        } else {
                            canonical_input.join(&pkg.path)
                        };
                        DiscoveredEntry {
                            path: pkg.path,
                            package_id: pkg.package_id,
                            stage,
                        }
                    })
                    .collect::<Vec<_>>();
                let results = discovery
                    .errors
                    .into_iter()
                    .map(|(path, message)| {
                        let cleaned_path = strip_temp_root(&path, &canonical_input, input_dir);
                        let cleaned_msg = strip_temp_root(&message, &canonical_input, input_dir);
                        fail(
                            None,
                            cleaned_path,
                            vec![ValidationError::new("", cleaned_msg)],
                        )
                    })
                    .collect::<Vec<_>>();
                (found, results, None)
            }
            Err(err) => (
                Vec::new(),
                Vec::new(),
                Some(strip_temp_root(&err, &canonical_input, input_dir)),
            ),
        };

    if !survey.has_manifest {
        let skill_paths: Vec<String> = found.iter().map(|p| p.path.clone()).collect();
        let mut docs =
            agent_plugins_package::staging::discover_mcp_documents(&canonical_input, &skill_paths)
                .map_err(Error::invalid)?;
        docs.sort_by(|a, b| ordinal_cmp(&a.0, &b.0));
        for (path, package_id) in docs {
            if !is_valid_package_id(&package_id) {
                results.push(fail(
                    None,
                    path.clone(),
                    vec![ValidationError::new(
                        path,
                        format!(
                            "{package_id} can't be a package id. Name the file with lowercase letters, digits, and hyphens, like warehouse.mcp.json."
                        ),
                    )],
                ));
            } else if let Some(other) = found.iter().find(|other| other.package_id == package_id) {
                results.push(fail(
                    Some(package_id.clone()),
                    path.clone(),
                    vec![ValidationError::new(
                        path.clone(),
                        format!(
                            "Two packages are named {package_id}: {} and {path}. Rename one.",
                            display_folder(&other.path)
                        ),
                    )],
                ));
            } else {
                let stage = canonical_input.join(&path);
                found.push(DiscoveredEntry {
                    path,
                    package_id,
                    stage,
                });
            }
        }
    }

    if found.is_empty() && results.is_empty() {
        let message = match fatal {
            Some(text) => text.replace(
                "No skills found: nothing here has a SKILL.md file",
                "Nothing to publish: nothing here has a SKILL.md file or an MCP document (mcp/*.json, *.mcp.json)",
            ),
            None => "Nothing to publish: the repository has no skills or MCP documents.".to_string(),
        };
        return Err(Error::invalid(message));
    }

    Ok(ExtractedRepo {
        found,
        initial_results: results,
        has_manifest: survey.has_manifest,
    })
}

async fn list_removed_packages(
    db: &sqlx::PgPool,
    ns: &str,
    repo_url: Option<&str>,
    source_root: &str,
    present: &HashSet<String>,
) -> Result<Vec<String>> {
    let Some(url) = repo_url else {
        return Ok(Vec::new());
    };
    let mut gone: Vec<String> = managed_packages_for_repo(db, ns, url, source_root)
        .await?
        .into_iter()
        .filter(|pkg_id| !present.contains(pkg_id))
        .collect();
    gone.sort_by(|a, b| ordinal_cmp(a, b));
    Ok(gone)
}

/// Renders the repository publish report as Markdown for CI job summaries and logs.
pub fn render_markdown(report: &RepositoryPublish, public_base_url: &str) -> String {
    let base_url = public_base_url.trim_end_matches('/');
    let failed = report
        .packages
        .iter()
        .filter(|p| p.action == ACTION_FAILED)
        .count();
    let going = report
        .packages
        .iter()
        .filter(|p| p.action == ACTION_WOULD_PUBLISH || p.action == ACTION_PUBLISHED)
        .count();
    let metadata_only = report
        .packages
        .iter()
        .filter(|p| p.action == ACTION_METADATA_ONLY)
        .count();
    let unchanged = report
        .packages
        .iter()
        .filter(|p| p.action == ACTION_UNCHANGED)
        .count();
    let published = report
        .packages
        .iter()
        .filter(|p| p.action == ACTION_PUBLISHED)
        .count();
    let skipped = report
        .packages
        .iter()
        .filter(|p| p.action == ACTION_SKIPPED)
        .count();

    let headline = if failed > 0 && (published > 0 || metadata_only > 0) {
        let mut parts = Vec::new();
        if published > 0 {
            parts.push(format!("published {published}"));
        }
        if metadata_only > 0 {
            parts.push(format!("{metadata_only} metadata-only"));
        }
        parts.push(format!("{failed} failed"));
        if skipped > 0 {
            parts.push(format!("{skipped} skipped"));
        }
        parts.join(", ")
    } else if failed > 0 && report.dry_run {
        format!("{failed} of {} failed (dry run)", report.packages.len())
    } else if failed > 0 {
        format!(
            "{failed} of {} failed, so nothing was published",
            report.packages.len()
        )
    } else if going == 0 && metadata_only == 0 {
        format!("nothing to publish, {unchanged} unchanged")
    } else if report.dry_run {
        if metadata_only > 0 {
            format!("{going} to publish, {metadata_only} metadata-only, {unchanged} unchanged (dry run)")
        } else {
            format!("{going} to publish, {unchanged} unchanged (dry run)")
        }
    } else if metadata_only > 0 {
        format!("published {published}, {metadata_only} metadata-only, {unchanged} unchanged")
    } else {
        format!("published {published}, {unchanged} unchanged")
    };

    let mut text = format!(
        "### {}: {headline}\n\n| Package | Version | Change |\n| --- | --- | --- |\n",
        report.namespace
    );

    for pkg in &report.packages {
        let name = match &pkg.package_id {
            Some(id) => format!("[{id}]({base_url}/p/{}/{id})", report.namespace),
            None => format!("`{}`", pkg.path),
        };
        let version = match pkg.action.as_str() {
            ACTION_WOULD_PUBLISH | ACTION_PUBLISHED => match (&pkg.live_version, &pkg.version) {
                (None, Some(v)) => format!("{v} (new)"),
                (Some(live), Some(v)) => format!("{live} \u{2192} {v}"),
                _ => String::new(),
            },
            ACTION_METADATA_ONLY => match (&pkg.version, pkg.listing_revision) {
                (Some(v), Some(rev)) => format!("{v} (listing rev {rev})"),
                (Some(v), None) => v.clone(),
                _ => String::new(),
            },
            ACTION_UNCHANGED => pkg.version.clone().unwrap_or_default(),
            _ => pkg.live_version.clone().unwrap_or_default(),
        };
        let change = match pkg.action.as_str() {
            ACTION_WOULD_PUBLISH | ACTION_PUBLISHED => {
                if pkg.live_version.is_none() {
                    format!("{} file(s)", pkg.files.len())
                } else {
                    pkg.files
                        .iter()
                        .filter(|f| f.status != "same")
                        .map(|f| format!("{} `{}`", f.status, f.path))
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            }
            ACTION_METADATA_ONLY => "metadata-only listing update".to_string(),
            ACTION_UNCHANGED => "unchanged".to_string(),
            ACTION_SKIPPED => "skipped".to_string(),
            _ => "**failed**, see below".to_string(),
        };
        let _ = writeln!(text, "| {name} | {version} | {change} |");
    }

    for pkg in report
        .packages
        .iter()
        .filter(|p| !p.errors.is_empty() || !p.warnings.is_empty())
    {
        let label = pkg.package_id.as_deref().unwrap_or(&pkg.path);
        let suffix = if !pkg.path.is_empty() && pkg.package_id.is_some() {
            format!(" (`{}`)", pkg.path)
        } else {
            String::new()
        };
        let _ = write!(text, "\n**{label}**{suffix}\n\n");
        for error in &pkg.errors {
            if error.path.is_empty() {
                let _ = writeln!(text, "- {}", error.message);
            } else {
                let _ = writeln!(text, "- `{}`: {}", error.path, error.message);
            }
        }
        for warning in &pkg.warnings {
            let _ = writeln!(text, "- Warning: {warning}");
        }
    }

    if !report.removed.is_empty() {
        let archived: Vec<&str> = report
            .removed
            .iter()
            .filter(|r| r.action == "archived")
            .map(|r| r.package_id.as_str())
            .collect();
        let reported: Vec<&str> = report
            .removed
            .iter()
            .filter(|r| r.action == "reported")
            .map(|r| r.package_id.as_str())
            .collect();
        if !archived.is_empty() {
            let _ = writeln!(
                text,
                "\nArchived, because the repository no longer holds them: {}.",
                archived.join(", ")
            );
        }
        if !reported.is_empty() {
            let _ = writeln!(
                text,
                "\nNo longer in the repository (publish with prune to archive them): {}.",
                reported.join(", ")
            );
        }
    }

    text
}

fn display_folder(path: &str) -> &str {
    if path.is_empty() {
        "the top folder"
    } else {
        path
    }
}

fn fail(
    package_id: Option<String>,
    path: String,
    errors: Vec<ValidationError>,
) -> RepositoryPackage {
    RepositoryPackage {
        package_id,
        path,
        action: ACTION_FAILED.to_string(),
        version: None,
        live_version: None,
        tags: Vec::new(),
        errors,
        files: Vec::new(),
        warnings: Vec::new(),
        listing_revision: None,
        content_digest: None,
        listing_digest: None,
    }
}
