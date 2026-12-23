//! The person's choice of whether a skill runs only when asked.
//!
//! Skills default to **manual invocation** (`disable-model-invocation: true`).
//! A publisher's `disable-model-invocation` / `behavior.invocation` setting is
//! treated as a suggestion only; only the user can opt into automatic use, and
//! explicit user choices persist across package updates in `state.db`.

use crate::catalog::CatalogComponent;
use crate::ledger::{InstallationLedger, OwnedResource};
use crate::paths::SystemPaths;
use std::collections::BTreeMap;
use std::path::Path;

pub const KV_NAME: &str = "invocation-overrides";

pub type Overrides = BTreeMap<String, bool>;

pub fn read(paths: &SystemPaths) -> Result<Overrides, String> {
    Ok(crate::state::kv_get(paths, KV_NAME)?.unwrap_or_default())
}

/// For planning and display: an unusable store falls back to manual defaults.
pub fn read_or_default(paths: &SystemPaths) -> Overrides {
    read(paths).unwrap_or_else(|error| {
        eprintln!("Agent Plugins ignored its skill invocation choices: {error}");
        Overrides::new()
    })
}

pub fn write(paths: &SystemPaths, overrides: &Overrides) -> Result<(), String> {
    crate::state::kv_set(paths, KV_NAME, overrides)
}

/// Records the user's explicit invocation choice (`true` = manual, `false` = auto).
/// Always stored explicitly so publisher changes on update never override the user.
pub fn set(overrides: &mut Overrides, item_id: &str, component: &CatalogComponent, manual: bool) {
    let key = key(item_id, &component.id);
    overrides.insert(key, manual);
}

/// Keeps installed skills behaving as they do now. The desktop app followed the
/// publisher's setting, so without this the first sync after an upgrade would
/// silently stop agents from using skills people already rely on.
pub fn keep_installed(paths: &SystemPaths, ledger: &InstallationLedger) -> Result<(), String> {
    let previous = read(paths)?;
    let mut next = previous.clone();
    for binding in ledger.bindings.values() {
        for id in &binding.resource_ids {
            let Some(OwnedResource::Path(owned)) = ledger.resources.get(id).map(|r| &r.owned)
            else {
                continue;
            };
            let file = Path::new(&owned.path).join("SKILL.md");
            if !file.is_file() {
                continue;
            }
            match crate::catalog::skill_is_manual(&file) {
                Ok(manual) => {
                    next.entry(key(&binding.installation_id, &binding.component_id))
                        .or_insert(manual);
                }
                Err(error) => eprintln!("{error}"),
            }
        }
    }
    if next == previous {
        return Ok(());
    }
    write(paths, &next)
}

/// Whether the skill is effectively manual (`true` by default unless the user
/// explicitly opted into automatic use).
pub fn effective(overrides: &Overrides, item_id: &str, component: &CatalogComponent) -> bool {
    overrides
        .get(&key(item_id, &component.id))
        .copied()
        .unwrap_or(true)
}

/// The value to materialize into SKILL.md when the effective choice differs from
/// the packaged `SKILL.md` frontmatter.
pub fn override_for(
    overrides: &Overrides,
    item_id: &str,
    component: &CatalogComponent,
) -> Option<bool> {
    let manual = effective(overrides, item_id, component);
    (manual != component.disable_model_invocation).then_some(manual)
}

fn key(item_id: &str, component_id: &str) -> String {
    format!("{item_id}:{component_id}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::CatalogComponentKind;

    fn sample_skill(publisher_manual: bool) -> CatalogComponent {
        CatalogComponent {
            id: "overnight".to_string(),
            kind: CatalogComponentKind::Skill,
            source: "skills/overnight".to_string(),
            digest: "abc".to_string(),
            effective_name: "ops-overnight".to_string(),
            description: "Diagnose overnight batch.".to_string(),
            disable_model_invocation: publisher_manual,
            mcp_server: None,
            tags: Vec::new(),
        }
    }

    #[test]
    fn defaults_to_manual_and_honors_user_override_across_updates() {
        let mut overrides = Overrides::new();
        let publisher_auto = sample_skill(false);
        let publisher_manual = sample_skill(true);

        // Without user opt-in, manual invocation is enforced even if publisher suggests auto.
        assert!(effective(&overrides, "ops/overnight", &publisher_auto));
        assert_eq!(
            override_for(&overrides, "ops/overnight", &publisher_auto),
            Some(true)
        );

        // User opts into automatic invocation.
        set(&mut overrides, "ops/overnight", &publisher_auto, false);
        assert!(!effective(&overrides, "ops/overnight", &publisher_auto));
        assert_eq!(
            override_for(&overrides, "ops/overnight", &publisher_auto),
            None
        );

        // Publisher updates skill to suggest manual; user's explicit choice still holds!
        assert!(!effective(&overrides, "ops/overnight", &publisher_manual));
        assert_eq!(
            override_for(&overrides, "ops/overnight", &publisher_manual),
            Some(false)
        );
    }
}
