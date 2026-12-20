//! Application state DTOs returned by sync and local state queries.

use crate::install::ItemStatus;
use serde::{Deserialize, Serialize};

/// How the last sync went.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Connectivity {
    /// The marketplace answered.
    #[default]
    Online,
    /// The marketplace could not be reached; everything shown is the saved copy.
    Offline,
    /// The marketplace answered with an error.
    Degraded,
}

/// What a package holds: only skills, only MCP servers, or both.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageKind {
    Skill,
    Mcp,
    Mixed,
}

impl PackageKind {
    pub fn of(skills: usize, mcp_servers: usize) -> Self {
        match (skills, mcp_servers) {
            (_, 0) => PackageKind::Skill,
            (0, _) => PackageKind::Mcp,
            _ => PackageKind::Mixed,
        }
    }
}

/// One package: from the catalog, installed, or both.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogItemState {
    /// `namespace/package`.
    pub id: String,
    pub name: String,
    pub kind: PackageKind,
    /// The catalog's current version; `None` for a package the catalog no
    /// longer lists.
    pub version: Option<String>,
    /// The version on this computer, `local` for a folder install.
    pub installed_version: Option<String>,
    /// The version the person pinned this package at; it is not updated.
    pub pinned_version: Option<String>,
    /// `marketplace` or `local`.
    pub origin: String,
    pub manual_invocation: bool,
    pub components: Vec<ComponentState>,
    pub status: ItemStatus,
    /// True when installing this package runs an MCP server and needs the
    /// person's approval.
    pub requires_approval: bool,
    /// One line per MCP server: what it connects to, so a person can decide.
    pub risk_details: Vec<String>,
    /// Each MCP server in the package, as a person deciding needs to see it.
    pub connectors: Vec<ConnectorState>,
    /// The archive digest an approval covers.
    pub digest: String,
}

/// One MCP server in a package.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorState {
    pub component_id: String,
    /// The name the AI apps list it under.
    pub name: String,
    /// `stdio`, `streamable-http` or `sse`.
    pub transport: String,
    /// The address of a remote server.
    pub url: Option<String>,
    /// The program a local server starts.
    pub command: Option<String>,
    /// Short plain-language summary of what this connector reaches.
    pub summary: String,
    /// Environment variables it reads. Only whether each is set, never its value.
    pub environment: Vec<EnvVarState>,
    /// `local`, `internal-remote` or `external-remote`.
    pub trust_tier: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvVarState {
    pub name: String,
    pub is_set: bool,
    pub required: bool,
    pub secret: bool,
    pub description: Option<String>,
    pub help_url: Option<String>,
}

/// A bundle from the catalog: packages that install together.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BundleState {
    pub id: String,
    pub name: String,
    /// Canonical ids of the members this person may see.
    pub members: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentState {
    pub id: String,
    /// `skill` or `mcpServer`.
    pub kind: String,
    pub status: ItemStatus,
    pub requires_approval: bool,
    /// Target IDs the person kept this component out of.
    pub excluded_apps: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemReference {
    pub id: String,
    /// For an update: the versions before and after.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_version: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemFailure {
    pub id: String,
    pub message: String,
}

/// A managed skill someone changed, put back to the published version.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoredItem {
    pub name: String,
    /// Where the changed copies were kept.
    pub backup_paths: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoUpdateReport {
    pub updated_items: Vec<ItemReference>,
    pub failed_items: Vec<ItemFailure>,
    /// Installed packages whose changed files the sync put back (Always in Sync).
    pub restored_items: Vec<RestoredItem>,
    /// Display names of installed packages whose missing files the sync put back.
    pub repaired_items: Vec<String>,
    /// Display names of installed packages the sync added to newly found agents.
    pub extended_items: Vec<String>,
    /// Display names of installed packages the sync took out of agents no
    /// longer found, or kept out.
    pub released_items: Vec<String>,
    /// A pulled package still in an app whose settings file was busy or
    /// damaged: why, one line each. The next sync tries again.
    pub still_pulled: Vec<String>,
    /// Display names of packages the sync uninstalled because their publisher
    /// or an admin pulled them from every PC.
    pub removed_items: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    pub connectivity: Connectivity,
    pub auto_update_report: AutoUpdateReport,
    pub catalog_message: Option<String>,
    pub items: Vec<CatalogItemState>,
    pub bundles: Vec<BundleState>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkPlanEntry {
    pub id: String,
    pub will_run: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BulkAction {
    Install,
    Replace,
    Uninstall,
}

/// What installing or removing a list of packages would do.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemsPlan {
    pub entries: Vec<BulkPlanEntry>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkFailure {
    pub id: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkResult {
    pub completed: Vec<String>,
    pub failures: Vec<BulkFailure>,
    pub backup_paths: Vec<String>,
}
