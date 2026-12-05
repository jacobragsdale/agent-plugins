//! Finding package versions: in the cached catalog, in the immutable package
//! cache, or downloaded from the marketplace.

use crate::delivery::{self, Catalog, CatalogPackage};
use crate::ledger::InstallationRecord;
use crate::package::{read_local_package, PackageOrigin, PackageSnapshot};
use crate::paths::SystemPaths;

pub(super) fn base_url() -> Result<&'static str, String> {
    crate::locator::marketplace_base_url()
        .ok_or_else(|| "This build has no marketplace configured.".to_string())
}

/// The catalog the last sync saved.
pub(super) fn catalog(paths: &SystemPaths) -> Result<Catalog, String> {
    delivery::cached_catalog(paths).ok_or_else(|| {
        "The marketplace catalog isn't on this computer yet. Refresh, then try again.".to_string()
    })
}

/// The files of an installed package as they were installed: the cached
/// archive of its version, or the local folder it came from. `None` when the
/// cached version is gone (the next sync downloads it again).
pub(super) fn installed_package(
    paths: &SystemPaths,
    record: &InstallationRecord,
) -> Option<PackageSnapshot> {
    match &record.origin {
        PackageOrigin::Marketplace => {
            delivery::cached_package(paths, &record.id(), &record.version, &record.archive_digest)
        }
        PackageOrigin::Local { path } => {
            read_local_package(std::path::Path::new(path), Some(&record.local_id)).ok()
        }
    }
}

/// `id` at `version` (the catalog's current one when `None`), from the
/// package cache or downloaded and verified.
pub(super) fn resolve(
    paths: &SystemPaths,
    catalog: &Catalog,
    id: &str,
    version: Option<&str>,
) -> Result<PackageSnapshot, String> {
    let base = base_url()?;
    let listed = catalog.package(id).ok_or_else(|| {
        format!("{id} isn't in the marketplace catalog: it was unpublished, or it isn't shared with you.")
    })?;
    match version {
        Some(version) if version != listed.version => {
            let (url, digest) = delivery::version_archive(base, id, version)?;
            delivery::fetch_package(paths, base, id, version, &url, &digest)
        }
        _ => delivery::fetch_package(
            paths,
            base,
            id,
            &listed.version,
            &listed.archive_url,
            &listed.archive_digest,
        ),
    }
}

/// Catalog packages matching `query` (id, name, description or tag, case
/// ignored; everything for an empty query). Deprecated packages are left out
/// unless `include_deprecated`, as the window's default search does.
pub fn search(query: &str, include_deprecated: bool) -> Result<Vec<CatalogPackage>, String> {
    let paths = SystemPaths::from_system()?;
    Ok(search_in(&catalog(&paths)?, query, include_deprecated))
}

pub(super) fn search_in(
    catalog: &Catalog,
    query: &str,
    include_deprecated: bool,
) -> Vec<CatalogPackage> {
    let query = query.trim().to_lowercase();
    let mut found = catalog
        .packages
        .iter()
        .filter(|package| include_deprecated || package.deprecated.is_none())
        .filter(|package| {
            query.is_empty()
                || package.id.to_lowercase().contains(&query)
                || package.name.to_lowercase().contains(&query)
                || package.description.to_lowercase().contains(&query)
                || package.tags.iter().any(|tag| tag.to_lowercase() == query)
        })
        .cloned()
        .collect::<Vec<_>>();
    found.sort_by(|left, right| left.id.cmp(&right.id));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_matches_tags_and_hides_deprecated_packages() {
        let package = |id: &str, tags: &[&str], deprecated: bool| CatalogPackage {
            id: id.to_string(),
            name: id.to_string(),
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
            deprecated: deprecated.then_some(crate::manifest::Deprecation {
                replaced_by: None,
                message: None,
            }),
            ..CatalogPackage::default()
        };
        let catalog = Catalog {
            packages: vec![
                package("data-team/warehouse", &["sql"], false),
                package("data-team/old", &["sql"], true),
                package("official/review", &["writing"], false),
            ],
            ..Catalog::default()
        };
        let ids = |found: Vec<CatalogPackage>| {
            found
                .into_iter()
                .map(|package| package.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(search_in(&catalog, "SQL", false)),
            ["data-team/warehouse"]
        );
        assert_eq!(
            ids(search_in(&catalog, "sql", true)),
            ["data-team/old", "data-team/warehouse"]
        );
        assert_eq!(search_in(&catalog, "", false).len(), 2);
    }
}
