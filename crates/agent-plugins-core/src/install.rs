//! Install status and the outcome of a change.

use serde::Serialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemStatus {
    Available,
    Installed,
    UpdateAvailable,
    /// Installed, but no longer in the catalog (revoked, or no longer
    /// visible to this person).
    Removed,
    Conflict,
    PartiallyInstalled,
    /// Installed files are gone. The next sync puts them back.
    Missing,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationOutcome {
    pub backup_paths: Vec<String>,
    /// Agents the package skipped, such as one whose settings file could not
    /// be read. Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}
