//! Ownership ledger for installed packages, their bindings, and the physical
//! resources they wrote. Stored in `state.db` (see [`crate::state`]).

use crate::digest::directory_digest;
use crate::package::{InstallScope, PackageOrigin};
use crate::paths::SystemPaths;
use crate::resource::{CapabilityResult, StructuredFormat};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

pub const NEWER_LEDGER_MESSAGE: &str = "A newer version of Agent Plugins manages the packages on this computer. Update Agent Plugins to install, update, or remove packages.";

// Record structs accept unknown fields so a ledger from a newer version still
// shows its packages, read-only.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OwnedPathKind {
    File,
    Directory,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnedPath {
    pub path: String,
    pub kind: OwnedPathKind,
    pub installed_digest: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnedStructuredEntry {
    pub document_path: String,
    pub format: StructuredFormat,
    pub key_path: Vec<String>,
    pub value_digest: String,
    pub document_digest: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnedTextBlock {
    pub document_path: String,
    pub marker_id: String,
    pub body_digest: String,
    pub document_digest: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "resourceType")]
pub enum OwnedResource {
    Path(OwnedPath),
    StructuredEntry(OwnedStructuredEntry),
    TextBlock(OwnedTextBlock),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceRecord {
    pub id: String,
    pub identity: String,
    pub desired_digest: String,
    pub owned: OwnedResource,
    pub consumer_binding_ids: Vec<String>,
    pub adapter_id: String,
    pub dialect_id: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BindingRecord {
    pub id: String,
    pub installation_id: String,
    pub component_id: String,
    pub target_id: String,
    pub dialect_id: String,
    pub scope: String,
    pub capability: CapabilityResult,
    pub resource_ids: Vec<String>,
}

/// One installed package, keyed `ns/pkg` in the ledger.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallationRecord {
    /// The namespace (team space).
    pub source_id: String,
    /// The package id within the namespace.
    pub local_id: String,
    /// The installed marketplace version. Empty only for a package imported
    /// from a V1 ledger whose version was not known; the first sync adopts the
    /// live version (see `state_import`).
    #[serde(default)]
    pub version: String,
    /// SHA-256 of the archive the installed version came from; empty for a
    /// local install and for an imported record not yet synced.
    #[serde(default)]
    pub archive_digest: String,
    pub origin: PackageOrigin,
    /// The version the person pinned; auto-update leaves the package there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_version: Option<String>,
    /// Stored in the `installations.scope` column, not in the record.
    #[serde(skip)]
    pub scope: InstallScope,
    /// Digest of the normalized package content (component ids and digests).
    pub item_digest: String,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub disable_model_invocation: bool,
    #[serde(default)]
    pub binding_ids: Vec<String>,
    #[serde(default)]
    pub selected_component_ids: Vec<String>,
    #[serde(default)]
    pub conflicts_with: Vec<String>,
}

impl InstallationRecord {
    pub fn id(&self) -> String {
        format!("{}/{}", self.source_id, self.local_id)
    }
}

#[derive(Clone, Debug, Default)]
pub struct InstallationLedger {
    pub items: BTreeMap<String, InstallationRecord>,
    pub bindings: BTreeMap<String, BindingRecord>,
    pub resources: BTreeMap<String, ResourceRecord>,
    pub last_transaction_id: Option<String>,
    /// A newer app version wrote this ledger. It is shown but never changed.
    pub read_only: bool,
}

impl InstallationLedger {
    pub fn resource_by_identity(&self, identity: &str) -> Option<&ResourceRecord> {
        self.resources
            .values()
            .find(|resource| resource.identity == identity)
    }

    pub fn resource_by_identity_mut(&mut self, identity: &str) -> Option<&mut ResourceRecord> {
        self.resources
            .values_mut()
            .find(|resource| resource.identity == identity)
    }
}

pub fn read(paths: &SystemPaths) -> Result<InstallationLedger, String> {
    crate::state::read_ledger(paths)
}

pub fn write(paths: &SystemPaths, ledger: &InstallationLedger) -> Result<(), String> {
    crate::state::write_ledger(paths, ledger)
}

/// `<directory>/<prefix><seconds>`, with a `-<n>` suffix when that name is
/// taken, so a second quarantine in the same second never replaces the first.
pub fn quarantine_path(directory: &Path, prefix: &str) -> std::path::PathBuf {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut target = directory.join(format!("{prefix}{seconds}"));
    let mut suffix = 1;
    while target.exists() {
        target = directory.join(format!("{prefix}{seconds}-{suffix}"));
        suffix += 1;
    }
    target
}

fn valid_item(id: &str, record: &InstallationRecord) -> bool {
    id == record.id()
        && !record.name.is_empty()
        && valid_digest(&record.item_digest)
        && (record.archive_digest.is_empty() || valid_digest(&record.archive_digest))
}

/// Drops the records that are invalid or point at nothing, keeping the rest.
/// References to a dropped record are removed rather than dropping their
/// owner, so one bad resource does not take its whole package with it.
pub(crate) fn prune(ledger: &mut InstallationLedger) {
    let mut dropped = Vec::new();
    ledger.items.retain(|id, record| {
        let keep = valid_item(id, record);
        if !keep {
            dropped.push(format!("package {id}"));
        }
        keep
    });
    let mut identities = BTreeSet::new();
    ledger.resources.retain(|id, resource| {
        let keep = id == &resource.id
            && !resource.identity.is_empty()
            && valid_digest(&resource.desired_digest)
            && identities.insert(resource.identity.clone());
        if !keep {
            dropped.push(format!("resource {id}"));
        }
        keep
    });
    loop {
        let before = (ledger.bindings.len(), ledger.resources.len());
        let items = &ledger.items;
        ledger.bindings.retain(|id, binding| {
            let keep = id == &binding.id && items.contains_key(&binding.installation_id);
            if !keep {
                dropped.push(format!("binding {id}"));
            }
            keep
        });
        let bindings = &ledger.bindings;
        ledger.resources.retain(|id, resource| {
            resource
                .consumer_binding_ids
                .retain(|binding_id| bindings.contains_key(binding_id));
            let keep = !resource.consumer_binding_ids.is_empty();
            if !keep {
                dropped.push(format!("resource {id}"));
            }
            keep
        });
        let resources = &ledger.resources;
        for binding in ledger.bindings.values_mut() {
            binding
                .resource_ids
                .retain(|resource_id| resources.contains_key(resource_id));
        }
        if before == (ledger.bindings.len(), ledger.resources.len()) {
            break;
        }
    }
    let bindings = &ledger.bindings;
    for record in ledger.items.values_mut() {
        record
            .binding_ids
            .retain(|binding_id| bindings.contains_key(binding_id));
    }
    if !dropped.is_empty() {
        eprintln!(
            "Ignored invalid entries in the installation ledger: {}",
            dropped.join(", ")
        );
    }
}

pub fn path_digest(path: &Path, kind: OwnedPathKind) -> Result<String, String> {
    match kind {
        OwnedPathKind::Directory => directory_digest(path),
        OwnedPathKind::File => {
            let bytes = fs::read(path)
                .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
            Ok(bytes_digest(&bytes))
        }
    }
}

pub use crate::locator::sha256_hex as bytes_digest;

pub(crate) fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resource::{normalized_path, stable_id};

    pub(crate) fn record(local_id: &str) -> InstallationRecord {
        InstallationRecord {
            source_id: "acme".to_string(),
            local_id: local_id.to_string(),
            version: "1.0.0".to_string(),
            archive_digest: "a".repeat(64),
            origin: PackageOrigin::Marketplace,
            pinned_version: None,
            scope: InstallScope::Global,
            item_digest: "b".repeat(64),
            name: format!("acme-{local_id}"),
            description: "Review code.".to_string(),
            disable_model_invocation: false,
            binding_ids: Vec::new(),
            selected_component_ids: Vec::new(),
            conflicts_with: Vec::new(),
        }
    }

    #[test]
    fn invalid_records_are_dropped_and_the_rest_are_kept() {
        let root = tempfile::tempdir().expect("tempdir");
        let paths = crate::state::tests::test_paths(root.path());
        let mut ledger = InstallationLedger::default();
        ledger.items.insert("acme/good".to_string(), record("good"));
        let mut bad = record("bad");
        bad.item_digest = "short".to_string();
        ledger.items.insert("acme/bad".to_string(), bad);
        write(&paths, &ledger).expect("write");
        let reread = read(&paths).expect("read");
        assert_eq!(reread.items.keys().collect::<Vec<_>>(), vec!["acme/good"]);
    }

    #[test]
    fn ledger_round_trips_with_scope_and_pin() {
        let root = tempfile::tempdir().expect("tempdir");
        let paths = crate::state::tests::test_paths(root.path());
        let mut ledger = InstallationLedger::default();
        let installation_id = "acme/review".to_string();
        let mut record = record("review");
        record.pinned_version = Some("1.0.0".to_string());
        let destination = root.path().join("home/.agents/skills/acme-review");
        let binding_id = stable_id("binding", "acme/review:review:codex:user");
        record.binding_ids = vec![binding_id.clone()];
        let identity = format!("path:{}", normalized_path(&destination));
        let resource_id = stable_id("resource", &identity);
        ledger.items.insert(installation_id.clone(), record);
        ledger.bindings.insert(
            binding_id.clone(),
            BindingRecord {
                id: binding_id.clone(),
                installation_id,
                component_id: "review".to_string(),
                target_id: "codex".to_string(),
                dialect_id: "codex-2026-08".to_string(),
                scope: "user".to_string(),
                capability: CapabilityResult::Native,
                resource_ids: vec![resource_id.clone()],
            },
        );
        ledger.resources.insert(
            resource_id.clone(),
            ResourceRecord {
                id: resource_id,
                identity,
                desired_digest: "c".repeat(64),
                owned: OwnedResource::Path(OwnedPath {
                    path: destination.display().to_string(),
                    kind: OwnedPathKind::Directory,
                    installed_digest: "c".repeat(64),
                }),
                consumer_binding_ids: vec![binding_id],
                adapter_id: "codex".to_string(),
                dialect_id: "codex-2026-08".to_string(),
            },
        );
        ledger.last_transaction_id = Some("tx-1".to_string());
        write(&paths, &ledger).expect("write");
        let reloaded = read(&paths).expect("read");
        assert_eq!(reloaded.items, ledger.items);
        assert_eq!(reloaded.bindings, ledger.bindings);
        assert_eq!(reloaded.resources, ledger.resources);
        assert_eq!(reloaded.last_transaction_id.as_deref(), Some("tx-1"));
    }
}
