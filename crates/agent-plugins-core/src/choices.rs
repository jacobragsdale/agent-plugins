//! The person's per-component choice of apps a component stays out of. Kept
//! in `state.db` under `package-choices`. (Holding updates is a version pin on
//! the installation record now.)

use crate::paths::SystemPaths;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const KV_NAME: &str = "package-choices";

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choices {
    /// Target IDs a component stays out of, keyed `<item id>:<component id>`.
    #[serde(default)]
    pub excluded_apps: BTreeMap<String, BTreeSet<String>>,
}

impl Choices {
    pub fn excluded(&self, item_id: &str, component_id: &str) -> Vec<String> {
        self.excluded_apps
            .get(&key(item_id, component_id))
            .map(|apps| apps.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn is_excluded(&self, item_id: &str, component_id: &str, target_id: &str) -> bool {
        self.excluded_apps
            .get(&key(item_id, component_id))
            .is_some_and(|apps| apps.contains(target_id))
    }

    pub fn set_excluded(&mut self, item_id: &str, component_id: &str, apps: BTreeSet<String>) {
        if apps.is_empty() {
            self.excluded_apps.remove(&key(item_id, component_id));
        } else {
            self.excluded_apps.insert(key(item_id, component_id), apps);
        }
    }

    /// Forgets every choice about `item_id`, when it is uninstalled.
    pub fn forget(&mut self, item_id: &str) {
        let prefix = format!("{item_id}:");
        self.excluded_apps
            .retain(|choice, _| !choice.starts_with(&prefix));
    }
}

pub fn read(paths: &SystemPaths) -> Result<Choices, String> {
    Ok(crate::state::kv_get(paths, KV_NAME)?.unwrap_or_default())
}

/// For planning and display: an unusable store means no choices.
pub fn read_or_default(paths: &SystemPaths) -> Choices {
    read(paths).unwrap_or_else(|error| {
        eprintln!("Agent Plugins ignored its saved package choices: {error}");
        Choices::default()
    })
}

pub fn write(paths: &SystemPaths, choices: &Choices) -> Result<(), String> {
    crate::state::kv_set(paths, KV_NAME, choices)
}

fn key(item_id: &str, component_id: &str) -> String {
    format!("{item_id}:{component_id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_round_trip_and_forget_a_package() {
        let root = tempfile::tempdir().expect("root");
        let paths = crate::state::tests::test_paths(root.path());
        let mut choices = Choices::default();
        choices.set_excluded("acme/one", "db", ["cursor".to_string()].into());
        choices.set_excluded("acme/two", "db", ["codex".to_string()].into());
        write(&paths, &choices).expect("write");
        let mut read_back = read(&paths).expect("read");
        assert!(read_back.is_excluded("acme/one", "db", "cursor"));
        read_back.forget("acme/one");
        assert!(!read_back.is_excluded("acme/one", "db", "cursor"));
        assert!(read_back.is_excluded("acme/two", "db", "codex"));
    }
}
