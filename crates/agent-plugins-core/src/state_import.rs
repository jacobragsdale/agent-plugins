//! First V2 launch: imports the V1 client's files (ledger v4 and its JSON
//! settings) into `state.db`, then renames each to `*.v4-imported`.
//!
//! What is kept:
//! - every installation, binding and resource, so untouched skill folders are
//!   not rewritten and MCP approvals (owned entries with the approved content)
//!   stand. Saved environment variables live in the user environment and are
//!   not touched;
//! - records keyed `ns/pkg` (V1 already keyed them `source id/package id`).
//!   The version comes from V1's `installed-versions.json` when it vouches for
//!   the installed content's digest. Otherwise it stays empty, and the first
//!   sync adopts the live marketplace version: when the live package has the
//!   same content the record is relabeled without touching files, otherwise
//!   it is updated like any other package (unless pinned);
//! - held packages become pinned at their known version (an unknown version
//!   stays pinned where it is);
//! - agent profiles, invocation overrides, excluded apps, skipped agents, and
//!   the telemetry outbox.
//!
//! What is dropped: `sources.json` (V2 has no sources), sync health keyed by
//! source, and the session-environment record of the removed startup module.
//! Ledgers older than v4 are not imported: V1 migrated them to v4 on its
//! first run.

use crate::ledger::{BindingRecord, InstallationLedger, InstallationRecord, ResourceRecord};
use crate::package::{InstallScope, PackageOrigin};
use crate::paths::SystemPaths;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const IMPORTED_SUFFIX: &str = ".v4-imported";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LedgerV4 {
    version: u8,
    #[serde(default)]
    items: BTreeMap<String, RecordV4>,
    #[serde(default)]
    bindings: BTreeMap<String, BindingRecord>,
    #[serde(default)]
    resources: BTreeMap<String, ResourceRecord>,
    #[serde(default)]
    last_transaction_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecordV4 {
    #[serde(default)]
    source_url: String,
    source_id: String,
    local_id: String,
    item_digest: String,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    disable_model_invocation: bool,
    #[serde(default)]
    binding_ids: Vec<String>,
    #[serde(default)]
    selected_component_ids: Vec<String>,
    #[serde(default)]
    conflicts_with: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChoicesV4 {
    #[serde(default)]
    held: BTreeSet<String>,
    #[serde(default)]
    excluded_apps: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QueuedEventV4 {
    queued_at: u64,
    event: serde_json::Value,
}

/// Every V1 file this importer reads or retires, `(directory, name)`.
fn v4_files(paths: &SystemPaths) -> Vec<PathBuf> {
    let data = paths.app_data();
    let cache = paths.cache.join("agent-plugins");
    let config = paths.config.join("agent-plugins");
    let mut files = Vec::new();
    for name in [
        "installations.json",
        "installations.json.previous",
        "agent-profiles.json",
        "agent-profiles.json.previous",
        "package-choices.json",
        "package-choices.json.previous",
        "invocation-overrides.json",
        "skipped-agents.json",
        "session-environment.json",
    ] {
        files.push(data.join(name));
    }
    for name in [
        "sync-health.json",
        "events-outbox.json",
        "installed-versions.json",
    ] {
        files.push(cache.join(name));
    }
    for name in ["sources.json", "sources.json.previous"] {
        files.push(config.join(name));
    }
    files
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = fs::read(path).ok()?;
    match serde_json::from_slice(&bytes) {
        Ok(value) => Some(value),
        Err(error) => {
            eprintln!(
                "Agent Plugins did not import the unreadable {}: {error}",
                path.display()
            );
            None
        }
    }
}

/// Imports into the open transaction. Missing files import as nothing.
pub(crate) fn import_v4(
    paths: &SystemPaths,
    transaction: &rusqlite::Transaction<'_>,
) -> Result<(), String> {
    let data = paths.app_data();
    let cache = paths.cache.join("agent-plugins");
    let choices = read_json::<ChoicesV4>(&data.join("package-choices.json")).unwrap_or_default();
    if let Some(ledger) = read_json::<LedgerV4>(&data.join("installations.json")) {
        if ledger.version != 4 {
            return Err(format!(
                "{} is ledger version {}; only version 4 can be imported. Run Agent Plugins 1.x once to upgrade it, or reset.",
                data.join("installations.json").display(),
                ledger.version
            ));
        }
        let versions =
            read_json::<BTreeMap<String, (String, String)>>(&cache.join("installed-versions.json"))
                .unwrap_or_default();
        let mut imported = InstallationLedger {
            bindings: ledger.bindings,
            resources: ledger.resources,
            last_transaction_id: ledger.last_transaction_id,
            ..InstallationLedger::default()
        };
        for (old_id, record) in ledger.items {
            let id = format!("{}/{}", record.source_id, record.local_id);
            let version = versions
                .get(&old_id)
                .filter(|(digest, _)| *digest == record.item_digest)
                .map(|(_, version)| version.clone())
                .unwrap_or_default();
            let origin = match record.source_url.strip_prefix("file:") {
                Some(path) => PackageOrigin::Local {
                    path: path.trim_start_matches("//").to_string(),
                },
                None => PackageOrigin::Marketplace,
            };
            let pinned_version = choices.held.contains(&old_id).then(|| version.clone());
            if id != old_id {
                for binding in imported.bindings.values_mut() {
                    if binding.installation_id == old_id {
                        binding.installation_id = id.clone();
                    }
                }
            }
            imported.items.insert(
                id,
                InstallationRecord {
                    source_id: record.source_id,
                    local_id: record.local_id,
                    version,
                    archive_digest: String::new(),
                    origin,
                    pinned_version,
                    scope: InstallScope::Global,
                    item_digest: record.item_digest,
                    name: record.name,
                    description: record.description,
                    disable_model_invocation: record.disable_model_invocation,
                    binding_ids: record.binding_ids,
                    selected_component_ids: record.selected_component_ids,
                    conflicts_with: record.conflicts_with,
                },
            );
        }
        crate::ledger::prune(&mut imported);
        crate::state::put_ledger(transaction, &imported)?;
    }
    if !choices.excluded_apps.is_empty() {
        let kept = crate::choices::Choices {
            excluded_apps: choices.excluded_apps,
        };
        put(transaction, crate::choices::KV_NAME, &kept)?;
    }
    for (file, name) in [
        (
            data.join("agent-profiles.json"),
            crate::agent_profiles::KV_NAME,
        ),
        (
            data.join("invocation-overrides.json"),
            crate::invocation::KV_NAME,
        ),
        (
            data.join("skipped-agents.json"),
            crate::executor::SKIPPED_AGENTS_KV,
        ),
    ] {
        if let Some(value) = read_json::<serde_json::Value>(&file) {
            put(transaction, name, &value)?;
        }
    }
    if let Some(queue) = read_json::<Vec<QueuedEventV4>>(&cache.join("events-outbox.json")) {
        for queued in queue {
            crate::telemetry::queue_in(transaction, queued.queued_at, &queued.event)?;
        }
    }
    Ok(())
}

fn put<T: serde::Serialize>(
    transaction: &rusqlite::Transaction<'_>,
    name: &str,
    value: &T,
) -> Result<(), String> {
    let text = serde_json::to_string(value)
        .map_err(|error| format!("Could not serialize {name}: {error}"))?;
    crate::state::kv_put(transaction, name, &text)
}

/// Renames every V1 file still present to `<name>.v4-imported`, so V1 data
/// stays on disk for support but is never read again.
pub(crate) fn rename_imported(paths: &SystemPaths) {
    for file in v4_files(paths) {
        if !file.exists() {
            continue;
        }
        let mut target = file.clone().into_os_string();
        target.push(IMPORTED_SUFFIX);
        if let Err(error) = crate::fs_retry::rename(&file, Path::new(&target)) {
            eprintln!("Could not retire {}: {error}", file.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resource::{normalized_path, stable_id};
    use serde_json::json;

    fn write(path: &Path, value: &serde_json::Value) {
        fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        fs::write(path, serde_json::to_vec_pretty(value).expect("json")).expect("write");
    }

    /// A V1 ledger as 1.x wrote it: one skill installed for Codex and an MCP
    /// server approved in Claude Code's settings, plus the settings files.
    fn v1_install(paths: &SystemPaths) -> (String, String) {
        let skill = paths.home.join(".agents/skills/acme-review");
        fs::create_dir_all(&skill).expect("skill");
        fs::write(
            skill.join("SKILL.md"),
            "---\nname: acme-review\ndescription: Reviews.\n---\n",
        )
        .expect("skill file");
        let skill_digest =
            crate::ledger::path_digest(&skill, crate::ledger::OwnedPathKind::Directory)
                .expect("digest");
        let skill_identity = format!("path:{}", normalized_path(&skill));
        let skill_resource = stable_id("resource", &skill_identity);
        let skill_binding = stable_id("binding", "acme/review:review:codex:user");
        let mcp_document = paths.home.join(".claude.json");
        fs::write(
            &mcp_document,
            r#"{"mcpServers":{"acme-db":{"command":"uvx","args":["db"]}}}"#,
        )
        .expect("document");
        let mcp_identity = format!(
            "entry:{}#mcpServers.acme-db",
            normalized_path(&mcp_document)
        );
        let mcp_resource = stable_id("resource", &mcp_identity);
        let mcp_binding = stable_id("binding", "acme/review:db:claude-code:user");
        let item_digest = "d".repeat(64);
        write(
            &paths.app_data().join("installations.json"),
            &json!({
                "version": 4,
                "items": {
                    "acme/review": {
                        "sourceKey": "source-0123456789abcdef",
                        "sourceUrl": "https://marketplace.contoso.internal/api/sources/acme/archive",
                        "sourceId": "acme",
                        "localId": "review",
                        "commit": "a".repeat(40),
                        "itemDigest": item_digest,
                        "name": "acme-review",
                        "description": "Reviews.",
                        "source": "skills/review",
                        "destination": {"path": skill.display().to_string(), "kind": "directory", "installedDigest": skill_digest},
                        "manifestVersion": 2,
                        "componentKind": "package",
                        "bindingIds": [mcp_binding, skill_binding]
                    }
                },
                "bindings": {
                    skill_binding.clone(): {
                        "id": skill_binding, "installationId": "acme/review", "componentId": "review",
                        "targetId": "codex", "dialectId": "codex-2026-08", "scope": "user",
                        "capability": {"level": "native"}, "resourceIds": [skill_resource]
                    },
                    mcp_binding.clone(): {
                        "id": mcp_binding, "installationId": "acme/review", "componentId": "db",
                        "targetId": "claude-code", "dialectId": "claude-code-2026-08", "scope": "user",
                        "capability": {"level": "native"}, "resourceIds": [mcp_resource]
                    }
                },
                "resources": {
                    skill_resource.clone(): {
                        "id": skill_resource, "identity": skill_identity, "desiredDigest": skill_digest,
                        "owned": {"resourceType": "path", "path": skill.display().to_string(), "kind": "directory", "installedDigest": skill_digest},
                        "consumerBindingIds": [skill_binding], "adapterId": "codex", "dialectId": "codex-2026-08"
                    },
                    mcp_resource.clone(): {
                        "id": mcp_resource, "identity": mcp_identity, "desiredDigest": "e".repeat(64),
                        "owned": {"resourceType": "structuredEntry", "documentPath": mcp_document.display().to_string(), "format": "json", "keyPath": ["mcpServers", "acme-db"], "valueDigest": "e".repeat(64), "documentDigest": "f".repeat(64)},
                        "consumerBindingIds": [mcp_binding], "adapterId": "claude-code", "dialectId": "claude-code-2026-08"
                    }
                },
                "lastTransactionId": "tx-v1"
            }),
        );
        write(
            &paths.cache.join("agent-plugins/installed-versions.json"),
            &json!({"acme/review": [item_digest, "1.4.0"]}),
        );
        write(
            &paths.app_data().join("package-choices.json"),
            &json!({"held": ["acme/review"], "excludedApps": {"acme/review:db": ["cursor"]}}),
        );
        write(
            &paths.app_data().join("invocation-overrides.json"),
            &json!({"acme/review:review": true}),
        );
        write(
            &paths.app_data().join("agent-profiles.json"),
            &json!({"version": 1, "profiles": [{"targetId": "codex", "enabled": true, "scopes": ["user"], "dialectId": "codex-2026-08"}]}),
        );
        write(
            &paths.cache.join("agent-plugins/events-outbox.json"),
            &json!([{"queuedAt": 1, "event": {"kind": "install", "packageId": "acme/review"}}]),
        );
        write(
            &paths.config.join("agent-plugins/sources.json"),
            &json!({"version": 1, "sources": []}),
        );
        (mcp_resource, skill_digest)
    }

    #[test]
    fn a_v4_ledger_is_imported_once_with_approvals_and_files_intact() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::state::tests::test_paths(temp.path());
        let (mcp_resource, skill_digest) = v1_install(&paths);
        let skill = paths.home.join(".agents/skills/acme-review");
        let document = fs::read(paths.home.join(".claude.json")).expect("document");

        let ledger = crate::ledger::read(&paths).expect("import");
        let record = &ledger.items["acme/review"];
        assert_eq!(record.version, "1.4.0");
        assert_eq!(record.pinned_version.as_deref(), Some("1.4.0"));
        assert_eq!(record.origin, PackageOrigin::Marketplace);
        assert_eq!(record.scope, InstallScope::Global);
        assert_eq!(record.binding_ids.len(), 2);
        assert_eq!(ledger.bindings.len(), 2);
        // The approved MCP entry is still owned with its approved digest.
        assert_eq!(
            ledger.resources[&mcp_resource].desired_digest,
            "e".repeat(64)
        );
        assert_eq!(ledger.last_transaction_id.as_deref(), Some("tx-v1"));
        // Nothing on disk was rewritten.
        assert_eq!(
            crate::ledger::path_digest(&skill, crate::ledger::OwnedPathKind::Directory)
                .expect("digest"),
            skill_digest
        );
        assert_eq!(
            fs::read(paths.home.join(".claude.json")).expect("document"),
            document
        );
        // Settings moved into kv.
        let choices = crate::choices::read_or_default(&paths);
        assert!(choices.is_excluded("acme/review", "db", "cursor"));
        assert_eq!(
            crate::invocation::read_or_default(&paths).get("acme/review:review"),
            Some(&true)
        );
        assert!(crate::agent_profiles::read(&paths)
            .iter()
            .any(
                |profile| profile.target_id == crate::agent_profiles::TargetId::Codex
                    && profile.enabled
            ));
        assert_eq!(crate::telemetry::queued_count(&paths), 1);
        // The old files are retired, not deleted.
        assert!(!paths.app_data().join("installations.json").exists());
        assert!(paths
            .app_data()
            .join("installations.json.v4-imported")
            .exists());
        assert!(paths
            .config
            .join("agent-plugins/sources.json.v4-imported")
            .exists());
    }

    #[test]
    fn a_second_open_does_not_import_again() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::state::tests::test_paths(temp.path());
        v1_install(&paths);
        let first = crate::ledger::read(&paths).expect("import");
        let revision = crate::state::state_revision(&paths);
        // A stray V1 ledger appearing later is retired, never imported.
        fs::copy(
            paths.app_data().join("installations.json.v4-imported"),
            paths.app_data().join("installations.json"),
        )
        .expect("copy");
        crate::state::forget_connection(&paths);
        let second = crate::ledger::read(&paths).expect("reopen");
        assert_eq!(first.items, second.items);
        assert_eq!(first.bindings, second.bindings);
        assert_eq!(crate::state::state_revision(&paths), revision);
        assert_eq!(crate::telemetry::queued_count(&paths), 1);
    }
}
