//! The person's choice of whether a skill runs only when asked. The source's
//! `disable-model-invocation` is the default; only choices that differ from
//! it are kept, keyed `<item id>:<component id>`, in `state.db`.

use crate::catalog::CatalogComponent;
use crate::paths::SystemPaths;
use std::collections::BTreeMap;

pub const KV_NAME: &str = "invocation-overrides";

pub type Overrides = BTreeMap<String, bool>;

pub fn read(paths: &SystemPaths) -> Result<Overrides, String> {
    Ok(crate::state::kv_get(paths, KV_NAME)?.unwrap_or_default())
}

/// For planning and display: an unusable store falls back to the source's values.
pub fn read_or_default(paths: &SystemPaths) -> Overrides {
    read(paths).unwrap_or_else(|error| {
        eprintln!("Agent Plugins ignored its skill invocation choices: {error}");
        Overrides::new()
    })
}

pub fn write(paths: &SystemPaths, overrides: &Overrides) -> Result<(), String> {
    crate::state::kv_set(paths, KV_NAME, overrides)
}

/// Records `manual` for a component, or forgets the choice when it matches the source.
pub fn set(overrides: &mut Overrides, item_id: &str, component: &CatalogComponent, manual: bool) {
    let key = key(item_id, &component.id);
    if manual == component.disable_model_invocation {
        overrides.remove(&key);
    } else {
        overrides.insert(key, manual);
    }
}

/// The value to write into SKILL.md, only when it differs from the source's.
pub fn override_for(
    overrides: &Overrides,
    item_id: &str,
    component: &CatalogComponent,
) -> Option<bool> {
    overrides
        .get(&key(item_id, &component.id))
        .copied()
        .filter(|manual| *manual != component.disable_model_invocation)
}

pub fn effective(overrides: &Overrides, item_id: &str, component: &CatalogComponent) -> bool {
    override_for(overrides, item_id, component).unwrap_or(component.disable_model_invocation)
}

fn key(item_id: &str, component_id: &str) -> String {
    format!("{item_id}:{component_id}")
}
