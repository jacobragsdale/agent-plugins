use super::model::{
    check_ids, format_commas, ordinal_cmp, CheckFailure, CheckedArchive, DryRunFile,
    InspectedPackage, SkillFacts, ValidationError, MANIFEST_FILE, MAX_ARCHIVE_BYTES, MAX_ENTRIES,
    MAX_FILES, MAX_UNCOMPRESSED_BYTES,
};
use crate::{Error, Result};
use agent_plugins_package::staging::{stage_tree, zip_tree, StageRequest};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use zip::ZipArchive;

#[derive(Clone, Debug)]
pub struct UploadData {
    pub namespace: String,
    pub package_id: String,
    pub files: Vec<(String, Vec<u8>)>,
    pub archive: Option<Vec<u8>>,
    pub name: Option<String>,
    pub description: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Survey {
    pub prefix: String,
    pub has_manifest: bool,
}

/// Rejects backslashes, absolute paths, NUL bytes, and `.` or `..` segments in a relative path.
pub fn safe_path(name: &str) -> Result<()> {
    if name.contains('\0') {
        return Err(Error::invalid(format!("Entry has an invalid path: {name}")));
    }
    if name.contains('\\') {
        return Err(Error::invalid(format!("Entry uses backslashes: {name}")));
    }
    if name.starts_with('/') || (name.len() > 1 && name.as_bytes()[1] == b':') {
        return Err(Error::invalid(format!(
            "Entry has an absolute path: {name}"
        )));
    }
    if name
        .split('/')
        .any(|segment| segment == ".." || segment == ".")
    {
        return Err(Error::invalid(format!(
            "Entry contains a relative path segment: {name}"
        )));
    }
    Ok(())
}

/// When every entry lives under one top-level directory (and `agent-plugins.json` is not at root),
/// that directory with trailing slash is the root prefix.
pub fn root_prefix(names: &[String]) -> String {
    if names.iter().any(|name| name == MANIFEST_FILE) {
        return String::new();
    }
    let mut top: Option<&str> = None;
    for name in names {
        let Some(slash) = name.find('/') else {
            return String::new();
        };
        if slash == 0 {
            return String::new();
        }
        let candidate = &name[..slash];
        match top {
            None => top = Some(candidate),
            Some(prev) if prev == candidate => {}
            Some(_) => return String::new(),
        }
    }
    top.map_or_else(String::new, |dir| format!("{dir}/"))
}

/// Applies size, entry-count, symlink, uniqueness, and path checks without requiring a manifest.
pub fn survey_zip(bytes: &[u8]) -> Result<Survey> {
    if bytes.len() > MAX_ARCHIVE_BYTES {
        return Err(Error::invalid(
            "The archive is larger than the 50 MB limit.",
        ));
    }
    let mut zip = open_zip(bytes)?;
    let entry_count = zip.len();
    let mut file_count = 0usize;
    let mut total_uncompressed = 0u64;
    let mut names = Vec::with_capacity(entry_count);

    for idx in 0..entry_count {
        let entry = zip
            .by_index_raw(idx)
            .map_err(|err| Error::invalid(format!("The upload is not a zip archive: {err}")))?;
        let name = entry.name().to_string();
        if !name.ends_with('/') {
            file_count += 1;
        }
        if file_count > MAX_FILES || entry_count > MAX_ENTRIES {
            return Err(Error::invalid(format!(
                "The archive has more than {} files, the most a client installs from one package.",
                format_commas(MAX_FILES)
            )));
        }
        if !name.is_empty() {
            safe_path(&name)?;
            if entry.is_symlink() || is_zip_symlink(entry.unix_mode()) {
                return Err(Error::invalid(format!(
                    "Symbolic links are not accepted: {name}"
                )));
            }
            names.push(name);
        }
        total_uncompressed = total_uncompressed
            .checked_add(entry.size())
            .ok_or_else(|| {
                Error::invalid(format!(
                    "The archive expands to more than {} MB, the most a client installs from one package.",
                    MAX_UNCOMPRESSED_BYTES / 1024 / 1024
                ))
            })?;
        if total_uncompressed > MAX_UNCOMPRESSED_BYTES {
            return Err(Error::invalid(format!(
                "The archive expands to more than {} MB, the most a client installs from one package.",
                MAX_UNCOMPRESSED_BYTES / 1024 / 1024
            )));
        }
    }

    check_unique(&names)?;
    let prefix = root_prefix(&names);
    let manifest_entry = format!("{prefix}{MANIFEST_FILE}");
    let has_manifest = names.iter().any(|n| n == &manifest_entry);
    Ok(Survey {
        prefix,
        has_manifest,
    })
}

/// Extracts entries under `prefix` into `destination`, enforcing streaming decompression bounds
/// so zip bombs with forged declared sizes are rejected safely.
pub fn extract_zip_to(bytes: &[u8], prefix: &str, destination: &Path) -> Result<()> {
    let mut zip = open_zip(bytes)?;
    fs::create_dir_all(destination)?;
    let root = destination.canonicalize()?;
    let mut extracted_total = 0u64;

    for idx in 0..zip.len() {
        let mut entry = zip
            .by_index(idx)
            .map_err(|err| Error::invalid(format!("The upload is not a zip archive: {err}")))?;
        let name = entry.name().to_string();
        if name.is_empty() {
            continue;
        }
        safe_path(&name)?;
        if entry.is_symlink() || is_zip_symlink(entry.unix_mode()) {
            return Err(Error::invalid(format!(
                "Symbolic links are not accepted: {name}"
            )));
        }
        let Some(relative) = name.strip_prefix(prefix) else {
            continue;
        };
        if relative.is_empty() {
            continue;
        }
        let target = join_strict(&root, relative)
            .ok_or_else(|| Error::invalid(format!("Entry escapes the archive root: {name}")))?;

        if relative.ends_with('/') {
            fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let declared = entry.size();
        let remaining = MAX_UNCOMPRESSED_BYTES.saturating_sub(extracted_total);
        let limit = declared.min(remaining);
        let mode = entry.unix_mode();
        let mut file = File::create_new(&target).map_err(|err| {
            if err.kind() == io::ErrorKind::AlreadyExists {
                Error::invalid(format!(
                    "The archive holds {name} more than once (names are compared ignoring case)."
                ))
            } else {
                Error::from(err)
            }
        })?;
        let copied = io::copy(&mut (&mut entry).take(limit.saturating_add(1)), &mut file)
            .map_err(|err| Error::invalid(format!("{name} is corrupt in the archive: {err}")))?;
        if copied > remaining {
            return Err(Error::invalid(format!(
                "The archive expands to more than {} MB, the most a client installs from one package.",
                MAX_UNCOMPRESSED_BYTES / 1024 / 1024
            )));
        }
        if copied > declared {
            return Err(Error::invalid(format!(
                "{name} is corrupt in the archive: entry is larger than declared."
            )));
        }
        extracted_total += copied;
        keep_executable_bits(&file, mode)?;
    }
    Ok(())
}

/// Reads every file under the archive's root prefix into a map of relative path -> bytes.
pub fn read_zip_files(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut zip = open_zip(bytes)?;
    let mut names = Vec::with_capacity(zip.len());
    for idx in 0..zip.len() {
        let entry = zip
            .by_index_raw(idx)
            .map_err(|err| Error::invalid(format!("The upload is not a zip archive: {err}")))?;
        names.push(entry.name().to_string());
    }
    let prefix = root_prefix(&names);
    let mut files = BTreeMap::new();
    let mut total_bytes = 0u64;

    for idx in 0..zip.len() {
        let mut entry = zip
            .by_index(idx)
            .map_err(|err| Error::invalid(format!("The upload is not a zip archive: {err}")))?;
        let name = entry.name().to_string();
        if name.ends_with('/') {
            continue;
        }
        let Some(relative) = name.strip_prefix(&prefix) else {
            continue;
        };
        if files.len() >= MAX_FILES {
            return Err(Error::invalid(format!(
                "The archive has more than {} files, the most a client installs from one package.",
                format_commas(MAX_FILES)
            )));
        }
        let remaining = MAX_UNCOMPRESSED_BYTES.saturating_sub(total_bytes);
        let declared = entry.size();
        let limit = declared.min(remaining);
        let mut buf = Vec::with_capacity((limit as usize).min(256 * 1024));
        let read = (&mut entry)
            .take(limit.saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|err| Error::invalid(format!("{name} is corrupt in the archive: {err}")))?;
        if (read as u64) > remaining {
            return Err(Error::invalid(format!(
                "The archive expands to more than {} MB, the most a client installs from one package.",
                MAX_UNCOMPRESSED_BYTES / 1024 / 1024
            )));
        }
        if (read as u64) > declared {
            return Err(Error::invalid(format!(
                "{name} is corrupt in the archive: entry is larger than declared."
            )));
        }
        total_bytes += read as u64;
        files.insert(relative.to_string(), buf);
    }
    Ok(files)
}

/// Reads one UTF-8 file under the archive's root prefix, or `None` when absent.
pub fn read_zip_entry(bytes: &[u8], path: &str) -> Result<Option<String>> {
    let mut zip = open_zip(bytes)?;
    let mut names = Vec::with_capacity(zip.len());
    for idx in 0..zip.len() {
        let entry = zip
            .by_index_raw(idx)
            .map_err(|err| Error::invalid(format!("The upload is not a zip archive: {err}")))?;
        names.push(entry.name().to_string());
    }
    let prefix = root_prefix(&names);
    let wanted = format!("{prefix}{}", path.trim_start_matches('/'));
    let mut entry = match zip.by_name(&wanted) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(err) => {
            return Err(Error::invalid(format!(
                "The upload is not a zip archive: {err}"
            )))
        }
    };
    if entry.name().ends_with('/') {
        return Ok(None);
    }
    let declared = entry.size().min(MAX_UNCOMPRESSED_BYTES);
    let mut buf = Vec::with_capacity((declared as usize).min(256 * 1024));
    let read = (&mut entry)
        .take(MAX_UNCOMPRESSED_BYTES.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|err| Error::invalid(format!("{wanted} is corrupt in the archive: {err}")))?;
    if (read as u64) > MAX_UNCOMPRESSED_BYTES {
        return Err(Error::invalid(format!(
            "The archive expands to more than {} MB, the most a client installs from one package.",
            MAX_UNCOMPRESSED_BYTES / 1024 / 1024
        )));
    }
    let text = String::from_utf8_lossy(&buf);
    Ok(Some(text.trim_start_matches('\u{feff}').to_string()))
}

/// Extracts the single package entry (`packages[0]`) from the archive's `agent-plugins.json`.
pub fn package_manifest(bytes: &[u8]) -> Result<serde_json::Value> {
    let text = read_zip_entry(bytes, MANIFEST_FILE)?.ok_or_else(|| {
        Error::invalid(format!("The archive has no {MANIFEST_FILE} at its root."))
    })?;
    let parsed: serde_json::Value = serde_json::from_str(&text)
        .map_err(|err| Error::invalid(format!("{MANIFEST_FILE} is not valid JSON: {err}")))?;
    let packages = parsed
        .as_object()
        .and_then(|obj| obj.get("packages"))
        .and_then(serde_json::Value::as_array);
    match packages {
        Some(list) if list.len() == 1 && list[0].is_object() => Ok(list[0].clone()),
        _ => Err(Error::invalid(
            "A marketplace upload must contain exactly one package.",
        )),
    }
}

/// Turns a browser/CLI upload into a publishable source zip. A zip that already has
/// `agent-plugins.json` at its root passes through unchanged (preserving exact digest).
pub async fn prepare_upload(upload: UploadData) -> Result<Vec<u8>> {
    check_ids(&upload.namespace, &upload.package_id)?;
    if upload.files.len() > MAX_FILES {
        return Err(Error::invalid(format!(
            "An upload holds at most {} files; this one has {}.",
            format_commas(MAX_FILES),
            format_commas(upload.files.len())
        )));
    }

    crate::blocking(move || prepare_upload_sync(upload)).await
}

fn prepare_upload_sync(upload: UploadData) -> Result<Vec<u8>> {
    if let Some(archive) = &upload.archive {
        let survey = survey_zip(archive)?;
        if survey.has_manifest && upload.files.is_empty() {
            return Ok(archive.clone());
        }
    }

    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    fs::create_dir_all(&input)?;

    if let Some(archive) = &upload.archive {
        let survey = survey_zip(archive)?;
        extract_zip_to(archive, &survey.prefix, &input)?;
    }

    let file_paths: Vec<String> = upload.files.iter().map(|(path, _)| path.clone()).collect();
    let strip = root_prefix(&file_paths);
    let root = input.canonicalize()?;
    let mut written = Vec::with_capacity(upload.files.len());
    let mut total_written = 0u64;

    for (path, bytes) in &upload.files {
        safe_path(path)?;
        let relative = path.strip_prefix(&strip).unwrap_or(path);
        let target = join_strict(&root, relative).ok_or_else(|| {
            Error::invalid(format!("{path} is not a file path inside the upload."))
        })?;
        if target == root {
            return Err(Error::invalid(format!(
                "{path} is not a file path inside the upload."
            )));
        }
        total_written = total_written
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| Error::invalid("The upload expands beyond 50 MB."))?;
        if total_written > MAX_UNCOMPRESSED_BYTES {
            return Err(Error::invalid("The upload expands beyond 50 MB."));
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = File::create(&target)?;
        out.write_all(bytes)?;
        written.push(target);
    }

    // One uploaded .json is an MCP document to wrap on its own.
    let stage_input = match written.as_slice() {
        [only]
            if upload.archive.is_none()
                && only
                    .to_str()
                    .is_some_and(|s| ends_with_ignore_ascii_case(s, ".json")) =>
        {
            only.clone()
        }
        _ => input.clone(),
    };

    let staging_dir = temp.path().join("staged");
    let request = StageRequest {
        namespace: &upload.namespace,
        package_id: Some(&upload.package_id),
        name: upload.name.as_deref(),
        description: upload.description.as_deref(),
    };
    let staged = stage_tree(&stage_input, &request, &staging_dir)
        .map_err(|msg| Error::invalid(strip_temp_root(&msg, &stage_input, &input)))?;
    zip_tree(&staged.root)
        .map_err(|msg| Error::invalid(strip_temp_root(&msg, &staged.root, &input)))
}

/// Stages a single path inside a repository (a skill folder, MCP document, or source root)
/// into a deterministic one-package zip archive.
pub async fn stage_path_to_zip(
    stage_input: PathBuf,
    ns: String,
    package_id: String,
    repo_root: PathBuf,
) -> Result<Vec<u8>> {
    crate::blocking(move || {
        let temp = tempfile::tempdir()?;
        let staging_dir = temp.path().join("staged");
        let request = StageRequest {
            namespace: &ns,
            package_id: Some(&package_id),
            name: None,
            description: None,
        };
        let staged = stage_tree(&stage_input, &request, &staging_dir)
            .map_err(|msg| Error::invalid(strip_temp_root(&msg, &stage_input, &repo_root)))?;
        zip_tree(&staged.root)
            .map_err(|msg| Error::invalid(strip_temp_root(&msg, &staged.root, &repo_root)))
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InspectDocument {
    #[serde(default)]
    fatal: Option<String>,
    #[serde(default)]
    errors: Vec<ValidationError>,
    #[serde(default)]
    warnings: Vec<String>,
    #[serde(default)]
    valid_installs: usize,
    #[serde(default)]
    source_id: Option<String>,
    #[serde(default)]
    content_digest: String,
    #[serde(default)]
    listing_digest: String,
    #[serde(default)]
    packages: Vec<InspectedPackage>,
}

/// Validates a source zip for `ns/package_id` in-process using `agent_plugins_package::inspection`,
/// checking manifest strictness, sidecar discovery.yaml, credential scans, compiled binaries,
/// stdio MCP prohibition, and IDs.
pub async fn inspect_archive(
    ns: &str,
    package_id: &str,
    archive: Vec<u8>,
) -> std::result::Result<CheckedArchive, CheckFailure> {
    inspect_archive_for_audience(
        ns,
        package_id,
        archive,
        agent_plugins_package::listing::AudienceFloor::Personal,
        None,
    )
    .await
}

pub async fn inspect_archive_for_audience(
    ns: &str,
    package_id: &str,
    archive: Vec<u8>,
    audience: agent_plugins_package::listing::AudienceFloor,
    taxonomy: Option<agent_plugins_package::listing::TaxonomySnapshot>,
) -> std::result::Result<CheckedArchive, CheckFailure> {
    let ns_owned = ns.to_string();
    let pkg_owned = package_id.to_string();
    let result = crate::blocking(move || {
        Ok(inspect_archive_sync(
            &ns_owned,
            &pkg_owned,
            &archive,
            audience,
            taxonomy.as_ref(),
        ))
    })
    .await
    .map_err(CheckFailure::Error)?;
    result
}

fn inspect_archive_sync(
    ns: &str,
    package_id: &str,
    archive: &[u8],
    audience: agent_plugins_package::listing::AudienceFloor,
    taxonomy: Option<&agent_plugins_package::listing::TaxonomySnapshot>,
) -> std::result::Result<CheckedArchive, CheckFailure> {
    let survey = survey_zip(archive).map_err(CheckFailure::Error)?;
    if !survey.has_manifest {
        return Err(CheckFailure::Error(Error::invalid(format!(
            "The archive has no {MANIFEST_FILE} at its root."
        ))));
    }

    let temp = tempfile::tempdir().map_err(|err| CheckFailure::Error(Error::from(err)))?;
    let dir = temp.path().join("source");
    extract_zip_to(archive, &survey.prefix, &dir).map_err(CheckFailure::Error)?;
    let canonical_dir = dir.canonicalize().unwrap_or_else(|_| dir.clone());
    let target_label = format!("{ns}/{package_id}");

    let doc: InspectDocument = match agent_plugins_package::inspection::inspect_with_options(
        &canonical_dir,
        audience,
        &target_label,
        taxonomy,
    ) {
        Ok(value) => serde_json::from_value(value).map_err(|err| {
            CheckFailure::Error(Error::internal(format!("Inspection output error: {err}")))
        })?,
        Err(fatal) => {
            let cleaned = strip_temp_root(&fatal, &canonical_dir, &dir);
            return Err(CheckFailure::Validation(vec![ValidationError::new(
                "", cleaned,
            )]));
        }
    };

    let fatal = doc
        .fatal
        .map(|text| strip_temp_root(&text, &canonical_dir, &dir));
    let errors: Vec<ValidationError> = doc
        .errors
        .into_iter()
        .map(|err| {
            ValidationError::new(
                strip_temp_root(&err.path, &canonical_dir, &dir),
                strip_temp_root(&err.message, &canonical_dir, &dir),
            )
        })
        .collect();

    let accepted = fatal.is_none() && errors.is_empty() && doc.valid_installs > 0;
    if !accepted {
        let problems = if let Some(msg) = fatal {
            vec![ValidationError::new("", msg)]
        } else if !errors.is_empty() {
            errors
        } else {
            vec![ValidationError::new("", "The package failed validation.")]
        };
        return Err(CheckFailure::Validation(problems));
    }

    if doc.source_id.as_deref() != Some(ns) {
        return Err(CheckFailure::Error(Error::invalid(format!(
            "agent-plugins.json declares source.id {}; the namespace is {ns}.",
            doc.source_id.as_deref().unwrap_or("")
        ))));
    }

    let mut packages = doc.packages;
    if packages.len() != 1 {
        return Err(CheckFailure::Error(Error::invalid(
            "A marketplace upload must contain exactly one package.",
        )));
    }

    let mut package = packages.remove(0);
    if package.package_id != package_id {
        return Err(CheckFailure::Error(Error::invalid(format!(
            "agent-plugins.json declares package {}; the request names {package_id}.",
            package.package_id
        ))));
    }
    for server in &mut package.mcp_servers {
        server.normalize();
    }
    let has_sidecar = package
        .skills
        .iter()
        .any(|s| s.listing.as_ref().is_some_and(|l| l.has_sidecar))
        || package
            .mcp_servers
            .iter()
            .any(|s| s.listing.as_ref().is_some_and(|l| l.has_sidecar));

    let manifest = package_manifest(archive).map_err(CheckFailure::Error)?;
    Ok(CheckedArchive {
        package,
        manifest,
        content_digest: doc.content_digest,
        listing_digest: doc.listing_digest,
        warnings: doc.warnings,
        has_sidecar,
    })
}

/// Computes content fingerprints for each skill in the archive, matching `Guidance.Inspect`
/// byte-for-byte (only text `.md`/`.txt` files, valid UTF-8, no NUL/shebang, no scripts,
/// explicit `manual == Some(false)`, no nested `SKILL.md`).
pub fn index_skills(skills: &[SkillFacts], files: &BTreeMap<String, Vec<u8>>) -> Vec<SkillFacts> {
    skills
        .iter()
        .map(|skill| inspect_skill(skill, files))
        .collect()
}

pub fn inspect_skill(skill: &SkillFacts, files: &BTreeMap<String, Vec<u8>>) -> SkillFacts {
    let mut out = skill.clone();
    out.fingerprint = None;

    let Some(root) = skill.path.as_deref().filter(|p| !p.is_empty()) else {
        return out;
    };
    if skill.has_scripts || skill.manual != Some(false) {
        return out;
    }

    let prefix = format!("{}/", root.trim_end_matches('/'));
    let root_skill_md = format!("{prefix}SKILL.md");
    if !files.contains_key(&root_skill_md) {
        return out;
    }

    let mut matching: Vec<(&str, &[u8])> = files
        .iter()
        .filter(|(path, _)| path.starts_with(&prefix))
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .collect();
    matching.sort_by(|(a, _), (b, _)| ordinal_cmp(a, b));

    let mut hasher = Sha256::new();
    for (path, bytes) in matching {
        let nested_skill_md =
            path != root_skill_md && ends_with_ignore_ascii_case(path, "/skill.md");
        let ext = csharp_extension(path);
        let allowed_ext = ext.eq_ignore_ascii_case(".md") || ext.eq_ignore_ascii_case(".txt");
        if nested_skill_md
            || !allowed_ext
            || bytes.contains(&0)
            || bytes.starts_with(b"#!")
            || std::str::from_utf8(bytes).is_err()
        {
            return out;
        }
        hasher.update(Sha256::digest(&path.as_bytes()[prefix.len()..]));
        hasher.update(Sha256::digest(bytes));
    }

    out.fingerprint = Some(hex::encode(hasher.finalize()));
    out
}

pub fn diff_files(
    proposed: &BTreeMap<String, Vec<u8>>,
    live: &BTreeMap<String, Vec<u8>>,
) -> Vec<DryRunFile> {
    let mut files = Vec::with_capacity(proposed.len() + live.len());
    for (path, bytes) in proposed {
        let status = match live.get(path) {
            None => "new",
            Some(current) if current == bytes => "same",
            Some(_) => "changed",
        };
        files.push(DryRunFile {
            path: path.clone(),
            status: status.to_string(),
        });
    }
    for path in live.keys() {
        if !proposed.contains_key(path) {
            files.push(DryRunFile {
                path: path.clone(),
                status: "removed".to_string(),
            });
        }
    }
    files.sort_by(|a, b| ordinal_cmp(&a.path, &b.path));
    files
}

fn open_zip(bytes: &[u8]) -> Result<ZipArchive<Cursor<&[u8]>>> {
    ZipArchive::new(Cursor::new(bytes))
        .map_err(|err| Error::invalid(format!("The upload is not a zip archive: {err}")))
}

fn is_zip_symlink(unix_mode: Option<u32>) -> bool {
    unix_mode.is_some_and(|mode| (mode & 0xF000) == 0xA000)
}

fn check_unique(names: &[String]) -> Result<()> {
    let mut seen = HashSet::with_capacity(names.len());
    let mut files = HashSet::with_capacity(names.len());
    for name in names {
        let key = name.to_lowercase();
        if !seen.insert(key.clone()) {
            return Err(Error::invalid(format!(
                "The archive holds {name} more than once (names are compared ignoring case)."
            )));
        }
        if !name.ends_with('/') {
            files.insert(key);
        }
    }
    for name in names {
        for (idx, ch) in name.char_indices() {
            if ch == '/' && idx > 0 {
                let prefix = &name[..idx];
                if files.contains(&prefix.to_lowercase()) {
                    return Err(Error::invalid(format!(
                        "The archive holds {prefix} as both a file and a folder."
                    )));
                }
            }
        }
    }
    Ok(())
}

fn join_strict(root: &Path, relative: &str) -> Option<PathBuf> {
    let trimmed = relative.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let mut out = root.to_path_buf();
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        let path_part = Path::new(part);
        let mut components = path_part.components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(seg)), None) => out.push(seg),
            _ => return None,
        }
    }
    if out.starts_with(root) {
        Some(out)
    } else {
        None
    }
}

#[cfg(unix)]
fn keep_executable_bits(file: &File, mode: Option<u32>) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    if mode.is_some_and(|m| (m & 0o111) != 0) {
        let mut perms = file.metadata()?.permissions();
        perms.set_mode(perms.mode() | 0o111);
        file.set_permissions(perms)?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn keep_executable_bits(_file: &File, _mode: Option<u32>) -> Result<()> {
    Ok(())
}

/// Strips temporary server paths from validator/staging error messages so callers only see
/// paths relative to their upload.
pub fn strip_temp_root(text: &str, primary: &Path, secondary: &Path) -> String {
    let mut out = text.to_string();
    for root in [primary, secondary] {
        let root_str = root.display().to_string();
        if root_str.is_empty() {
            continue;
        }
        out = out
            .replace(&format!("{root_str}/"), "")
            .replace(&format!("{root_str}\\"), "")
            .replace(&root_str, "the upload");
    }
    out
}

fn ends_with_ignore_ascii_case(text: &str, suffix: &str) -> bool {
    text.len() >= suffix.len()
        && text.is_char_boundary(text.len() - suffix.len())
        && text[text.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// Matches .NET `Path.GetExtension(path)`: returns `""` if no dot or dot is the last character
/// of the file name, otherwise `".ext"`.
fn csharp_extension(path: &str) -> &str {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    match file_name.rfind('.') {
        Some(dot) if dot + 1 < file_name.len() => &file_name[dot..],
        _ => "",
    }
}
