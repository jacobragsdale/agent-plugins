use crate::manifest::Deprecation;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Catalog {
    pub generated_at: Option<String>,
    pub packages: Vec<CatalogPackage>,
    pub bundles: Vec<CatalogBundle>,
    pub starter_kits: Vec<StarterKit>,
    pub onboarding_bundle: Option<String>,
    pub revoked: Vec<String>,
}

impl Catalog {
    pub fn package(&self, id: &str) -> Option<&CatalogPackage> {
        self.packages.iter().find(|package| package.id == id)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CatalogPackage {
    pub id: String,
    pub namespace: String,
    pub package_id: String,
    pub kind: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub archive_digest: String,
    pub archive_url: String,
    pub tags: Vec<String>,
    pub publisher: Option<Publisher>,
    pub team_name: Option<String>,
    pub components: Vec<ComponentFacts>,
    pub mcp_servers: Vec<McpServerFacts>,
    pub has_scripts: bool,
    pub trust_tier: Option<String>,
    pub provenance: Option<Provenance>,
    pub deprecated: Option<Deprecation>,
    pub installs: u64,
    pub active_users: u64,
    pub published_at: Option<String>,
    pub restricted: bool,
    pub shared_with_you: bool,
    #[serde(default)]
    pub quality_tier: String,
    #[serde(default)]
    pub official_override: bool,
    #[serde(default)]
    pub team_verified: bool,
    #[serde(default)]
    pub directory_linked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_users_in_department: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub systems: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub side_effects: Vec<String>,
    #[serde(default)]
    pub listing_revision: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing_digest: Option<String>,
}

impl CatalogPackage {
    /// Effective quality tier (`official`, `team`, or `community`), falling back
    /// cleanly for older catalog snapshots that did not serialize `qualityTier`.
    pub fn effective_quality_tier(&self) -> &str {
        match self.quality_tier.as_str() {
            "official" | "team" | "community" => &self.quality_tier,
            _ if self.official_override || self.namespace == "official" => "official",
            _ if self.team_name.is_some() => "team",
            _ => "community",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Publisher {
    pub account: String,
    pub display_name: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ComponentFacts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub kind: String,
    pub name: String,
    pub description: Option<String>,
    pub transport: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub systems: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub side_effects: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invocation: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prerequisites: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<String>,
}

/// What a package's MCP server definition says, header templates included.
#[derive(Clone, Debug, Default, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct McpServerFacts {
    pub name: String,
    pub transport: String,
    pub url: Option<String>,
    pub path: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub env: Vec<EnvFact>,
}

impl McpServerFacts {
    /// Versions published before remote-only servers may still list a program
    /// or an SSE address. No helper installs those.
    pub fn is_remote(&self) -> bool {
        self.transport == crate::mcp::TRANSPORT
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct EnvFact {
    pub name: String,
    #[serde(default = "required_by_default")]
    pub required: bool,
    pub secret: bool,
    pub description: Option<String>,
    pub help_url: Option<String>,
}

fn required_by_default() -> bool {
    true
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Provenance {
    pub source_repo_url: Option<String>,
    pub source_branch: Option<String>,
    pub source_path: Option<String>,
    pub source_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_root: Option<String>,
    pub managed_by_git: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CatalogBundle {
    pub id: String,
    pub namespace: String,
    pub bundle_id: String,
    pub name: String,
    pub description: String,
    pub members: Vec<String>,
    pub composition: Composition,
    pub restricted: bool,
    pub shared_with_you: bool,
    pub updated_at: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Composition {
    pub skills: u32,
    pub mcp_servers: u32,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StarterKit {
    pub namespace: String,
    pub team_name: Option<String>,
    pub bundle: String,
}
