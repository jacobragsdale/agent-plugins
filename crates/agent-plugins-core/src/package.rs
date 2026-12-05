//! One package version ready to plan: where its files are, which version and
//! archive it came from, and its normalized catalog entry.
//!
//! Marketplace packages are extracted once per version into the immutable
//! cache `<cache>/agent-plugins/packages/<ns>/<pkg>/<version>/` (see
//! [`crate::delivery`]); local packages are read in place.

use crate::catalog::{read_manifest_catalog, CatalogItem};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Where an installed package came from.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum PackageOrigin {
    #[default]
    Marketplace,
    /// `agent-plugins install --local <path>`.
    Local { path: String },
}

/// Where an installation applies. Only `Global` (the person's own apps) is
/// reachable today; `Project` is reserved for per-repository installs.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum InstallScope {
    #[default]
    Global,
    Project(PathBuf),
}

impl InstallScope {
    /// The `installations.scope` column: `global` or `project:<path>`.
    pub fn to_column(&self) -> String {
        match self {
            InstallScope::Global => "global".to_string(),
            InstallScope::Project(path) => format!("project:{}", path.display()),
        }
    }

    pub fn from_column(value: &str) -> Self {
        match value.strip_prefix("project:") {
            Some(path) if !path.is_empty() => InstallScope::Project(PathBuf::from(path)),
            _ => InstallScope::Global,
        }
    }
}

/// A package version on disk, normalized for the planner and executor.
#[derive(Clone, Debug)]
pub struct PackageSnapshot {
    pub origin: PackageOrigin,
    /// The marketplace version, or `local` for a local folder.
    pub version: String,
    /// SHA-256 of the downloaded archive; empty for a local folder.
    pub archive_digest: String,
    /// The extracted package root, holding `agent-plugins.json`.
    pub root: PathBuf,
    pub item: CatalogItem,
}

/// Reads a package root whose manifest must declare `namespace` and exactly
/// one package, `package_id`. The server checks the same when it accepts a
/// version; the client checks again so a mislabeled archive cannot install
/// under another name.
pub fn read_marketplace_package(
    root: &Path,
    namespace: &str,
    package_id: &str,
    version: &str,
    archive_digest: &str,
) -> Result<PackageSnapshot, String> {
    let item = single_package(root, Some(package_id))?;
    if item.source_id != namespace {
        return Err(format!(
            "The archive for {namespace}/{package_id} declares the namespace {}.",
            item.source_id
        ));
    }
    Ok(PackageSnapshot {
        origin: PackageOrigin::Marketplace,
        version: version.to_string(),
        archive_digest: archive_digest.to_string(),
        root: root.to_path_buf(),
        item,
    })
}

/// A package folder on this computer, for `install --local`. A folder whose
/// manifest declares several packages needs `package_id`.
pub fn read_local_package(
    path: &Path,
    package_id: Option<&str>,
) -> Result<PackageSnapshot, String> {
    let root = std::fs::canonicalize(path)
        .map_err(|error| format!("Could not open {}: {error}", path.display()))?;
    let item = single_package(&root, package_id)?;
    Ok(PackageSnapshot {
        origin: PackageOrigin::Local {
            path: root.display().to_string(),
        },
        version: "local".to_string(),
        archive_digest: String::new(),
        root,
        item,
    })
}

fn single_package(root: &Path, package_id: Option<&str>) -> Result<CatalogItem, String> {
    let mut catalog = read_manifest_catalog(root)?;
    let wanted = match package_id {
        Some(package_id) => package_id.to_string(),
        None if catalog.manifest.packages().len() == 1 => catalog.manifest.packages()[0].id.clone(),
        None => {
            return Err(format!(
                "{} declares several packages; name the one to install.",
                root.display()
            ))
        }
    };
    catalog.items.remove(&wanted).ok_or_else(|| {
        let reason = catalog
            .errors
            .first()
            .map(|error| format!(" {}", error.message))
            .unwrap_or_default();
        format!(
            "{} does not declare a usable package {wanted}.{reason}",
            root.display()
        )
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;

    /// A one-package source tree: `skills/<skill>` plus, when `mcp` is set, an
    /// MCP server `<skill>-mcp.json` with that body.
    pub(crate) fn write_package(
        root: &Path,
        namespace: &str,
        package_id: &str,
        skill: &str,
        mcp: Option<&str>,
    ) {
        let skill_dir = root.join("skills").join(skill);
        fs::create_dir_all(&skill_dir).expect("skill dir");
        fs::write(
            skill_dir.join("SKILL.md"),
            format!("---\nname: {skill}\ndescription: The {skill} skill.\ntags: [data, sql]\n---\n\n# {skill}\n"),
        )
        .expect("skill");
        let mut components = vec![format!(
            r#"{{"kind":"skill","id":"{skill}","path":"skills/{skill}"}}"#
        )];
        if let Some(body) = mcp {
            fs::create_dir_all(root.join("mcp")).expect("mcp dir");
            fs::write(root.join("mcp/server.json"), body).expect("mcp");
            components
                .push(r#"{"kind":"mcpServer","id":"server","path":"mcp/server.json"}"#.to_string());
        }
        fs::write(
            root.join(crate::manifest::SOURCE_MANIFEST_FILE),
            format!(
                r#"{{"version":2,"source":{{"id":"{namespace}","name":"Test","description":"Test space."}},"packages":[{{"id":"{package_id}","tags":["team"],"components":[{}]}}]}}"#,
                components.join(",")
            ),
        )
        .expect("manifest");
    }

    /// `package_id` from the source tree at `root`, as marketplace version
    /// 1.0.0 of a made-up archive.
    pub(crate) fn snapshot_of(root: &Path, package_id: &str) -> PackageSnapshot {
        let catalog = read_manifest_catalog(root).expect("catalog");
        PackageSnapshot {
            origin: PackageOrigin::Marketplace,
            version: "1.0.0".to_string(),
            archive_digest: "a".repeat(64),
            root: root.to_path_buf(),
            item: catalog.items[package_id].clone(),
        }
    }

    #[test]
    fn a_marketplace_archive_must_match_its_namespace() {
        let root = tempfile::tempdir().expect("tempdir");
        write_package(root.path(), "acme", "review", "review", None);
        let package =
            read_marketplace_package(root.path(), "acme", "review", "1.0.0", "").expect("package");
        assert_eq!(package.item.id, "acme/review");
        assert_eq!(package.item.components[0].effective_name, "acme-review");
        assert_eq!(package.item.tags, ["team", "data", "sql"]);
        let error = read_marketplace_package(root.path(), "other", "review", "1.0.0", "")
            .expect_err("wrong namespace");
        assert!(error.contains("declares the namespace acme"), "{error}");
    }

    #[test]
    fn scopes_round_trip_through_their_column() {
        assert_eq!(InstallScope::from_column("global"), InstallScope::Global);
        let project = InstallScope::Project(PathBuf::from("/work/repo"));
        assert_eq!(InstallScope::from_column(&project.to_column()), project);
    }
}
