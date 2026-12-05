//! Declarative resources shared by target adapters and the central executor.

use crate::ledger::OwnedPathKind;
use crate::locator::hex_encode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "level")]
pub enum CapabilityResult {
    Native,
    LosslessTranslation,
    LossyTranslation {
        losses: Vec<String>,
    },
    Unsupported {
        reason: String,
    },
    Blocked {
        reason: String,
        required_action: String,
    },
}

impl CapabilityResult {
    pub fn is_supported(&self) -> bool {
        matches!(
            self,
            Self::Native | Self::LosslessTranslation | Self::LossyTranslation { .. }
        )
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StructuredFormat {
    Json,
    Jsonc,
    Toml,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PathMaterialization {
    /// Directory copy without SKILL.md rewriting. Tests construct this; adapters
    /// currently emit [`Self::AgentSkill`].
    #[cfg_attr(not(test), allow(dead_code))]
    Copy,
    AgentSkill {
        effective_name: String,
        /// The person's `disable-model-invocation`, only when it differs from the source's.
        disable_model_invocation: Option<bool>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesiredPath {
    pub path: PathBuf,
    pub kind: OwnedPathKind,
    pub source: PathBuf,
    pub source_digest: String,
    pub materialization: PathMaterialization,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DesiredStructuredEntry {
    pub document_path: PathBuf,
    pub format: StructuredFormat,
    pub key_path: Vec<String>,
    pub value: Value,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesiredTextBlock {
    pub document_path: PathBuf,
    pub marker_id: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DesiredResource {
    Path(DesiredPath),
    StructuredEntry(DesiredStructuredEntry),
    /// Instruction-file blocks. The executor handles them; no adapter emits one yet.
    #[cfg_attr(not(test), allow(dead_code))]
    TextBlock(DesiredTextBlock),
}

impl DesiredResource {
    pub fn identity(&self) -> String {
        match self {
            Self::Path(resource) => format!("path:{}", normalized_path(&resource.path)),
            Self::StructuredEntry(resource) => format!(
                "entry:{}:{}",
                normalized_path(&resource.document_path),
                resource.key_path.join(".")
            ),
            Self::TextBlock(resource) => format!(
                "block:{}:{}",
                normalized_path(&resource.document_path),
                resource.marker_id
            ),
        }
    }

    pub fn desired_digest(&self) -> Result<String, String> {
        let mut hasher = Sha256::new();
        match self {
            Self::Path(resource) => {
                hash_field(&mut hasher, resource.source_digest.as_bytes());
                match &resource.materialization {
                    PathMaterialization::Copy => hash_field(&mut hasher, b"copy"),
                    PathMaterialization::AgentSkill {
                        effective_name,
                        disable_model_invocation,
                    } => {
                        hash_field(&mut hasher, b"skill");
                        hash_field(&mut hasher, effective_name.as_bytes());
                        // Absent keeps the digest of installs made before the choice existed.
                        if let Some(manual) = disable_model_invocation {
                            hash_field(&mut hasher, if *manual { b"manual" } else { b"auto" });
                        }
                    }
                }
            }
            Self::StructuredEntry(resource) => {
                let bytes = serde_json::to_vec(&resource.value).map_err(|error| {
                    format!("Could not serialize a desired config entry: {error}")
                })?;
                hash_field(&mut hasher, &bytes);
            }
            Self::TextBlock(resource) => hash_field(&mut hasher, resource.body.as_bytes()),
        }
        Ok(hex_encode(&hasher.finalize()))
    }
}

#[derive(Clone, Debug)]
pub struct BindingPlan {
    pub id: String,
    pub installation_id: String,
    pub component_id: String,
    pub target_id: String,
    pub dialect_id: String,
    pub scope: String,
    pub capability: CapabilityResult,
    pub resource_ids: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityReport {
    pub component_id: String,
    pub target_id: String,
    pub capability: CapabilityResult,
}

#[derive(Clone, Debug)]
pub struct PlannedResource {
    pub id: String,
    pub desired: DesiredResource,
    pub consumer_binding_ids: Vec<String>,
    pub adapter_id: String,
    pub dialect_id: String,
}

#[derive(Clone, Debug, Default)]
pub struct OperationPlan {
    pub bindings: BTreeMap<String, BindingPlan>,
    pub resources: BTreeMap<String, PlannedResource>,
    pub compatibility: Vec<CompatibilityReport>,
    pub warnings: Vec<String>,
}

impl OperationPlan {
    pub fn add_binding(&mut self, binding: BindingPlan) -> Result<(), String> {
        if self.bindings.insert(binding.id.clone(), binding).is_some() {
            return Err("An adapter produced a duplicate binding id.".to_string());
        }
        Ok(())
    }

    pub fn add_resource(
        &mut self,
        desired: DesiredResource,
        binding_id: &str,
        adapter_id: &str,
        dialect_id: &str,
    ) -> Result<String, String> {
        let identity = desired.identity();
        let desired_digest = desired.desired_digest()?;
        let resource_id = stable_id("resource", &identity);
        if let Some(existing) = self.resources.get_mut(&resource_id) {
            if existing.desired.identity() != identity
                || existing.desired.desired_digest()? != desired_digest
            {
                return Err(format!(
                    "Conflicting desired content targets physical resource {identity}."
                ));
            }
            if !existing
                .consumer_binding_ids
                .iter()
                .any(|consumer| consumer == binding_id)
            {
                existing.consumer_binding_ids.push(binding_id.to_string());
                existing.consumer_binding_ids.sort();
            }
            return Ok(resource_id);
        }
        self.resources.insert(
            resource_id.clone(),
            PlannedResource {
                id: resource_id.clone(),
                desired,
                consumer_binding_ids: vec![binding_id.to_string()],
                adapter_id: adapter_id.to_string(),
                dialect_id: dialect_id.to_string(),
            },
        );
        Ok(resource_id)
    }
}

pub fn stable_id(prefix: &str, value: &str) -> String {
    let digest = Sha256::digest(value.as_bytes());
    format!("{prefix}-{}", &hex_encode(&digest)[..24])
}

fn hash_field(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

pub fn normalized_path(path: &std::path::Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(source_digest: &str) -> DesiredResource {
        DesiredResource::Path(DesiredPath {
            path: PathBuf::from("/tmp/home/.agents/skills/acme-review"),
            kind: OwnedPathKind::Directory,
            source: PathBuf::from("/tmp/source/review"),
            source_digest: source_digest.to_string(),
            materialization: PathMaterialization::Copy,
        })
    }

    #[test]
    fn identical_physical_resources_coalesce_consumers() {
        let mut plan = OperationPlan::default();
        let first = plan
            .add_resource(path(&"a".repeat(64)), "cursor", "cursor", "cursor-current")
            .expect("first");
        let second = plan
            .add_resource(path(&"a".repeat(64)), "codex", "codex", "codex-current")
            .expect("second");
        assert_eq!(first, second);
        assert_eq!(
            plan.resources[&first].consumer_binding_ids,
            vec!["codex", "cursor"]
        );
    }

    #[test]
    fn different_content_at_one_identity_is_rejected() {
        let mut plan = OperationPlan::default();
        plan.add_resource(path(&"a".repeat(64)), "cursor", "cursor", "cursor-current")
            .expect("first");
        assert!(plan
            .add_resource(path(&"b".repeat(64)), "codex", "codex", "codex-current")
            .expect_err("collision")
            .contains("Conflicting desired content"));
    }

    #[test]
    fn text_block_identity_includes_marker() {
        let resource = DesiredResource::TextBlock(DesiredTextBlock {
            document_path: PathBuf::from("home/.agents/AGENTS.md"),
            marker_id: "acme-review".to_string(),
            body: "Review every change.\n".to_string(),
        });
        assert_eq!(
            resource.identity(),
            "block:home/.agents/agents.md:acme-review"
        );
        assert_eq!(resource.desired_digest().expect("digest").len(), 64);
    }
}
