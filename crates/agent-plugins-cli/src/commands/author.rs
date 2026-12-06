//! Authoring and CI: validate, publish, publish-repo, withdraw, deprecate,
//! revoke, feedback.

use super::discover::{compatibility, component_kind, scratch_dir};
use super::{api, base_url, block_on, cached_state, paths, Target};
use crate::cli::{
    DeprecateArgs, FeedbackArgs, FeedbackKind, PublishArgs, PublishRepoArgs, RevokeArgs,
    ValidateArgs, Visibility, WithdrawArgs,
};
use crate::error::CliError;
use crate::output::{plain, Report, Text};
use crate::terminal::Session;
use agent_plugins_core::catalog::read_manifest_catalog;
use agent_plugins_core::marketplace::{self, ApiError};
use agent_plugins_core::staging::{self, scan_for_secrets, stage_tree, zip_tree, StageRequest};
use reqwest::blocking::multipart::{Form, Part};
use reqwest::Method;
use serde_json::{json, Value};
use std::io::Write as _;
use std::path::Path;

/// The server's limit for one upload, zipped.
const MAX_ARCHIVE_BYTES: u64 = 50 * 1024 * 1024;
/// The server's limit for feedback text.
const MAX_FEEDBACK_CHARS: usize = 4000;

/// What the desktop app would refuse to download, in its own limits.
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

/// Stages one package the way publishing would and checks it: the
/// validator, the secret scan, the size limits, and which apps can use each
/// part. A package that can't even be staged is reported, not raised.
fn check_package(
    input: &Path,
    display_path: &str,
    namespace: &str,
    package_id: Option<&str>,
) -> Result<Value, CliError> {
    let staging = scratch_dir("validate")?;
    let checked = check_staged(input, display_path, namespace, package_id, &staging);
    let _ = std::fs::remove_dir_all(&staging);
    checked
}

fn check_staged(
    input: &Path,
    display_path: &str,
    namespace: &str,
    package_id: Option<&str>,
    staging: &Path,
) -> Result<Value, CliError> {
    let request = StageRequest {
        namespace,
        package_id,
        name: None,
        description: None,
    };
    let staged = match stage_tree(input, &request, staging) {
        Ok(staged) => staged,
        Err(message) => {
            return Ok(json!({
                "path": display_path,
                "packageId": package_id,
                "valid": false,
                "errors": [{ "path": display_path, "message": message }],
                "secrets": [],
                "sizeProblems": [],
            }))
        }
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
                errors
                    .push(json!({ "path": "", "message": "Nothing in it installs into any app." }));
            }
            errors
        }
        Err(message) => vec![json!({ "path": "", "message": message })],
    };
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
    let valid = errors.is_empty() && secrets.is_empty() && limits.is_empty();
    Ok(json!({
        "path": display_path,
        "namespace": namespace,
        "packageId": staged.package_id,
        "valid": valid,
        "fileCount": staged.file_count,
        "totalBytes": staged.total_bytes,
        "archiveBytes": archive_bytes,
        "errors": errors,
        "secrets": secrets,
        "sizeProblems": limits,
        "components": components.iter().map(|component| json!({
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
        for (path, package_id) in mcp_documents(root, &skills) {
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

/// `*.mcp.json` anywhere and `*.json` directly in an `mcp` folder, outside
/// hidden folders, `node_modules`, and skill folders; sorted by path.
fn mcp_documents(root: &Path, skill_paths: &[String]) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if name.starts_with('.') || name == "node_modules" || kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                stack.push(entry.path());
            } else if name.to_ascii_lowercase().ends_with(".json") {
                files.push(entry.path());
            }
        }
    }
    let mut documents = files
        .into_iter()
        .filter_map(|file| {
            let relative = file
                .strip_prefix(root)
                .ok()?
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            let path = relative.join("/");
            if skill_paths
                .iter()
                .any(|skill| skill.is_empty() || path.starts_with(&format!("{skill}/")))
            {
                return None;
            }
            let name = relative.last()?;
            let lower = name.to_ascii_lowercase();
            if let Some(stem) = lower.strip_suffix(".mcp.json") {
                Some((path.clone(), stem.to_string()))
            } else if relative.len() >= 2 && relative[relative.len() - 2] == "mcp" {
                lower
                    .strip_suffix(".json")
                    .map(|stem| (path.clone(), stem.to_string()))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    documents.sort();
    documents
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
            )?);
        }
    }
    let valid = errors.is_empty() && packages.iter().all(|package| package["valid"] == true);
    let data = json!({
        "path": root.display().to_string(),
        "repo": args.repo,
        "namespace": namespace,
        "valid": valid,
        "packages": packages,
        "errors": errors,
    });
    let text = validation_markdown(&data);
    if valid {
        return Report::new(data, text);
    }
    if !session.json {
        // CI shows the report itself (a job summary, a log).
        crate::output::emit(&text);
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
    // Fail before any work when nobody can be asked.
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
    let me = api(Method::GET, "me", None)?;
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
            })).with_hint(format!("`agent-plugins validate {}` shows every problem.", args.path.display())));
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
    if args.dry_run {
        form = form.text("dryRun", "true");
    }
    let (status, body) =
        marketplace::upload(&format!("packages/{id}/versions"), form).map_err(publish_problem)?;
    let mut data = serde_json::from_str::<Value>(&body).map_err(|error| {
        CliError::internal(format!(
            "The marketplace answered with an unreadable version: {error}"
        ))
    })?;
    let url = format!("{base}/p/{id}");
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
        text.line(format!(
            "dry run: {id} {} passed every check; nothing was published",
            plain(&data["version"])
        ));
    } else if status == 200 {
        text.line(format!(
            "{id} {} was already published with these files; nothing changed",
            plain(&data["version"])
        ));
    } else if data["waitingForPublicReview"] == true {
        text.line(format!(
            "published {id} {}; everyone else sees it once an admin approves its MCP server",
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
        .with_hint("Preview with --dry-run, show the user, then run again with --yes.")
        .with_details(json!({ "flag": "--yes" }))
}

/// A refused publish, with the version the server suggests when the
/// version number was the problem.
fn publish_problem(error: ApiError) -> CliError {
    let suggested = match &error {
        ApiError::Status { body, .. } => serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|problem| problem["suggestedVersion"].as_str().map(str::to_string)),
        ApiError::Transport(_) => None,
    };
    let classified = CliError::from_api(error);
    match suggested {
        Some(version) => classified.with_hint(format!("Publish {version} or higher.")),
        None => classified,
    }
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

/// The repository as a zip, without tool leftovers (`.git`,
/// `node_modules`, caches) or links, the way `git archive` would send it.
fn zip_repository(root: &Path) -> Result<Vec<u8>, CliError> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir)
            .map_err(|error| CliError::internal(format!("{}: {error}", dir.display())))?;
        for entry in entries {
            let entry = entry.map_err(|error| CliError::internal(error.to_string()))?;
            let name = entry.file_name();
            let skip = name
                .to_str()
                .is_none_or(agent_plugins_core::digest::is_tool_leftover);
            let kind = entry
                .file_type()
                .map_err(|error| CliError::internal(error.to_string()))?;
            if skip || kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                stack.push(entry.path());
            } else {
                files.push(entry.path());
            }
        }
    }
    files.sort();
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    for file in files {
        let relative = file
            .strip_prefix(root)
            .map_err(|error| CliError::internal(error.to_string()))?
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        writer
            .start_file(relative, options)
            .map_err(|error| CliError::internal(error.to_string()))?;
        let bytes = std::fs::read(&file)
            .map_err(|error| CliError::internal(format!("{}: {error}", file.display())))?;
        writer
            .write_all(&bytes)
            .map_err(|error| CliError::internal(error.to_string()))?;
    }
    let archive = writer
        .finish()
        .map_err(|error| CliError::internal(error.to_string()))?
        .into_inner();
    if archive.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err(CliError::validation(
            "The repository is larger than the 50 MB upload limit. Run publish-repo on the folder that holds the skills.",
        ));
    }
    Ok(archive)
}

pub fn publish_repo(args: &PublishRepoArgs, session: &Session) -> Result<Report, CliError> {
    marketplace::namespace_path(&args.namespace).map_err(CliError::usage)?;
    let root = args
        .path
        .canonicalize()
        .map_err(|error| CliError::not_found(format!("{}: {error}", args.path.display())))?;
    let archive = zip_repository(&root)?;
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
        run_url: found.run_url,
    };
    let mut form = Form::new()
        .part("archive", archive_part(archive, "repository.zip")?)
        .text("dryRun", args.dry_run.to_string())
        .text("prune", args.prune.to_string());
    for (field, value) in [
        ("sourceRepoUrl", &provenance.repo_url),
        ("sourceBranch", &provenance.branch),
        ("sourceCommit", &provenance.commit),
        ("changelog", &args.changelog),
    ] {
        if let Some(value) = value {
            form = form.text(field, value.clone());
        }
    }
    let provenance_json = json!({
        "sourceRepoUrl": provenance.repo_url,
        "sourceBranch": provenance.branch,
        "sourceCommit": provenance.commit,
        "runUrl": provenance.run_url,
    });
    let path = format!("namespaces/{}/publish-repo", args.namespace);
    let (report, failed) = match marketplace::upload(&path, form) {
        Ok((_, body)) => (parse_repository_report(&body)?, false),
        Err(ApiError::Status {
            status: 422,
            body,
            message,
        }) => match serde_json::from_str::<Value>(&body) {
            Ok(report) if report["packages"].is_array() => (report, true),
            _ => {
                return Err(CliError::from_api(ApiError::Status {
                    status: 422,
                    body,
                    message,
                }))
            }
        },
        Err(error) => return Err(CliError::from_api(error)),
    };
    let mut data = report;
    data["provenance"] = provenance_json;
    let text = repository_markdown(&data);
    if failed || data["failed"] == true {
        if !session.json {
            crate::output::emit(&text);
        }
        return Err(CliError::validation(format!(
            "Some packages in the repository failed{}; see the report.",
            if args.dry_run {
                " (dry run)"
            } else {
                ", so nothing was published"
            }
        ))
        .with_details(data));
    }
    Report::new(data, text)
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
    let (published, would, unchanged, failed) = (
        count("published"),
        count("would-publish"),
        count("unchanged"),
        count("failed"),
    );
    let dry_run = data["dryRun"] == true;
    let headline = if failed > 0 {
        format!("{failed} of {} failed", packages.len())
    } else if dry_run {
        format!("{would} to publish, {unchanged} unchanged (dry run)")
    } else if published == 0 {
        format!("nothing to publish, {unchanged} unchanged")
    } else {
        format!("published {published}, {unchanged} unchanged")
    };
    let mut text = Text::default();
    text.line(format!("### {}: {headline}", plain(&data["namespace"])));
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

pub fn withdraw(args: &WithdrawArgs) -> Result<Report, CliError> {
    let id = Target::parse(&args.target)?.plain("package")?.package_id();
    let version = Target::parse(&format!("{id}@{}", args.version))?
        .version
        .unwrap_or_default();
    let path = format!("packages/{id}/versions/{version}/yank");
    if args.undo {
        api(Method::DELETE, &path, None)?;
        return Report::new(
            json!({ "id": id, "version": version, "withdrawn": false }),
            format!("restored {id} {version}\n"),
        );
    }
    api(Method::PUT, &path, None)?;
    Report::new(
        json!({ "id": id, "version": version, "withdrawn": true }),
        format!("withdrew {id} {version}: computers that have it move to the newest version left at their next sync\n"),
    )
}

pub fn deprecate(args: &DeprecateArgs) -> Result<Report, CliError> {
    let id = Target::parse(&args.target)?.plain("package")?.package_id();
    let path = format!("packages/{id}/deprecation");
    if args.undo {
        api(Method::DELETE, &path, None)?;
        return Report::new(
            json!({ "id": id, "deprecated": null }),
            format!("{id} is no longer deprecated\n"),
        );
    }
    if let Some(replacement) = &args.replaced_by {
        Target::parse(replacement)?.plain("replacement")?;
    }
    let body = json!({ "replacedBy": args.replaced_by, "message": args.message });
    api(Method::PUT, &path, Some(&body))?;
    let mut text = format!("deprecated {id}");
    if let Some(replacement) = &args.replaced_by {
        text.push_str(&format!("; people are pointed to {replacement}"));
    }
    text.push('\n');
    Report::new(json!({ "id": id, "deprecated": body }), text)
}

pub fn revoke(args: &RevokeArgs, session: &Session) -> Result<Report, CliError> {
    let id = Target::parse(&args.target)?.plain("package")?.package_id();
    let path = format!("packages/{id}/revoke");
    if args.undo {
        api(Method::DELETE, &path, None)?;
        return Report::new(
            json!({ "id": id, "revoked": false }),
            format!("restored {id}: it is offered again, but computers that removed it don't reinstall it on their own\n"),
        );
    }
    if !args.yes {
        session.confirm(
            &format!("Remove {id} from every computer that has it?"),
            || {
                CliError::usage(format!(
                    "Revoking removes {id} from every computer, so it needs a confirmation."
                ))
                .with_hint("Run again with --yes once the owners agree.")
                .with_details(json!({ "flag": "--yes" }))
            },
        )?;
    }
    api(Method::PUT, &path, None)?;
    Report::new(
        json!({ "id": id, "revoked": true }),
        format!("revoked {id}: every computer that has it removes it at its next sync\n"),
    )
}

/// The AI app this command runs inside, from the variables it sets.
fn calling_app() -> Option<&'static str> {
    let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if set("CLAUDECODE") {
        Some("claude-code")
    } else if set("CURSOR_TRACE_ID") || set("CURSOR_AGENT") {
        Some("cursor")
    } else if set("CODEX_HOME") || set("CODEX_SANDBOX") {
        Some("codex")
    } else {
        None
    }
}

pub fn feedback(args: &FeedbackArgs, session: &Session) -> Result<Report, CliError> {
    let id = Target::parse(&args.target)?.plain("package")?.package_id();
    let text = args.text.trim();
    if text.is_empty() {
        return Err(CliError::usage(
            "Say what happened: the feedback text is empty.",
        ));
    }
    if text.chars().count() > MAX_FEEDBACK_CHARS {
        return Err(CliError::validation(format!(
            "Feedback is at most {MAX_FEEDBACK_CHARS} characters; this has {}.",
            text.chars().count()
        )));
    }
    let item = cached_state()
        .ok()
        .and_then(|state| state.items.into_iter().find(|item| item.id == id));
    let app = args
        .app
        .clone()
        .or_else(|| calling_app().map(str::to_string));
    let mut context = json!({
        "version": item.as_ref().and_then(|item| item.installed_version.clone()),
        "app": app,
        "os": std::env::consts::OS,
        "environment": agent_plugins_env::environment_kind(),
        "clientVersion": marketplace::CLIENT_VERSION,
    });
    if args.include_mcp_test {
        let installed = item
            .as_ref()
            .is_some_and(|item| super::discover::is_installed(item.status));
        if !installed {
            return Err(CliError::not_found(format!(
                "{id} is not installed here, so its MCP server can't be tested."
            ))
            .with_hint("Send it without --include-mcp-test."));
        }
        let paths = paths()?;
        let report = block_on(agent_plugins_core::mcp_bridge::test_installed(
            &paths,
            &id,
            app.as_deref().unwrap_or("claude-desktop"),
        ))?;
        // Only what the contract allows: no message, URL, or variable.
        context["mcpTest"] = json!({
            "ok": report.ok,
            "transport": report.transport,
            "errorKind": report.error_kind,
            "httpStatus": report.http_status,
            "missingRuntime": report.missing_runtime,
        });
    }
    let kind = match args.kind {
        FeedbackKind::Bug => "bug",
        FeedbackKind::Improvement => "improvement",
    };
    let body = json!({ "kind": kind, "text": text, "context": context });
    let mut preview = Text::default();
    preview.line(format!("to the owners of {id} ({kind}):"));
    preview.line(format!("  {text}"));
    preview.line(format!(
        "  context: {}",
        serde_json::to_string(&body["context"]).unwrap_or_default()
    ));
    let send = args.yes || {
        if session.interactive {
            eprint!("{}", preview.into_string());
            session
                .confirm("Send it?", || CliError::usage("Not sent."))
                .is_ok()
        } else {
            false
        }
    };
    if !send {
        let mut text = Text::default();
        text.line(format!(
            "Not sent. This is what would go to the owners of {id}:"
        ));
        text.line(format!("  kind     {kind}"));
        text.line(format!("  text     {}", args.text.trim()));
        text.line(format!(
            "  context  {}",
            serde_json::to_string(&body["context"]).unwrap_or_default()
        ));
        text.line("Show it to the user; with their agreement run again with --yes.");
        return Report::new(
            json!({ "sent": false, "to": id, "feedback": body }),
            text.into_string(),
        );
    }
    let created = api(
        Method::POST,
        &format!("packages/{id}/feedback"),
        Some(&body),
    )?;
    Report::new(
        json!({ "sent": true, "to": id, "id": created["id"], "feedback": body }),
        format!("Sent to the owners of {id}. They see it on the package page.\n"),
    )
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
    fn the_repository_zip_leaves_out_tool_leftovers() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(temp.path().join(".git")).expect("git");
        std::fs::write(temp.path().join(".git").join("HEAD"), "ref").expect("head");
        std::fs::create_dir_all(temp.path().join("skills/a")).expect("skill");
        std::fs::write(temp.path().join("skills/a/SKILL.md"), "x").expect("skill md");
        let archive = zip_repository(temp.path()).expect("zip");
        let reader = zip::ZipArchive::new(std::io::Cursor::new(archive)).expect("read");
        let names = reader.file_names().collect::<Vec<_>>();
        assert_eq!(names, ["skills/a/SKILL.md"]);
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
