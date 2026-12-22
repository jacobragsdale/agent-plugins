//! Authoring and CI: validate, publish, publish-repo, publish-status.

use super::base_url;
use super::discover::{compatibility, component_kind, scratch_dir};
use super::effects::{AuthenticatedRead, PreviewUpload, WriteClient};
use crate::cli::{
    AudienceArg, PublishArgs, PublishRepoArgs, PublishStatusArgs, ValidateArgs, Visibility,
};
use crate::error::CliError;
use crate::output::{plain, Report, Text};
use crate::terminal::Session;
use agent_plugins_core::catalog::read_manifest_catalog;
use agent_plugins_core::inspection::inspect_with_options;
use agent_plugins_core::listing::{AudienceFloor, TaxonomySnapshot};
use agent_plugins_core::marketplace::{self, ApiError};
use agent_plugins_core::staging::{
    self, scan_for_secrets, stage_repository_narrow, stage_tree, zip_tree, StageRequest,
};
use reqwest::blocking::multipart::{Form, Part};
use serde_json::{json, Value};
use std::path::Path;

/// The server's limit for one upload, zipped.
const MAX_ARCHIVE_BYTES: u64 = 50 * 1024 * 1024;
/// Maximum packages included inline in concise stdout summaries before setting `truncated: true`.
const MAX_SUMMARY_PACKAGES: usize = 25;

/// What the local helper would refuse to download, in its own limits.
fn size_problems(files: usize, bytes: u64, archive_bytes: u64) -> Vec<String> {
    let mut problems = Vec::new();
    if files > agent_plugins_core::sources::MAX_SOURCE_FILES {
        problems.push(format!(
            "{files} files; a package holds at most {}",
            agent_plugins_core::sources::MAX_SOURCE_FILES
        ));
    }
    if bytes > agent_plugins_core::sources::MAX_SOURCE_BYTES {
        problems.push(format!(
            "{} MB unzipped; the limit is 50 MB",
            bytes / (1024 * 1024)
        ));
    }
    if archive_bytes > MAX_ARCHIVE_BYTES {
        problems.push(format!(
            "{} MB zipped; the limit is 50 MB",
            archive_bytes / (1024 * 1024)
        ));
    }
    problems
}

/// A namespace to validate under when none is named: the manifest's source,
/// else `local`. Validation does not depend on it beyond package naming.
pub(crate) fn validation_namespace(path: &Path, given: Option<&str>) -> String {
    given
        .map(str::to_string)
        .or_else(|| {
            let bytes =
                std::fs::read(path.join(agent_plugins_core::manifest::SOURCE_MANIFEST_FILE))
                    .ok()?;
            let agent_plugins_core::manifest::SourceManifest::V2(manifest) =
                agent_plugins_core::manifest::SourceManifest::from_slice(&bytes).ok()?;
            Some(manifest.source.id)
        })
        .unwrap_or_else(|| "local".to_string())
}

fn load_taxonomy_file(path: &Path) -> Result<TaxonomySnapshot, CliError> {
    let raw = std::fs::read_to_string(path)
        .map_err(|e| CliError::not_found(format!("{}: {e}", path.display())))?;
    serde_json::from_str(&raw).map_err(|e| {
        CliError::validation(format!(
            "{} is not a valid taxonomy snapshot: {e}",
            path.display()
        ))
    })
}

fn write_report_file(path: &Path, data: &Value) -> Result<(), CliError> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| {
            CliError::internal(format!("Could not create {}: {e}", parent.display()))
        })?;
    }
    let pretty =
        serde_json::to_string_pretty(data).map_err(|e| CliError::internal(e.to_string()))?;
    std::fs::write(path, pretty)
        .map_err(|e| CliError::internal(format!("Could not write {}: {e}", path.display())))
}

/// Stages one package the way publishing would and checks it through the shared
/// inspector, secret scan, size limits, and app compatibility check.
fn check_package(
    input: &Path,
    display_path: &str,
    namespace: &str,
    package_id: Option<&str>,
    audience: Option<AudienceArg>,
    taxonomy: Option<&TaxonomySnapshot>,
) -> Result<Value, CliError> {
    let staging = scratch_dir("validate")?;
    let checked = check_staged(
        input,
        display_path,
        namespace,
        package_id,
        audience,
        taxonomy,
        &staging,
    );
    let _ = std::fs::remove_dir_all(&staging);
    checked
}

fn check_staged(
    input: &Path,
    display_path: &str,
    namespace: &str,
    package_id: Option<&str>,
    audience: Option<AudienceArg>,
    taxonomy: Option<&TaxonomySnapshot>,
    staging: &Path,
) -> Result<Value, CliError> {
    let request = StageRequest {
        namespace,
        package_id,
        name: None,
        description: None,
    };
    let invalid = |message: String| {
        json!({
            "path": display_path,
            "packageId": package_id,
            "valid": false,
            "errors": [{ "path": display_path, "message": message }],
            "secrets": [],
            "sizeProblems": [],
            "warnings": [],
            "proposedFixes": [],
        })
    };
    let staged = match stage_tree(input, &request, staging) {
        Ok(staged) => staged,
        Err(message) => return Ok(invalid(message)),
    };

    let floor = audience
        .map(AudienceArg::to_floor)
        .unwrap_or(AudienceFloor::Personal);
    // A definition the marketplace refuses, such as a local stdio server, leaves nothing to inspect.
    let inspected = match inspect_with_options(&staged.root, floor, display_path, taxonomy) {
        Ok(inspected) => inspected,
        Err(message) => return Ok(invalid(message)),
    };

    let report = agent_plugins_core::validate_source(&staged.root.display().to_string());
    let mut errors = match report {
        Ok(report) => {
            let mut errors = report
                .errors
                .iter()
                .map(|error| json!({ "path": error.path, "message": error.message }))
                .collect::<Vec<_>>();
            if report.valid_installs == 0 && errors.is_empty() {
                errors.push(
                    json!({ "path": "", "message": "No supported agent can use this plugin." }),
                );
            }
            errors
        }
        Err(message) => vec![json!({ "path": "", "message": message })],
    };

    let listing_errors = inspected["listingErrors"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut warnings = inspected["listingWarnings"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let proposed_fixes = inspected["proposedFixes"]
        .as_array()
        .cloned()
        .unwrap_or_default();

    // When --audience was explicitly specified (shared/official), listing errors fail validation.
    // When omitted, structural/syntax sidecar errors still fail, while backfill hints surface as warnings.
    if audience.is_some() {
        for err in &listing_errors {
            errors.push(err.clone());
        }
    } else {
        for err in &listing_errors {
            let code = err["code"].as_str().unwrap_or_default();
            if matches!(
                code,
                "invalid_yaml"
                    | "unknown_key"
                    | "invalid_version"
                    | "duplicate_key"
                    | "conflicting_example"
                    | "invalid_side_effect"
                    | "invalid_dependency_id"
                    | "unknown_server_id"
            ) {
                errors.push(err.clone());
            } else {
                warnings.push(err.clone());
            }
        }
    }

    let secrets = scan_for_secrets(&staged.root)
        .map_err(CliError::internal)?
        .into_iter()
        .map(|finding| json!({ "path": finding.path, "reason": finding.reason }))
        .collect::<Vec<_>>();
    let archive_bytes = zip_tree(&staged.root).map_err(CliError::internal)?.len() as u64;
    let limits = size_problems(staged.file_count, staged.total_bytes, archive_bytes);
    let (components, compatible) = match read_manifest_catalog(&staged.root) {
        Ok(catalog) => {
            let components = catalog
                .items
                .values()
                .flat_map(|item| item.components.clone())
                .collect::<Vec<_>>();
            let compatible = compatibility(&components, &staged.root, &[])?;
            (components, compatible)
        }
        Err(message) => {
            errors.push(json!({ "path": "", "message": message }));
            (Vec::new(), Value::Array(Vec::new()))
        }
    };

    let inspected_pkg = inspected["packages"]
        .as_array()
        .and_then(|list| list.first());
    let valid = errors.is_empty() && secrets.is_empty() && limits.is_empty();
    let canonical_id = format!("{namespace}/{}", staged.package_id);

    Ok(json!({
        "id": canonical_id,
        "path": display_path,
        "namespace": namespace,
        "packageId": staged.package_id,
        "valid": valid,
        "fileCount": staged.file_count,
        "totalBytes": staged.total_bytes,
        "archiveBytes": archive_bytes,
        "stagedFiles": inspected["stagedFiles"],
        "installedFiles": inspected["installedFiles"],
        "contentDigest": inspected["contentDigest"],
        "listingDigest": inspected["listingDigest"],
        "listing": inspected_pkg.and_then(|p| p.get("listing")).cloned().unwrap_or(Value::Null),
        "rolledUpSideEffects": inspected_pkg.and_then(|p| p.get("rolledUpSideEffects")).cloned().unwrap_or_else(|| json!([])),
        "contradictions": inspected_pkg.and_then(|p| p.get("contradictions")).cloned().unwrap_or_else(|| json!([])),
        "pendingDependencies": inspected_pkg.and_then(|p| p.get("pendingDependencies")).cloned().unwrap_or_else(|| json!([])),
        "errors": errors,
        "listingErrors": listing_errors,
        "warnings": warnings,
        "proposedFixes": proposed_fixes,
        "secrets": secrets,
        "sizeProblems": limits,
        "components": components.iter().map(|component| json!({
            "id": format!("{canonical_id}/{}", component.id),
            "name": component.effective_name,
            "kind": component_kind(component),
        })).collect::<Vec<_>>(),
        "compatibility": compatible,
    }))
}

/// What a repository publishes, found the way the marketplace finds it:
/// the packages `agent-plugins.json` declares, or every `SKILL.md` folder
/// plus, without a manifest, every `*.mcp.json` and `mcp/*.json` document.
fn discover_repository(
    root: &Path,
    namespace: &str,
) -> (Vec<(String, String)>, Vec<Value>, Option<String>) {
    let mut found = Vec::new();
    let mut errors = Vec::new();
    let mut fatal = None;
    match staging::discover(root, namespace) {
        Ok(discovery) => {
            found.extend(
                discovery
                    .packages
                    .into_iter()
                    .map(|package| (package.path, package.package_id)),
            );
            errors.extend(
                discovery
                    .errors
                    .into_iter()
                    .map(|(path, message)| json!({ "path": path, "message": message })),
            );
        }
        Err(message) => fatal = Some(message),
    }
    let has_manifest = root
        .join(agent_plugins_core::manifest::SOURCE_MANIFEST_FILE)
        .is_file();
    if !has_manifest {
        let skills = found
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        for (path, package_id) in staging::discover_mcp_documents(root, &skills).unwrap_or_default()
        {
            if agent_plugins_core::manifest::validate_package_id(&package_id, "package").is_err() {
                errors.push(json!({ "path": path, "message": format!("{package_id} can't be a package id. Name the file with lowercase letters, digits, and hyphens, like warehouse.mcp.json.") }));
            } else if let Some((other, _)) = found.iter().find(|(_, id)| *id == package_id) {
                let other = if other.is_empty() {
                    "the top folder"
                } else {
                    other.as_str()
                };
                errors.push(json!({ "path": path, "message": format!("Two packages are named {package_id}: {other} and {path}. Rename one.") }));
            } else {
                found.push((path, package_id));
            }
        }
    }
    (found, errors, fatal)
}

pub fn validate(args: &ValidateArgs, session: &Session) -> Result<Report, CliError> {
    let path = &args.path;
    if path.to_string_lossy().starts_with("https://") {
        return Err(CliError::usage(
            "Validate a folder on this computer, not an address.",
        ));
    }
    let root = path
        .canonicalize()
        .map_err(|error| CliError::not_found(format!("{}: {error}", path.display())))?;
    let namespace = validation_namespace(&root, args.namespace.as_deref());
    let taxonomy = match &args.taxonomy {
        Some(tax_path) => Some(load_taxonomy_file(tax_path)?),
        None => None,
    };

    let mut errors = Vec::new();
    let mut packages = Vec::new();
    if args.repo {
        let (found, found_errors, fatal) = discover_repository(&root, &namespace);
        errors = found_errors;
        if found.is_empty() && errors.is_empty() {
            let message = fatal.map_or_else(
                || "Nothing to publish: the repository has no skills or MCP documents.".to_string(),
                |fatal| fatal.replace(
                    "No skills found: nothing here has a SKILL.md file",
                    "Nothing to publish: nothing here has a SKILL.md file or an MCP document (mcp/*.json, *.mcp.json)",
                ),
            );
            return Err(CliError::validation(message));
        }
        for (relative, package_id) in &found {
            let input = if relative.is_empty() {
                root.clone()
            } else {
                root.join(relative)
            };
            let display = if relative.is_empty() {
                ".".to_string()
            } else {
                relative.clone()
            };
            packages.push(check_package(
                &input,
                &display,
                &namespace,
                Some(package_id),
                args.audience,
                taxonomy.as_ref(),
            )?);
        }
    } else {
        let declared = std::fs::read(root.join(agent_plugins_core::manifest::SOURCE_MANIFEST_FILE))
            .ok()
            .and_then(|bytes| agent_plugins_core::manifest::SourceManifest::from_slice(&bytes).ok())
            .map(
                |agent_plugins_core::manifest::SourceManifest::V2(manifest)| {
                    manifest
                        .packages
                        .into_iter()
                        .map(|package| package.id)
                        .collect::<Vec<_>>()
                },
            )
            .unwrap_or_default();
        let ids = match (&args.package_id, declared.len()) {
            (Some(id), _) => vec![Some(id.clone())],
            (None, 2..) => declared.into_iter().map(Some).collect(),
            _ => vec![None],
        };
        for package_id in ids {
            packages.push(check_package(
                &root,
                &path.display().to_string(),
                &namespace,
                package_id.as_deref(),
                args.audience,
                taxonomy.as_ref(),
            )?);
        }
    }

    let valid = errors.is_empty() && packages.iter().all(|package| package["valid"] == true);
    let total = packages.len();
    let full_data = json!({
        "path": root.display().to_string(),
        "repo": args.repo,
        "namespace": namespace,
        "audience": args.audience.map(AudienceArg::as_str),
        "valid": valid,
        "total": total,
        "omitted": 0,
        "truncated": false,
        "packages": packages,
        "errors": errors,
    });

    if let Some(output_path) = &args.output {
        write_report_file(output_path, &full_data)?;
    }

    // Keep stdout bounded while preserving all failing packages and explicit truncation counts.
    let (stdout_packages, omitted, truncated) = if total > MAX_SUMMARY_PACKAGES {
        let mut selected: Vec<Value> = packages
            .iter()
            .filter(|p| p["valid"] != true)
            .cloned()
            .collect();
        for p in &packages {
            if selected.len() >= MAX_SUMMARY_PACKAGES {
                break;
            }
            if p["valid"] == true {
                selected.push(p.clone());
            }
        }
        let omitted = total.saturating_sub(selected.len());
        (selected, omitted, omitted > 0)
    } else {
        (packages.clone(), 0, false)
    };

    let mut data = json!({
        "path": root.display().to_string(),
        "repo": args.repo,
        "namespace": namespace,
        "audience": args.audience.map(AudienceArg::as_str),
        "valid": valid,
        "total": total,
        "omitted": omitted,
        "truncated": truncated,
        "packages": stdout_packages,
        "errors": errors,
    });
    if let Some(output_path) = &args.output {
        data["reportFile"] = json!(output_path.display().to_string());
    }

    let text = validation_markdown(&full_data);
    if valid {
        return Report::new(data, text);
    }
    if !session.json {
        // CI shows the report itself (a job summary, a log).
        crate::output::emit(&text);
    }

    // Surface actionable field-level diagnostics when a listing error caused the failure
    // (matching the publishing plan's exit-8 error shape while preserving full report data).
    let first_listing_error = packages
        .iter()
        .filter_map(|p| p["listingErrors"].as_array())
        .flatten()
        .next();

    if let (Some(issue), true) = (first_listing_error, args.audience.is_some()) {
        let msg = issue["message"]
            .as_str()
            .unwrap_or("Listing metadata failed validation.")
            .to_string();
        let hint = issue["hint"].as_str().map(str::to_string).unwrap_or_else(|| {
            format!(
                "Update the listing file, then run `agent-plugins validate {} --audience {} --json`.",
                args.path.display(),
                args.audience.map(AudienceArg::as_str).unwrap_or("shared")
            )
        });
        let mut details = data;
        if let Value::Object(ref mut map) = details {
            if let Some(p) = issue.get("path") {
                map.insert("path".to_string(), p.clone());
            }
            if let Some(f) = issue.get("field") {
                map.insert("field".to_string(), f.clone());
            }
            if let Some(r) = issue.get("required") {
                map.insert("required".to_string(), r.clone());
            }
            if let Some(f) = issue.get("found") {
                map.insert("found".to_string(), f.clone());
            }
        }
        return Err(CliError::validation(msg)
            .with_hint(hint)
            .with_details(details));
    }

    let failed = packages
        .iter()
        .filter(|package| package["valid"] != true)
        .count()
        + errors.len();
    Err(CliError::validation(format!(
        "{failed} problem package(s): see the report. Nothing is publishable until they are fixed."
    ))
    .with_details(data))
}

/// The report as Markdown, for a terminal, a CI log, or a job summary.
fn validation_markdown(data: &Value) -> String {
    let mut text = Text::default();
    let packages = data["packages"].as_array().cloned().unwrap_or_default();
    let errors = data["errors"].as_array().cloned().unwrap_or_default();
    let good = packages
        .iter()
        .filter(|package| package["valid"] == true)
        .count();
    text.line(format!(
        "### Agent Plugins validation: {good} of {} package(s) publishable{}",
        packages.len(),
        if errors.is_empty() {
            String::new()
        } else {
            format!(", {} folder(s) unreadable", errors.len())
        }
    ));
    text.line("");
    text.line("| Package | Path | Files | Result |");
    text.line("| --- | --- | --- | --- |");
    for package in &packages {
        text.line(format!(
            "| {} | {} | {} | {} |",
            plain(&package["packageId"]),
            plain(&package["path"]),
            plain(&package["fileCount"]),
            if package["valid"] == true {
                "ok"
            } else {
                "**fails**"
            }
        ));
    }
    text.line("");
    for package in &packages {
        let name = plain(&package["packageId"]);
        for error in package["errors"].as_array().into_iter().flatten() {
            text.line(format!(
                "- {name}: {}: {}",
                plain(&error["path"]),
                plain(&error["message"])
            ));
        }
        for secret in package["secrets"].as_array().into_iter().flatten() {
            text.line(format!(
                "- {name}: secret in {}: {}",
                plain(&secret["path"]),
                plain(&secret["reason"])
            ));
        }
        for problem in package["sizeProblems"].as_array().into_iter().flatten() {
            text.line(format!("- {name}: too big: {}", plain(problem)));
        }
        for warning in package["warnings"].as_array().into_iter().flatten() {
            let msg = warning["message"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| plain(warning));
            text.line(format!("- {name}: warning: {msg}"));
        }
        let unsupported = package["compatibility"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|entry| entry["supported"] == false && entry["tier1"] == true)
            .map(|entry| {
                format!(
                    "{} ({})",
                    plain(&entry["appName"]),
                    plain(&entry["component"])
                )
            })
            .collect::<Vec<_>>();
        if !unsupported.is_empty() {
            text.line(format!(
                "- {name}: not usable in {}",
                unsupported.join(", ")
            ));
        }
    }
    for error in &errors {
        text.line(format!(
            "- {}: {}",
            plain(&error["path"]),
            plain(&error["message"])
        ));
    }
    text.into_string()
}

fn archive_part(archive: Vec<u8>, name: &str) -> Result<Part, CliError> {
    Part::bytes(archive)
        .file_name(name.to_string())
        .mime_str("application/zip")
        .map_err(|error| CliError::internal(error.to_string()))
}

pub fn publish(args: &PublishArgs, session: &Session) -> Result<Report, CliError> {
    // Fail before any network or disk work when nobody can be asked.
    if !args.dry_run && !args.yes && !session.interactive {
        return Err(publish_needs_yes());
    }
    let changelog = match (&args.changelog, &args.changelog_file) {
        (Some(text), _) => Some(text.clone()),
        (None, Some(file)) => Some(
            std::fs::read_to_string(file)
                .map_err(|error| CliError::not_found(format!("{}: {error}", file.display())))?
                .trim()
                .to_string(),
        ),
        (None, None) => None,
    };
    let visibility = if args.private {
        Some(Visibility::Private)
    } else {
        args.visibility
    };

    let reader = AuthenticatedRead::new(session.timeout);
    let me = reader.get_json("me")?;
    let namespace = args
        .namespace
        .clone()
        .or_else(|| me["namespace"].as_str().map(str::to_string))
        .ok_or_else(|| CliError::usage("Name the namespace to publish to with --namespace."))?;
    let allowed = me["admin"] == true
        || me["namespaces"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|candidate| candidate == namespace.as_str());
    if !allowed {
        return Err(CliError::auth(format!(
            "{} may publish to {} but not to {namespace}.",
            plain(&me["account"]),
            me["namespaces"]
                .as_array()
                .into_iter()
                .flatten()
                .map(plain)
                .collect::<Vec<_>>()
                .join(", ")
        ))
        .with_hint("To suggest a change to someone else's package, send its owners feedback."));
    }
    let staging = scratch_dir("publish")?;
    let staged = (|| {
        let request = StageRequest {
            namespace: &namespace,
            package_id: args.package_id.as_deref(),
            name: None,
            description: None,
        };
        let staged = stage_tree(&args.path, &request, &staging).map_err(CliError::validation)?;
        let findings = scan_for_secrets(&staged.root).map_err(CliError::internal)?;
        if !findings.is_empty() {
            return Err(CliError::validation(
                "The package contains files that look like secrets. Remove them and publish again.",
            )
            .with_details(json!({ "secrets": findings.iter().map(|finding| json!({ "path": finding.path, "reason": finding.reason })).collect::<Vec<_>>() })));
        }
        let report = agent_plugins_core::validate_source(&staged.root.display().to_string())
            .map_err(CliError::validation)?;
        if !report.errors.is_empty() || report.valid_installs == 0 {
            return Err(CliError::validation("The package failed validation.").with_details(json!({
                "errors": report.errors.iter().map(|error| json!({ "path": error.path, "message": error.message })).collect::<Vec<_>>(),
            })).with_hint(format!("`agent-plugins validate {} --json` shows every problem.", args.path.display())));
        }
        let archive = zip_tree(&staged.root).map_err(CliError::internal)?;
        Ok((
            staged.package_id,
            staged.file_count,
            staged.total_bytes,
            archive,
        ))
    })();
    let _ = std::fs::remove_dir_all(&staging);
    let (package_id, file_count, total_bytes, archive) = staged?;
    if archive.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err(CliError::validation(
            "The package archive is larger than the 50 MB limit.",
        ));
    }
    let id = format!("{namespace}/{package_id}");
    let base = base_url()?;
    let mut preview = Text::default();
    preview.line(format!(
        "publish {id} {}",
        args.version.as_deref().unwrap_or("(next version)")
    ));
    preview.line(format!("  as        {}", plain(&me["account"])));
    preview.line(format!(
        "  contents  {file_count} file(s), {} KB ({} KB zipped)",
        total_bytes / 1024,
        archive.len() / 1024
    ));
    if let Some(visibility) = visibility {
        preview.line(format!("  who       {}", visibility.as_str()));
    }
    if !args.tags.is_empty() {
        preview.line(format!("  tags      {}", args.tags.join(", ")));
    }
    if let Some(changelog) = &changelog {
        preview.line(format!("  changelog {changelog}"));
    }
    if !args.dry_run && !args.yes {
        eprint!("{}", preview.into_string());
        session.confirm("Publish?", publish_needs_yes)?;
    }

    let mut form = Form::new()
        .part("archive", archive_part(archive, "package.zip")?)
        .text("tags", args.tags.join(","));
    if let Some(version) = &args.version {
        form = form.text("version", version.clone());
    }
    if let Some(changelog) = &changelog {
        form = form.text("changelog", changelog.clone());
    }
    if let Some(visibility) = visibility {
        form = form.text("visibility", visibility.as_str());
    }
    if let Some(plan_id) = &args.if_plan {
        form = form.text("ifPlan", plan_id.clone());
    }

    let endpoint = format!("packages/{id}/versions");
    let upload_result = if args.dry_run {
        PreviewUpload::new(session.timeout).upload_preview(&endpoint, form)
    } else {
        WriteClient::new(session.timeout).upload(&endpoint, form)
    };
    let (status, body) = upload_result.map_err(|e| publish_problem(e, args.if_plan.as_deref()))?;
    let mut data = serde_json::from_str::<Value>(&body).map_err(|error| {
        CliError::internal(format!(
            "The marketplace answered with an unreadable version: {error}"
        ))
    })?;
    let url = format!("{base}/p/{id}");
    data["id"] = json!(id);
    data["package"] = json!(id);
    data["url"] = json!(url);
    data["dryRun"] = json!(args.dry_run);

    let mut text = Text::default();
    if args.dry_run {
        let files = data["files"].as_array().cloned().unwrap_or_default();
        let unchanged = files.iter().filter(|file| file["status"] == "same").count();
        for file in files.iter().filter(|file| file["status"] != "same") {
            text.line(format!(
                "  {:<8} {}",
                plain(&file["status"]),
                plain(&file["path"])
            ));
        }
        if unchanged > 0 {
            text.line(format!("  {unchanged} file(s) unchanged"));
        }
        if let Some(readers) = data["effectiveReaders"].as_str() {
            text.line(format!("  readers   {readers}"));
        }
        if let Some(plan_id) = data["planId"].as_str() {
            text.line(format!("  planId    {plan_id}"));
        }
        if data["metadataOnly"] == true {
            text.line(format!(
                "dry run: {id} {} would update listing metadata only (no reinstall); nothing was published",
                plain(&data["version"])
            ));
        } else {
            text.line(format!(
                "dry run: {id} {} passed every check; nothing was published",
                plain(&data["version"])
            ));
        }
    } else if data["metadataOnly"] == true {
        text.line(format!(
            "updated listing for {id} {} (listing rev {}); no reinstall needed",
            plain(&data["version"]),
            plain(&data["listingRevision"])
        ));
    } else if status == 200 {
        text.line(format!(
            "{id} {} was already published with these files; nothing changed",
            plain(&data["version"])
        ));
    } else if data["approval"] == "pending" {
        text.line(format!(
            "published {id} {}; people can install it once an admin approves its MCP server",
            plain(&data["version"])
        ));
    } else {
        text.line(format!("published {id} {}", plain(&data["version"])));
    }
    for warning in data["warnings"].as_array().into_iter().flatten() {
        text.line(format!("warning: {}", plain(warning)));
    }
    if !args.dry_run {
        text.line(format!("  {url}"));
    }
    Report::new(data, text.into_string())
}

fn publish_needs_yes() -> CliError {
    CliError::usage("publish changes what people install, so it needs a confirmation.")
        .with_hint("Preview with --dry-run --json, show the user, then run again with --if-plan <PLAN_ID> --yes.")
        .with_details(json!({ "flag": "--yes" }))
}

/// A refused publish, preserving server hints and adding read-only plan status
/// recovery on timeout when `--if-plan` was used.
fn publish_problem(error: ApiError, if_plan: Option<&str>) -> CliError {
    let is_timeout =
        matches!(&error, ApiError::Transport(msg) if msg.contains(marketplace::TIMED_OUT));
    let mut classified = CliError::from_api(error);
    if is_timeout {
        if let Some(plan_id) = if_plan {
            classified = classified.with_hint(format!(
                "The request timed out. Check whether the release completed with `agent-plugins publish-status {plan_id} --json` before retrying."
            ));
        }
    }
    classified
}

/// Where the code came from, as CI systems say it.
#[derive(Debug, Default, PartialEq, Eq)]
struct Provenance {
    repo_url: Option<String>,
    branch: Option<String>,
    commit: Option<String>,
    run_url: Option<String>,
}

/// Provenance from the CI system's variables: GitHub Actions, Azure DevOps,
/// GitLab, Jenkins (and any CI that sets `GIT_*`), and Bitbucket.
fn ci_provenance(var: impl Fn(&str) -> Option<String>) -> Provenance {
    let get = |name: &str| {
        var(name)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let first = |names: &[&str]| names.iter().find_map(|name| get(name));
    let github = get("GITHUB_REPOSITORY").map(|repository| {
        format!(
            "{}/{repository}",
            get("GITHUB_SERVER_URL").unwrap_or_else(|| "https://github.com".to_string())
        )
    });
    let repo_url = github
        .clone()
        .or_else(|| {
            first(&[
                "BUILD_REPOSITORY_URI",
                "CI_PROJECT_URL",
                "BITBUCKET_GIT_HTTP_ORIGIN",
                "GIT_URL",
            ])
        })
        .map(|url| without_credentials(&url));
    let branch = first(&[
        "GITHUB_REF_NAME",
        "BUILD_SOURCEBRANCH",
        "CI_COMMIT_REF_NAME",
        "BITBUCKET_BRANCH",
        "GIT_BRANCH",
    ])
    .map(|branch| {
        branch
            .trim_start_matches("refs/heads/")
            .trim_start_matches("origin/")
            .to_string()
    });
    let commit = first(&[
        "GITHUB_SHA",
        "BUILD_SOURCEVERSION",
        "CI_COMMIT_SHA",
        "BITBUCKET_COMMIT",
        "GIT_COMMIT",
    ]);
    let run_url = match (github, get("GITHUB_RUN_ID")) {
        (Some(repository), Some(run)) => Some(format!("{repository}/actions/runs/{run}")),
        _ => match (
            get("SYSTEM_COLLECTIONURI"),
            get("SYSTEM_TEAMPROJECT"),
            get("BUILD_BUILDID"),
        ) {
            (Some(collection), Some(project), Some(build)) => Some(format!(
                "{}/{project}/_build/results?buildId={build}",
                collection.trim_end_matches('/')
            )),
            _ => first(&["CI_JOB_URL", "BUILD_URL"]),
        },
    };
    Provenance {
        repo_url,
        branch,
        commit,
        run_url,
    }
}

/// A repository URL without a user or password in it (Jenkins puts them there).
fn without_credentials(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut parsed) if !parsed.username().is_empty() || parsed.password().is_some() => {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.to_string()
        }
        _ => url.to_string(),
    }
}

/// Narrow deterministic repository archiver: stages only declared/discovered
/// package inputs, manifest, and sidecar listing files — never `.git`, `evals/`,
/// pipeline files, or unrelated application code — and scans those exact staged
/// bytes locally before upload.
fn stage_and_scan_repository(
    root: &Path,
    namespace: &str,
) -> Result<(Vec<u8>, Vec<String>), CliError> {
    let staging = scratch_dir("publish-repo")?;
    let outcome = (|| {
        let narrow =
            stage_repository_narrow(root, namespace, &staging).map_err(CliError::validation)?;
        let findings = scan_for_secrets(&staging.join("repo")).map_err(CliError::internal)?;
        if !findings.is_empty() {
            return Err(CliError::validation(
                "The staged repository contains files that look like secrets. Remove them and try again.",
            )
            .with_details(json!({
                "secrets": findings.iter().map(|f| json!({ "path": f.path, "reason": f.reason })).collect::<Vec<_>>(),
            })));
        }
        if narrow.archive.len() as u64 > MAX_ARCHIVE_BYTES {
            return Err(CliError::validation(
                "The repository upload is larger than the 50 MB limit. Run publish-repo on the folder that holds the skills.",
            ));
        }
        Ok((narrow.archive, narrow.files))
    })();
    let _ = std::fs::remove_dir_all(&staging);
    outcome
}

pub fn publish_repo(args: &PublishRepoArgs, session: &Session) -> Result<Report, CliError> {
    marketplace::namespace_path(&args.namespace).map_err(CliError::usage)?;
    let root = args
        .path
        .canonicalize()
        .map_err(|error| CliError::not_found(format!("{}: {error}", args.path.display())))?;
    let (archive, staged_files) = stage_and_scan_repository(&root, &args.namespace)?;
    let found = ci_provenance(|name| std::env::var(name).ok());
    let clip = |value: Option<String>, max: usize| {
        value.map(|value| value.chars().take(max).collect::<String>())
    };
    let provenance = Provenance {
        repo_url: clip(
            args.source_repo_url
                .clone()
                .map(|url| without_credentials(&url))
                .or(found.repo_url),
            512,
        ),
        branch: clip(args.source_branch.clone().or(found.branch), 256),
        commit: clip(args.source_commit.clone().or(found.commit), 64),
        run_url: clip(args.run_url.clone().or(found.run_url), 512),
    };
    let mut form = Form::new()
        .part("archive", archive_part(archive, "repository.zip")?)
        .text("prune", args.prune.to_string());
    if !args.dry_run {
        form = form.text("dryRun", "false");
    }
    for (field, value) in [
        ("sourceRepoUrl", &provenance.repo_url),
        ("sourceBranch", &provenance.branch),
        ("sourceCommit", &provenance.commit),
        ("sourceRoot", &args.source_root),
        ("runUrl", &provenance.run_url),
        ("changelog", &args.changelog),
        ("ifPlan", &args.if_plan),
    ] {
        if let Some(value) = value {
            form = form.text(field, value.clone());
        }
    }
    let provenance_json = json!({
        "sourceRepoUrl": provenance.repo_url,
        "sourceBranch": provenance.branch,
        "sourceCommit": provenance.commit,
        "sourceRoot": args.source_root,
        "runUrl": provenance.run_url,
    });
    let path = format!("namespaces/{}/publish-repo", args.namespace);
    let upload_result = if args.dry_run {
        PreviewUpload::new(session.timeout).upload_preview(&path, form)
    } else {
        WriteClient::new(session.timeout).upload(&path, form)
    };
    let (report, failed) = match upload_result {
        Ok((_, body)) => (parse_repository_report(&body)?, false),
        Err(ApiError::Status {
            status: 422,
            body,
            message,
        }) => match serde_json::from_str::<Value>(&body) {
            Ok(report) if report["packages"].is_array() => (report, true),
            _ => {
                return Err(publish_problem(
                    ApiError::Status {
                        status: 422,
                        body,
                        message,
                    },
                    args.if_plan.as_deref(),
                ))
            }
        },
        Err(error) => return Err(publish_problem(error, args.if_plan.as_deref())),
    };
    let mut data = report;
    data["provenance"] = provenance_json;
    data["stagedFiles"] = json!(staged_files);
    if let Some(output_path) = &args.output {
        write_report_file(output_path, &data)?;
        data["reportFile"] = json!(output_path.display().to_string());
    }
    let text = repository_markdown(&data);
    if failed || data["failed"] == true {
        if !session.json {
            crate::output::emit(&text);
        }
        let packages = data["packages"].as_array().cloned().unwrap_or_default();
        let published = packages
            .iter()
            .filter(|p| p["action"] == "published")
            .count();
        let meta_only = packages
            .iter()
            .filter(|p| p["action"] == "metadata-only")
            .count();
        let failed_count = packages.iter().filter(|p| p["action"] == "failed").count();
        let message = if args.dry_run {
            format!("{failed_count} package(s) failed (dry run); see the report.")
        } else if published > 0 || meta_only > 0 {
            format!(
                "Repository publish partially succeeded: published {published}, {meta_only} metadata-only, {failed_count} failed; see the report."
            )
        } else {
            "Some packages in the repository failed, so nothing was published; see the report."
                .to_string()
        };
        let mut err = CliError::validation(message).with_details(data);
        if let Some(plan_id) = &args.if_plan {
            err = err.with_hint(format!(
                "Inspect the recorded plan result with `agent-plugins publish-status {plan_id} --json`, fix failing packages, and create a fresh preview."
            ));
        }
        return Err(err);
    }
    Report::new(data, text)
}

/// `agent-plugins publish-status <planId>` — read-only plan status check after a timeout or retry.
pub fn publish_status(args: &PublishStatusArgs, session: &Session) -> Result<Report, CliError> {
    let plan_id = args.plan_id.trim();
    if plan_id.is_empty() || !plan_id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Err(CliError::usage(format!("Invalid plan ID `{plan_id}`."))
            .with_hint("Pass the UUID planId returned by `publish --dry-run --json` or `publish-repo --dry-run --json`."));
    }
    let reader = AuthenticatedRead::new(session.timeout);
    let data = reader.get_json(&format!("publish-plans/{plan_id}"))?;
    let mut text = Text::default();
    text.line(format!(
        "plan {} ({}): {}",
        plain(&data["planId"]),
        plain(&data["kind"]),
        plain(&data["status"])
    ));
    text.line(format!("  namespace: {}", plain(&data["namespace"])));
    if let Some(pkg) = data["packageId"].as_str() {
        text.line(format!("  package:   {}/{pkg}", plain(&data["namespace"])));
    }
    text.line(format!("  expiresAt: {}", plain(&data["expiresAt"])));
    if let Some(applied_at) = data["appliedAt"].as_str() {
        text.line(format!("  appliedAt: {applied_at}"));
    }
    Report::new(data, text.into_string())
}

fn parse_repository_report(body: &str) -> Result<Value, CliError> {
    serde_json::from_str(body).map_err(|error| {
        CliError::internal(format!(
            "The marketplace answered with an unreadable report: {error}"
        ))
    })
}

/// The publish-repo report as Markdown, for a CI job summary and log.
fn repository_markdown(data: &Value) -> String {
    let packages = data["packages"].as_array().cloned().unwrap_or_default();
    let count = |action: &str| {
        packages
            .iter()
            .filter(|package| package["action"] == action)
            .count()
    };
    let (published, metadata_only, would, unchanged, failed, skipped) = (
        count("published"),
        count("metadata-only"),
        count("would-publish"),
        count("unchanged"),
        count("failed"),
        count("skipped"),
    );
    let dry_run = data["dryRun"] == true;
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
    } else if failed > 0 {
        format!("{failed} of {} failed", packages.len())
    } else if dry_run {
        if metadata_only > 0 {
            format!("{would} to publish, {metadata_only} metadata-only, {unchanged} unchanged (dry run)")
        } else {
            format!("{would} to publish, {unchanged} unchanged (dry run)")
        }
    } else if published == 0 && metadata_only == 0 {
        format!("nothing to publish, {unchanged} unchanged")
    } else if metadata_only > 0 {
        format!("published {published}, {metadata_only} metadata-only, {unchanged} unchanged")
    } else {
        format!("published {published}, {unchanged} unchanged")
    };
    let mut text = Text::default();
    text.line(format!("### {}: {headline}", plain(&data["namespace"])));
    if let Some(plan_id) = data["planId"].as_str() {
        text.line(format!("Plan ID: `{plan_id}`"));
    }
    text.line("");
    text.line("| Package | Path | Version | Change |");
    text.line("| --- | --- | --- | --- |");
    for package in &packages {
        text.line(format!(
            "| {} | {} | {} | {} |",
            plain(&package["packageId"]),
            plain(&package["path"]),
            plain(&package["version"]),
            plain(&package["action"])
        ));
    }
    for package in &packages {
        for error in package["errors"].as_array().into_iter().flatten() {
            text.line(format!(
                "- {}: {}: {}",
                plain(&package["path"]),
                plain(&error["path"]),
                plain(&error["message"])
            ));
        }
        for warning in package["warnings"].as_array().into_iter().flatten() {
            text.line(format!(
                "- {}: warning: {}",
                plain(&package["packageId"]),
                plain(warning)
            ));
        }
    }
    let removed = data["removed"].as_array().cloned().unwrap_or_default();
    for package in &removed {
        let action = if package["action"] == "archived" {
            "archived"
        } else {
            "removed from the repository (run with --prune to archive it)"
        };
        text.line(format!("- {}: {action}", plain(&package["packageId"])));
    }
    if let Some(commit) = data["provenance"]["sourceCommit"].as_str() {
        text.line("");
        text.line(format!(
            "Source: {} {} {commit}",
            plain(&data["provenance"]["sourceRepoUrl"]),
            plain(&data["provenance"]["sourceBranch"])
        ));
    }
    text.into_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn provenance(vars: &[(&str, &str)]) -> Provenance {
        let vars = vars
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect::<BTreeMap<_, _>>();
        ci_provenance(|name| vars.get(name).cloned())
    }

    #[test]
    fn provenance_comes_from_each_ci_system() {
        assert_eq!(
            provenance(&[
                ("GITHUB_SERVER_URL", "https://github.contoso.internal"),
                ("GITHUB_REPOSITORY", "data-team/skills"),
                ("GITHUB_REF_NAME", "main"),
                ("GITHUB_SHA", "abc123"),
                ("GITHUB_RUN_ID", "42"),
            ]),
            Provenance {
                repo_url: Some("https://github.contoso.internal/data-team/skills".to_string()),
                branch: Some("main".to_string()),
                commit: Some("abc123".to_string()),
                run_url: Some(
                    "https://github.contoso.internal/data-team/skills/actions/runs/42".to_string()
                ),
            }
        );
        assert_eq!(
            provenance(&[
                (
                    "BUILD_REPOSITORY_URI",
                    "https://dev.contoso.internal/org/project/_git/skills"
                ),
                ("BUILD_SOURCEBRANCH", "refs/heads/main"),
                ("BUILD_SOURCEVERSION", "def456"),
                ("SYSTEM_COLLECTIONURI", "https://dev.contoso.internal/org/"),
                ("SYSTEM_TEAMPROJECT", "project"),
                ("BUILD_BUILDID", "7"),
            ]),
            Provenance {
                repo_url: Some("https://dev.contoso.internal/org/project/_git/skills".to_string()),
                branch: Some("main".to_string()),
                commit: Some("def456".to_string()),
                run_url: Some(
                    "https://dev.contoso.internal/org/project/_build/results?buildId=7".to_string()
                ),
            }
        );
        // Jenkins: credentials in GIT_URL never leave the runner.
        let jenkins = provenance(&[
            (
                "GIT_URL",
                "https://builder:s3cret@git.contoso.internal/data/skills.git",
            ),
            ("GIT_BRANCH", "origin/main"),
            ("GIT_COMMIT", "0a1b2c"),
            (
                "BUILD_URL",
                "https://jenkins.contoso.internal/job/skills/9/",
            ),
        ]);
        assert_eq!(
            jenkins.repo_url.as_deref(),
            Some("https://git.contoso.internal/data/skills.git")
        );
        assert_eq!(jenkins.branch.as_deref(), Some("main"));
        assert_eq!(
            jenkins.run_url.as_deref(),
            Some("https://jenkins.contoso.internal/job/skills/9/")
        );
        assert_eq!(provenance(&[]), Provenance::default());
    }

    #[test]
    fn repository_discovery_finds_skills_and_mcp_documents_like_the_server() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let skill = root.join("skills").join("query");
        std::fs::create_dir_all(&skill).expect("skill");
        std::fs::write(
            skill.join("SKILL.md"),
            "---\nname: query\ndescription: Query the warehouse.\n---\n\nBody\n",
        )
        .expect("skill md");
        std::fs::write(skill.join("helper.json"), "{}").expect("inside a skill");
        std::fs::create_dir_all(root.join("mcp")).expect("mcp");
        std::fs::write(root.join("mcp").join("warehouse.json"), "{}").expect("mcp doc");
        std::fs::write(root.join("tools.mcp.json"), "{}").expect("mcp doc");
        std::fs::create_dir_all(root.join("node_modules").join("x")).expect("modules");
        std::fs::write(root.join("node_modules").join("x").join("a.mcp.json"), "{}")
            .expect("ignored");
        std::fs::write(root.join("package.json"), "{}").expect("not mcp");
        let (found, errors, fatal) = discover_repository(root, "data-team");
        assert!(errors.is_empty(), "{errors:?}");
        assert!(fatal.is_none());
        let ids = found.iter().map(|(_, id)| id.as_str()).collect::<Vec<_>>();
        assert!(ids.contains(&"query"), "{ids:?}");
        assert!(ids.contains(&"warehouse"), "{ids:?}");
        assert!(ids.contains(&"tools"), "{ids:?}");
        assert_eq!(found.len(), 3, "{found:?}");
    }

    #[test]
    fn narrow_repository_upload_excludes_git_evals_pipelines_and_unrelated_code() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        std::fs::create_dir_all(root.join(".git")).expect("git");
        std::fs::write(root.join(".git/HEAD"), "ref").expect("head");
        std::fs::create_dir_all(root.join("evals")).expect("evals");
        std::fs::write(root.join("evals/a.yaml"), "cases: []\n").expect("evals yaml");
        std::fs::write(root.join("azure-pipelines.yml"), "trigger: main\n").expect("ci");
        std::fs::write(root.join("AGENTS.md"), "# agents\n").expect("agents");
        std::fs::write(root.join("src_unrelated.rs"), "fn main() {}\n").expect("code");
        std::fs::create_dir_all(root.join("skills/a")).expect("skill");
        std::fs::write(
            root.join("skills/a/SKILL.md"),
            "---\nname: a\ndescription: Skill A.\n---\nBody\n",
        )
        .expect("skill md");
        std::fs::write(root.join("skills/a/discovery.yaml"), "version: 1\n").expect("listing");

        let (archive, files) = stage_and_scan_repository(root, "contoso").expect("narrow archive");
        let reader = zip::ZipArchive::new(std::io::Cursor::new(archive)).expect("read zip");
        let mut names: Vec<String> = reader.file_names().map(str::to_string).collect();
        names.sort();
        assert_eq!(names, ["skills/a/SKILL.md", "skills/a/discovery.yaml"]);
        assert_eq!(files.len(), 2);
    }

    #[test]
    fn size_limits_match_what_the_app_downloads() {
        assert!(size_problems(10, 1024, 1024).is_empty());
        assert_eq!(size_problems(2_001, 1024, 1024).len(), 1);
        assert_eq!(
            size_problems(1, 60 * 1024 * 1024, 60 * 1024 * 1024).len(),
            2
        );
    }
}
