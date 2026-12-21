//! Persisted package facts shared by publishing, approval and discovery.
use agent_plugins_package::{hash::sha256_hex, wire};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// One stored MCP server: what everyone sees, plus what a review needs.
#[derive(Clone, Debug, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct McpServerFacts {
    #[serde(flatten)]
    pub server: wire::McpServerFacts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing: Option<agent_plugins_package::listing::NormalizedListing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<agent_plugins_package::listing::ComponentReviewFacts>,
}

impl std::ops::Deref for McpServerFacts {
    type Target = wire::McpServerFacts;
    fn deref(&self) -> &Self::Target {
        &self.server
    }
}

impl std::borrow::Borrow<wire::McpServerFacts> for McpServerFacts {
    fn borrow(&self) -> &wire::McpServerFacts {
        &self.server
    }
}

impl McpServerFacts {
    pub fn from_json(value: Option<&serde_json::Value>) -> Vec<Self> {
        let Some(value) = value else {
            return Vec::new();
        };
        serde_json::from_value(value.clone()).unwrap_or_default()
    }

    /// SHA-256 over the sorted launch properties `(name, transport, url)`.
    /// A later version whose MCP servers launch identically inherits an earlier approval.
    pub fn launch_spec(servers: &[Self]) -> String {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Spec<'a> {
            name: &'a str,
            transport: &'a str,
            url: &'a Option<String>,
        }
        let mut ordered: Vec<&Self> = servers.iter().collect();
        ordered.sort_by(|a, b| ordinal_cmp(&a.name, &b.name));
        let entries: Vec<Spec<'_>> = ordered
            .into_iter()
            .map(|s| Spec {
                name: &s.name,
                transport: &s.transport,
                url: &s.url,
            })
            .collect();
        let bytes = serde_json::to_vec(&entries).unwrap_or_default();
        sha256_hex(&bytes)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SkillFacts {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub has_scripts: bool,
    #[serde(default)]
    pub manual: Option<bool>,
    #[serde(default)]
    pub aliases: Option<Vec<String>>,
    #[serde(default)]
    pub examples: Option<Vec<String>>,
    #[serde(default)]
    pub negative_examples: Option<Vec<String>>,
    #[serde(default)]
    pub depends_on_mcp: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing: Option<agent_plugins_package::listing::NormalizedListing>,
}

/// Ordinal comparison matching .NET `StringComparer.Ordinal` (UTF-16 code-unit order).
pub(crate) fn ordinal_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}
