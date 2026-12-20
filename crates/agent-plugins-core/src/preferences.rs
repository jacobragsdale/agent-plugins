//! Local user discovery preferences stored in `state.db`:
//! - Declined packages persist across package updates so a dismissed result
//!   stays hidden unless the user restores it.

use crate::paths::SystemPaths;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const KV_NAME: &str = "discovery-preferences";

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DiscoveryPreferences {
    /// Canonical `namespace/package` IDs declined by the user; kept across updates.
    pub declined_packages: BTreeSet<String>,
}

impl DiscoveryPreferences {
    pub fn decline(&mut self, package_id: &str) -> bool {
        self.declined_packages.insert(package_id.to_string())
    }

    pub fn restore(&mut self, package_id: &str) -> bool {
        self.declined_packages.remove(package_id)
    }

    pub fn declined_list(&self) -> Vec<String> {
        self.declined_packages.iter().cloned().collect()
    }
}

pub fn read(paths: &SystemPaths) -> Result<DiscoveryPreferences, String> {
    Ok(crate::state::kv_get(paths, KV_NAME)?.unwrap_or_default())
}

pub fn read_or_default(paths: &SystemPaths) -> DiscoveryPreferences {
    read(paths).unwrap_or_else(|error| {
        eprintln!("Agent Plugins ignored its discovery preferences: {error}");
        DiscoveryPreferences::default()
    })
}

pub fn write(paths: &SystemPaths, prefs: &DiscoveryPreferences) -> Result<(), String> {
    crate::state::kv_set(paths, KV_NAME, prefs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_persist_declines_and_ignore_legacy_fields() {
        let root = tempfile::tempdir().expect("root");
        let paths = crate::state::tests::test_paths(root.path());
        let mut prefs = read(&paths).expect("default");
        assert!(prefs.declined_packages.is_empty());

        assert!(prefs.decline("operations/overnight"));
        write(&paths, &prefs).expect("write");

        let loaded = read(&paths).expect("read");
        assert!(loaded.declined_packages.contains("operations/overnight"));

        let legacy: DiscoveryPreferences = serde_json::from_str(
            r#"{"proactiveSuggestions":true,"declinedPackages":["operations/overnight"]}"#,
        )
        .expect("legacy");
        assert!(legacy.declined_packages.contains("operations/overnight"));
    }
}
