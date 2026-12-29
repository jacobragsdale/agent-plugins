use super::{claim_publisher, compute_listing, policy_digest, publisher_exists};
use crate::packages::{load_package, PackageRow, VersionRow};
use crate::publish::archive::{inspect_archive, inspect_archive_for_audience, read_zip_files};
use crate::publish::bindings::{normalize_repo_url, normalize_source_root};
use crate::publish::model::{
    approval_text, check_target, clip_opt, clip_str, format_commas, merge_tags, normalize_tags,
    trust_tier, CheckFailure, CheckedArchive, CommitResult, McpServerFacts, Provenance,
    PublishInput, PublishedVersion, SemVer, SkillFacts, Visibility, APPROVAL_APPROVED,
    APPROVAL_NOT_REQUIRED, APPROVAL_PENDING, AUTO_APPROVER, MAX_CHANGELOG, MAX_README,
    OFFICIAL_NAMESPACE,
};
use crate::publish::plans;
use crate::{AppState, Error, Identity, Result};
use agent_plugins_package::hash::sha256_hex;
use agent_plugins_package::listing::AudienceFloor;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Intent {
    Preview,
    Publish,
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

/// A direct publish whose files match the live version: updates the listing and who may read it,
/// under the same checks and plan as any other publish.
pub(super) async fn execute_listing_only(
    state: &AppState,
    user: &Identity,
    input: &PublishInput,
    checked: CheckedArchive,
) -> std::result::Result<PublishedVersion, CheckFailure> {
    let publish = PreparedPublish::prepare(state, user, input, Some(checked)).await?;
    let ns = &input.namespace;
    let mut tx = state.db.begin().await.map_err(Error::from)?;
    crate::db::lock(&mut tx, ns).await?;
    if let Some(plan_id) = input.if_plan {
        let existing = load_package(&mut tx, ns, &input.package_id).await?;
        if let Some(replay) = publish
            .verify_plan(&mut tx, state, plan_id, existing.as_ref())
            .await?
        {
            return Ok(replay.version);
        }
    }
    let (version, _) = update_listing_only(
        &mut tx,
        state,
        user,
        ns,
        &input.package_id,
        ListingChange {
            checked: &publish.checked,
            tags: &publish.tags,
            provenance: None,
            visibility: input.visibility,
            groups: &input.groups,
        },
    )
    .await?;
    crate::access::rules::apply_publish_access(
        &mut tx,
        &publish.canonical_id,
        input.visibility.map(Visibility::as_db),
        &input.groups,
        &user.account,
    )
    .await?;
    if let Some(plan_id) = input.if_plan {
        let recorded = serde_json::to_value(&version).unwrap_or(Value::Null);
        plans::mark_applied(&mut tx, plan_id, "applied", &recorded).await?;
    }
    plans::invalidate_for_package(&mut tx, ns, &input.package_id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(version)
}

/// Applies an audited listing-only revision update without bumping runtime version or reinstalling.
pub(super) async fn apply_listing_only(
    state: &AppState,
    user: &Identity,
    ns: &str,
    package_id: &str,
    checked: &CheckedArchive,
    provenance: Option<&Provenance>,
    dry_run: bool,
) -> std::result::Result<(PublishedVersion, i32), CheckFailure> {
    check_target(user, ns, package_id)?;
    let mut tx = state.db.begin().await.map_err(Error::from)?;
    crate::db::lock(&mut tx, ns).await?;
    let updated = update_listing_only(
        &mut tx,
        state,
        user,
        ns,
        package_id,
        ListingChange {
            checked,
            tags: &checked.package.tags,
            provenance,
            visibility: None,
            groups: &[],
        },
    )
    .await?;
    if dry_run {
        tx.rollback().await.map_err(Error::from)?;
    } else {
        tx.commit().await.map_err(Error::from)?;
    }
    Ok(updated)
}

/// What a listing-only update writes, and the readers its audience floor must allow for.
struct ListingChange<'a> {
    checked: &'a CheckedArchive,
    tags: &'a [String],
    provenance: Option<&'a Provenance>,
    visibility: Option<Visibility>,
    groups: &'a [String],
}

async fn update_listing_only(
    tx: &mut PgConnection,
    state: &AppState,
    user: &Identity,
    ns: &str,
    package_id: &str,
    change: ListingChange<'_>,
) -> std::result::Result<(PublishedVersion, i32), CheckFailure> {
    let checked = change.checked;
    let enforce =
        checked.has_sidecar || state.config.flag("Publishing__EnforceMetadataFloor", false);
    let Some(mut pkg) = load_package(&mut *tx, ns, package_id).await? else {
        return Err(Error::not_found(&format!("The package {ns}/{package_id}")).into());
    };
    let Some(live) = pkg.latest_version().cloned() else {
        return Err(Error::not_found(&format!("Live version of {ns}/{package_id}")).into());
    };
    check_source_control(&pkg, change.provenance)?;

    if enforce {
        let audience = determine_audience_floor(
            state,
            ns,
            package_id,
            change.visibility,
            change.groups,
            Some(&pkg),
        )
        .await?;
        if audience != AudienceFloor::Personal {
            // Re-validate stored normalized metadata against the shared/official floor.
            let skills_val = serde_json::to_value(&checked.package.skills).ok();
            let mcp_val = serde_json::to_value(&checked.package.mcp_servers).ok();
            let mut floor_issues = crate::access::rules::validate_stored_listing_for_shared(
                ns,
                package_id,
                skills_val.as_ref(),
                mcp_val.as_ref(),
            );
            if audience == AudienceFloor::Official
                && checked
                    .package
                    .rolled_up_side_effects
                    .contains(&agent_plugins_package::listing::SideEffect::Unknown)
            {
                floor_issues.push(agent_plugins_package::listing::ListingIssue {
                    path: format!("{ns}/{package_id}"),
                    field: Some("behavior.sideEffects".to_string()),
                    code: "unknown_side_effects".to_string(),
                    message: "Official or promoted listings must resolve `unknown` side effects."
                        .to_string(),
                    hint: Some(
                        "Replace `unknown` with concrete side effects in discovery.yaml."
                            .to_string(),
                    ),
                    required: None,
                    found: None,
                    severity: agent_plugins_package::listing::IssueSeverity::Error,
                });
            }
            if !floor_issues.is_empty() {
                let errs = floor_issues
                    .into_iter()
                    .map(|i| crate::publish::model::ValidationError::new(i.path, i.message))
                    .collect();
                return Err(CheckFailure::Validation(errs));
            }
        }
    }

    let next_rev = pkg.listing_revision + 1;
    let tags = merge_tags(&[], change.tags);
    let now = Utc::now();
    let allowed_domains = state.config.list("Mcp__AllowedRemoteDomains");
    let canonical_id = format!("{ns}/{package_id}");

    let updated_desc = checked
        .package
        .description
        .as_deref()
        .map(|d| clip_str(d, 1024))
        .unwrap_or_else(|| pkg.description.clone());
    let updated_name = checked
        .package
        .name
        .as_deref()
        .map(|n| clip_str(n, 120))
        .unwrap_or_else(|| pkg.name.clone());

    sqlx::query(
        r#"UPDATE "Packages"
           SET "Name" = $1,
               "Description" = $2,
               "Tags" = $3,
               "ListingRevision" = $4,
               "ListingDigest" = $5,
               "ListingJson" = $6,
               "UpdatedAt" = $7
           WHERE "Id" = $8"#,
    )
    .bind(&updated_name)
    .bind(&updated_desc)
    .bind(&tags)
    .bind(next_rev)
    .bind(&checked.listing_digest)
    .bind(checked.package.listing.as_ref().map(sqlx::types::Json))
    .bind(now)
    .bind(pkg.id)
    .execute(&mut *tx)
    .await
    .map_err(Error::from)?;

    sqlx::query(
        r#"UPDATE "PackageVersions"
           SET "ListingRevision" = $1,
               "ListingDigest" = $2,
               "ListingJson" = $3,
               "SkillsJson" = $4,
               "McpServersJson" = $5,
               "Tags" = $6
           WHERE "Id" = $7"#,
    )
    .bind(next_rev)
    .bind(&checked.listing_digest)
    .bind(checked.package.listing.as_ref().map(sqlx::types::Json))
    .bind(sqlx::types::Json(&checked.package.skills))
    .bind(sqlx::types::Json(&checked.package.mcp_servers))
    .bind(&tags)
    .bind(live.id)
    .execute(&mut *tx)
    .await
    .map_err(Error::from)?;

    crate::db::audit(
        &mut *tx,
        &user.account,
        "listing.update",
        &canonical_id,
        Some(&format!(
            "v{} listing rev {} (metadata-only)",
            live.version, next_rev
        )),
    )
    .await?;

    pkg.name = updated_name;
    pkg.description = updated_desc;
    pkg.tags = tags.clone();
    pkg.listing_revision = next_rev;

    let mut view = version_view(&pkg, &live, checked.warnings.clone(), &allowed_domains);
    view.tags = tags;
    view.listing_revision = next_rev;
    view.content_digest = Some(checked.content_digest.clone());
    view.listing_digest = Some(checked.listing_digest.clone());
    view.metadata_only = Some(true);
    Ok((view, next_rev))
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
        if !input.groups.is_empty() {
            crate::access::rules::check_may_set_groups(state, user, &input.namespace).await?;
        }
        let mut checked = match pre_checked {
            Some(pre) => pre,
            None => {
                inspect_archive(&input.namespace, &input.package_id, input.archive.clone()).await?
            }
        };

        // Enforce the server-side audience floor when a sidecar listing file is present,
        // when Publishing__EnforceMetadataFloor is enabled globally, or when sharing a
        // personal package with security groups on publish.
        let publisher_kind: Option<String> =
            sqlx::query_scalar(r#"SELECT "Kind" FROM "Publishers" WHERE "Namespace" = $1"#)
                .bind(&input.namespace)
                .fetch_optional(&state.db)
                .await
                .map_err(Error::from)?;
        let is_personal_share =
            !input.groups.is_empty() && publisher_kind.as_deref() != Some("Team");
        let enforce_floor = checked.has_sidecar
            || is_personal_share
            || state.config.flag("Publishing__EnforceMetadataFloor", false);
        if enforce_floor {
            let mut conn = state.db.acquire().await.map_err(Error::from)?;
            let existing_pkg = load_package(&mut conn, &input.namespace, &input.package_id)
                .await
                .map_err(CheckFailure::Error)?;
            drop(conn);
            let audience = determine_audience_floor(
                state,
                &input.namespace,
                &input.package_id,
                input.visibility,
                &input.groups,
                existing_pkg.as_ref(),
            )
            .await?;
            if audience != AudienceFloor::Personal {
                let taxonomy = crate::taxonomy::load_snapshot(&state.db).await.ok();
                checked = inspect_archive_for_audience(
                    &input.namespace,
                    &input.package_id,
                    input.archive.clone(),
                    audience,
                    taxonomy,
                )
                .await?;
            }
        }

        let tags = merge_tags(&given, &checked.package.tags);
        // Compute archive digest and readme outside any DB transaction.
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
            Ok((digest, raw_skills, readme))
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

        // If applying a bound plan, check replay / drift before storing any blob.
        if intent == Intent::Publish {
            if let Some(plan_id) = self.input.if_plan {
                let mut conn = state.db.acquire().await?;
                if let Some(replay) = self.verify_plan(&mut conn, state, plan_id, None).await? {
                    return Ok((replay, None));
                }
            }
        }

        let path = if intent == Intent::Preview {
            format!("{}/{}.zip", self.canonical_id, self.version)
        } else {
            if let Some(retry) = self.preflight(&state.db).await? {
                return Ok((retry, None));
            }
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
        let existing = load_package(&mut tx, ns, package_id).await?;

        if intent == Intent::Publish {
            if let Some(plan_id) = self.input.if_plan {
                if let Some(replay) = self
                    .verify_plan(&mut tx, state, plan_id, existing.as_ref())
                    .await?
                {
                    tx.rollback().await?;
                    return Ok((replay, None));
                }
            }
        }

        if let Some(retry) = self.check(&mut tx, existing.as_ref(), intent).await? {
            tx.rollback().await?;
            return Ok((retry, None));
        }
        claim_publisher(&mut tx, ns, now).await?;
        let is_new_pkg = existing.is_none();
        let mut pkg = match existing {
            Some(pkg) => pkg,
            None => self.create_package(&mut tx, now).await?,
        };
        let previous = pkg.latest_version().map(|v| v.storage_path.clone());
        let next_listing_rev = if is_new_pkg {
            1
        } else {
            pkg.listing_revision.saturating_add(1)
        };
        let version = self
            .insert_version(&mut tx, &pkg, &path, next_listing_rev, now)
            .await?;
        pkg.listing_revision = next_listing_rev;
        self.update_listing(&mut tx, &mut pkg, &version).await?;
        self.record_publish(&mut tx, &version, is_new_pkg).await?;
        let mut warnings = review_warnings(&pkg, &version);
        for w in &self.checked.warnings {
            if !warnings.contains(w) {
                warnings.push(w.clone());
            }
        }
        let mut view = version_view(&pkg, &version, warnings, &self.allowed_domains);
        view.listing_revision = next_listing_rev;
        view.content_digest = Some(self.checked.content_digest.clone());
        view.listing_digest = Some(self.checked.listing_digest.clone());
        let result = CommitResult {
            version: view,
            created: true,
        };

        if intent == Intent::Preview {
            tx.rollback().await?;
        } else {
            if let Some(plan_id) = self.input.if_plan {
                let recorded = serde_json::to_value(&result.version).unwrap_or(Value::Null);
                plans::mark_applied(&mut tx, plan_id, "applied", &recorded).await?;
            }
            plans::invalidate_for_package(&mut tx, ns, package_id).await?;
            tx.commit().await?;
            tracing::info!(account = %self.user.account, namespace = %pkg.namespace,
                package = %pkg.package_id, version = %self.version, "Published package version");
        }
        Ok((result, previous))
    }

    async fn verify_plan(
        &self,
        conn: &mut PgConnection,
        state: &AppState,
        plan_id: uuid::Uuid,
        existing: Option<&PackageRow>,
    ) -> Result<Option<CommitResult>> {
        let Some(plan) = plans::load_plan(conn, plan_id).await? else {
            return Err(plans::plan_drift(format!(
                "Publish plan {plan_id} was not found. Preview it again to get a new plan."
            )));
        };
        if plan.kind != plans::KIND_PACKAGE {
            return Err(plans::plan_drift(
                "This plan ID belongs to a repository publish, not a single-package publish.",
            ));
        }
        if plan.status == "applied" {
            if plan.actor.eq_ignore_ascii_case(&self.user.account)
                && plan.namespace == self.input.namespace
                && plan.package_id.as_deref() == Some(self.input.package_id.as_str())
                && plan.archive_digest == self.digest
            {
                if let Some(recorded) = plan.result_json {
                    if let Ok(version) = serde_json::from_value::<PublishedVersion>(recorded.0) {
                        return Ok(Some(CommitResult {
                            version,
                            created: false,
                        }));
                    }
                }
            }
            return Err(plans::plan_drift(format!(
                "Publish plan {plan_id} was already applied. Preview the next release first."
            )));
        }
        if plan.status != "pending" {
            return Err(plans::plan_drift(format!(
                "Publish plan {plan_id} is no longer active (status: {}). Preview it again.",
                plan.status
            )));
        }
        if plan.expires_at <= Utc::now() {
            return Err(plans::plan_drift(format!(
                "Publish plan {plan_id} expired. Preview it again and ask for approval."
            )));
        }
        if !plan.actor.eq_ignore_ascii_case(&self.user.account) {
            return Err(plans::plan_drift(
                "Publish plan belongs to a different account. Preview and approve as the same publisher.",
            ));
        }
        if plan.namespace != self.input.namespace
            || plan.package_id.as_deref() != Some(self.input.package_id.as_str())
        {
            return Err(plans::plan_drift(format!(
                "Publish plan {plan_id} targets {}/{}, not {}.",
                plan.namespace,
                plan.package_id.as_deref().unwrap_or(""),
                self.canonical_id
            )));
        }
        if plan.archive_digest != self.digest {
            return Err(plans::plan_drift(
                "Package bytes changed since the preview. Preview it again before publishing.",
            ));
        }
        let requested_vis = self.input.visibility.map(|v| v.as_db().to_string());
        if plan.target_visibility != requested_vis {
            return Err(plans::plan_drift(
                "Requested visibility differs from the previewed plan. Preview it again.",
            ));
        }
        if plan.policy_digest != policy_digest(state) {
            return Err(plans::plan_drift(
                "Marketplace publishing policy changed since the preview. Preview it again.",
            ));
        }
        if let Some(pkg) = existing {
            let current_rev = json!({
                "version": pkg.latest_version().map(|v| v.version.clone()),
                "listingRevision": pkg.listing_revision,
                "managedByGit": pkg.managed_by_git,
            });
            if plan.live_revisions_json.0 != current_rev {
                return Err(plans::plan_drift(
                    "The live package changed since the preview. Preview it again to see the new difference.",
                ));
            }
        }
        Ok(None)
    }

    async fn preflight(&self, db: &PgPool) -> Result<Option<CommitResult>> {
        let mut conn = db.acquire().await?;
        let ns = &self.input.namespace;
        let existing = load_package(&mut conn, ns, &self.input.package_id).await?;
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
        existing: Option<&PackageRow>,
        intent: Intent,
    ) -> Result<Option<CommitResult>> {
        let ns = &self.input.namespace;
        let package_id = &self.input.package_id;
        let canonical_id = &self.canonical_id;
        let version_str = &self.version;
        let Some(pkg) = existing else {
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
        if let Some(published) = pkg.versions.iter().find(|v| v.version == *version_str) {
            if intent != Intent::Preview
                && published.archive_digest == self.digest
                && published.purged_at.is_none()
            {
                return Ok(Some(CommitResult {
                    version: version_view(pkg, published, Vec::new(), &self.allowed_domains),
                    created: false,
                }));
            }
            return Err(version_conflict(
                &format!(
                    "{canonical_id} {version_str} was already published, and version numbers are never reused (even after a withdrawal)."
                ),
                &pkg.versions,
            ));
        }
        if pkg.revoked_at.is_some() {
            return Err(Error::conflict(if pkg.revoked_by_admin {
                "An admin removed this package from every PC. Ask the marketplace admins to restore it before publishing a new version."
            } else {
                "This package was removed from every PC. Restore it before publishing a new version."
            }));
        }

        check_source_control(pkg, self.input.provenance.as_ref())?;

        if let Some(prev) = pkg.latest_version() {
            if prev.semver().is_some_and(|live| self.semver < live) {
                return Err(version_conflict(
                    &format!("{canonical_id} {version_str} is lower than the live version {}, so no PC would get it.", prev.version),
                    &pkg.versions,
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
        sqlx::query(r#"DELETE FROM "Events" WHERE "PackageId" = $1"#)
            .bind(&self.canonical_id)
            .execute(&mut *conn)
            .await?;
        let binding_id = self.input.provenance.as_ref().and_then(|p| p.binding_id);
        Ok(sqlx::query_as(
            r#"INSERT INTO "Packages" (
                "Namespace", "PackageId", "Name", "Description", "Tags",
                "CreatedAt", "UpdatedAt", "RevokedByAdmin", "ManagedByGit",
                "SourceBindingId", "ListingRevision", "ListingDigest", "ListingJson", "ContentDigest"
            ) VALUES ($1, $2, $2, $2, '{}', $3, $3, false, $4, $5, 1, $6, $7, $8)
            RETURNING *"#,
        )
        .bind(&self.input.namespace)
        .bind(&self.input.package_id)
        .bind(now)
        .bind(self.input.provenance.is_some())
        .bind(binding_id)
        .bind(&self.checked.listing_digest)
        .bind(self.checked.package.listing.as_ref().map(sqlx::types::Json))
        .bind(&self.checked.content_digest)
        .fetch_one(conn)
        .await?)
    }

    async fn insert_version(
        &self,
        conn: &mut PgConnection,
        pkg: &PackageRow,
        path: &str,
        listing_revision: i32,
        now: DateTime<Utc>,
    ) -> Result<VersionRow> {
        let facts = &self.checked.package;
        let source = self.input.provenance.as_ref();
        let (approval, reviewed_by, reviewed_at) = decide_approval(
            self.user,
            &pkg.versions,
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
               "Readme", "SkillsJson", "SourceBranch", "SourceCommit", "SourcePath", "SourceRepoUrl",
               "ContentDigest", "ListingDigest", "ListingJson", "ListingRevision",
               "SourceRoot", "RunUrl", "ProvenanceMode"
           ) VALUES (
               $1, $2, $3, $4, $5,
               $6, $7, $8, $9, $10,
               false, $11, $12, NULL, NULL,
               $13, $14, NULL, $15, $16,
               $17, $18, $19, $20, $21, $22,
               $23, $24, $25, $26,
               $27, $28, $29
           )
           RETURNING *"#,
        )
        .bind(pkg.id)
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
        .bind(&self.checked.content_digest)
        .bind(&self.checked.listing_digest)
        .bind(facts.listing.as_ref().map(sqlx::types::Json))
        .bind(listing_revision)
        .bind(clip_opt(source.and_then(|s| s.source_root.as_deref()), 256))
        .bind(clip_opt(source.and_then(|s| s.run_url.as_deref()), 512))
        .bind(
            source
                .and_then(|s| s.provenance_mode.as_deref())
                .unwrap_or("claimed"),
        )
        .fetch_one(conn)
        .await?)
    }

    async fn update_listing(
        &self,
        conn: &mut PgConnection,
        pkg: &mut PackageRow,
        version: &VersionRow,
    ) -> Result<()> {
        (pkg.name, pkg.description, pkg.tags) = compute_listing(pkg, version);
        let dep = self.checked.package.deprecated.as_ref();
        let binding_id = self
            .input
            .provenance
            .as_ref()
            .and_then(|p| p.binding_id)
            .or(pkg.source_binding_id);
        sqlx::query(
            r#"UPDATE "Packages"
               SET "Name" = $1, "Description" = $2, "Tags" = $3, "UpdatedAt" = $4,
                   "ManagedByGit" = $5,
                   "SourceBindingId" = $6,
                   "ListingRevision" = $7,
                   "ListingDigest" = $8,
                   "ListingJson" = $9,
                   "ContentDigest" = $10,
                   "DeprecatedAt" = CASE WHEN $11 THEN COALESCE("DeprecatedAt", $4) ELSE "DeprecatedAt" END,
                   "DeprecatedReplacedBy" = CASE WHEN $11 THEN $12 ELSE "DeprecatedReplacedBy" END,
                   "DeprecationMessage" = CASE WHEN $11 THEN $13 ELSE "DeprecationMessage" END
               WHERE "Id" = $14"#,
        )
        .bind(&pkg.name)
        .bind(&pkg.description)
        .bind(&pkg.tags)
        .bind(version.published_at)
        .bind(self.input.provenance.is_some())
        .bind(binding_id)
        .bind(version.listing_revision)
        .bind(&self.checked.listing_digest)
        .bind(self.checked.package.listing.as_ref().map(sqlx::types::Json))
        .bind(&self.checked.content_digest)
        .bind(dep.is_some())
        .bind(clip_opt(dep.and_then(|d| d.replaced_by.as_deref()), 81))
        .bind(clip_opt(dep.and_then(|d| d.message.as_deref()), 1024))
        .bind(pkg.id)
        .execute(conn)
        .await?;
        Ok(())
    }

    async fn record_publish(
        &self,
        conn: &mut PgConnection,
        version: &VersionRow,
        is_new_pkg: bool,
    ) -> Result<()> {
        if self.input.visibility.is_some() || !self.input.groups.is_empty() {
            crate::access::rules::apply_publish_access(
                conn,
                &self.canonical_id,
                self.input.visibility.map(Visibility::as_db),
                &self.input.groups,
                &self.user.account,
            )
            .await?;
        } else if is_new_pkg {
            // If this is a brand-new package created under a registered CI binding,
            // apply the binding's defaultVisibility (defaults to team-private).
            if let Some(binding_id) = self.input.provenance.as_ref().and_then(|p| p.binding_id) {
                let default_vis: Option<String> = sqlx::query_scalar(
                    r#"SELECT "DefaultVisibility" FROM "RepoBindings" WHERE "Id" = $1"#,
                )
                .bind(binding_id)
                .fetch_optional(&mut *conn)
                .await?;
                if let Some(vis) = default_vis {
                    crate::access::apply_visibility(
                        conn,
                        &self.canonical_id,
                        &vis,
                        &self.user.account,
                    )
                    .await?;
                }
            }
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
}

/// Enforces one source of truth per package:
/// - Direct publishes cannot overwrite Git-managed items (pointing at the owning Git source).
/// - Git publishes cannot silently hijack directly-managed or detached items (require owner adoption).
/// - Git publishes from a different repo or source root collide and are refused.
fn check_source_control(pkg: &PackageRow, provenance: Option<&Provenance>) -> Result<()> {
    let live = pkg.latest_version();
    match provenance {
        None => {
            if pkg.managed_by_git {
                let mut err = Error::conflict(format!(
                    "{} is published from Git, so it changes there. Edit the repository, or have an owner detach it from Git first.",
                    pkg.name
                ))
                .with("managedByGit", true);
                if let Some(v) = live {
                    if let Some(url) = &v.source_repo_url {
                        err = err.with("sourceRepoUrl", url);
                    }
                    if let Some(branch) = &v.source_branch {
                        err = err.with("sourceBranch", branch);
                    }
                    if let Some(path) = &v.source_path {
                        err = err.with("sourcePath", path);
                    }
                    if let Some(commit) = &v.source_commit {
                        err = err.with("sourceCommit", commit);
                    }
                }
                return Err(err);
            }
        }
        Some(incoming) => {
            if !pkg.managed_by_git {
                let reason = if pkg.detached_at.is_some() {
                    format!(
                        "{}/{} was detached from Git and is now directly managed. An owner has to move it back to Git on its page before CI can publish it.",
                        pkg.namespace, pkg.package_id
                    )
                } else {
                    format!(
                        "{}/{} is directly managed, so CI can't publish it. An owner has to move it to Git on its page first.",
                        pkg.namespace, pkg.package_id
                    )
                };
                return Err(Error::conflict(reason).with("adoptionRequired", true).with(
                    "adoptEndpoint",
                    format!(
                        "/api/v2/packages/{}/{}/adopt-git",
                        pkg.namespace, pkg.package_id
                    ),
                ));
            }
            if let (Some(existing_bid), Some(incoming_bid)) =
                (pkg.source_binding_id, incoming.binding_id)
            {
                if existing_bid != incoming_bid {
                    return Err(Error::conflict(format!(
                        "{}/{} is bound to a different CI repository binding ({existing_bid}). Owner approval is required to rebind it.",
                        pkg.namespace, pkg.package_id
                    ))
                    .with("sourceCollision", true));
                }
            }
            if let Some(v) = live {
                if let (Some(existing_url), Some(incoming_url)) = (
                    v.source_repo_url.as_deref(),
                    incoming.source_repo_url.as_deref(),
                ) {
                    if normalize_repo_url(existing_url) != normalize_repo_url(incoming_url) {
                        let mut err = Error::conflict(format!(
                            "{}/{} is already managed by a different Git repository ({existing_url}).",
                            pkg.namespace, pkg.package_id
                        ))
                        .with("sourceCollision", true)
                        .with("sourceRepoUrl", existing_url);
                        if let Some(branch) = &v.source_branch {
                            err = err.with("sourceBranch", branch);
                        }
                        if let Some(path) = &v.source_path {
                            err = err.with("sourcePath", path);
                        }
                        return Err(err);
                    }
                }
                let existing_root = normalize_source_root(v.source_root.as_deref())
                    .unwrap_or_else(|_| ".".to_string());
                let incoming_root = normalize_source_root(incoming.source_root.as_deref())
                    .unwrap_or_else(|_| ".".to_string());
                if v.source_root.is_some() && !existing_root.eq_ignore_ascii_case(&incoming_root) {
                    return Err(Error::conflict(format!(
                        "{}/{} is managed from source root `{existing_root}`, not `{incoming_root}`.",
                        pkg.namespace, pkg.package_id
                    ))
                    .with("sourceCollision", true)
                    .with("sourceRoot", existing_root));
                }
            }
        }
    }
    Ok(())
}

/// The access rules as they will be once this publish has applied its visibility and groups.
pub(super) async fn rules_after_publish(
    state: &AppState,
    ns: &str,
    package_id: &str,
    requested_visibility: Option<Visibility>,
    requested_groups: &[String],
) -> Result<std::collections::HashMap<String, crate::access::Rule>> {
    let mut rules = crate::access::load_rules(&state.db).await?;
    if requested_visibility.is_some() || !requested_groups.is_empty() {
        rules
            .entry(format!("{ns}/{package_id}"))
            .and_modify(|r| {
                if let Some(vis) = requested_visibility {
                    r.visibility = vis;
                }
                r.groups.extend(requested_groups.iter().cloned());
            })
            .or_insert(crate::access::Rule {
                visibility: requested_visibility.unwrap_or(Visibility::Private),
                user_ids: Vec::new(),
                teams: Vec::new(),
                groups: requested_groups.to_vec(),
            });
    }
    Ok(rules)
}

async fn determine_audience_floor(
    state: &AppState,
    ns: &str,
    package_id: &str,
    requested_visibility: Option<Visibility>,
    requested_groups: &[String],
    existing: Option<&PackageRow>,
) -> Result<AudienceFloor> {
    if ns == OFFICIAL_NAMESPACE || existing.is_some_and(|p| p.official_override) {
        return Ok(AudienceFloor::Official);
    }
    let kind: Option<String> =
        sqlx::query_scalar(r#"SELECT "Kind" FROM "Publishers" WHERE "Namespace" = $1"#)
            .bind(ns)
            .fetch_optional(&state.db)
            .await?;
    if kind.as_deref() == Some("Team") {
        return Ok(AudienceFloor::Shared);
    }
    let rules = rules_after_publish(
        state,
        ns,
        package_id,
        requested_visibility,
        requested_groups,
    )
    .await?;
    let (is_private, lists) = crate::access::effective(&rules, ns, Some(package_id));
    let personal_only = is_private
        && lists
            .iter()
            .all(|r| r.user_ids.is_empty() && r.teams.is_empty() && r.groups.is_empty());
    if personal_only {
        Ok(AudienceFloor::Personal)
    } else {
        Ok(AudienceFloor::Shared)
    }
}

fn review_warnings(pkg: &PackageRow, new_version: &VersionRow) -> Vec<String> {
    if new_version.mcp_approval != APPROVAL_PENDING {
        Vec::new()
    } else if let Some(rev) = pkg.reviewed_version() {
        vec![format!(
            "Everyone keeps getting {} {} until an admin approves the MCP servers in {}.",
            pkg.name, rev.version, new_version.version
        )]
    } else {
        vec![format!(
            "Nobody can install {} until an admin approves its MCP servers.",
            pkg.name
        )]
    }
}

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
                    v.mcp_servers_json.as_ref(),
                )) == spec
        })
        .max_by_key(|v| v.semver());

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
    warnings: Vec<String>,
    allowed_domains: &[String],
) -> PublishedVersion {
    let servers = McpServerFacts::from_json(ver.mcp_servers_json.as_ref());
    PublishedVersion {
        id: pkg.canonical_id(),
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
        warnings,
        listing_revision: pkg.listing_revision,
        content_digest: ver
            .content_digest
            .clone()
            .or_else(|| pkg.content_digest.clone()),
        listing_digest: ver
            .listing_digest
            .clone()
            .or_else(|| pkg.listing_digest.clone()),
        metadata_only: None,
    }
}

fn version_conflict(message: &str, versions: &[VersionRow]) -> Error {
    let next = SemVer::next_patch_from(versions.iter().map(|v| v.version.as_str())).to_string();
    Error::conflict(format!("{message} Publish {next} or later.")).with("suggestedVersion", next)
}
