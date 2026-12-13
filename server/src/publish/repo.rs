use super::archive::{
    extract_zip_to, inspect_archive, stage_path_to_zip, strip_temp_root, survey_zip,
};
use super::model::{
    blank, check_owner, format_commas, is_valid_package_id, merge_tags, ordinal_cmp, CheckFailure,
    CheckedArchive, Provenance, PublishInput, RemovedPackage, RepositoryPackage, RepositoryPublish,
    ValidationError, MAX_CHANGELOG,
};
use super::service::{
    archive_package, dry_run_package, live_version, managed_packages_for_repo, next_version,
    publish_package, unchanged_version,
};
use crate::{AppState, Error, Identity, Result};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

pub const ACTION_FAILED: &str = "failed";
pub const ACTION_PUBLISHED: &str = "published";
pub const ACTION_UNCHANGED: &str = "unchanged";
pub const ACTION_WOULD_PUBLISH: &str = "would-publish";

#[derive(Clone, Debug)]
pub struct RepositoryInput {
    pub namespace: String,
    pub archive: Vec<u8>,
    pub dry_run: bool,
    pub prune: bool,
    pub source_repo_url: Option<String>,
    pub source_branch: Option<String>,
    pub source_commit: Option<String>,
    pub changelog: Option<String>,
}

struct DiscoveredEntry {
    path: String,
    package_id: String,
    stage: PathBuf,
}

struct ExtractedRepo {
    found: Vec<DiscoveredEntry>,
    initial_results: Vec<RepositoryPackage>,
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
    {
        return Err(Error::invalid(
            "sourceRepoUrl is at most 512 characters, sourceBranch 256, and sourceCommit 64.",
        ));
    }

    let temp = tempfile::tempdir()?;
    let input_dir = temp.path().join("repository");
    let input_for_blocking = input_dir.clone();
    let archive_bytes = request.archive.clone();
    let ns_for_blocking = ns.clone();

    let ExtractedRepo {
        found,
        initial_results,
    } = crate::blocking(move || {
        extract_and_discover(&archive_bytes, &input_for_blocking, &ns_for_blocking)
    })
    .await?;

    let mut results = initial_results;
    let provenance_base = Provenance {
        source_repo_url: blank(request.source_repo_url.as_deref()),
        source_branch: blank(request.source_branch.as_deref()),
        source_path: None,
        source_commit: blank(request.source_commit.as_deref()),
    };

    // Plan every package first: stage, inspect, check unchanged, and dry-run.
    let mut planned: Vec<(usize, PublishInput, CheckedArchive)> = Vec::new();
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
            Ok(PlanOutcome::WouldPublish {
                pkg,
                publish_input,
                checked,
            }) => {
                let idx = results.len();
                planned.push((idx, *publish_input, *checked));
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

    // All-or-nothing preflight: publish only when every discovered package passed.
    let preflight_failed = results.iter().any(|r| r.action == ACTION_FAILED);
    if !request.dry_run && !preflight_failed {
        for (idx, publish_input, checked) in planned {
            match publish_package(state, user, publish_input, Some(checked)).await {
                Ok(committed) => {
                    results[idx].action = ACTION_PUBLISHED.to_string();
                    results[idx].version = Some(committed.version.version);
                    results[idx].tags = committed.version.tags;
                    results[idx].warnings = committed.version.warnings;
                }
                Err(failure) => {
                    // Another publish got in between, or the store failed: keep going so a rerun finishes it.
                    results[idx].action = ACTION_FAILED.to_string();
                    results[idx].errors = failure.into_validation_errors();
                }
            }
        }
    }

    // Drop extracted repository tempdir before DB cleanup queries finish.
    drop(temp);

    let present: HashSet<String> = results
        .iter()
        .filter_map(|r| r.package_id.clone())
        .collect();
    let should_prune = request.prune && !request.dry_run && !preflight_failed;
    let removed = find_and_prune_removed(
        state,
        user,
        &ns,
        provenance_base.source_repo_url.as_deref(),
        &present,
        should_prune,
    )
    .await?;

    results.sort_by(|a, b| {
        let ka = a.package_id.as_deref().unwrap_or(&a.path);
        let kb = b.package_id.as_deref().unwrap_or(&b.path);
        ordinal_cmp(ka, kb)
    });
    let failed = results.iter().any(|r| r.action == ACTION_FAILED);

    Ok(RepositoryPublish {
        namespace: ns,
        dry_run: request.dry_run,
        packages: results,
        removed,
        failed,
    })
}

enum PlanOutcome {
    Unchanged(RepositoryPackage),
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

    if let Some(live) = unchanged_version(state, ns, &entry.package_id, &bytes).await? {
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
        }));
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
        provenance: Some(Provenance {
            source_path: Some(entry.path.clone()),
            ..provenance_base.clone()
        }),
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
        for (path, package_id) in discover_mcp_documents(&canonical_input, &skill_paths)? {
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
    })
}

/// Finds MCP documents outside discovered skill folders: every `*.json` directly inside an `mcp/`
/// directory and every `*.mcp.json`, skipping hidden directories/files and `node_modules`.
fn discover_mcp_documents(root: &Path, skill_paths: &[String]) -> Result<Vec<(String, String)>> {
    let mut json_files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                continue;
            }
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if name_str.starts_with('.') || name_str == "node_modules" {
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                stack.push(path);
            } else if file_type.is_file()
                && strip_suffix_ignore_ascii_case(name_str, ".json").is_some()
            {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                json_files.push(rel);
            }
        }
    }

    json_files.sort_by(|a, b| ordinal_cmp(a, b));

    let mut out = Vec::new();
    for relative in json_files {
        let segments: Vec<&str> = relative.split('/').collect();
        if segments
            .iter()
            .any(|seg| seg.starts_with('.') || *seg == "node_modules")
        {
            continue;
        }
        if skill_paths
            .iter()
            .any(|skill| skill.is_empty() || relative.starts_with(&format!("{skill}/")))
        {
            continue;
        }
        let Some(&name) = segments.last() else {
            continue;
        };
        if let Some(stem) = strip_suffix_ignore_ascii_case(name, ".mcp.json") {
            if !stem.is_empty() {
                let id = stem.to_ascii_lowercase();
                out.push((relative, id));
            }
        } else if segments.len() >= 2 && segments[segments.len() - 2] == "mcp" {
            if let Some(stem) = strip_suffix_ignore_ascii_case(name, ".json") {
                let id = stem.to_ascii_lowercase();
                out.push((relative, id));
            }
        }
    }
    Ok(out)
}

fn strip_suffix_ignore_ascii_case<'a>(text: &'a str, suffix: &str) -> Option<&'a str> {
    let bytes = text.as_bytes();
    let suffix_bytes = suffix.as_bytes();
    if bytes.len() >= suffix_bytes.len()
        && bytes[bytes.len() - suffix_bytes.len()..].eq_ignore_ascii_case(suffix_bytes)
    {
        Some(&text[..text.len() - suffix.len()])
    } else {
        None
    }
}

async fn find_and_prune_removed(
    state: &AppState,
    user: &Identity,
    ns: &str,
    repo_url: Option<&str>,
    present: &HashSet<String>,
    prune: bool,
) -> Result<Vec<RemovedPackage>> {
    let Some(url) = repo_url else {
        return Ok(Vec::new());
    };
    let mut gone: Vec<String> = managed_packages_for_repo(&state.db, ns, url)
        .await?
        .into_iter()
        .filter(|pkg_id| !present.contains(pkg_id))
        .collect();
    gone.sort_by(|a, b| ordinal_cmp(a, b));

    let mut removed = Vec::with_capacity(gone.len());
    for package_id in gone {
        if prune {
            archive_package(state, user, ns, &package_id).await?;
        }
        removed.push(RemovedPackage {
            package_id,
            action: if prune { "archived" } else { "reported" }.to_string(),
        });
    }
    Ok(removed)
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

    let headline = if failed > 0 && published > 0 {
        format!("published {published}, {failed} failed")
    } else if failed > 0 && report.dry_run {
        format!("{failed} of {} failed (dry run)", report.packages.len())
    } else if failed > 0 {
        format!(
            "{failed} of {} failed, so nothing was published",
            report.packages.len()
        )
    } else if going == 0 {
        format!("nothing to publish, {unchanged} unchanged")
    } else if report.dry_run {
        format!("{going} to publish, {unchanged} unchanged (dry run)")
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
            ACTION_UNCHANGED => "unchanged".to_string(),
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
    }
}
