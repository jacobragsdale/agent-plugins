//! Workstation setup only. Keep the desktop client's skill folders and original
//! JSON intact. A completed import must never resurrect an uninstalled skill.
use super::{bump_revision, load_ledger, meta_get, meta_set, put_ledger, quietly, sql_error};
use crate::ledger::{BindingRecord, InstallationLedger, InstallationRecord, ResourceRecord};
use crate::package::PackageOrigin;
use crate::paths::SystemPaths;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DesktopLedger {
    version: u8,
    items: BTreeMap<String, serde_json::Value>,
    bindings: BTreeMap<String, BindingRecord>,
    resources: BTreeMap<String, ResourceRecord>,
    last_transaction_id: Option<String>,
}

fn optional_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn convert(paths: &SystemPaths, old: DesktopLedger) -> Result<InstallationLedger, String> {
    if old.version != 4 {
        return Err("Unrecognized desktop installation format".into());
    }
    let versions = optional_json::<BTreeMap<String, (String, String)>>(
        &paths.cache.join("agent-plugins/installed-versions.json"),
    )?
    .unwrap_or_default();
    #[derive(Default, Deserialize)]
    struct Choices {
        #[serde(default)]
        held: BTreeSet<String>,
    }
    let choices = optional_json::<Choices>(&paths.app_data().join("package-choices.json"))?
        .unwrap_or_default();
    let mut ledger = InstallationLedger {
        bindings: old.bindings,
        resources: old.resources,
        last_transaction_id: old.last_transaction_id,
        ..Default::default()
    };
    for (old_id, mut value) in old.items {
        let origin = match value
            .get("sourceUrl")
            .and_then(|s| s.as_str())
            .and_then(|s| s.strip_prefix("file:"))
        {
            Some(path) => PackageOrigin::Local {
                path: path.trim_start_matches("//").into(),
            },
            None => PackageOrigin::Marketplace,
        };
        let record = value.as_object_mut().ok_or("Invalid installation record")?;
        record.insert("origin".into(), serde_json::json!(origin));
        record.entry("description").or_insert_with(|| "".into());
        let mut item: InstallationRecord =
            serde_json::from_value(value).map_err(|e| e.to_string())?;
        if let Some((digest, version)) = versions.get(&old_id) {
            if *digest == item.item_digest {
                item.version.clone_from(version);
            }
        }
        if choices.held.contains(&old_id) {
            item.pinned_version = Some(item.version.clone());
        }
        let id = item.id();
        if id != old_id {
            for binding in ledger
                .bindings
                .values_mut()
                .filter(|b| b.installation_id == old_id)
            {
                binding.installation_id.clone_from(&id);
            }
        }
        if ledger.items.insert(id, item).is_some() {
            return Err("Duplicate desktop installation".into());
        }
    }
    let mut checked = ledger.clone();
    crate::ledger::prune(&mut checked);
    if checked.items != ledger.items
        || checked.bindings != ledger.bindings
        || checked.resources != ledger.resources
    {
        return Err("Incomplete desktop installation records".into());
    }
    Ok(ledger)
}

/// V2 already uses this database. V1 used a JSON ledger with the same resource
/// and binding records. Never replace an existing library with an older copy.
pub fn prepare_upgrade(paths: &SystemPaths) -> Result<InstallationLedger, String> {
    quietly(paths, |tx| {
        let current = load_ledger(tx)?;
        if current.read_only {
            return Err(crate::ledger::NEWER_LEDGER_MESSAGE.into());
        }
        let counts: (i64, i64, i64) = tx.query_row(
            "SELECT (SELECT count(*) FROM installations), (SELECT count(*) FROM bindings), (SELECT count(*) FROM resources)",
            [], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?))
        ).map_err(sql_error)?;
        if counts
            != (
                current.items.len() as i64,
                current.bindings.len() as i64,
                current.resources.len() as i64,
            )
        {
            return Err("Could not verify all installed skills".into());
        }
        if meta_get(tx, "v4_import")?.is_some() {
            return Ok(current);
        }
        let Some(old) =
            optional_json::<DesktopLedger>(&paths.app_data().join("installations.json"))?
        else {
            if paths
                .app_data()
                .join("installations.json.previous")
                .try_exists()
                .map_err(|e| e.to_string())?
            {
                return Err("Only a backup of the desktop installation records was found".into());
            }
            return Ok(current);
        };
        let imported = convert(paths, old)?;
        if counts != (0, 0, 0) {
            return Err("Found two different installation libraries".into());
        }
        put_ledger(tx, &imported)?;
        meta_set(tx, "v4_import", &crate::marketplace::rfc3339_now())?;
        bump_revision(tx)?;
        Ok(imported)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::test_paths;
    use serde_json::json;

    #[test]
    fn preserves_skill_ownership_and_never_reimports_after_removal() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = test_paths(tmp.path());
        let skill = paths.home.join(".agents/skills/acme-review");
        fs::create_dir_all(&skill).unwrap();
        let file = skill.join("SKILL.md");
        fs::write(&file, "Locally edited review instructions").unwrap();
        let digest = "a".repeat(64);
        let data = paths.app_data();
        let cache = paths.cache.join("agent-plugins");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&cache).unwrap();
        let old = json!({
            "version":4,
            "items":{"acme/review":{"sourceId":"acme","localId":"review","name":"acme-review",
                "description":"Reviews", "itemDigest":digest,"bindingIds":["binding"]}},
            "bindings":{"binding":{"id":"binding","installationId":"acme/review","componentId":"review",
                "targetId":"codex","dialectId":"codex","scope":"user","capability":{"level":"native"},"resourceIds":["skill"]}},
            "resources":{"skill":{"id":"skill","identity":"path:acme-review","desiredDigest":digest,
                "owned":{"resourceType":"path","path":skill,"kind":"directory","installedDigest":digest},
                "consumerBindingIds":["binding"],"adapterId":"codex","dialectId":"codex"}}
        });
        let source = data.join("installations.json");
        fs::write(&source, old.to_string()).unwrap();
        fs::write(
            data.join("package-choices.json"),
            r#"{"held":["acme/review"]}"#,
        )
        .unwrap();
        fs::write(
            cache.join("installed-versions.json"),
            json!({"acme/review":[digest,"1.2.0"]}).to_string(),
        )
        .unwrap();
        let first = prepare_upgrade(&paths).unwrap();
        assert_eq!(
            first.items["acme/review"].pinned_version.as_deref(),
            Some("1.2.0")
        );
        let next = prepare_upgrade(&paths).unwrap();
        assert_eq!(first.items, next.items);
        assert_eq!(first.resources, next.resources);
        assert_eq!(first.bindings, next.bindings);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "Locally edited review instructions"
        );
        assert_eq!(fs::read_to_string(&source).unwrap(), old.to_string());
        crate::state::write_ledger(&paths, &InstallationLedger::default()).unwrap();
        assert!(prepare_upgrade(&paths).unwrap().items.is_empty());
    }

    #[test]
    fn unreadable_database_rows_are_not_mistaken_for_an_empty_library() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = test_paths(tmp.path());
        let db = crate::state::connect(&paths).unwrap();
        db.execute(
            "INSERT INTO installations (id,version,digest,scope,record) VALUES ('acme/review','1.0.0','','global','{')",
            [],
        ).unwrap();
        assert!(prepare_upgrade(&paths).is_err());
        let count: i64 = db
            .query_row("SELECT count(*) FROM installations", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn damaged_records_block_replacement_but_allow_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = test_paths(tmp.path());
        fs::create_dir_all(paths.app_data()).unwrap();
        let file = paths.app_data().join("installations.json");
        fs::write(&file, "{").unwrap();
        assert!(prepare_upgrade(&paths).is_err());
        fs::write(
            &file,
            r#"{"version":4,"items":{},"bindings":{},"resources":{}}"#,
        )
        .unwrap();
        assert!(prepare_upgrade(&paths).is_ok());
    }
}
