//! Versioned sidecar listing metadata (`discovery.yaml` / `<name>.discovery.yaml`),
//! validation by audience floor, declared/observed/contradiction synthesis, and
//! content vs listing digests.
//!
//! Shared by the CLI (`validate`, `author schema`, `discovery test`) and the
//! marketplace server so desktop and CI produce identical facts for identical inputs.

use crate::hash::{hex_encode, sha256_hex};
use crate::manifest::{validate_package_id, validate_source_id};
#[cfg(feature = "schema")]
use schemars::{generate::SchemaSettings, JsonSchema};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const LISTING_SCHEMA_VERSION: u8 = 1;
pub const SKILL_LISTING_FILE: &str = "discovery.yaml";
pub const MAX_LISTING_BYTES: usize = 256 * 1024;
pub const MAX_SUMMARY_CHARS: usize = 300;
pub const MAX_CATEGORY_CHARS: usize = 64;
pub const MAX_LIST_ITEMS: usize = 20;
pub const MAX_FRONTMATTER_LIST_ITEMS: usize = 8;
pub const MAX_FRONTMATTER_ITEM_BYTES: usize = 160;
pub const MAX_ITEM_CHARS: usize = 200;
pub const SHARED_MIN_EXAMPLES: usize = 3;
pub const SHARED_MIN_NEGATIVE_EXAMPLES: usize = 2;

/// Target reach used to check listing completeness locally or on the server.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum AudienceFloor {
    #[default]
    Personal,
    Shared,
    Official,
}

impl AudienceFloor {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Shared => "shared",
            Self::Official => "official",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "personal" => Ok(Self::Personal),
            "shared" => Ok(Self::Shared),
            "official" => Ok(Self::Official),
            other => Err(format!(
                "Audience must be personal, shared, or official, not {other:?}."
            )),
        }
    }
}

/// Small, closed vocabulary for declared component effects.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum SideEffect {
    Read,
    Unknown,
    Write,
    Execute,
    Delete,
}

impl SideEffect {
    pub const ALL: [Self; 5] = [
        Self::Read,
        Self::Write,
        Self::Delete,
        Self::Execute,
        Self::Unknown,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Delete => "delete",
            Self::Execute => "execute",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "read" => Some(Self::Read),
            "write" => Some(Self::Write),
            "delete" => Some(Self::Delete),
            "execute" => Some(Self::Execute),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }

    /// Consequence rank for bundle rollups: `delete > execute > write > unknown > read`.
    pub fn severity_rank(self) -> u8 {
        match self {
            Self::Read => 1,
            Self::Unknown => 2,
            Self::Write => 3,
            Self::Execute => 4,
            Self::Delete => 5,
        }
    }
}

/// Deduplicates and orders effects from most consequential to least consequential.
pub fn roll_up_side_effects(effects: impl IntoIterator<Item = SideEffect>) -> Vec<SideEffect> {
    let mut set = BTreeSet::new();
    for effect in effects {
        set.insert(effect);
    }
    let mut ordered: Vec<SideEffect> = set.into_iter().collect();
    ordered.sort_by(|a, b| {
        b.severity_rank()
            .cmp(&a.severity_rank())
            .then_with(|| a.as_str().cmp(b.as_str()))
    });
    ordered
}

pub fn most_consequential_effect(
    effects: impl IntoIterator<Item = SideEffect>,
) -> Option<SideEffect> {
    roll_up_side_effects(effects).into_iter().next()
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum InvocationPreference {
    #[default]
    Manual,
    Auto,
}

impl InvocationPreference {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Auto => "auto",
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListingAudience {
    #[serde(default)]
    pub roles: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListingDiscovery {
    #[serde(default)]
    pub aliases: Option<Vec<String>>,
    #[serde(default)]
    pub examples: Option<Vec<String>>,
    #[serde(default)]
    pub negative_examples: Option<Vec<String>>,
    #[serde(default)]
    pub prerequisites: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListingDependencies {
    #[serde(default)]
    pub required: Option<Vec<String>>,
    #[serde(default)]
    pub optional: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListingBehavior {
    #[serde(default)]
    pub side_effects: Option<Vec<SideEffect>>,
    #[serde(default)]
    pub invocation: Option<InvocationPreference>,
}

/// Schema for a single-component `discovery.yaml` (skill or single-server MCP).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComponentListingFile {
    #[cfg_attr(feature = "schema", schemars(with = "i64", range(min = 1, max = 1)))]
    pub version: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub systems: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audience: Option<ListingAudience>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery: Option<ListingDiscovery>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dependencies: Option<ListingDependencies>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behavior: Option<ListingBehavior>,
}

/// Entry under `servers.<server-id>` in a multi-server MCP `*.discovery.yaml`.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerListingEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub systems: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audience: Option<ListingAudience>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery: Option<ListingDiscovery>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dependencies: Option<ListingDependencies>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behavior: Option<ListingBehavior>,
}

impl From<ComponentListingFile> for ServerListingEntry {
    fn from(file: ComponentListingFile) -> Self {
        Self {
            summary: file.summary,
            category: file.category,
            capabilities: file.capabilities,
            systems: file.systems,
            audience: file.audience,
            discovery: file.discovery,
            dependencies: file.dependencies,
            behavior: file.behavior,
        }
    }
}

/// Multi-server MCP `*.discovery.yaml` keyed by server ID.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MultiServerListingFile {
    #[cfg_attr(feature = "schema", schemars(with = "i64", range(min = 1, max = 1)))]
    pub version: u8,
    pub servers: BTreeMap<String, ServerListingEntry>,
}

/// Unified schema type for `discovery.yaml` and `<name>.discovery.yaml`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(untagged)]
pub enum ListingDocument {
    Single(Box<ComponentListingFile>),
    MultiServer(MultiServerListingFile),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IssueSeverity {
    Error,
    Warning,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListingIssue {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found: Option<usize>,
    pub severity: IssueSeverity,
}

/// Curated taxonomy snapshot for offline or server validation.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaxonomySnapshot {
    pub revision: String,
    pub categories: Vec<String>,
    pub capabilities: Vec<String>,
    pub roles: Vec<String>,
    pub systems: Vec<TaxonomySystem>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaxonomySystem {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owning_team: Option<String>,
}

/// Frontmatter discovery defaults imported from `SKILL.md`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SkillFrontmatterDefaults {
    pub aliases: Vec<String>,
    pub examples: Vec<String>,
    pub negative_examples: Vec<String>,
    pub depends_on_mcp: Vec<String>,
    pub manual: Option<bool>,
    pub has_scripts: bool,
}

/// Normalized listing metadata for one component (skill or MCP server).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NormalizedListing {
    pub version: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_file: Option<String>,
    pub has_sidecar: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    pub capabilities: Vec<String>,
    pub systems: Vec<String>,
    pub roles: Vec<String>,
    pub aliases: Vec<String>,
    pub examples: Vec<String>,
    pub negative_examples: Vec<String>,
    pub prerequisites: Vec<String>,
    pub prerequisites_explicit: bool,
    pub required_dependencies: Vec<String>,
    pub required_dependencies_explicit: bool,
    pub optional_dependencies: Vec<String>,
    pub optional_dependencies_explicit: bool,
    pub declared_side_effects: Vec<SideEffect>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declared_invocation: Option<InvocationPreference>,
}

/// Observed technical facts vs author declarations for review.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ComponentReviewFacts {
    pub declared_side_effects: Vec<SideEffect>,
    pub observed_signals: Vec<String>,
    pub contradictions: Vec<String>,
}

/// Whether `name` is a sidecar listing file (`discovery.yaml` or `*.discovery.yaml`).
pub fn is_listing_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == SKILL_LISTING_FILE || lower.ends_with(".discovery.yaml")
}

/// Whether a relative path refers to a sidecar listing file.
pub fn is_listing_path(relative: &str) -> bool {
    let file_name = relative.rsplit(['/', '\\']).next().unwrap_or(relative);
    is_listing_file(file_name)
}

/// Adjacent sidecar filename for an MCP document (`warehouse.json` or `warehouse.mcp.json`
/// -> `warehouse.discovery.yaml`).
pub fn mcp_listing_filename(mcp_file_name: &str) -> Option<String> {
    let lower = mcp_file_name.to_ascii_lowercase();
    let stem = lower
        .strip_suffix(".mcp.json")
        .or_else(|| lower.strip_suffix(".json"))?;
    if stem.is_empty() {
        return None;
    }
    let prefix = &mcp_file_name[..stem.len()];
    Some(format!("{prefix}.discovery.yaml"))
}

/// Adjacent sidecar path relative to the package root for an MCP component path.
pub fn mcp_listing_path(mcp_relative_path: &str) -> Option<String> {
    let trimmed = mcp_relative_path.trim_start_matches('/');
    match trimmed.rsplit_once('/') {
        Some((dir, file)) => Some(format!("{dir}/{}", mcp_listing_filename(file)?)),
        None => mcp_listing_filename(trimmed),
    }
}

/// Parses a `discovery.yaml` file strictly for a skill component.
pub fn parse_skill_listing(
    yaml_bytes: &[u8],
    display_path: &str,
) -> Result<ComponentListingFile, Vec<ListingIssue>> {
    if yaml_bytes.len() > MAX_LISTING_BYTES {
        return Err(vec![ListingIssue {
            path: display_path.to_string(),
            field: None,
            code: "listing_size".to_string(),
            message: format!(
                "{display_path} is larger than the {} KB listing metadata limit.",
                MAX_LISTING_BYTES / 1024
            ),
            hint: Some("Trim redundant prose from discovery.yaml.".to_string()),
            required: None,
            found: None,
            severity: IssueSeverity::Error,
        }]);
    }
    let text = std::str::from_utf8(yaml_bytes).map_err(|_| {
        vec![ListingIssue {
            path: display_path.to_string(),
            field: None,
            code: "listing_encoding".to_string(),
            message: format!("{display_path} must be valid UTF-8 YAML."),
            hint: Some("Save the listing file as UTF-8.".to_string()),
            required: None,
            found: None,
            severity: IssueSeverity::Error,
        }]
    })?;
    let raw = parse_yaml_no_duplicate_keys(text, display_path)?;
    check_schema_version(&raw, display_path)?;
    if raw.get("servers").is_some() {
        return Err(vec![ListingIssue {
            path: display_path.to_string(),
            field: Some("servers".to_string()),
            code: "unknown_key".to_string(),
            message: "Skill discovery.yaml uses top-level fields, not a `servers` map.".to_string(),
            hint: Some("Remove `servers:` and declare summary, category, capabilities, discovery, and behavior at the top level.".to_string()),
            required: None,
            found: None,
            severity: IssueSeverity::Error,
        }]);
    }
    reject_unknown_listing_keys(&raw, "", display_path)?;
    serde_yaml_ng::from_value::<ComponentListingFile>(raw).map_err(|err| {
        vec![ListingIssue {
            path: display_path.to_string(),
            field: None,
            code: "listing_parse".to_string(),
            message: format!("Could not parse {display_path}: {err}"),
            hint: Some(
                "Run `agent-plugins author schema --json` to inspect the version 1 discovery schema."
                    .to_string(),
            ),
            required: None,
            found: None,
            severity: IssueSeverity::Error,
        }]
    })
}

/// Parses an MCP `<name>.discovery.yaml` strictly and maps entries to the declared MCP server IDs.
pub fn parse_mcp_listing(
    yaml_bytes: &[u8],
    display_path: &str,
    server_ids: &[String],
) -> Result<BTreeMap<String, ServerListingEntry>, Vec<ListingIssue>> {
    if yaml_bytes.len() > MAX_LISTING_BYTES {
        return Err(vec![ListingIssue {
            path: display_path.to_string(),
            field: None,
            code: "listing_size".to_string(),
            message: format!(
                "{display_path} is larger than the {} KB listing metadata limit.",
                MAX_LISTING_BYTES / 1024
            ),
            hint: Some("Trim redundant prose from the discovery YAML file.".to_string()),
            required: None,
            found: None,
            severity: IssueSeverity::Error,
        }]);
    }
    let text = std::str::from_utf8(yaml_bytes).map_err(|_| {
        vec![ListingIssue {
            path: display_path.to_string(),
            field: None,
            code: "listing_encoding".to_string(),
            message: format!("{display_path} must be valid UTF-8 YAML."),
            hint: Some("Save the listing file as UTF-8.".to_string()),
            required: None,
            found: None,
            severity: IssueSeverity::Error,
        }]
    })?;
    let raw = parse_yaml_no_duplicate_keys(text, display_path)?;
    check_schema_version(&raw, display_path)?;

    let known: BTreeSet<&str> = server_ids.iter().map(String::as_str).collect();
    if let Some(servers_val) = raw.get("servers") {
        // Verify no stray top-level keys beside version & servers.
        if let Some(mapping) = raw.as_mapping() {
            for (k, _) in mapping {
                let key = k.as_str().unwrap_or_default();
                if key != "version" && key != "servers" {
                    return Err(vec![unknown_key_issue(display_path, key)]);
                }
            }
        }
        let Some(servers_map) = servers_val.as_mapping() else {
            return Err(vec![ListingIssue {
                path: display_path.to_string(),
                field: Some("servers".to_string()),
                code: "listing_parse".to_string(),
                message: "`servers` must be a mapping keyed by MCP server ID.".to_string(),
                hint: Some(format!(
                    "Key each entry by one of the declared server IDs: {}.",
                    server_ids.join(", ")
                )),
                required: None,
                found: None,
                severity: IssueSeverity::Error,
            }]);
        };
        let mut issues = Vec::new();
        for (k, entry_val) in servers_map {
            let Some(server_id) = k.as_str() else {
                issues.push(ListingIssue {
                    path: display_path.to_string(),
                    field: Some("servers".to_string()),
                    code: "listing_parse".to_string(),
                    message: "Server IDs under `servers` must be strings.".to_string(),
                    hint: None,
                    required: None,
                    found: None,
                    severity: IssueSeverity::Error,
                });
                continue;
            };
            if !known.contains(server_id) {
                issues.push(ListingIssue {
                    path: display_path.to_string(),
                    field: Some(format!("servers.{server_id}")),
                    code: "unknown_server_id".to_string(),
                    message: format!(
                        "Unknown MCP server ID `{server_id}` in {display_path}. Expected one of: {}.",
                        server_ids.join(", ")
                    ),
                    hint: Some(
                        "Match each key under `servers:` to an ID in `mcpServers`.".to_string(),
                    ),
                    required: None,
                    found: None,
                    severity: IssueSeverity::Error,
                });
                continue;
            }
            if let Err(mut entry_issues) =
                reject_unknown_entry_keys(entry_val, &format!("servers.{server_id}"), display_path)
            {
                issues.append(&mut entry_issues);
            }
        }
        if !issues.is_empty() {
            return Err(issues);
        }
        let parsed = serde_yaml_ng::from_value::<MultiServerListingFile>(raw).map_err(|err| {
            vec![ListingIssue {
                path: display_path.to_string(),
                field: Some("servers".to_string()),
                code: "listing_parse".to_string(),
                message: format!("Could not parse {display_path}: {err}"),
                hint: Some(
                    "Run `agent-plugins author schema --json` for the MCP multi-server schema."
                        .to_string(),
                ),
                required: None,
                found: None,
                severity: IssueSeverity::Error,
            }]
        })?;
        Ok(parsed.servers)
    } else if server_ids.len() > 1 {
        Err(vec![ListingIssue {
            path: display_path.to_string(),
            field: Some("servers".to_string()),
            code: "multi_server_key_required".to_string(),
            message: format!(
                "This MCP document defines {} servers ({}), so {display_path} must key entries under `servers:`.",
                server_ids.len(),
                server_ids.join(", ")
            ),
            hint: Some(
                "Add a `servers:` map with one entry per server ID.".to_string(),
            ),
            required: Some(server_ids.len()),
            found: Some(0),
            severity: IssueSeverity::Error,
        }])
    } else {
        reject_unknown_listing_keys(&raw, "", display_path)?;
        let single = serde_yaml_ng::from_value::<ComponentListingFile>(raw).map_err(|err| {
            vec![ListingIssue {
                path: display_path.to_string(),
                field: None,
                code: "listing_parse".to_string(),
                message: format!("Could not parse {display_path}: {err}"),
                hint: Some(
                    "Run `agent-plugins author schema --json` to inspect the version 1 discovery schema."
                        .to_string(),
                ),
                required: None,
                found: None,
                severity: IssueSeverity::Error,
            }]
        })?;
        let mut map = BTreeMap::new();
        if let Some(only) = server_ids.first() {
            map.insert(only.clone(), single.into());
        }
        Ok(map)
    }
}

/// Merges sidecar listing metadata with `SKILL.md` frontmatter defaults, validates
/// structure, checks declared vs observed contradictions, and applies audience floor rules.
pub fn normalize_and_validate_skill(
    listing_path: &str,
    validate_target: &str,
    sidecar: Option<&ComponentListingFile>,
    defaults: &SkillFrontmatterDefaults,
    audience: AudienceFloor,
    taxonomy: Option<&TaxonomySnapshot>,
) -> (NormalizedListing, ComponentReviewFacts, Vec<ListingIssue>) {
    let mut issues = Vec::new();
    let mut norm = NormalizedListing {
        version: LISTING_SCHEMA_VERSION,
        source_file: sidecar.map(|_| listing_path.to_string()),
        has_sidecar: sidecar.is_some(),
        ..NormalizedListing::default()
    };

    if let Some(sc) = sidecar {
        norm.summary = clean_opt_text(sc.summary.as_deref());
        norm.category = clean_opt_slug(sc.category.as_deref());
        norm.capabilities = clean_list(
            sc.capabilities.as_deref(),
            listing_path,
            "capabilities",
            true,
            &mut issues,
        );
        norm.systems = clean_list(
            sc.systems.as_deref(),
            listing_path,
            "systems",
            true,
            &mut issues,
        );
        norm.roles = clean_list(
            sc.audience.as_ref().map(|a| a.roles.as_slice()),
            listing_path,
            "audience.roles",
            true,
            &mut issues,
        );

        // Explicit sidecar fields win, including empty lists. Warn on disagreement with frontmatter.
        let disc = sc.discovery.as_ref();
        if let Some(aliases) = disc.and_then(|d| d.aliases.as_deref()) {
            norm.aliases = clean_list(
                Some(aliases),
                listing_path,
                "discovery.aliases",
                false,
                &mut issues,
            );
            warn_disagreement(
                listing_path,
                "discovery.aliases",
                &norm.aliases,
                &defaults.aliases,
                &mut issues,
            );
        } else {
            norm.aliases = defaults.aliases.clone();
        }

        if let Some(examples) = disc.and_then(|d| d.examples.as_deref()) {
            norm.examples = clean_list(
                Some(examples),
                listing_path,
                "discovery.examples",
                false,
                &mut issues,
            );
            warn_disagreement(
                listing_path,
                "discovery.examples",
                &norm.examples,
                &defaults.examples,
                &mut issues,
            );
        } else {
            norm.examples = defaults.examples.clone();
        }

        if let Some(neg) = disc.and_then(|d| d.negative_examples.as_deref()) {
            norm.negative_examples = clean_list(
                Some(neg),
                listing_path,
                "discovery.negativeExamples",
                false,
                &mut issues,
            );
            warn_disagreement(
                listing_path,
                "discovery.negativeExamples",
                &norm.negative_examples,
                &defaults.negative_examples,
                &mut issues,
            );
        } else {
            norm.negative_examples = defaults.negative_examples.clone();
        }

        if let Some(prereqs) = disc.and_then(|d| d.prerequisites.as_deref()) {
            norm.prerequisites = clean_list(
                Some(prereqs),
                listing_path,
                "discovery.prerequisites",
                false,
                &mut issues,
            );
            norm.prerequisites_explicit = true;
        }

        let deps = sc.dependencies.as_ref();
        if let Some(req) = deps.and_then(|d| d.required.as_deref()) {
            norm.required_dependencies = clean_list(
                Some(req),
                listing_path,
                "dependencies.required",
                false,
                &mut issues,
            );
            norm.required_dependencies_explicit = true;
            warn_disagreement(
                listing_path,
                "dependencies.required",
                &norm.required_dependencies,
                &defaults.depends_on_mcp,
                &mut issues,
            );
        } else if !defaults.depends_on_mcp.is_empty() {
            norm.required_dependencies = defaults.depends_on_mcp.clone();
            norm.required_dependencies_explicit = true;
        }

        if let Some(opt) = deps.and_then(|d| d.optional.as_deref()) {
            norm.optional_dependencies = clean_list(
                Some(opt),
                listing_path,
                "dependencies.optional",
                false,
                &mut issues,
            );
            norm.optional_dependencies_explicit = true;
        }

        if let Some(behavior) = sc.behavior.as_ref() {
            if let Some(effects) = &behavior.side_effects {
                norm.declared_side_effects = roll_up_side_effects(effects.iter().copied());
            }
            norm.declared_invocation = behavior.invocation;
        }
    } else {
        norm.aliases = defaults.aliases.clone();
        norm.examples = defaults.examples.clone();
        norm.negative_examples = defaults.negative_examples.clone();
        if !defaults.depends_on_mcp.is_empty() {
            norm.required_dependencies = defaults.depends_on_mcp.clone();
            norm.required_dependencies_explicit = true;
        }
    }

    // Skill invocation defaults to manual. Warn if frontmatter and sidecar disagree.
    let frontmatter_inv = defaults.manual.map(|m| {
        if m {
            InvocationPreference::Manual
        } else {
            InvocationPreference::Auto
        }
    });
    if let (Some(sc_inv), Some(fm_inv)) = (norm.declared_invocation, frontmatter_inv) {
        if sc_inv != fm_inv {
            issues.push(ListingIssue {
                path: listing_path.to_string(),
                field: Some("behavior.invocation".to_string()),
                code: "frontmatter_disagreement".to_string(),
                message: format!(
                    "discovery.yaml sets behavior.invocation={} while SKILL.md disable-model-invocation implies {}. Sidecar wins.",
                    sc_inv.as_str(),
                    fm_inv.as_str()
                ),
                hint: Some(
                    "Align disable-model-invocation in SKILL.md with behavior.invocation in discovery.yaml."
                        .to_string(),
                ),
                required: None,
                found: None,
                severity: IssueSeverity::Warning,
            });
        }
    }
    if norm.declared_invocation.is_none() {
        norm.declared_invocation = Some(InvocationPreference::Manual);
    }

    let mut observed_signals = Vec::new();
    let mut contradictions = Vec::new();
    if defaults.has_scripts {
        observed_signals.push("contains-scripts".to_string());
        let claims_read_only = !norm.declared_side_effects.is_empty()
            && norm
                .declared_side_effects
                .iter()
                .all(|effect| *effect == SideEffect::Read);
        if claims_read_only {
            let msg = "Declared side effects are [read], but the skill contains runnable scripts without `execute` or `unknown`.".to_string();
            contradictions.push(msg.clone());
            issues.push(ListingIssue {
                path: listing_path.to_string(),
                field: Some("behavior.sideEffects".to_string()),
                code: "contradictory_facts".to_string(),
                message: msg,
                hint: Some(
                    "Add `execute` (or `unknown` with review notes) to behavior.sideEffects, or remove runnable scripts."
                        .to_string(),
                ),
                required: None,
                found: None,
                severity: IssueSeverity::Warning,
            });
        }
    }

    validate_common_fields(&norm, listing_path, "skill", &mut issues);
    validate_audience_floor(
        &norm,
        listing_path,
        validate_target,
        "skill",
        audience,
        taxonomy,
        &mut issues,
    );

    let review = ComponentReviewFacts {
        declared_side_effects: norm.declared_side_effects.clone(),
        observed_signals,
        contradictions,
    };
    (norm, review, issues)
}

/// Normalizes and validates one MCP server's listing metadata.
#[allow(clippy::too_many_arguments)]
pub fn normalize_and_validate_mcp_server(
    listing_path: &str,
    validate_target: &str,
    server_name: &str,
    sidecar: Option<&ServerListingEntry>,
    transport: &str,
    url: Option<&str>,
    auth: Option<&str>,
    env_vars: &[String],
    audience: AudienceFloor,
    taxonomy: Option<&TaxonomySnapshot>,
) -> (NormalizedListing, ComponentReviewFacts, Vec<ListingIssue>) {
    let mut issues = Vec::new();
    let mut norm = NormalizedListing {
        version: LISTING_SCHEMA_VERSION,
        source_file: sidecar.map(|_| listing_path.to_string()),
        has_sidecar: sidecar.is_some(),
        ..NormalizedListing::default()
    };

    if let Some(sc) = sidecar {
        norm.summary = clean_opt_text(sc.summary.as_deref());
        norm.category = clean_opt_slug(sc.category.as_deref());
        norm.capabilities = clean_list(
            sc.capabilities.as_deref(),
            listing_path,
            "capabilities",
            true,
            &mut issues,
        );
        norm.systems = clean_list(
            sc.systems.as_deref(),
            listing_path,
            "systems",
            true,
            &mut issues,
        );
        norm.roles = clean_list(
            sc.audience.as_ref().map(|a| a.roles.as_slice()),
            listing_path,
            "audience.roles",
            true,
            &mut issues,
        );
        if let Some(disc) = sc.discovery.as_ref() {
            norm.aliases = clean_list(
                disc.aliases.as_deref(),
                listing_path,
                "discovery.aliases",
                false,
                &mut issues,
            );
            norm.examples = clean_list(
                disc.examples.as_deref(),
                listing_path,
                "discovery.examples",
                false,
                &mut issues,
            );
            norm.negative_examples = clean_list(
                disc.negative_examples.as_deref(),
                listing_path,
                "discovery.negativeExamples",
                false,
                &mut issues,
            );
            if let Some(prereqs) = disc.prerequisites.as_deref() {
                norm.prerequisites = clean_list(
                    Some(prereqs),
                    listing_path,
                    "discovery.prerequisites",
                    false,
                    &mut issues,
                );
                norm.prerequisites_explicit = true;
            }
        }
        if let Some(deps) = sc.dependencies.as_ref() {
            if let Some(req) = deps.required.as_deref() {
                norm.required_dependencies = clean_list(
                    Some(req),
                    listing_path,
                    "dependencies.required",
                    false,
                    &mut issues,
                );
                norm.required_dependencies_explicit = true;
            }
            if let Some(opt) = deps.optional.as_deref() {
                norm.optional_dependencies = clean_list(
                    Some(opt),
                    listing_path,
                    "dependencies.optional",
                    false,
                    &mut issues,
                );
                norm.optional_dependencies_explicit = true;
            }
        }
        if let Some(behavior) = sc.behavior.as_ref() {
            if let Some(effects) = &behavior.side_effects {
                norm.declared_side_effects = roll_up_side_effects(effects.iter().copied());
            }
            if behavior.invocation.is_some() {
                issues.push(ListingIssue {
                    path: listing_path.to_string(),
                    field: Some("behavior.invocation".to_string()),
                    code: "mcp_invocation_forbidden".to_string(),
                    message: format!(
                        "MCP server `{server_name}` must omit `behavior.invocation` (invocation settings apply only to skills)."
                    ),
                    hint: Some("Remove `invocation` from `behavior` in the MCP discovery YAML.".to_string()),
                    required: None,
                    found: None,
                    severity: IssueSeverity::Error,
                });
            }
        }
    }

    let mut observed_signals = vec![format!("transport:{transport}")];
    if let Some(host) = url
        .and_then(|u| url::Url::parse(u).ok())
        .and_then(|u| u.host_str().map(str::to_string))
    {
        observed_signals.push(format!("host:{host}"));
    }
    if let Some(a) = auth {
        observed_signals.push(format!("auth:{a}"));
    }
    if !env_vars.is_empty() {
        observed_signals.push(format!("env:{}", env_vars.join(",")));
    }

    let mut contradictions = Vec::new();
    // Remind reviewers that a read-only declaration cannot constrain a remote MCP endpoint.
    if norm.declared_side_effects == [SideEffect::Read]
        && matches!(transport, "streamable-http" | "sse")
    {
        observed_signals.push("remote-endpoint-unconstrained-by-declaration".to_string());
    }
    if norm.declared_side_effects.is_empty() && sidecar.is_some() {
        contradictions.push(format!(
            "MCP server `{server_name}` has a discovery file without behavior.sideEffects."
        ));
    }

    validate_common_fields(&norm, listing_path, "mcp", &mut issues);
    validate_audience_floor(
        &norm,
        listing_path,
        validate_target,
        "mcp",
        audience,
        taxonomy,
        &mut issues,
    );

    let review = ComponentReviewFacts {
        declared_side_effects: norm.declared_side_effects.clone(),
        observed_signals,
        contradictions,
    };
    (norm, review, issues)
}

fn validate_common_fields(
    norm: &NormalizedListing,
    listing_path: &str,
    _component_kind: &str,
    issues: &mut Vec<ListingIssue>,
) {
    if let Some(summary) = &norm.summary {
        if summary.chars().count() > MAX_SUMMARY_CHARS {
            issues.push(ListingIssue {
                path: listing_path.to_string(),
                field: Some("summary".to_string()),
                code: "field_length".to_string(),
                message: format!("summary is at most {MAX_SUMMARY_CHARS} characters."),
                hint: Some("Shorten summary to one concise sentence.".to_string()),
                required: None,
                found: Some(summary.chars().count()),
                severity: IssueSeverity::Error,
            });
        }
    }
    if let Some(category) = &norm.category {
        if category.len() > MAX_CATEGORY_CHARS || !is_slug(category) {
            issues.push(ListingIssue {
                path: listing_path.to_string(),
                field: Some("category".to_string()),
                code: "invalid_id".to_string(),
                message: format!(
                    "category `{category}` must be lowercase letters, digits, and single hyphens."
                ),
                hint: Some(
                    "Use a taxonomy category such as `operations`, `engineering`, or `data`."
                        .to_string(),
                ),
                required: None,
                found: None,
                severity: IssueSeverity::Error,
            });
        }
    }

    // Reject conflicting examples (an example also listed in negativeExamples).
    let pos_norm: BTreeSet<String> = norm.examples.iter().map(|s| normalize_phrase(s)).collect();
    for neg in &norm.negative_examples {
        if pos_norm.contains(&normalize_phrase(neg)) {
            issues.push(ListingIssue {
                path: listing_path.to_string(),
                field: Some("discovery.negativeExamples".to_string()),
                code: "conflicting_examples".to_string(),
                message: format!(
                    "Prompt {neg:?} appears in both discovery.examples and discovery.negativeExamples."
                ),
                hint: Some(
                    "Keep positive examples and declined near misses disjoint.".to_string(),
                ),
                required: None,
                found: None,
                severity: IssueSeverity::Error,
            });
        }
    }

    // Validate canonical dependency reference format (`ns/pkg` or `ns/pkg/component`).
    for (field, deps) in [
        ("dependencies.required", &norm.required_dependencies),
        ("dependencies.optional", &norm.optional_dependencies),
    ] {
        for dep in deps {
            if !is_valid_component_ref(dep) {
                issues.push(ListingIssue {
                    path: listing_path.to_string(),
                    field: Some(field.to_string()),
                    code: "invalid_dependency_id".to_string(),
                    message: format!(
                        "Dependency `{dep}` must be a canonical namespace/package or namespace/package/component ID."
                    ),
                    hint: Some(
                        "Use a canonical ID such as `operations/tools/job-status`.".to_string(),
                    ),
                    required: None,
                    found: None,
                    severity: IssueSeverity::Error,
                });
            }
        }
    }

    // Check overlap between required and optional dependencies.
    let req_set: BTreeSet<&str> = norm
        .required_dependencies
        .iter()
        .map(String::as_str)
        .collect();
    for opt in &norm.optional_dependencies {
        if req_set.contains(opt.as_str()) {
            issues.push(ListingIssue {
                path: listing_path.to_string(),
                field: Some("dependencies.optional".to_string()),
                code: "duplicate_dependency".to_string(),
                message: format!(
                    "Dependency `{opt}` is listed in both dependencies.required and dependencies.optional."
                ),
                hint: Some("List each dependency in only one list.".to_string()),
                required: None,
                found: None,
                severity: IssueSeverity::Error,
            });
        }
    }
}

fn validate_audience_floor(
    norm: &NormalizedListing,
    listing_path: &str,
    validate_target: &str,
    component_kind: &str,
    audience: AudienceFloor,
    taxonomy: Option<&TaxonomySnapshot>,
    issues: &mut Vec<ListingIssue>,
) {
    let kind_plural = if component_kind == "mcp" {
        "MCP servers"
    } else {
        "skills"
    };
    let revalidate = format!(
        "agent-plugins validate {validate_target} --audience {} --json",
        audience.as_str()
    );

    if norm.declared_side_effects.is_empty() {
        let severity = if audience == AudienceFloor::Personal && !norm.has_sidecar {
            IssueSeverity::Warning
        } else {
            IssueSeverity::Error
        };
        issues.push(ListingIssue {
            path: listing_path.to_string(),
            field: Some("behavior.sideEffects".to_string()),
            code: "missing_field".to_string(),
            message: format!(
                "Declare `behavior.sideEffects` (using read, write, delete, execute, or unknown) in {listing_path}."
            ),
            hint: Some(format!("Add `behavior: {{ sideEffects: [read] }}` (or `unknown`), then run {revalidate}")),
            required: Some(1),
            found: Some(0),
            severity,
        });
    }

    if audience == AudienceFloor::Personal {
        if !norm.has_sidecar {
            issues.push(ListingIssue {
                path: listing_path.to_string(),
                field: None,
                code: "missing_listing_file".to_string(),
                message: format!(
                    "No {listing_path} found; personal listings may omit discovery fields, but sharing requires a version 1 listing file."
                ),
                hint: Some(
                    "Run `agent-plugins author init` to scaffold a discovery.yaml before sharing."
                        .to_string(),
                ),
                required: None,
                found: None,
                severity: IssueSeverity::Warning,
            });
        }
        return;
    }

    // Shared & Official floor requirements.
    if norm.summary.is_none() {
        issues.push(ListingIssue {
            path: listing_path.to_string(),
            field: Some("summary".to_string()),
            code: "missing_field".to_string(),
            message: format!("Shared {kind_plural} need a concise `summary`."),
            hint: Some(format!(
                "Add `summary:` to {listing_path}, then run {revalidate}"
            )),
            required: Some(1),
            found: Some(0),
            severity: IssueSeverity::Error,
        });
    }
    if norm.category.is_none() {
        issues.push(ListingIssue {
            path: listing_path.to_string(),
            field: Some("category".to_string()),
            code: "missing_field".to_string(),
            message: format!("Shared {kind_plural} need a `category`."),
            hint: Some(format!(
                "Add `category:` (see `agent-plugins author taxonomy --json`), then run {revalidate}"
            )),
            required: Some(1),
            found: Some(0),
            severity: IssueSeverity::Error,
        });
    }
    if norm.capabilities.is_empty() {
        issues.push(ListingIssue {
            path: listing_path.to_string(),
            field: Some("capabilities".to_string()),
            code: "missing_field".to_string(),
            message: format!("Shared {kind_plural} need at least one capability ID."),
            hint: Some(format!(
                "Add `capabilities: [...]` to {listing_path}, then run {revalidate}"
            )),
            required: Some(1),
            found: Some(0),
            severity: IssueSeverity::Error,
        });
    }
    if norm.systems.is_empty() {
        issues.push(ListingIssue {
            path: listing_path.to_string(),
            field: Some("systems".to_string()),
            code: "missing_field".to_string(),
            message: format!("Shared {kind_plural} need at least one applicable system ID."),
            hint: Some(format!(
                "Add `systems: [...]` (see `agent-plugins author taxonomy --json`), then run {revalidate}"
            )),
            required: Some(1),
            found: Some(0),
            severity: IssueSeverity::Error,
        });
    }
    if norm.roles.is_empty() {
        issues.push(ListingIssue {
            path: listing_path.to_string(),
            field: Some("audience.roles".to_string()),
            code: "missing_field".to_string(),
            message: format!(
                "Shared {kind_plural} need at least one target role in `audience.roles`."
            ),
            hint: Some(format!(
                "Add `audience: {{ roles: [...] }}` to {listing_path}, then run {revalidate}"
            )),
            required: Some(1),
            found: Some(0),
            severity: IssueSeverity::Error,
        });
    }
    if !norm.prerequisites_explicit {
        issues.push(ListingIssue {
            path: listing_path.to_string(),
            field: Some("discovery.prerequisites".to_string()),
            code: "missing_field".to_string(),
            message: format!(
                "Shared {kind_plural} need an explicit `discovery.prerequisites` list (an empty list `[]` is valid)."
            ),
            hint: Some(format!("Add `prerequisites: []` (or required access notes), then run {revalidate}")),
            required: Some(1),
            found: Some(0),
            severity: IssueSeverity::Error,
        });
    }
    if !norm.required_dependencies_explicit {
        issues.push(ListingIssue {
            path: listing_path.to_string(),
            field: Some("dependencies.required".to_string()),
            code: "missing_field".to_string(),
            message: format!(
                "Shared {kind_plural} need an explicit `dependencies.required` list (an empty list `[]` is valid)."
            ),
            hint: Some(format!("Add `dependencies: {{ required: [], optional: [] }}`, then run {revalidate}")),
            required: Some(1),
            found: Some(0),
            severity: IssueSeverity::Error,
        });
    }
    if !norm.optional_dependencies_explicit {
        issues.push(ListingIssue {
            path: listing_path.to_string(),
            field: Some("dependencies.optional".to_string()),
            code: "missing_field".to_string(),
            message: format!(
                "Shared {kind_plural} need an explicit `dependencies.optional` list (an empty list `[]` is valid)."
            ),
            hint: Some(format!("Add `optional: []` under `dependencies`, then run {revalidate}")),
            required: Some(1),
            found: Some(0),
            severity: IssueSeverity::Error,
        });
    }
    if norm.examples.len() < SHARED_MIN_EXAMPLES {
        let missing = SHARED_MIN_EXAMPLES - norm.examples.len();
        issues.push(ListingIssue {
            path: listing_path.to_string(),
            field: Some("discovery.examples".to_string()),
            code: "min_items".to_string(),
            message: format!("Shared {kind_plural} need three distinct realistic example prompts."),
            hint: Some(format!(
                "Add {missing} more realistic example(s), then run {revalidate}"
            )),
            required: Some(SHARED_MIN_EXAMPLES),
            found: Some(norm.examples.len()),
            severity: IssueSeverity::Error,
        });
    }
    if norm.negative_examples.len() < SHARED_MIN_NEGATIVE_EXAMPLES {
        let missing = SHARED_MIN_NEGATIVE_EXAMPLES - norm.negative_examples.len();
        let noun = if missing == 1 {
            "one more near miss".to_string()
        } else {
            format!("{missing} more near misses")
        };
        let label = if component_kind == "mcp" {
            "this MCP server"
        } else {
            "this skill"
        };
        issues.push(ListingIssue {
            path: listing_path.to_string(),
            field: Some("discovery.negativeExamples".to_string()),
            code: "min_items".to_string(),
            message: format!(
                "Shared {kind_plural} need two distinct requests {label} should decline."
            ),
            hint: Some(format!("Add {noun}, then run {revalidate}")),
            required: Some(SHARED_MIN_NEGATIVE_EXAMPLES),
            found: Some(norm.negative_examples.len()),
            severity: IssueSeverity::Error,
        });
    }

    if norm.declared_side_effects.contains(&SideEffect::Unknown) {
        if audience == AudienceFloor::Official {
            issues.push(ListingIssue {
                path: listing_path.to_string(),
                field: Some("behavior.sideEffects".to_string()),
                code: "unknown_side_effects".to_string(),
                message: "Official or promoted listings must resolve `unknown` side effects."
                    .to_string(),
                hint: Some(format!(
                    "Replace `unknown` with specific side effects (read, write, delete, execute), then run {revalidate}"
                )),
                required: None,
                found: None,
                severity: IssueSeverity::Error,
            });
        } else {
            issues.push(ListingIssue {
                path: listing_path.to_string(),
                field: Some("behavior.sideEffects".to_string()),
                code: "unknown_side_effects_review".to_string(),
                message:
                    "Declared side effects include `unknown`; explain the behavior clearly during review."
                        .to_string(),
                hint: Some(
                    "Replace `unknown` with concrete effects when known, or document why in the release notes."
                        .to_string(),
                ),
                required: None,
                found: None,
                severity: IssueSeverity::Warning,
            });
        }
    }

    // Optional taxonomy check against curated system IDs, categories, roles, capabilities.
    if let Some(tax) = taxonomy {
        if let Some(category) = &norm.category {
            if !tax.categories.is_empty() && !tax.categories.iter().any(|c| c == category) {
                issues.push(ListingIssue {
                    path: listing_path.to_string(),
                    field: Some("category".to_string()),
                    code: "unknown_taxonomy_value".to_string(),
                    message: format!("Category `{category}` is not in the approved taxonomy."),
                    hint: Some(format!("Choose one of: {}.", tax.categories.join(", "))),
                    required: None,
                    found: None,
                    severity: IssueSeverity::Warning,
                });
            }
        }
        if !tax.systems.is_empty() {
            let known_ids: BTreeSet<&str> = tax.systems.iter().map(|s| s.id.as_str()).collect();
            for sys in &norm.systems {
                if !known_ids.contains(sys.as_str()) {
                    let alias_hit = tax
                        .systems
                        .iter()
                        .find(|s| s.aliases.iter().any(|a| a.eq_ignore_ascii_case(sys)));
                    let hint = match alias_hit {
                        Some(hit) => format!("Use canonical system ID `{}` instead of `{sys}`.", hit.id),
                        None => "Run `agent-plugins author taxonomy --json` to view approved system IDs.".to_string(),
                    };
                    issues.push(ListingIssue {
                        path: listing_path.to_string(),
                        field: Some("systems".to_string()),
                        code: "unknown_taxonomy_value".to_string(),
                        message: format!(
                            "System ID `{sys}` is not in the curated system directory."
                        ),
                        hint: Some(hint),
                        required: None,
                        found: None,
                        severity: IssueSeverity::Warning,
                    });
                }
            }
        }
    }
}

/// Computes the installed-content digest of a staged package directory,
/// excluding `discovery.yaml` / `*.discovery.yaml` and tool leftovers.
pub fn content_digest_dir(root: &Path) -> Result<String, String> {
    let mut files = BTreeMap::new();
    collect_dir_files(root, root, &mut files)?;
    Ok(content_digest_files(&files))
}

/// Computes the installed-content digest from a map of relative archive paths -> bytes,
/// excluding `discovery.yaml` / `*.discovery.yaml` and tool leftovers.
pub fn content_digest_files(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut hasher = Sha256::new();
    for (relative, bytes) in files {
        let trimmed = relative.trim_start_matches('/');
        if trimmed.is_empty()
            || is_listing_path(trimmed)
            || trimmed.split('/').any(crate::digest::is_tool_leftover)
        {
            continue;
        }
        hasher.update(b"file");
        hasher.update((trimmed.len() as u64).to_le_bytes());
        hasher.update(trimmed.as_bytes());
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    hex_encode(&hasher.finalize())
}

/// Computes a deterministic digest over normalized listing metadata JSON.
pub fn listing_digest_value(value: &serde_json::Value) -> String {
    let canonical = canonicalize_json(value);
    let bytes = serde_json::to_vec(&canonical).unwrap_or_default();
    sha256_hex(&bytes)
}

fn canonicalize_json(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut sorted = serde_json::Map::new();
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for k in keys {
                sorted.insert(k.clone(), canonicalize_json(&map[k]));
            }
            serde_json::Value::Object(sorted)
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(canonicalize_json).collect())
        }
        other => other.clone(),
    }
}

fn collect_dir_files(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, Vec<u8>>,
) -> Result<(), String> {
    let mut entries = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name();
        if name.to_str().is_some_and(crate::digest::is_tool_leftover) {
            continue;
        }
        let path = entry.path();
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_dir() {
            collect_dir_files(root, &path, out)?;
        } else if kind.is_file() {
            let rel = crate::catalog::relative_path(root, &path)?;
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            out.insert(rel, bytes);
        }
    }
    Ok(())
}

/// Generates the JSON Schema for `discovery.yaml` / `*.discovery.yaml`.
#[cfg(feature = "schema")]
pub fn listing_schema_json() -> Result<String, String> {
    let generator = SchemaSettings::draft2020_12().into_generator();
    let schema = generator.into_root_schema_for::<ListingDocument>();
    let value = serde_json::to_value(schema)
        .map_err(|e| format!("Could not prepare discovery listing schema: {e}"))?;
    serde_json::to_string_pretty(&value)
        .map(|text| text + "\n")
        .map_err(|e| format!("Could not format discovery listing schema: {e}"))
}

/// Complete offline schema payload for `agent-plugins author schema --json`.
pub fn author_schema_document() -> serde_json::Value {
    #[cfg(feature = "schema")]
    let json_schema: serde_json::Value = listing_schema_json()
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(serde_json::Value::Null);
    #[cfg(not(feature = "schema"))]
    let json_schema = serde_json::Value::Null;

    serde_json::json!({
        "schemaVersion": LISTING_SCHEMA_VERSION,
        "files": {
            "skill": "skills/<id>/discovery.yaml",
            "mcp": "mcp/<name>.discovery.yaml"
        },
        "vocabularies": {
            "sideEffects": SideEffect::ALL.iter().map(|e| e.as_str()).collect::<Vec<_>>(),
            "invocation": ["manual", "auto"],
            "audiences": ["personal", "shared", "official"]
        },
        "requirementsByAudience": {
            "personal": {
                "description": "Visible only to the author.",
                "required": ["name", "description", "behavior.sideEffects"],
                "defaults": { "behavior.invocation": "manual" },
                "optional": ["summary", "category", "capabilities", "systems", "audience.roles", "discovery", "dependencies"]
            },
            "shared": {
                "description": "Team-private, individual shares, or public packages.",
                "required": [
                    "version",
                    "summary",
                    "category",
                    "capabilities (>=1)",
                    "systems (>=1)",
                    "audience.roles (>=1)",
                    "discovery.prerequisites (explicit list, [] allowed)",
                    "discovery.examples (>=3 distinct)",
                    "discovery.negativeExamples (>=2 distinct)",
                    "dependencies.required (explicit list, [] allowed)",
                    "dependencies.optional (explicit list, [] allowed)",
                    "behavior.sideEffects (>=1)"
                ],
                "notes": ["Explain any `unknown` side effects in review.", "Omit `behavior.invocation` for MCP servers."]
            },
            "official": {
                "description": "Official namespace or admin-promoted packages.",
                "required": ["all shared requirements", "no `unknown` side effects", "independent discovery cases", "recorded review by authorized reviewer"]
            }
        },
        "examples": {
            "skill": SAMPLE_SKILL_LISTING_YAML,
            "mcp": SAMPLE_MCP_LISTING_YAML,
            "mcpMultiServer": SAMPLE_MULTI_MCP_LISTING_YAML
        },
        "jsonSchema": json_schema
    })
}

pub const SAMPLE_SKILL_LISTING_YAML: &str = r#"version: 1
summary: Trace an overnight processing failure to the failed step and its owner.
category: operations
capabilities: [diagnose-job-failure, locate-owner]
systems: [batch-processing]
audience:
  roles: [on-call-engineer, support-analyst]
discovery:
  aliases: [nightly batch, overnight jobs]
  examples:
    - Which step broke last night's processing?
    - Who owns the failed settlement job?
    - Why didn't the overnight load finish?
  negativeExamples:
    - Restart the overnight load.
    - Change the settlement schedule.
  prerequisites: [Read access to job history]
dependencies:
  required: [operations/tools/job-status]
  optional: []
behavior:
  sideEffects: [read]
  invocation: manual
"#;

pub const SAMPLE_MCP_LISTING_YAML: &str = r#"version: 1
summary: Query warehouse tables and job status endpoints for read-only analysis.
category: data
capabilities: [query-warehouse, inspect-job-status]
systems: [data-warehouse]
audience:
  roles: [data-engineer, support-analyst]
discovery:
  aliases: [warehouse mcp, sql warehouse]
  examples:
    - Check row counts for last night's settlement table.
    - Query job status history in the warehouse.
    - Inspect warehouse schema for positions table.
  negativeExamples:
    - Drop or truncate a warehouse table.
    - Grant database permissions to a user.
  prerequisites: [Active corporate sign-in or WAREHOUSE_TOKEN]
dependencies:
  required: []
  optional: []
behavior:
  sideEffects: [read]
"#;

pub const SAMPLE_MULTI_MCP_LISTING_YAML: &str = r#"version: 1
servers:
  warehouse:
    summary: Query warehouse tables for read-only reporting.
    category: data
    capabilities: [query-warehouse]
    systems: [data-warehouse]
    audience:
      roles: [data-engineer]
    discovery:
      aliases: [sql warehouse]
      examples:
        - Check row counts for last night's load.
        - Inspect the positions table columns.
        - Query failed batch rows in the warehouse.
      negativeExamples:
        - Truncate the warehouse table.
        - Modify database user permissions.
      prerequisites: []
    dependencies:
      required: []
      optional: []
    behavior:
      sideEffects: [read]
"#;

// =========================================================================
// Internal YAML strictness & field validation helpers
// =========================================================================

fn parse_yaml_no_duplicate_keys(
    text: &str,
    display_path: &str,
) -> Result<serde_yaml_ng::Value, Vec<ListingIssue>> {
    // Reject obvious duplicate mapping keys at the same indentation block before serde_yaml_ng
    // silently overwrites them or fails opaquely.
    if let Some((line, key)) = find_duplicate_yaml_key(text) {
        return Err(vec![ListingIssue {
            path: display_path.to_string(),
            field: Some(key.clone()),
            code: "duplicate_key".to_string(),
            message: format!("Duplicate key `{key}` at line {line} in {display_path}."),
            hint: Some("Remove the duplicate key so each field appears once.".to_string()),
            required: None,
            found: None,
            severity: IssueSeverity::Error,
        }]);
    }
    let value: serde_yaml_ng::Value = serde_yaml_ng::from_str(text).map_err(|err| {
        vec![ListingIssue {
            path: display_path.to_string(),
            field: None,
            code: "listing_parse".to_string(),
            message: format!("Invalid YAML in {display_path}: {err}"),
            hint: Some(
                "Fix the YAML syntax (quote values containing colons or #) and re-run validate."
                    .to_string(),
            ),
            required: None,
            found: None,
            severity: IssueSeverity::Error,
        }]
    })?;
    if !value.is_mapping() {
        return Err(vec![ListingIssue {
            path: display_path.to_string(),
            field: None,
            code: "listing_parse".to_string(),
            message: format!("{display_path} must be a YAML mapping starting with `version: 1`."),
            hint: Some(
                "Run `agent-plugins author schema --json` for a valid template.".to_string(),
            ),
            required: None,
            found: None,
            severity: IssueSeverity::Error,
        }]);
    }
    Ok(value)
}

/// Lightweight indentation-scoped duplicate key detector for block YAML mappings.
fn find_duplicate_yaml_key(text: &str) -> Option<(usize, String)> {
    let mut scopes: Vec<(usize, BTreeSet<String>)> = Vec::new();
    for (idx, raw_line) in text.lines().enumerate() {
        let trimmed_start = raw_line.trim_start_matches(' ');
        if trimmed_start.is_empty() || trimmed_start.starts_with('#') {
            continue;
        }
        let indent = raw_line.len() - trimmed_start.len();
        if trimmed_start.starts_with("- ") || trimmed_start == "-" {
            // Inside a list item: pop any deeper mapping scopes.
            while scopes.last().is_some_and(|(i, _)| *i > indent) {
                scopes.pop();
            }
            continue;
        }
        let Some((key_part, _)) = trimmed_start.split_once(':') else {
            continue;
        };
        let key = key_part.trim().trim_matches(['"', '\'']);
        if key.is_empty() || key.contains(' ') {
            continue;
        }
        while scopes.last().is_some_and(|(i, _)| *i > indent) {
            scopes.pop();
        }
        if scopes.last().is_none_or(|(i, _)| *i < indent) {
            scopes.push((indent, BTreeSet::new()));
        }
        if let Some((_, keys)) = scopes.last_mut() {
            if !keys.insert(key.to_string()) {
                return Some((idx + 1, key.to_string()));
            }
        }
    }
    None
}

fn check_schema_version(
    raw: &serde_yaml_ng::Value,
    display_path: &str,
) -> Result<(), Vec<ListingIssue>> {
    match raw.get("version").and_then(serde_yaml_ng::Value::as_u64) {
        Some(v) if v == u64::from(LISTING_SCHEMA_VERSION) => Ok(()),
        Some(other) => Err(vec![ListingIssue {
            path: display_path.to_string(),
            field: Some("version".to_string()),
            code: "unsupported_version".to_string(),
            message: format!(
                "{display_path} declares unsupported schema version {other}; expected {LISTING_SCHEMA_VERSION}."
            ),
            hint: Some(format!("Set `version: {LISTING_SCHEMA_VERSION}`.")),
            required: Some(usize::from(LISTING_SCHEMA_VERSION)),
            found: Some(other as usize),
            severity: IssueSeverity::Error,
        }]),
        None => Err(vec![ListingIssue {
            path: display_path.to_string(),
            field: Some("version".to_string()),
            code: "missing_version".to_string(),
            message: format!("{display_path} must declare `version: {LISTING_SCHEMA_VERSION}`."),
            hint: Some(format!("Add `version: {LISTING_SCHEMA_VERSION}` at the top of {display_path}.")),
            required: Some(usize::from(LISTING_SCHEMA_VERSION)),
            found: Some(0),
            severity: IssueSeverity::Error,
        }]),
    }
}

fn reject_unknown_listing_keys(
    raw: &serde_yaml_ng::Value,
    prefix: &str,
    display_path: &str,
) -> Result<(), Vec<ListingIssue>> {
    const TOP: &[&str] = &[
        "version",
        "summary",
        "category",
        "capabilities",
        "systems",
        "audience",
        "discovery",
        "dependencies",
        "behavior",
    ];
    let mut issues = Vec::new();
    check_mapping_keys(raw, TOP, prefix, display_path, &mut issues);
    check_nested_sections(raw, prefix, display_path, &mut issues);
    if issues.is_empty() {
        Ok(())
    } else {
        Err(issues)
    }
}

fn reject_unknown_entry_keys(
    raw: &serde_yaml_ng::Value,
    prefix: &str,
    display_path: &str,
) -> Result<(), Vec<ListingIssue>> {
    const ENTRY: &[&str] = &[
        "summary",
        "category",
        "capabilities",
        "systems",
        "audience",
        "discovery",
        "dependencies",
        "behavior",
    ];
    let mut issues = Vec::new();
    check_mapping_keys(raw, ENTRY, prefix, display_path, &mut issues);
    check_nested_sections(raw, prefix, display_path, &mut issues);
    if issues.is_empty() {
        Ok(())
    } else {
        Err(issues)
    }
}

fn check_nested_sections(
    raw: &serde_yaml_ng::Value,
    prefix: &str,
    display_path: &str,
    issues: &mut Vec<ListingIssue>,
) {
    let join = |section: &str| {
        if prefix.is_empty() {
            section.to_string()
        } else {
            format!("{prefix}.{section}")
        }
    };
    if let Some(aud) = raw.get("audience") {
        check_mapping_keys(aud, &["roles"], &join("audience"), display_path, issues);
    }
    if let Some(disc) = raw.get("discovery") {
        check_mapping_keys(
            disc,
            &["aliases", "examples", "negativeExamples", "prerequisites"],
            &join("discovery"),
            display_path,
            issues,
        );
    }
    if let Some(deps) = raw.get("dependencies") {
        check_mapping_keys(
            deps,
            &["required", "optional"],
            &join("dependencies"),
            display_path,
            issues,
        );
    }
    if let Some(beh) = raw.get("behavior") {
        check_mapping_keys(
            beh,
            &["sideEffects", "invocation"],
            &join("behavior"),
            display_path,
            issues,
        );
    }
}

fn check_mapping_keys(
    value: &serde_yaml_ng::Value,
    allowed: &[&str],
    prefix: &str,
    display_path: &str,
    issues: &mut Vec<ListingIssue>,
) {
    let Some(mapping) = value.as_mapping() else {
        return;
    };
    for (k, _) in mapping {
        let key = k.as_str().unwrap_or("<non-string>");
        if !allowed.contains(&key) {
            let full = if prefix.is_empty() {
                key.to_string()
            } else {
                format!("{prefix}.{key}")
            };
            issues.push(unknown_key_issue(display_path, &full));
        }
    }
}

fn unknown_key_issue(display_path: &str, field: &str) -> ListingIssue {
    ListingIssue {
        path: display_path.to_string(),
        field: Some(field.to_string()),
        code: "unknown_key".to_string(),
        message: format!("Unknown key `{field}` in {display_path}."),
        hint: Some(
            "Remove or rename the unknown key. Run `agent-plugins author schema --json` to see valid keys."
                .to_string(),
        ),
        required: None,
        found: None,
        severity: IssueSeverity::Error,
    }
}

fn clean_opt_text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn clean_opt_slug(value: Option<&str>) -> Option<String> {
    value
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}

fn clean_list(
    values: Option<&[String]>,
    display_path: &str,
    field: &str,
    require_slug: bool,
    issues: &mut Vec<ListingIssue>,
) -> Vec<String> {
    let Some(values) = values else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in values {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            issues.push(ListingIssue {
                path: display_path.to_string(),
                field: Some(field.to_string()),
                code: "empty_item".to_string(),
                message: format!("{field} contains an empty item."),
                hint: Some(format!("Remove blank entries from {field}.")),
                required: None,
                found: None,
                severity: IssueSeverity::Error,
            });
            continue;
        }
        if trimmed.chars().count() > MAX_ITEM_CHARS {
            issues.push(ListingIssue {
                path: display_path.to_string(),
                field: Some(field.to_string()),
                code: "item_too_long".to_string(),
                message: format!("{field} entry exceeds {MAX_ITEM_CHARS} characters."),
                hint: Some("Keep each listing entry concise.".to_string()),
                required: None,
                found: Some(trimmed.chars().count()),
                severity: IssueSeverity::Error,
            });
            continue;
        }
        let normalized = if require_slug {
            trimmed.to_ascii_lowercase()
        } else {
            trimmed.to_string()
        };
        if require_slug && !is_slug(&normalized) {
            issues.push(ListingIssue {
                path: display_path.to_string(),
                field: Some(field.to_string()),
                code: "invalid_id".to_string(),
                message: format!(
                    "{field} entry `{trimmed}` must be lowercase letters, digits, and single hyphens."
                ),
                hint: Some(format!("Rewrite `{trimmed}` as a slug like `diagnose-job-failure`.")),
                required: None,
                found: None,
                severity: IssueSeverity::Error,
            });
            continue;
        }
        let dedup_key = normalize_phrase(&normalized);
        if !seen.insert(dedup_key) {
            issues.push(ListingIssue {
                path: display_path.to_string(),
                field: Some(field.to_string()),
                code: "duplicate_item".to_string(),
                message: format!("Duplicate entry {trimmed:?} in {field}."),
                hint: Some(format!("Make every item in {field} distinct.")),
                required: None,
                found: None,
                severity: IssueSeverity::Error,
            });
            continue;
        }
        out.push(normalized);
    }
    if out.len() > MAX_LIST_ITEMS {
        issues.push(ListingIssue {
            path: display_path.to_string(),
            field: Some(field.to_string()),
            code: "max_items".to_string(),
            message: format!(
                "{field} has {} entries; the maximum is {MAX_LIST_ITEMS}.",
                out.len()
            ),
            hint: Some(format!("Keep at most {MAX_LIST_ITEMS} entries in {field}.")),
            required: Some(MAX_LIST_ITEMS),
            found: Some(out.len()),
            severity: IssueSeverity::Error,
        });
    }
    out
}

fn warn_disagreement(
    display_path: &str,
    field: &str,
    sidecar: &[String],
    frontmatter: &[String],
    issues: &mut Vec<ListingIssue>,
) {
    if frontmatter.is_empty() {
        return;
    }
    let sc_set: BTreeSet<String> = sidecar.iter().map(|s| normalize_phrase(s)).collect();
    let fm_set: BTreeSet<String> = frontmatter.iter().map(|s| normalize_phrase(s)).collect();
    if sc_set != fm_set {
        issues.push(ListingIssue {
            path: display_path.to_string(),
            field: Some(field.to_string()),
            code: "frontmatter_disagreement".to_string(),
            message: format!(
                "{field} in {display_path} differs from SKILL.md frontmatter; {display_path} takes precedence."
            ),
            hint: Some(
                "Remove duplicated discovery keys from SKILL.md frontmatter or align them with discovery.yaml."
                    .to_string(),
            ),
            required: None,
            found: None,
            severity: IssueSeverity::Warning,
        });
    }
}

fn normalize_phrase(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

pub fn is_slug(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn is_valid_component_ref(value: &str) -> bool {
    let parts: Vec<&str> = value.split('/').collect();
    match parts.as_slice() {
        [ns, pkg] => validate_source_id(ns).is_ok() && validate_package_id(pkg, "package").is_ok(),
        [ns, pkg, comp] => {
            validate_source_id(ns).is_ok()
                && validate_package_id(pkg, "package").is_ok()
                && validate_package_id(comp, "component").is_ok()
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sample_skill_and_passes_shared_and_official() {
        let parsed = parse_skill_listing(
            SAMPLE_SKILL_LISTING_YAML.as_bytes(),
            "skills/overnight/discovery.yaml",
        )
        .expect("valid skill listing");
        let (norm, review, issues) = normalize_and_validate_skill(
            "skills/overnight/discovery.yaml",
            "skills/overnight",
            Some(&parsed),
            &SkillFrontmatterDefaults::default(),
            AudienceFloor::Official,
            None,
        );
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(norm.category.as_deref(), Some("operations"));
        assert_eq!(norm.examples.len(), 3);
        assert_eq!(norm.negative_examples.len(), 2);
        assert_eq!(norm.declared_side_effects, vec![SideEffect::Read]);
        assert!(review.contradictions.is_empty());
    }

    #[test]
    fn shared_floor_reports_missing_negative_example_precisely() {
        let yaml = r#"version: 1
summary: Trace overnight failures.
category: operations
capabilities: [diagnose-job-failure]
systems: [batch-processing]
audience:
  roles: [on-call-engineer]
discovery:
  aliases: [nightly batch]
  examples:
    - Which step broke last night?
    - Who owns the failed job?
    - Why didn't the overnight load finish?
  negativeExamples:
    - Restart the overnight load.
  prerequisites: []
dependencies:
  required: []
  optional: []
behavior:
  sideEffects: [read]
"#;
        let parsed = parse_skill_listing(yaml.as_bytes(), "skills/overnight/discovery.yaml")
            .expect("parses");
        let (_, _, issues) = normalize_and_validate_skill(
            "skills/overnight/discovery.yaml",
            "skills/overnight",
            Some(&parsed),
            &SkillFrontmatterDefaults::default(),
            AudienceFloor::Shared,
            None,
        );
        let err = issues
            .iter()
            .find(|i| i.field.as_deref() == Some("discovery.negativeExamples"))
            .expect("negative example issue");
        assert_eq!(err.severity, IssueSeverity::Error);
        assert_eq!(err.required, Some(2));
        assert_eq!(err.found, Some(1));
        assert!(err
            .message
            .contains("Shared skills need two distinct requests this skill should decline."));
        assert!(err
            .hint
            .as_deref()
            .unwrap()
            .contains("agent-plugins validate skills/overnight --audience shared --json"));
    }

    #[test]
    fn rejects_unknown_keys_duplicate_keys_and_conflicting_examples() {
        let bad_key = "version: 1\nextraField: nope\n";
        let err = parse_skill_listing(bad_key.as_bytes(), "discovery.yaml").unwrap_err();
        assert_eq!(err[0].code, "unknown_key");
        assert_eq!(err[0].field.as_deref(), Some("extraField"));

        let dup_key = "version: 1\nsummary: a\nsummary: b\n";
        let err = parse_skill_listing(dup_key.as_bytes(), "discovery.yaml").unwrap_err();
        assert_eq!(err[0].code, "duplicate_key");

        let conflict = r#"version: 1
discovery:
  examples: [Check overnight load]
  negativeExamples: [  check   overnight load  ]
behavior:
  sideEffects: [read]
"#;
        let parsed = parse_skill_listing(conflict.as_bytes(), "discovery.yaml").unwrap();
        let (_, _, issues) = normalize_and_validate_skill(
            "discovery.yaml",
            "skills/x",
            Some(&parsed),
            &SkillFrontmatterDefaults::default(),
            AudienceFloor::Personal,
            None,
        );
        assert!(issues.iter().any(|i| i.code == "conflicting_examples"));
    }

    #[test]
    fn sidecar_empty_list_overrides_frontmatter_and_warns() {
        let yaml = r#"version: 1
discovery:
  aliases: []
behavior:
  sideEffects: [read]
"#;
        let parsed = parse_skill_listing(yaml.as_bytes(), "skills/x/discovery.yaml").unwrap();
        let defaults = SkillFrontmatterDefaults {
            aliases: vec!["legacy alias".to_string()],
            has_scripts: true,
            ..Default::default()
        };
        let (norm, review, issues) = normalize_and_validate_skill(
            "skills/x/discovery.yaml",
            "skills/x",
            Some(&parsed),
            &defaults,
            AudienceFloor::Personal,
            None,
        );
        assert!(norm.aliases.is_empty(), "explicit empty sidecar must win");
        assert!(issues.iter().any(|i| i.code == "frontmatter_disagreement"));
        assert!(
            !review.contradictions.is_empty(),
            "scripts contradict read-only"
        );
    }

    #[test]
    fn mcp_multi_server_rejects_unknown_server_and_invocation() {
        let servers = vec!["warehouse".to_string(), "billing".to_string()];
        let unknown_server = r#"version: 1
servers:
  ghost:
    summary: nope
"#;
        let err = parse_mcp_listing(
            unknown_server.as_bytes(),
            "mcp/suite.discovery.yaml",
            &servers,
        )
        .unwrap_err();
        assert_eq!(err[0].code, "unknown_server_id");

        let single_with_inv = r#"version: 1
summary: Query warehouse.
behavior:
  sideEffects: [read]
  invocation: manual
"#;
        let parsed = parse_mcp_listing(
            single_with_inv.as_bytes(),
            "mcp/warehouse.discovery.yaml",
            &["warehouse".to_string()],
        )
        .unwrap();
        let (_, _, issues) = normalize_and_validate_mcp_server(
            "mcp/warehouse.discovery.yaml",
            "mcp/warehouse.json",
            "warehouse",
            parsed.get("warehouse"),
            "streamable-http",
            Some("https://mcp.contoso.internal/wh"),
            Some("negotiate"),
            &[],
            AudienceFloor::Personal,
            None,
        );
        assert!(issues.iter().any(|i| i.code == "mcp_invocation_forbidden"));
    }

    #[test]
    fn content_digest_ignores_listing_files_while_listing_digest_changes() {
        let mut files_v1 = BTreeMap::new();
        files_v1.insert("agent-plugins.json".to_string(), b"{}".to_vec());
        files_v1.insert("skills/a/SKILL.md".to_string(), b"body".to_vec());
        files_v1.insert(
            "skills/a/discovery.yaml".to_string(),
            b"version: 1\nsummary: one\n".to_vec(),
        );

        let mut files_v2 = files_v1.clone();
        files_v2.insert(
            "skills/a/discovery.yaml".to_string(),
            b"version: 1\nsummary: two\n".to_vec(),
        );

        assert_eq!(
            content_digest_files(&files_v1),
            content_digest_files(&files_v2)
        );

        let d1 = listing_digest_value(&serde_json::json!({"summary": "one"}));
        let d2 = listing_digest_value(&serde_json::json!({"summary": "two"}));
        assert_ne!(d1, d2);
    }

    #[test]
    fn side_effect_rollup_orders_most_consequential_first() {
        assert_eq!(
            roll_up_side_effects([
                SideEffect::Read,
                SideEffect::Delete,
                SideEffect::Write,
                SideEffect::Execute,
                SideEffect::Unknown,
                SideEffect::Read,
            ]),
            vec![
                SideEffect::Delete,
                SideEffect::Execute,
                SideEffect::Write,
                SideEffect::Unknown,
                SideEffect::Read,
            ]
        );
    }
}
