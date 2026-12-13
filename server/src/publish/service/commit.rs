use super::{
    claim_publisher, compute_listing, latest_version, load_package_with_versions, publisher_exists,
    reviewed_version, PackageRow, VersionRow,
};
use crate::notifications::fire_webhook;
use crate::publish::archive::{index_skills, inspect_archive, read_zip_files};
use crate::publish::model::{
    approval_text, check_target, clip_opt, clip_str, format_commas, merge_tags, normalize_tags,
    trust_tier, CheckFailure, CheckedArchive, CommitResult, McpServerFacts, PublishInput,
    PublishedVersion, SemVer, SkillFacts, APPROVAL_APPROVED, APPROVAL_NOT_REQUIRED,
    APPROVAL_PENDING, AUTO_APPROVER, MAX_CHANGELOG, MAX_README, OFFICIAL_NAMESPACE,
};
use crate::{AppState, Error, Identity, Result};
use agent_plugins_package::hash::sha256_hex;
use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Intent {
    Preview,
    Publish,
    /// The live version whose files were checked. None means no version was live.
    SkillEdit(Option<i32>),
}

impl Intent {
    fn check_live(self, current: Option<i32>) -> Result<()> {
        if matches!(self, Self::SkillEdit(expected) if expected != current) {
            return Err(Error::conflict(
                "This package changed while publishing. Review and try again.",
            ));
        }
        Ok(())
    }
}

struct PreparedPublish<'a> {
    user: &'a Identity,
    input: &'a PublishInput,
    checked: CheckedArchive,
    semver: SemVer,
    version: String,
    tags: Vec<String>,
    digest: String,
    canonical_id: String,
    skills: Vec<SkillFacts>,
    readme: Option<String>,
    allowed_domains: Vec<String>,
    auto_approve: bool,
}

pub(super) async fn execute(
    state: &AppState,
    user: &Identity,
    input: &PublishInput,
    pre_checked: Option<CheckedArchive>,
    intent: Intent,
) -> std::result::Result<(CommitResult, Option<String>), CheckFailure> {
    let publish = PreparedPublish::prepare(state, user, input, pre_checked).await?;
    Ok(publish.run(state, intent).await?)
}

impl<'a> PreparedPublish<'a> {
    async fn prepare(
        state: &AppState,
        user: &'a Identity,
        input: &'a PublishInput,
        pre_checked: Option<CheckedArchive>,
    ) -> std::result::Result<Self, CheckFailure> {
        check_target(user, &input.namespace, &input.package_id)?;
        let semver = SemVer::parse_problem(&input.version)?;
        let given = normalize_tags(&input.tags)?;
        if let Some(changelog) = &input.changelog {
            let len = changelog.chars().count();
            if len > MAX_CHANGELOG {
                return Err(Error::invalid(format!(
                    "The changelog is at most {} characters; this one has {}.",
                    format_commas(MAX_CHANGELOG),
                    format_commas(len)
                ))
                .into());
            }
        }
        let checked = match pre_checked {
            Some(pre) => pre,
            None => {
                inspect_archive(&input.namespace, &input.package_id, input.archive.clone()).await?
            }
        };
        let tags = merge_tags(&given, &checked.package.tags);
        // Pre-compute skill fingerprints and readme outside any DB transaction.
        let archive_for_meta = input.archive.clone();
        let raw_skills = checked.package.skills.clone();
        let (digest, skills, readme) = crate::blocking(move || {
            let digest = sha256_hex(&archive_for_meta);
            if raw_skills.is_empty() {
                return Ok((digest, Vec::new(), None));
            }
            let files = read_zip_files(&archive_for_meta)?;
            let readme = raw_skills[0].path.as_deref().and_then(|path| {
                let entry = format!("{}/SKILL.md", path.trim_end_matches('/'));
                files.get(entry.trim_start_matches('/')).map(|bytes| {
                    let text = String::from_utf8_lossy(bytes);
                    clip_str(text.trim_start_matches('\u{feff}'), MAX_README)
                })
            });
            Ok((digest, index_skills(&raw_skills, &files), readme))
        })
        .await?;

        Ok(Self {
            user,
            input,
            checked,
            semver,
            version: semver.to_string(),
            tags,
            canonical_id: format!("{}/{}", input.namespace, input.package_id),
            digest,
            skills,
            readme,
            allowed_domains: state.config.list("Mcp__AllowedRemoteDomains"),
            auto_approve: state.config.flag("Mcp__AutoApproveInternalRemote", true),
        })
    }

    async fn run(
        &self,
        state: &AppState,
        intent: Intent,
    ) -> Result<(CommitResult, Option<String>)> {
        let ns = &self.input.namespace;
        let package_id = &self.input.package_id;
        let path = if intent == Intent::Preview {
            format!("{}/{}.zip", self.canonical_id, self.version)
        } else {
            if let Some(retry) = self.preflight(&state.db).await? {
                return Ok((retry, None));
            }
            // No database connection is held during the immutable upload. A later
            // rollback leaves the artifact available for an identical retry.
            store_archive(
                state,
                ns,
                package_id,
                &self.version,
                &self.digest,
                &self.input.archive,
            )
            .await?
        };

        let now = Utc::now();
        let mut tx = state.db.begin().await?;
        crate::db::lock(&mut tx, ns).await?;
        let existing = load_package_with_versions(&mut tx, ns, package_id).await?;
        if let Some(retry) = self.check(&mut tx, existing.as_ref(), intent).await? {
            tx.rollback().await?;
            return Ok((retry, None));
        }
        claim_publisher(&mut tx, ns, now).await?;
        let (mut pkg, versions) = match existing {
            Some(rows) => rows,
            None => (self.create_package(&mut tx, now).await?, Vec::new()),
        };
        let previous = latest_version(&pkg, &versions).map(|v| v.storage_path.clone());
        let version = self
            .insert_version(&mut tx, pkg.id, &versions, &path, now)
            .await?;
        self.update_listing(&mut tx, &mut pkg, &version).await?;
        self.record_publish(&mut tx, &version).await?;
        let waiting = version.mcp_approval == APPROVAL_PENDING
            && crate::access::needs_review(&mut tx, ns, package_id).await?;
        let warnings = review_warnings(&pkg, &versions, &version, waiting);
        let result = CommitResult {
            version: version_view(&pkg, &version, waiting, warnings, &self.allowed_domains),
            created: true,
        };

        if intent == Intent::Preview {
            tx.rollback().await?;
        } else {
            tx.commit().await?;
            self.notify(state, &pkg, waiting);
        }
        Ok((result, previous))
    }

    async fn preflight(&self, db: &PgPool) -> Result<Option<CommitResult>> {
        let mut conn = db.acquire().await?;
        let ns = &self.input.namespace;
        let existing = load_package_with_versions(&mut conn, ns, &self.input.package_id).await?;
        // Only the locked read can decide whether the skill revision is still current.
        if let Some(retry) = self
            .check(&mut conn, existing.as_ref(), Intent::Publish)
            .await?
        {
            return Ok(Some(retry));
        }
        if ns != OFFICIAL_NAMESPACE && !publisher_exists(&mut conn, ns).await? {
            return Err(Error::not_found(&format!("The namespace {ns}")));
        }
        Ok(None)
    }

    /// Both reads must apply the same conflict precedence, including a retry before revocation.
    async fn check(
        &self,
        conn: &mut PgConnection,
        existing: Option<&(PackageRow, Vec<VersionRow>)>,
        intent: Intent,
    ) -> Result<Option<CommitResult>> {
        let ns = &self.input.namespace;
        let package_id = &self.input.package_id;
        let canonical_id = &self.canonical_id;
        let version_str = &self.version;
        let Some((pkg, versions)) = existing else {
            intent.check_live(None)?;
            let bundle_exists: bool = sqlx::query_scalar(
                r#"SELECT EXISTS(
                       SELECT 1 FROM "Bundles" WHERE "Namespace" = $1 AND "BundleId" = $2
                   )"#,
            )
            .bind(ns)
            .bind(package_id)
            .fetch_one(conn)
            .await?;
            if bundle_exists {
                return Err(Error::conflict(format!(
                    "{ns} already has a bundle called {package_id}. Pick another name."
                )));
            }
            return Ok(None);
        };
        if let Some(published) = versions.iter().find(|v| v.version == *version_str) {
            if intent != Intent::Preview
                && published.archive_digest == self.digest
                && published.purged_at.is_none()
            {
                return Ok(Some(CommitResult {
                    version: version_view(pkg, published, false, Vec::new(), &self.allowed_domains),
                    created: false,
                }));
            }
            return Err(version_conflict(
                &format!(
                    "{canonical_id} {version_str} was already published, and version numbers are never reused (even after a withdrawal)."
                ),
                versions,
            ));
        }
        if pkg.revoked_at.is_some() {
            return Err(Error::conflict(if pkg.revoked_by_admin {
                "An admin removed this package from every PC. Ask the marketplace admins to restore it before publishing a new version."
            } else {
                "This package was removed from every PC. Restore it before publishing a new version."
            }));
        }
        if pkg.managed_by_git && self.input.provenance.is_none() {
            return Err(Error::conflict(format!(
                "{} is published from Git, so it changes there. Edit the repository, or have an owner detach it from Git first.",
                pkg.name
            )));
        }

        let previous = latest_version(pkg, versions);
        intent.check_live(previous.map(|v| v.id))?;
        if let Some(prev) = previous {
            if SemVer::try_parse(&prev.version).is_some_and(|live| self.semver < live) {
                return Err(version_conflict(
                    &format!("{canonical_id} {version_str} is lower than the live version {}, so no PC would get it.", prev.version),
                    versions,
                ));
            }
        }
        Ok(None)
    }

    async fn create_package(
        &self,
        conn: &mut PgConnection,
        now: DateTime<Utc>,
    ) -> Result<PackageRow> {
        // A freed id starts over without the deleted package's install history.
        sqlx::query(r#"DELETE FROM "Events" WHERE "PackageId" = $1"#)
            .bind(&self.canonical_id)
            .execute(&mut *conn)
            .await?;
        Ok(sqlx::query_as(
            r#"INSERT INTO "Packages" (
                "Namespace", "PackageId", "Name", "Description", "Tags",
                "CreatedAt", "UpdatedAt", "RevokedByAdmin", "ManagedByGit"
            ) VALUES ($1, $2, $2, $2, '{}', $3, $3, false, $4) RETURNING *"#,
        )
        .bind(&self.input.namespace)
        .bind(&self.input.package_id)
        .bind(now)
        .bind(self.input.provenance.is_some())
        .fetch_one(conn)
        .await?)
    }

    async fn insert_version(
        &self,
        conn: &mut PgConnection,
        package_id: i32,
        versions: &[VersionRow],
        path: &str,
        now: DateTime<Utc>,
    ) -> Result<VersionRow> {
        let facts = &self.checked.package;
        let source = self.input.provenance.as_ref();
        let (approval, reviewed_by, reviewed_at) = decide_approval(
            self.user,
            versions,
            &facts.mcp_servers,
            &self.allowed_domains,
            self.auto_approve,
            now,
        );
        Ok(sqlx::query_as(
            r#"INSERT INTO "PackageVersions" (
               "PackageId", "Version", "StoragePath", "ArchiveDigest", "SizeBytes",
               "ManifestJson", "ComponentKinds", "PublishedBy", "PublishedAt", "Changelog",
               "Yanked", "Tags", "McpServersJson", "PurgedAt", "PurgedBy",
               "ManagedByGit", "McpApproval", "McpReviewNote", "McpReviewedAt", "McpReviewedBy",
               "Readme", "SkillsJson", "SourceBranch", "SourceCommit", "SourcePath", "SourceRepoUrl"
           ) VALUES (
               $1, $2, $3, $4, $5,
               $6, $7, $8, $9, $10,
               false, $11, $12, NULL, NULL,
               $13, $14, NULL, $15, $16,
               $17, $18, $19, $20, $21, $22
           )
           RETURNING *"#,
        )
        .bind(package_id)
        .bind(&self.version)
        .bind(path)
        .bind(&self.digest)
        .bind(self.input.archive.len() as i64)
        .bind(sqlx::types::Json(&self.checked.manifest))
        .bind(facts.component_kinds())
        .bind(&self.user.account)
        .bind(now)
        .bind(self.input.changelog.as_deref().filter(|s| !s.is_empty()))
        .bind(&self.tags)
        .bind(sqlx::types::Json(&facts.mcp_servers))
        .bind(source.is_some())
        .bind(approval)
        .bind(reviewed_at)
        .bind(reviewed_by)
        .bind(&self.readme)
        .bind(sqlx::types::Json(&self.skills))
        .bind(clip_opt(
            source.and_then(|s| s.source_branch.as_deref()),
            256,
        ))
        .bind(clip_opt(
            source.and_then(|s| s.source_commit.as_deref()),
            64,
        ))
        .bind(clip_opt(source.and_then(|s| s.source_path.as_deref()), 512))
        .bind(clip_opt(
            source.and_then(|s| s.source_repo_url.as_deref()),
            512,
        ))
        .fetch_one(conn)
        .await?)
    }

    async fn update_listing(
        &self,
        conn: &mut PgConnection,
        pkg: &mut PackageRow,
        version: &VersionRow,
    ) -> Result<()> {
        // The locked check rejected downgrades, so the new unyanked version is live.
        (pkg.name, pkg.description, pkg.tags) = compute_listing(pkg, version);
        let dep = self.checked.package.deprecated.as_ref();
        sqlx::query(
            r#"UPDATE "Packages"
               SET "Name" = $1, "Description" = $2, "Tags" = $3, "UpdatedAt" = $4,
                   "ManagedByGit" = $5,
                   "DeprecatedAt" = CASE WHEN $6 THEN COALESCE("DeprecatedAt", $4) ELSE "DeprecatedAt" END,
                   "DeprecatedReplacedBy" = CASE WHEN $6 THEN $7 ELSE "DeprecatedReplacedBy" END,
                   "DeprecationMessage" = CASE WHEN $6 THEN $8 ELSE "DeprecationMessage" END
               WHERE "Id" = $9"#,
        )
        .bind(&pkg.name)
        .bind(&pkg.description)
        .bind(&pkg.tags)
        .bind(version.published_at)
        .bind(self.input.provenance.is_some())
        .bind(dep.is_some())
        .bind(clip_opt(dep.and_then(|d| d.replaced_by.as_deref()), 81))
        .bind(clip_opt(dep.and_then(|d| d.message.as_deref()), 1024))
        .bind(pkg.id)
        .execute(conn)
        .await?;
        Ok(())
    }

    async fn record_publish(&self, conn: &mut PgConnection, version: &VersionRow) -> Result<()> {
        if let Some(vis) = self.input.visibility {
            crate::access::apply_visibility(
                conn,
                &self.canonical_id,
                vis.as_db_str(),
                &self.user.account,
            )
            .await?;
        }
        sqlx::query(r#"UPDATE "Publishers" SET "LastPublishedAt" = $1 WHERE "Namespace" = $2"#)
            .bind(version.published_at)
            .bind(&self.input.namespace)
            .execute(&mut *conn)
            .await?;

        let detail = match &self.input.provenance {
            Some(source) => format!(
                "{} from {} {}",
                self.version,
                version.source_repo_url.as_deref().unwrap_or(""),
                clip_opt(source.source_commit.as_deref(), 64).unwrap_or_default()
            ),
            None => self.version.clone(),
        };
        crate::db::audit(
            conn,
            &self.user.account,
            "publish",
            &self.canonical_id,
            Some(&detail),
        )
        .await
    }

    fn notify(&self, state: &AppState, pkg: &PackageRow, waiting: bool) {
        if waiting {
            fire_webhook(
                state.http.clone(),
                state.config.clone(),
                format!(
                    "{} {} ({}) has MCP servers waiting for an admin.",
                    pkg.name, self.version, self.canonical_id
                ),
                Some("/admin".to_string()),
            );
        }
        tracing::info!(account = %self.user.account, namespace = %pkg.namespace,
            package = %pkg.package_id, version = %self.version, "Published package version");
    }
}

fn review_warnings(
    pkg: &PackageRow,
    versions: &[VersionRow],
    new_version: &VersionRow,
    waiting: bool,
) -> Vec<String> {
    if !waiting {
        Vec::new()
    } else if let Some(rev) = reviewed_version(pkg, versions) {
        vec![format!(
            "Everyone outside the team keeps getting {} {} until an admin approves the MCP servers in {}.",
            pkg.name, rev.version, new_version.version
        )]
    } else {
        vec![format!(
            "Only the team sees {} until an admin approves its MCP servers.",
            pkg.name
        )]
    }
}

/// Uploads an archive to the original immutable version path.
/// On 409 Conflict, confirms existing bytes match before reusing; if Artifact Keeper returns
/// 404 on GET (reserved deleted path), falls back to a content-addressed `.alt.zip` path.
async fn store_archive(
    state: &AppState,
    ns: &str,
    package_id: &str,
    version: &str,
    digest: &str,
    archive: &[u8],
) -> Result<String> {
    let label = format!("{ns}/{package_id} {version}");
    let short = &digest[..digest.len().min(12)];
    let primary = format!("{ns}/{package_id}/{version}.zip");
    match try_put_or_adopt(state, &primary, archive, &label).await? {
        PutOutcome::Stored(path) => Ok(path),
        PutOutcome::ReservedDeleted => {
            let alt = format!("{ns}/{package_id}/{version}.{short}.alt.zip");
            match try_put_or_adopt(state, &alt, archive, &label).await? {
                PutOutcome::Stored(path) => Ok(path),
                PutOutcome::ReservedDeleted => {
                    let nonce = &uuid::Uuid::new_v4().simple().to_string()[..8];
                    let unique = format!("{ns}/{package_id}/{version}.{short}.{nonce}.alt.zip");
                    state.store.put(&unique, archive.to_vec()).await?;
                    Ok(unique)
                }
            }
        }
    }
}

enum PutOutcome {
    Stored(String),
    ReservedDeleted,
}

async fn try_put_or_adopt(
    state: &AppState,
    path: &str,
    archive: &[u8],
    label: &str,
) -> Result<PutOutcome> {
    match state.store.put(path, archive.to_vec()).await {
        Ok(()) => Ok(PutOutcome::Stored(path.to_string())),
        Err(err) if err.status == 409 => match state.store.get(path).await {
            Ok(existing) => {
                if existing == archive {
                    tracing::warn!(
                        path = %path,
                        "Adopted stored archive left by an earlier unfinished publish"
                    );
                    Ok(PutOutcome::Stored(path.to_string()))
                } else {
                    Err(Error::conflict(format!(
                        "{label} is already in the package store with different content, left by an earlier publish that did not finish. Publish a new version number."
                    )))
                }
            }
            Err(get_err) if get_err.status == 404 => Ok(PutOutcome::ReservedDeleted),
            Err(get_err) => Err(get_err),
        },
        Err(err) => Err(err),
    }
}

fn decide_approval(
    user: &Identity,
    earlier_versions: &[VersionRow],
    servers: &[McpServerFacts],
    allowed_domains: &[String],
    auto_approve_internal_remote: bool,
    now: DateTime<Utc>,
) -> (&'static str, Option<String>, Option<DateTime<Utc>>) {
    if servers.is_empty() {
        return (APPROVAL_NOT_REQUIRED, None, None);
    }
    let spec = McpServerFacts::launch_spec(servers);
    let carried = earlier_versions
        .iter()
        .filter(|v| {
            v.mcp_approval == APPROVAL_APPROVED
                && McpServerFacts::launch_spec(&McpServerFacts::from_json(
                    v.mcp_servers_json.as_ref().map(|j| &j.0),
                )) == spec
        })
        .max_by_key(|v| SemVer::try_parse(&v.version));

    if user.is_admin {
        (APPROVAL_APPROVED, Some(user.account.clone()), Some(now))
    } else if auto_approve_internal_remote
        && trust_tier(servers, allowed_domains).as_deref() == Some("internal-remote")
    {
        (
            APPROVAL_APPROVED,
            Some(AUTO_APPROVER.to_string()),
            Some(now),
        )
    } else if let Some(prev) = carried {
        (APPROVAL_APPROVED, prev.mcp_reviewed_by.clone(), Some(now))
    } else {
        (APPROVAL_PENDING, None, None)
    }
}

fn version_view(
    pkg: &PackageRow,
    ver: &VersionRow,
    waiting: bool,
    warnings: Vec<String>,
    allowed_domains: &[String],
) -> PublishedVersion {
    let servers = McpServerFacts::from_json(ver.mcp_servers_json.as_ref().map(|j| &j.0));
    PublishedVersion {
        id: format!("{}/{}", pkg.namespace, pkg.package_id),
        namespace: pkg.namespace.clone(),
        package_id: pkg.package_id.clone(),
        version: ver.version.clone(),
        archive_digest: ver.archive_digest.clone(),
        size_bytes: ver.size_bytes,
        published_by: ver.published_by.clone(),
        published_at: ver.published_at,
        component_kinds: ver.component_kinds.clone(),
        tags: ver.tags.clone(),
        approval: approval_text(&ver.mcp_approval).to_string(),
        trust_tier: trust_tier(&servers, allowed_domains),
        waiting_for_public_review: waiting,
        warnings,
    }
}

fn version_conflict(message: &str, versions: &[VersionRow]) -> Error {
    let next = SemVer::next_patch_from(versions.iter().map(|v| v.version.as_str())).to_string();
    Error::conflict(format!("{message} Publish {next} or later.")).with("suggestedVersion", next)
}

#[cfg(test)]
mod tests {
    use super::Intent;

    #[test]
    fn skill_edits_require_the_same_live_revision() {
        for (checked, live) in [(None, Some(1)), (Some(1), None), (Some(1), Some(2))] {
            assert_eq!(
                Intent::SkillEdit(checked)
                    .check_live(live)
                    .unwrap_err()
                    .status,
                409
            );
            assert!(Intent::Publish.check_live(live).is_ok());
        }
        for id in [None, Some(1)] {
            assert!(Intent::SkillEdit(id).check_live(id).is_ok());
        }
    }
}
