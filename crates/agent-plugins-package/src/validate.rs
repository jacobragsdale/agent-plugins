//! Publisher-side validation of a package folder: the manifest must parse
//! strictly, and every package must normalize.

use crate::catalog::{read_manifest_catalog, ManifestCatalog};
use crate::manifest::{SourceManifest, SOURCE_MANIFEST_FILE};
use crate::mcp::McpServer;
use std::fs;
use std::path::Path;

/// Compiled binary extensions refused on publish: skills carry instructions
/// and text scripts, never pre-built native executables or libraries.
const BLOCKED_BINARY_EXTENSIONS: [&str; 10] = [
    "exe", "dll", "msi", "so", "dylib", "com", "scr", "cpl", "ocx", "sys",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceValidationError {
    pub path: String,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceValidationReport {
    pub source_id: String,
    pub valid_installs: usize,
    pub errors: Vec<SourceValidationError>,
}

/// Validates the package folder at `input`.
pub fn validate_source(input: &str) -> Result<SourceValidationReport, String> {
    let root = Path::new(input);
    require_strict_manifest(root)?;
    let catalog = read_manifest_catalog(root)?;
    let mut report = report_catalog(&catalog);
    reject_stdio_mcp_servers(&catalog, &mut report);
    reject_compiled_binaries(root, &mut report)?;
    Ok(report)
}

/// Publishing is strict even though the client reads fetched manifests
/// tolerantly: the manifest must parse with no unknown field or bad package.
fn require_strict_manifest(root: &Path) -> Result<(), String> {
    let path = root.join(SOURCE_MANIFEST_FILE);
    let bytes =
        fs::read(&path).map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    SourceManifest::from_slice(&bytes).map(|_| ())
}

fn report_catalog(catalog: &ManifestCatalog) -> SourceValidationReport {
    SourceValidationReport {
        source_id: catalog.manifest.source().id.clone(),
        valid_installs: catalog.items.len(),
        errors: catalog
            .errors
            .iter()
            .map(|error| SourceValidationError {
                path: error.path.clone(),
                message: error.message.clone(),
            })
            .collect(),
    }
}

fn reject_stdio_mcp_servers(catalog: &ManifestCatalog, report: &mut SourceValidationReport) {
    for item in catalog.items.values() {
        for component in &item.components {
            if matches!(component.mcp_server, Some(McpServer::Stdio { .. })) {
                report.errors.push(SourceValidationError {
                    path: component.source.clone(),
                    message: "Local stdio MCP servers are not supported. Use a Skill for local workflows, or publish a remote streamable-http MCP server.".to_string(),
                });
            }
        }
    }
}

fn reject_compiled_binaries(
    root: &Path,
    report: &mut SourceValidationReport,
) -> Result<(), String> {
    let mut stack = vec![root.to_path_buf()];
    let mut found = Vec::new();
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir)
            .map_err(|error| format!("Could not read {}: {error}", dir.display()))?
        {
            let entry = entry.map_err(|error| error.to_string())?;
            let kind = entry.file_type().map_err(|error| error.to_string())?;
            let path = entry.path();
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file() {
                if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
                    let lower = ext.to_ascii_lowercase();
                    if BLOCKED_BINARY_EXTENSIONS.contains(&lower.as_str()) {
                        let relative = path
                            .strip_prefix(root)
                            .unwrap_or(&path)
                            .to_string_lossy()
                            .replace('\\', "/");
                        found.push((relative, lower));
                    }
                }
            }
        }
    }
    found.sort();
    for (relative, ext) in found {
        report.errors.push(SourceValidationError {
            path: relative,
            message: format!(
                "Compiled binary files (.{ext}) are not allowed in packages; remove it before publishing."
            ),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn write_package(root: &Path) {
        fs::create_dir_all(root.join("skills/review")).unwrap();
        fs::write(
            root.join("skills/review/SKILL.md"),
            "---\nname: review\ndescription: Test.\n---\n# Review\n",
        )
        .unwrap();
        fs::write(root.join(SOURCE_MANIFEST_FILE),r#"{"version":2,"source":{"id":"acme","name":"Test","description":"Test space."},"packages":[{"id":"review","tags":["team"],"components":[{"kind":"skill","id":"review","path":"skills/review"}]}]}"#).unwrap();
    }

    #[test]
    fn a_valid_package_folder_reports_its_installs() {
        let root = tempfile::tempdir().expect("root");
        write_package(root.path());
        let report = validate_source(&root.path().display().to_string()).expect("valid");
        assert_eq!(report.source_id, "acme");
        assert_eq!(report.valid_installs, 1);
        assert!(report.errors.is_empty());
    }

    #[test]
    fn an_unknown_manifest_field_fails_publishing() {
        let root = tempfile::tempdir().expect("root");
        write_package(root.path());
        let manifest = root.path().join(SOURCE_MANIFEST_FILE);
        let text = fs::read_to_string(&manifest).expect("manifest");
        fs::write(
            &manifest,
            text.replacen("\"version\":2", "\"version\":2,\"extra\":1", 1),
        )
        .expect("write");
        assert!(validate_source(&root.path().display().to_string()).is_err());
    }

    #[test]
    fn stdio_mcp_servers_are_refused_on_publish() {
        let root = tempfile::tempdir().expect("root");
        fs::create_dir_all(root.path().join("mcp")).expect("dir");
        fs::write(
            root.path().join("mcp/db.json"),
            r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json","mcpServers":{"db":{"type":"stdio","command":"uvx","args":["db-mcp"]}}}"#,
        )
        .expect("mcp");
        fs::write(
            root.path().join(SOURCE_MANIFEST_FILE),
            r#"{"version":2,"source":{"id":"acme","name":"Acme","description":"Acme"},"packages":[{"id":"db","components":[{"kind":"mcpServer","path":"mcp/db.json"}]}]}"#,
        )
        .expect("manifest");
        let report = validate_source(&root.path().display().to_string()).expect("report");
        assert!(
            report.errors.iter().any(|error| error
                .message
                .contains("Local stdio MCP servers are not supported")),
            "{:?}",
            report.errors
        );
    }

    #[test]
    fn compiled_binaries_are_refused_on_publish() {
        let root = tempfile::tempdir().expect("root");
        write_package(root.path());
        fs::write(root.path().join("skills/review/helper.exe"), b"MZ").expect("exe");
        fs::write(root.path().join("skills/review/lib.DLL"), b"MZ").expect("dll");
        let report = validate_source(&root.path().display().to_string()).expect("report");
        assert_eq!(report.errors.len(), 2, "{:?}", report.errors);
        assert!(report.errors[0].path.ends_with("helper.exe"));
        assert!(report.errors[1].path.ends_with("lib.DLL"));
    }
}
