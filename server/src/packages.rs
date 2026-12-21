//! Stored packages and their versions, shared by the catalog, publishing and administration.
use crate::publish::model::SemVer;
use crate::Result;
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::{PgConnection, PgPool};
use std::collections::HashMap;

/// A package together with the versions its query loaded.
#[derive(Clone, Debug, sqlx::FromRow)]
#[cfg_attr(test, derive(Default))]
#[sqlx(rename_all = "PascalCase")]
pub(crate) struct PackageRow {
    pub id: i32,
    pub namespace: String,
    pub package_id: String,
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub revoked_by_admin: bool,
    pub managed_by_git: bool,
    pub source_binding_id: Option<i32>,
    pub detached_at: Option<DateTime<Utc>>,
    pub official_override: bool,
    pub deprecated_at: Option<DateTime<Utc>>,
    pub deprecated_replaced_by: Option<String>,
    pub deprecation_message: Option<String>,
    pub listing_revision: i32,
    pub listing_digest: Option<String>,
    pub listing_json: Option<Value>,
    pub content_digest: Option<String>,
    #[sqlx(skip)]
    pub versions: Vec<VersionRow>,
}

#[derive(Clone, Debug, sqlx::FromRow)]
#[cfg_attr(test, derive(Default))]
#[sqlx(rename_all = "PascalCase")]
pub(crate) struct VersionRow {
    pub id: i32,
    pub package_id: i32,
    pub version: String,
    pub storage_path: String,
    pub archive_digest: String,
    pub size_bytes: i64,
    pub component_kinds: Vec<String>,
    pub tags: Vec<String>,
    pub published_by: String,
    pub published_at: DateTime<Utc>,
    pub changelog: Option<String>,
    pub yanked: bool,
    pub purged_at: Option<DateTime<Utc>>,
    pub mcp_servers_json: Option<Value>,
    pub skills_json: Option<Value>,
    pub mcp_approval: String,
    pub mcp_reviewed_by: Option<String>,
    pub mcp_review_note: Option<String>,
    pub managed_by_git: bool,
    pub source_repo_url: Option<String>,
    pub source_branch: Option<String>,
    pub source_path: Option<String>,
    pub source_commit: Option<String>,
    pub source_root: Option<String>,
    pub run_url: Option<String>,
    pub provenance_mode: String,
    pub content_digest: Option<String>,
    pub listing_digest: Option<String>,
    pub listing_json: Option<Value>,
    pub listing_revision: i32,
    /// Only [`load_package`] reads the manifest and the readme; [`load_catalog_packages`] leaves
    /// them empty, because they are most of a version's bytes.
    #[sqlx(default)]
    pub manifest_json: Value,
    #[sqlx(default)]
    pub readme: Option<String>,
}

impl PackageRow {
    pub fn canonical_id(&self) -> String {
        format!("{}/{}", self.namespace, self.package_id)
    }

    /// The newest version nobody withdrew, whether or not its MCP servers were reviewed.
    pub fn latest_version(&self) -> Option<&VersionRow> {
        self.newest(|_| true)
    }

    /// The newest version people may install.
    pub fn reviewed_version(&self) -> Option<&VersionRow> {
        self.newest(VersionRow::reviewed)
    }

    fn newest(&self, accept: impl Fn(&VersionRow) -> bool) -> Option<&VersionRow> {
        if self.revoked_at.is_some() {
            return None;
        }
        self.versions
            .iter()
            .filter(|v| !v.yanked && v.purged_at.is_none() && accept(v))
            .max_by_key(|v| v.semver())
    }
}

impl VersionRow {
    /// Whether people may install it: it has no MCP servers, or an admin approved them.
    pub fn reviewed(&self) -> bool {
        matches!(self.mcp_approval.as_str(), "NotRequired" | "Approved")
    }

    pub fn semver(&self) -> Option<SemVer> {
        SemVer::try_parse(&self.version)
    }
}

/// Every package, or one namespace's, by ID and with the versions nobody withdrew.
pub(crate) async fn load_catalog_packages(
    db: &PgPool,
    namespace: Option<&str>,
) -> Result<Vec<PackageRow>> {
    let mut packages: Vec<PackageRow> = sqlx::query_as(
        r#"SELECT * FROM "Packages"
           WHERE $1::text IS NULL OR "Namespace" = $1
           ORDER BY "Namespace", "PackageId""#,
    )
    .bind(namespace)
    .fetch_all(db)
    .await?;
    let versions: Vec<VersionRow> = sqlx::query_as(
        r#"SELECT v."Id", v."PackageId", v."Version", v."StoragePath", v."ArchiveDigest",
                  v."SizeBytes", v."ComponentKinds", v."Tags", v."PublishedBy", v."PublishedAt",
                  v."Changelog", v."Yanked", v."PurgedAt", v."McpServersJson", v."SkillsJson",
                  v."McpApproval", v."McpReviewedBy", v."McpReviewNote", v."ManagedByGit",
                  v."SourceRepoUrl", v."SourceBranch", v."SourcePath", v."SourceCommit",
                  v."SourceRoot", v."RunUrl", v."ProvenanceMode", v."ContentDigest",
                  v."ListingDigest", v."ListingJson", v."ListingRevision"
           FROM "PackageVersions" v
           JOIN "Packages" p ON p."Id" = v."PackageId"
           WHERE NOT v."Yanked" AND v."PurgedAt" IS NULL
             AND ($1::text IS NULL OR p."Namespace" = $1)"#,
    )
    .bind(namespace)
    .fetch_all(db)
    .await?;

    let mut by_package: HashMap<i32, Vec<VersionRow>> = HashMap::new();
    for version in versions {
        by_package
            .entry(version.package_id)
            .or_default()
            .push(version);
    }
    for package in &mut packages {
        package.versions = by_package.remove(&package.id).unwrap_or_default();
    }
    Ok(packages)
}

/// One package with all its versions, the withdrawn and purged ones included.
pub(crate) async fn load_package(
    conn: &mut PgConnection,
    ns: &str,
    package_id: &str,
) -> Result<Option<PackageRow>> {
    let package: Option<PackageRow> =
        sqlx::query_as(r#"SELECT * FROM "Packages" WHERE "Namespace" = $1 AND "PackageId" = $2"#)
            .bind(ns)
            .bind(package_id)
            .fetch_optional(&mut *conn)
            .await?;
    let Some(mut package) = package else {
        return Ok(None);
    };
    package.versions = sqlx::query_as(r#"SELECT * FROM "PackageVersions" WHERE "PackageId" = $1"#)
        .bind(package.id)
        .fetch_all(conn)
        .await?;
    Ok(Some(package))
}
