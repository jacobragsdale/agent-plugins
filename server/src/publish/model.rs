pub(crate) use crate::facts::{ordinal_cmp, McpServerFacts, SkillFacts};
use crate::{Error, Identity, Result};
use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};

use std::collections::BTreeSet;
use std::fmt;
use std::sync::OnceLock;

pub const MANIFEST_FILE: &str = "agent-plugins.json";
pub const MAX_ARCHIVE_BYTES: usize = 50 * 1024 * 1024;
pub const MAX_UPLOAD_REQUEST_BYTES: usize = MAX_ARCHIVE_BYTES + 1024 * 1024;
pub const MAX_UNCOMPRESSED_BYTES: u64 = 50 * 1024 * 1024;
pub const MAX_FILES: usize = 2_000;
pub const MAX_ENTRIES: usize = 2 * MAX_FILES;
pub const MAX_TAGS: usize = 10;
pub const MAX_TAG_LENGTH: usize = 32;
pub const MAX_CHANGELOG: usize = 4_096;
pub const MAX_REVIEW_NOTE: usize = 2_048;
pub const MAX_README: usize = 64 * 1024;
pub const MCP_SERVER_KIND: &str = "mcpServer";
pub const AUTO_APPROVER: &str = "auto: internal remote";
pub const OFFICIAL_NAMESPACE: &str = "official";

pub const TRUST_INTERNAL_REMOTE: &str = "internal-remote";
pub const TRUST_EXTERNAL_REMOTE: &str = "external-remote";
pub const TRUST_LOCAL: &str = "local";

pub const APPROVAL_NOT_REQUIRED: &str = "NotRequired";
pub const APPROVAL_PENDING: &str = "Pending";
pub const APPROVAL_APPROVED: &str = "Approved";
pub const APPROVAL_REJECTED: &str = "Rejected";

/// Release version `major.minor.patch`. Pre-releases are rejected by the marketplace.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl SemVer {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    pub fn try_parse(text: &str) -> Option<Self> {
        let caps = semver_regex().captures(text.trim())?;
        Some(Self {
            major: caps.get(1)?.as_str().parse().ok()?,
            minor: caps.get(2)?.as_str().parse().ok()?,
            patch: caps.get(3)?.as_str().parse().ok()?,
        })
    }

    pub fn parse_problem(text: &str) -> Result<Self> {
        Self::try_parse(text).ok_or_else(|| {
            if text.contains('-') {
                Error::invalid(format!(
                    "{text} is a pre-release. The marketplace takes release versions only (major.minor.patch, for example 1.2.0)."
                ))
            } else {
                Error::invalid(format!(
                    "{text} is not a version number. Use major.minor.patch, for example 1.2.0."
                ))
            }
        })
    }

    pub fn next_patch_from<'a>(versions: impl IntoIterator<Item = &'a str>) -> Self {
        versions
            .into_iter()
            .filter_map(Self::try_parse)
            .max()
            .map_or(Self::new(1, 0, 0), |highest| Self {
                patch: highest.patch.saturating_add(1),
                ..highest
            })
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Visibility {
    Inherit,
    Public,
    Private,
}

impl Visibility {
    pub fn parse_wire(value: &str) -> Result<Self> {
        match value {
            "inherit" => Ok(Self::Inherit),
            "public" => Ok(Self::Public),
            "private" => Ok(Self::Private),
            other => Err(Error::invalid(format!(
                "Who can install it is inherit, public, or private, not {other}."
            ))),
        }
    }

    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::Inherit => "Inherit",
            Self::Public => "Public",
            Self::Private => "Private",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ValidationError {
    pub path: String,
    pub message: String,
}

impl ValidationError {
    pub fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Deprecation {
    #[serde(default)]
    pub replaced_by: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedPackage {
    pub package_id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub kind: String,
    #[serde(default)]
    pub deprecated: Option<Deprecation>,
    #[serde(default)]
    pub skills: Vec<SkillFacts>,
    #[serde(default)]
    pub mcp_servers: Vec<McpServerFacts>,
    #[serde(default)]
    pub listing: Option<serde_json::Value>,
    #[serde(default)]
    pub rolled_up_side_effects: Vec<agent_plugins_package::listing::SideEffect>,
    #[serde(default)]
    pub contradictions: Vec<String>,
    #[serde(default)]
    pub pending_dependencies: Vec<String>,
}

impl InspectedPackage {
    pub fn component_kinds(&self) -> Vec<String> {
        let mut kinds = Vec::with_capacity(2);
        if !self.skills.is_empty() {
            kinds.push("skill".to_string());
        }
        if !self.mcp_servers.is_empty() {
            kinds.push(MCP_SERVER_KIND.to_string());
        }
        kinds
    }
}

#[derive(Clone, Debug)]
pub struct CheckedArchive {
    pub package: InspectedPackage,
    pub manifest: serde_json::Value,
    pub content_digest: String,
    pub listing_digest: String,
    pub warnings: Vec<String>,
    pub has_sidecar: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Provenance {
    pub source_repo_url: Option<String>,
    pub source_branch: Option<String>,
    pub source_path: Option<String>,
    pub source_commit: Option<String>,
    pub source_root: Option<String>,
    pub run_url: Option<String>,
    pub binding_id: Option<i32>,
    pub provenance_mode: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PublishInput {
    pub namespace: String,
    pub package_id: String,
    pub version: String,
    pub tags: Vec<String>,
    pub changelog: Option<String>,
    pub archive: Vec<u8>,
    pub visibility: Option<Visibility>,
    pub groups: Vec<String>,
    pub provenance: Option<Provenance>,
    pub if_plan: Option<uuid::Uuid>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishedVersion {
    pub id: String,
    pub namespace: String,
    pub package_id: String,
    pub version: String,
    pub archive_digest: String,
    pub size_bytes: i64,
    pub published_by: String,
    pub published_at: DateTime<Utc>,
    pub component_kinds: Vec<String>,
    pub tags: Vec<String>,
    pub approval: String,
    pub trust_tier: Option<String>,
    pub waiting_for_public_review: bool,
    pub warnings: Vec<String>,
    #[serde(default)]
    pub listing_revision: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_visibility: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata_only: Option<bool>,
}

#[derive(Clone, Debug)]
pub struct CommitResult {
    pub version: PublishedVersion,
    pub created: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DryRunFile {
    pub path: String,
    pub status: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DryRunView {
    pub version: String,
    pub component_kinds: Vec<String>,
    pub size_bytes: i64,
    pub tags: Vec<String>,
    pub approval: String,
    pub trust_tier: Option<String>,
    pub warnings: Vec<String>,
    pub files: Vec<DryRunFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_readers: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_edit_control: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing_digest: Option<String>,
    #[serde(default)]
    pub listing_revision: i32,
    #[serde(default)]
    pub side_effects: Vec<String>,
    #[serde(default)]
    pub contradictions: Vec<String>,
    #[serde(default)]
    pub metadata_only: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicReview {
    pub id: String,
    pub namespace: String,
    pub package_id: String,
    pub name: String,
    pub version: String,
    pub live_version: Option<String>,
    pub published_by: String,
    pub published_at: DateTime<Utc>,
    pub changelog: Option<String>,
    pub component_kinds: Vec<String>,
    pub mcp_servers: Vec<McpServerFacts>,
    pub trust_tier: Option<String>,
    pub audience: String,
    pub installed_base: i32,
    #[serde(default)]
    pub side_effects: Vec<String>,
    #[serde(default)]
    pub contradictions: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AdoptGitRequest {
    pub binding_id: Option<i32>,
    pub source_repo_url: Option<String>,
    pub source_branch: Option<String>,
    pub source_root: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DeprecationRequest {
    pub replaced_by: Option<String>,
    pub message: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRequest {
    pub decision: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryPackage {
    pub package_id: Option<String>,
    pub path: String,
    pub action: String,
    pub version: Option<String>,
    pub live_version: Option<String>,
    pub tags: Vec<String>,
    pub errors: Vec<ValidationError>,
    pub files: Vec<DryRunFile>,
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing_revision: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing_digest: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemovedPackage {
    pub package_id: String,
    pub action: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryPublish {
    pub namespace: String,
    pub dry_run: bool,
    pub packages: Vec<RepositoryPackage>,
    pub removed: Vec<RemovedPackage>,
    pub failed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance_mode: Option<String>,
}

/// Internal error carrying structured `ValidationError` entries for both HTTP ProblemDetails
/// and `publish-repo` per-package failure reporting.
#[derive(Debug)]
pub enum CheckFailure {
    Validation(Vec<ValidationError>),
    Error(Error),
}

impl CheckFailure {
    pub fn into_error(self) -> Error {
        match self {
            Self::Validation(errors) => {
                Error::invalid("The package failed validation.").with("errors", errors)
            }
            Self::Error(err) => err,
        }
    }

    pub fn into_validation_errors(self) -> Vec<ValidationError> {
        match self {
            Self::Validation(errors) if !errors.is_empty() => errors,
            Self::Validation(_) => vec![ValidationError::new("", "The package failed validation.")],
            Self::Error(err) => vec![ValidationError::new("", err.title)],
        }
    }
}

impl From<Error> for CheckFailure {
    fn from(value: Error) -> Self {
        Self::Error(value)
    }
}

pub fn approval_text(db_value: &str) -> &'static str {
    match db_value {
        APPROVAL_NOT_REQUIRED => "not-required",
        APPROVAL_PENDING => "pending",
        APPROVAL_APPROVED => "approved",
        _ => "rejected",
    }
}

pub fn trust_tier(servers: &[McpServerFacts], allowed_remote_domains: &[String]) -> Option<String> {
    if servers.is_empty() {
        return None;
    }
    if servers.iter().any(|s| !s.is_remote()) {
        return Some(TRUST_LOCAL.to_string());
    }
    if servers
        .iter()
        .all(|s| is_internal_url(s.url.as_deref(), allowed_remote_domains))
    {
        Some(TRUST_INTERNAL_REMOTE.to_string())
    } else {
        Some(TRUST_EXTERNAL_REMOTE.to_string())
    }
}

pub fn is_internal_url(url: Option<&str>, allowed_remote_domains: &[String]) -> bool {
    let Some(raw) = url else {
        return false;
    };
    let Ok(parsed) = url::Url::parse(raw) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    allowed_remote_domains.iter().any(|pattern| {
        let pattern = pattern.trim().to_ascii_lowercase();
        if let Some(suffix) = pattern.strip_prefix('*') {
            suffix.starts_with('.') && host.ends_with(suffix)
        } else {
            host == pattern
        }
    })
}

pub fn check_target(user: &Identity, ns: &str, package_id: &str) -> Result<()> {
    check_owner(user, ns)?;
    check_ids(ns, package_id)
}

pub fn check_owner(user: &Identity, ns: &str) -> Result<()> {
    if user.owns(ns) {
        return Ok(());
    }
    if user.is_machine {
        Err(Error::forbidden(format!(
            "{} may not publish to {ns}. A team owner creates a publish token for {ns}, or registers this pipeline under the team's CI settings.",
            user.account
        )))
    } else if user.in_team(ns) {
        Err(Error::forbidden(format!(
            "{} is a member of {ns}, not a publisher. Ask a team owner to make you a publisher.",
            user.account
        )))
    } else {
        Err(Error::forbidden(format!(
            "{} does not own the namespace {ns}.",
            user.account
        )))
    }
}

pub fn check_ids(ns: &str, package_id: &str) -> Result<()> {
    if !is_valid_source_id(ns) {
        return Err(Error::invalid(format!("{ns} is not a valid namespace.")));
    }
    if !is_valid_package_id(package_id) {
        return Err(Error::invalid(format!(
            "{package_id} is not a valid package id."
        )));
    }
    Ok(())
}

pub fn is_valid_source_id(value: &str) -> bool {
    agent_plugins_package::manifest::validate_source_id(value).is_ok()
}

pub fn is_valid_package_id(value: &str) -> bool {
    agent_plugins_package::manifest::validate_package_id(value, "package").is_ok()
}

pub fn is_valid_replacement(value: &str) -> bool {
    replacement_regex().is_match(value)
}

pub fn is_valid_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= MAX_TAG_LENGTH
        && !tag.starts_with('-')
        && !tag.ends_with('-')
        && !tag.contains("--")
        && tag
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

pub fn normalize_tags(tags: &[String]) -> Result<Vec<String>> {
    let mut seen = BTreeSet::new();
    let mut normalized = Vec::new();
    for raw in tags {
        let tag = raw.trim().to_ascii_lowercase();
        if tag.is_empty() {
            continue;
        }
        if seen.insert(tag.clone()) {
            normalized.push(tag);
        }
    }
    if let Some(invalid) = normalized.iter().find(|tag| !is_valid_tag(tag)) {
        return Err(Error::invalid(format!(
            "The tag \"{invalid}\" is not valid. A tag is up to {MAX_TAG_LENGTH} lowercase letters, digits, and single hyphens."
        )));
    }
    if normalized.len() > MAX_TAGS {
        return Err(Error::invalid(format!(
            "A version has at most {MAX_TAGS} tags; this one has {}.",
            normalized.len()
        )));
    }
    Ok(normalized)
}

pub fn merge_tags(given: &[String], found: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for tag in given {
        if out.len() >= MAX_TAGS {
            break;
        }
        if seen.insert(tag.clone()) {
            out.push(tag.clone());
        }
    }
    for raw in found {
        if out.len() >= MAX_TAGS {
            break;
        }
        let candidate = raw.trim().to_ascii_lowercase().replace(' ', "-");
        if is_valid_tag(&candidate) && seen.insert(candidate.clone()) {
            out.push(candidate);
        }
    }
    out
}

pub fn clip_opt(text: Option<&str>, max_chars: usize) -> Option<String> {
    text.map(|s| clip_str(s, max_chars))
}

pub fn clip_str(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        text.chars().take(max_chars).collect()
    }
}

pub fn blank(text: Option<&str>) -> Option<String> {
    text.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn format_commas(value: usize) -> String {
    let digits = value.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn semver_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^(0|[1-9]\d{0,8})\.(0|[1-9]\d{0,8})\.(0|[1-9]\d{0,8})$")
            .expect("valid semver regex")
    })
}

fn replacement_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^[a-z][a-z0-9-]{1,15}/[a-z0-9][a-z0-9-]{0,63}$")
            .expect("valid replacement regex")
    })
}
