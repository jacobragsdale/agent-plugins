//! Finding package versions: in the cached catalog, in the immutable package
//! cache, or downloaded from the marketplace.

use crate::delivery::{self, Catalog};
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
