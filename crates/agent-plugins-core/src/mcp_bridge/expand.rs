//! `${VAR}` references, filled in from declared variables only.

use super::{BridgeTarget, EnvSource};
use crate::mcp::environment_references;
use std::collections::{BTreeMap, BTreeSet};

/// Every name `texts` reference.
pub(super) fn referenced<'t>(texts: impl IntoIterator<Item = &'t str>) -> BTreeSet<String> {
    texts
        .into_iter()
        .flat_map(environment_references)
        .map(|(_, name)| name.to_string())
        .collect()
}

/// The variables a session may use.
#[derive(Debug, Default)]
pub(super) struct Resolved {
    /// Declared variables that have a value.
    pub values: BTreeMap<String, String>,
    /// Referenced variables without a value.
    pub missing: Vec<String>,
}

/// Reads the values of `referenced` names (and, with `every_declared`, of
/// every declared name, for a stdio server that reads its variables itself).
/// A reference to an undeclared name is an error, and that name is never
/// read.
pub(super) fn resolve(
    target: &BridgeTarget,
    referenced: &BTreeSet<String>,
    every_declared: bool,
    env: &dyn EnvSource,
) -> Result<Resolved, String> {
    let undeclared: Vec<String> = referenced
        .iter()
        .filter(|name| !target.declared_env.contains(name))
        .map(|name| format!("${{{name}}}"))
        .collect();
    if !undeclared.is_empty() {
        return Err(format!(
            "{} uses {}, which its manifest does not declare. Agent Plugins reads only the variables a server declares, so it will not start this server; ask its publisher to declare {}.",
            target.server_name,
            undeclared.join(", "),
            if undeclared.len() == 1 { "it" } else { "them" },
        ));
    }
    let wanted: BTreeSet<&String> = if every_declared {
        target.declared_env.iter().collect()
    } else {
        referenced.iter().collect()
    };
    let values: BTreeMap<String, String> = wanted
        .into_iter()
        .filter_map(|name| {
            env.get(name)
                .filter(|value| !value.is_empty())
                .map(|value| (name.clone(), value))
        })
        .collect();
    let missing = referenced
        .iter()
        .filter(|name| !values.contains_key(*name))
        .cloned()
        .collect();
    Ok(Resolved { values, missing })
}

impl Resolved {
    /// `text` with every reference replaced by its value. References without
    /// a value stay as written; callers refuse before that matters.
    pub fn expand(&self, text: &str) -> String {
        let mut expanded = String::with_capacity(text.len());
        let mut copied = 0;
        for (range, name) in environment_references(text) {
            expanded.push_str(&text[copied..range.start]);
            match self.values.get(name) {
                Some(value) => expanded.push_str(value),
                None => expanded.push_str(&text[range.clone()]),
            }
            copied = range.end;
        }
        expanded.push_str(&text[copied..]);
        expanded
    }
}

/// What to tell someone whose server needs variables they have not set.
pub(super) fn missing_message(target: &BridgeTarget, missing: &[String]) -> String {
    let commands = missing
        .iter()
        .map(|name| format!("`agent-plugins mcp env set {name} --prompt`"))
        .collect::<Vec<_>>()
        .join(", then ");
    format!(
        "{} needs {} set before it can start. Run {commands}, then restart {}.",
        target.server_name,
        missing.join(", "),
        super::app_name(&target.app),
    )
}
