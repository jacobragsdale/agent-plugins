//! Persisted package facts shared by publishing, approval and discovery.
use agent_plugins_package::hash::sha256_hex;
use serde::{Deserialize, Deserializer, Serialize};
use std::cmp::Ordering;

#[derive(Clone, Debug, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EnvVarFacts {
    pub name: String,
    #[serde(default = "default_true")]
    pub required: bool,
    #[serde(default)]
    pub secret: bool,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub help_url: Option<String>,
}

const fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct McpServerFacts {
    pub name: String,
    pub transport: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub args: Vec<String>,
    #[serde(default)]
    pub auth: Option<String>,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub header_names: Vec<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub env: Vec<EnvVarFacts>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub remote: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing: Option<agent_plugins_package::listing::NormalizedListing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<agent_plugins_package::listing::ComponentReviewFacts>,
}

impl McpServerFacts {
    pub fn is_remote(&self) -> bool {
        matches!(self.transport.as_str(), "streamable-http" | "sse")
    }

    pub fn normalize(&mut self) {
        self.remote = self.is_remote();
    }

    pub fn from_json(value: Option<&serde_json::Value>) -> Vec<Self> {
        let Some(value) = value else {
            return Vec::new();
        };
        let mut servers: Vec<Self> = serde_json::from_value(value.clone()).unwrap_or_default();
        for server in &mut servers {
            server.normalize();
        }
        servers
    }

    /// SHA-256 over the sorted launch properties `(name, transport, command, args, url)`.
    /// A later version whose MCP servers launch identically inherits an earlier approval.
    pub fn launch_spec(servers: &[Self]) -> String {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Spec<'a> {
            name: &'a str,
            transport: &'a str,
            command: &'a Option<String>,
            args: &'a [String],
            url: &'a Option<String>,
        }
        let mut ordered: Vec<&Self> = servers.iter().collect();
        ordered.sort_by(|a, b| ordinal_cmp(&a.name, &b.name));
        let entries: Vec<Spec<'_>> = ordered
            .into_iter()
            .map(|s| Spec {
                name: &s.name,
                transport: &s.transport,
                command: &s.command,
                args: &s.args,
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
    #[serde(default)]
    pub fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing: Option<agent_plugins_package::listing::NormalizedListing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<agent_plugins_package::listing::ComponentReviewFacts>,
}

fn null_default<'de, D, T>(deserializer: D) -> std::result::Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Ordinal comparison matching .NET `StringComparer.Ordinal` (UTF-16 code-unit order).
pub(crate) fn ordinal_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}
