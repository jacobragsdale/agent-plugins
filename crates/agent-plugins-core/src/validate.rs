//! Publisher-side validation of a package folder: the manifest must parse
//! strictly, and every package must normalize.

use crate::catalog::{read_manifest_catalog, ManifestCatalog};
use crate::manifest::{SourceManifest, SOURCE_MANIFEST_FILE};
use std::fs;
use std::path::Path;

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
    Ok(report_catalog(&read_manifest_catalog(root)?))
}

/// Publishing is strict even though the app reads fetched manifests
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_valid_package_folder_reports_its_installs() {
        let root = tempfile::tempdir().expect("root");
        crate::package::tests::write_package(root.path(), "acme", "review", "review", None);
        let report = validate_source(&root.path().display().to_string()).expect("valid");
        assert_eq!(report.source_id, "acme");
        assert_eq!(report.valid_installs, 1);
        assert!(report.errors.is_empty());
    }

    #[test]
    fn an_unknown_manifest_field_fails_publishing() {
        let root = tempfile::tempdir().expect("root");
        crate::package::tests::write_package(root.path(), "acme", "review", "review", None);
        let manifest = root.path().join(SOURCE_MANIFEST_FILE);
        let text = fs::read_to_string(&manifest).expect("manifest");
        fs::write(
            &manifest,
            text.replacen("\"version\":2", "\"version\":2,\"extra\":1", 1),
        )
        .expect("write");
        assert!(validate_source(&root.path().display().to_string()).is_err());
    }
}
