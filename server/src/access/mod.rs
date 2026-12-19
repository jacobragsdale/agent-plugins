mod bundles;
mod catalog;
pub(crate) mod rules;
mod teams;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use agent_plugins_package::manifest::{validate_package_id, validate_source_id};
use agent_plugins_package::wire;
use axum::routing::{delete, get, put};
use axum::Router;
use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use crate::{AppState, Config, Error, Identity, Result};

pub use rules::{apply_visibility, needs_review};

pub const OFFICIAL_NAMESPACE: &str = "official";
pub const MAX_ENTRIES: usize = 200;
pub const MAX_ENTRY_LENGTH: usize = 256;

/// Visibility on the wire (`"inherit"`, `"public"`, `"private"`); stored in Postgres as PascalCase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    Inherit,
    Public,
    Private,
}

impl Visibility {
    pub(crate) fn from_db(value: &str) -> Self {
        if value.eq_ignore_ascii_case("private") {
            Self::Private
        } else if value.eq_ignore_ascii_case("public") {
            Self::Public
        } else {
            Self::Inherit
        }
    }

    pub(crate) fn parse_input(value: &str) -> Result<Self> {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("inherit") {
            Ok(Self::Inherit)
        } else if trimmed.eq_ignore_ascii_case("public") {
            Ok(Self::Public)
        } else if trimmed.eq_ignore_ascii_case("private") {
            Ok(Self::Private)
        } else {
            Err(Error::invalid(format!(
                "Visibility must be inherit, public, or private, not {trimmed}."
            )))
        }
    }

    pub(crate) fn as_db(self) -> &'static str {
        match self {
            Self::Inherit => "Inherit",
            Self::Public => "Public",
            Self::Private => "Private",
        }
    }

    pub(crate) fn as_wire(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Public => "public",
            Self::Private => "private",
        }
    }
}

/// Stored access rule with resolved user ids.
#[derive(Clone, Debug)]
pub(crate) struct Rule {
    pub visibility: Visibility,
    pub user_ids: Vec<i32>,
    pub teams: Vec<String>,
    pub groups: Vec<String>,
}

/// Package row together with its versions.
#[derive(Clone, Debug)]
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
    pub official_override: bool,
    pub deprecated_at: Option<DateTime<Utc>>,
    pub deprecated_replaced_by: Option<String>,
    pub deprecation_message: Option<String>,
    pub listing_revision: i32,
    pub listing_digest: Option<String>,
    pub listing_json: Option<serde_json::Value>,
    pub content_digest: Option<String>,
    pub versions: Vec<VersionRow>,
}

impl PackageRow {
    pub(crate) fn canonical_id(&self) -> String {
        format!("{}/{}", self.namespace, self.package_id)
    }
}

/// Package version row.
#[derive(Clone, Debug)]
pub(crate) struct VersionRow {
    pub id: i32,
    pub version: String,
    pub storage_path: String,
    pub archive_digest: String,
    pub size_bytes: i64,
    pub component_kinds: Vec<String>,
    pub published_by: String,
    pub published_at: DateTime<Utc>,
    pub changelog: Option<String>,
    pub yanked: bool,
    pub mcp_servers_json: Option<serde_json::Value>,
    pub skills_json: Option<serde_json::Value>,
    pub mcp_approval: String,
    pub mcp_review_note: Option<String>,
    pub purged_at: Option<DateTime<Utc>>,
    pub readme: Option<String>,
    pub source_repo_url: Option<String>,
    pub source_branch: Option<String>,
    pub source_path: Option<String>,
    pub source_commit: Option<String>,
    pub managed_by_git: bool,
    pub content_digest: Option<String>,
    pub listing_digest: Option<String>,
    pub listing_json: Option<serde_json::Value>,
    pub listing_revision: i32,
    pub source_root: Option<String>,
    pub run_url: Option<String>,
    pub provenance_mode: String,
}

/// Publisher row with optional personal owner account.
#[derive(Clone, Debug)]
pub(crate) struct PublisherInfo {
    pub display_name: String,
    pub kind: String,
    pub starter_kit_namespace: Option<String>,
    pub starter_kit_bundle_id: Option<String>,
    pub owner_account: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct SkillFacts {
    pub name: Option<String>,
    pub description: Option<String>,
    pub path: Option<String>,
    pub has_scripts: Option<bool>,
    pub listing: Option<agent_plugins_package::listing::NormalizedListing>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PersonView {
    pub account: String,
    pub display_name: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeamRef {
    pub namespace: String,
    pub display_name: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PublisherView {
    pub account: String,
    pub display_name: String,
}

/// Caller-scoped snapshot of visibility rules and bundle grants for a single request.
#[derive(Clone)]
pub struct View {
    pub(crate) state: AppState,
    pub(crate) user: Identity,
    pub(crate) rules: HashMap<String, Rule>,
    pub(crate) granted: HashMap<String, bool>,
    pub(crate) token_bundle_members: Option<HashSet<String>>,
}

impl View {
    /// Loads visibility rules, bundle grants, and scoped-token membership once for this request.
    pub async fn load(state: &AppState, user: &Identity) -> Result<Self> {
        let rules = load_rules(&state.db).await?;
        let plain = Self {
            state: state.clone(),
            user: user.clone(),
            rules: rules.clone(),
            granted: HashMap::new(),
            token_bundle_members: None,
        };

        let granting_bundles: Vec<(String, String, Vec<String>)> = sqlx::query_as(
            r#"SELECT "Namespace", "BundleId", "Members" FROM "Bundles" WHERE "GrantTeamItems" = true"#,
        )
        .fetch_all(&state.db)
        .await?;

        let mut granted: HashMap<String, bool> = HashMap::new();
        for (b_ns, b_id, members) in granting_bundles {
            if !plain.can_see_bundle(&b_ns, &b_id) {
                continue;
            }
            let review = rule_needs_review(&rules, &b_ns, Some(&b_id));
            let prefix = format!("{b_ns}/");
            for member in members.into_iter().filter(|m| m.starts_with(&prefix)) {
                granted
                    .entry(member)
                    .and_modify(|other| *other = *other && review)
                    .or_insert(review);
            }
        }

        let token_bundle_members =
            if let Some(scoped) = user.token.as_ref().and_then(|t| t.bundle.as_deref()) {
                let (b_ns, b_id) = split(scoped);
                let members: Option<Vec<String>> = if let Some(b_id) = b_id {
                    sqlx::query_scalar(
                    r#"SELECT "Members" FROM "Bundles" WHERE "Namespace" = $1 AND "BundleId" = $2"#,
                )
                .bind(b_ns)
                .bind(b_id)
                .fetch_optional(&state.db)
                .await?
                } else {
                    None
                };
                Some(members.unwrap_or_default().into_iter().collect())
            } else {
                None
            };

        Ok(Self {
            state: state.clone(),
            user: user.clone(),
            rules,
            granted,
            token_bundle_members,
        })
    }

    /// Returns the caller-filtered V2 catalog document.
    pub async fn catalog(&self) -> Result<wire::Catalog> {
        catalog::build_catalog(self).await
    }

    /// Returns caller-filtered package detail including visible versions.
    pub async fn detail(&self, ns: &str, id: &str) -> Result<serde_json::Value> {
        catalog::build_detail(self, ns, id).await
    }

    /// Whether the caller may see the bundle, respecting bundle-scoped tokens.
    pub fn can_see_bundle(&self, ns: &str, id: &str) -> bool {
        if let Some(only) = self.user.token.as_ref().and_then(|t| t.bundle.as_deref()) {
            let canonical = format!("{ns}/{id}");
            if only != canonical {
                return false;
            }
        }
        self.can_see(ns, Some(id))
    }

    /// Verifies the caller may download/read `ns/id` at `version` and returns `(StoragePath, ArchiveDigest)`.
    pub async fn readable(&self, ns: &str, id: &str, version: &str) -> Result<(String, String)> {
        let (package, _) = self.visible_package(ns, id).await?;
        let found = package.versions.iter().find(|v| v.version == version);
        let insider = self.user.insider(ns);
        let Some(ver) = found else {
            return Err(Error::not_found(&format!("{ns}/{id} {version}")));
        };
        if ver.purged_at.is_some() || !(insider || (!ver.yanked && package.revoked_at.is_none())) {
            return Err(Error::not_found(&format!("{ns}/{id} {version}")));
        }
        if !insider
            && matches!(ver.mcp_approval.as_str(), "Pending" | "Rejected")
            && self.review_applies(&package.namespace, &package.package_id) != Some(false)
        {
            return Err(Error::forbidden(format!(
                "The MCP servers in {} {} wait for an admin's review before they reach everyone. Install the version the catalog lists.",
                package.name, ver.version
            )));
        }
        Ok((ver.storage_path.clone(), ver.archive_digest.clone()))
    }

    /// Whether the caller may see a namespace, package, or bundle by its access rules alone.
    pub(crate) fn can_see(&self, ns: &str, id: Option<&str>) -> bool {
        if self.user.insider(ns) {
            return true;
        }
        let (is_private, lists) = effective(&self.rules, ns, id);
        !is_private || lists.iter().any(|rule| self.listed(rule))
    }

    /// Whether this caller reaches the package only through an audience requiring MCP review;
    /// `None` when no rule or bundle grant lets them see it.
    pub(crate) fn review_applies(&self, ns: &str, package_id: &str) -> Option<bool> {
        if self.user.insider(ns) {
            return Some(false);
        }
        let by_rule = self.can_see(ns, Some(package_id));
        let canonical = format!("{ns}/{package_id}");
        let by_grant = self.granted.get(&canonical).copied();
        if !by_rule && by_grant.is_none() {
            return None;
        }
        let rule_needs = !by_rule || rule_needs_review(&self.rules, ns, Some(package_id));
        let grant_needs = by_grant.unwrap_or(true);
        Some(rule_needs && grant_needs)
    }

    /// The version of `package` this caller installs, or `None` when hidden/revoked/unreviewed.
    pub(crate) fn live<'a>(&self, package: &'a PackageRow) -> Option<&'a VersionRow> {
        if package.revoked_at.is_some() {
            return None;
        }
        let canonical = package.canonical_id();
        if let Some(members) = &self.token_bundle_members {
            if !members.contains(&canonical) {
                return None;
            }
        }
        if self.user.insider(&package.namespace) {
            return latest_version(package);
        }
        match self.review_applies(&package.namespace, &package.package_id) {
            None => None,
            Some(true) => reviewed_version(package),
            Some(false) => latest_version(package),
        }
    }

    /// Visible only because a share list or bundle grant names the caller (not an insider and private).
    pub(crate) fn shared_with_you(&self, ns: &str, id: Option<&str>) -> bool {
        if self.user.insider(ns) {
            return false;
        }
        let (is_private, lists) = effective(&self.rules, ns, id);
        is_private
            && (lists.iter().any(|rule| self.listed(rule))
                || id.is_some_and(|i| self.granted.contains_key(&format!("{ns}/{i}"))))
    }

    fn listed(&self, rule: &Rule) -> bool {
        self.user
            .user_id
            .is_some_and(|uid| rule.user_ids.contains(&uid))
            || rule.teams.iter().any(|team| self.user.in_team(team))
            || rule.groups.iter().any(|group| self.user.in_group(group))
    }

    /// Loads one package (with all versions) and checks caller visibility.
    pub(crate) async fn visible_package(
        &self,
        ns: &str,
        package_id: &str,
    ) -> Result<(PackageRow, Option<VersionRow>)> {
        let Some(package) = load_one_package(&self.state.db, ns, package_id).await? else {
            return Err(Error::not_found(&format!("The package {ns}/{package_id}")));
        };
        let canonical = package.canonical_id();
        if self
            .token_bundle_members
            .as_ref()
            .is_some_and(|members| !members.contains(&canonical))
        {
            return Err(Error::not_found(&format!("The package {ns}/{package_id}")));
        }
        let live = self.live(&package).cloned();
        if live.is_some() || self.user.insider(ns) {
            Ok((package, live))
        } else {
            Err(Error::not_found(&format!("The package {ns}/{package_id}")))
        }
    }

    /// Canonical IDs of every live package the caller may currently install.
    pub(crate) async fn visible_ids(&self) -> Result<HashSet<String>> {
        let packages = load_catalog_packages(&self.state.db).await?;
        Ok(packages
            .iter()
            .filter(|package| self.live(package).is_some())
            .map(PackageRow::canonical_id)
            .collect())
    }
}

/// Mounts all access, catalog, detail, team, directory, and bundle routes relative to `/api/v2`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/catalog",
            get(catalog::get_catalog).layer(tower_http::compression::CompressionLayer::new()),
        )
        .route("/search", get(catalog::get_search))
        .route("/recommendations", get(catalog::get_recommendations))
        .route("/mine", get(catalog::get_mine))
        .route("/packages/{ns}/{packageId}", get(catalog::get_package))
        .route("/access/{ns}", get(rules::get_space).put(rules::set_space))
        .route(
            "/access/{ns}/{id}",
            get(rules::get_item).put(rules::set_item),
        )
        .route("/teams", get(teams::list).post(teams::create))
        .route(
            "/teams/{ns}",
            get(teams::get).put(teams::rename).delete(teams::delete),
        )
        .route(
            "/teams/{ns}/members",
            put(teams::set_member).delete(teams::remove_member),
        )
        .route("/teams/{ns}/groups", put(teams::set_group))
        .route("/teams/{ns}/groups/{group}", delete(teams::remove_group))
        .route("/teams/{ns}/starter-kit", put(teams::set_starter_kit))
        .route(
            "/teams/{ns}/oidc-publishers",
            put(teams::add_oidc_publisher).delete(teams::remove_oidc_publisher),
        )
        .route("/directory", get(teams::directory))
        .route(
            "/bundles/{ns}/{id}",
            get(bundles::get).put(bundles::save).delete(bundles::delete),
        )
        .route(
            "/bundles/{ns}/{id}/access-check",
            get(bundles::access_check),
        )
}

/// Distinct install counts (all time) and active user counts (30-day heartbeats) per canonical package ID.
pub async fn counts(db: &PgPool) -> Result<HashMap<String, (u64, u64)>> {
    let installs: Vec<(String, i64)> = sqlx::query_as(
        r#"SELECT "PackageId", COUNT(DISTINCT "UserId")::bigint
           FROM "Events"
           WHERE "Kind" = 'install' AND "PackageId" IS NOT NULL
           GROUP BY "PackageId""#,
    )
    .fetch_all(db)
    .await?;

    let mut result: HashMap<String, (u64, u64)> = HashMap::new();
    for (id, count) in installs {
        result.insert(id, (count.max(0) as u64, 0));
    }
    for (id, count) in active_counts(db).await? {
        result
            .entry(id)
            .and_modify(|entry| entry.1 = count.max(0) as u64)
            .or_insert((0, count.max(0) as u64));
    }
    Ok(result)
}

pub(crate) async fn active_counts(db: &PgPool) -> Result<Vec<(String, i64)>> {
    Ok(sqlx::query_as(
        r#"SELECT pkg, COUNT(DISTINCT "UserId")::bigint
           FROM "Heartbeats" CROSS JOIN LATERAL unnest("Installed") AS pkg
           WHERE "OccurredAt" >= now() - interval '30 days'
           GROUP BY pkg"#,
    )
    .fetch_all(db)
    .await?)
}

/// Namespaces that have at least one AD/Entra group binding in `"TeamGroupBindings"` ("directory linked").
pub(crate) async fn load_directory_linked_teams(db: &PgPool) -> Result<HashSet<String>> {
    let rows: Vec<String> =
        sqlx::query_scalar(r#"SELECT DISTINCT "Namespace" FROM "TeamGroupBindings""#)
            .fetch_all(db)
            .await?;
    Ok(rows.into_iter().collect())
}

/// Namespaces with an active independent admin verification record in `"Publishers"`.
pub(crate) async fn load_verified_teams(db: &PgPool) -> Result<HashSet<String>> {
    let rows: Vec<String> = sqlx::query_scalar(
        r#"SELECT "Namespace"
           FROM "Publishers"
           WHERE "AdminVerifiedAt" IS NOT NULL
             AND ("AdminVerificationExpiresAt" IS NULL OR "AdminVerificationExpiresAt" > now())"#,
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().collect())
}

/// Distinct active users in the caller's department per package (30-day heartbeats),
/// strictly filtered to counts >= `PEER_PRIVACY_FLOOR` (5).
pub(crate) async fn peer_counts_for_department(
    db: &PgPool,
    department: Option<&str>,
) -> Result<HashMap<String, u64>> {
    let Some(dept) = department.map(str::trim).filter(|d| !d.is_empty()) else {
        return Ok(HashMap::new());
    };
    let floor = agent_plugins_package::search::PEER_PRIVACY_FLOOR;
    let rows: Vec<(String, i64)> = sqlx::query_as(
        r#"SELECT pkg, COUNT(DISTINCT h."UserId")::bigint AS cnt
           FROM "Heartbeats" h
           JOIN "Users" u ON u."Id" = h."UserId"
           CROSS JOIN LATERAL unnest(h."Installed") AS pkg
           WHERE h."OccurredAt" >= now() - interval '30 days'
             AND u."Department" IS NOT NULL
             AND lower(u."Department") = lower($1)
           GROUP BY pkg
           HAVING COUNT(DISTINCT h."UserId") >= $2"#,
    )
    .bind(dept)
    .bind(floor as i64)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(pkg, cnt)| {
            let n = cnt.max(0) as u64;
            (n >= floor).then_some((pkg, n))
        })
        .collect())
}

/// Loads every access rule, overriding blocked personal publishers' namespaces and items to empty private rules.
pub(crate) async fn load_rules(db: &PgPool) -> Result<HashMap<String, Rule>> {
    let stored: Vec<(String, String, Vec<String>, Vec<String>)> =
        sqlx::query_as(r#"SELECT "Target", "Visibility", "Teams", "Groups" FROM "AccessRules""#)
            .fetch_all(db)
            .await?;

    let listed: Vec<(String, i32)> =
        sqlx::query_as(r#"SELECT "Target", "UserId" FROM "AccessRuleUsers""#)
            .fetch_all(db)
            .await?;

    let mut users_by_target: HashMap<String, Vec<i32>> = HashMap::new();
    for (target, user_id) in listed {
        users_by_target.entry(target).or_default().push(user_id);
    }

    let mut rules: HashMap<String, Rule> = HashMap::with_capacity(stored.len());
    for (target, visibility, teams, groups) in stored {
        let user_ids = users_by_target.remove(&target).unwrap_or_default();
        rules.insert(
            target,
            Rule {
                visibility: Visibility::from_db(&visibility),
                user_ids,
                teams,
                groups,
            },
        );
    }

    let hidden: Vec<String> = sqlx::query_scalar(
        r#"SELECT p."Namespace"
           FROM "Publishers" p
           WHERE p."Kind" = 'Personal'
             AND EXISTS (SELECT 1 FROM "Blocks" b WHERE b."UserId" = p."OwnerUserId")"#,
    )
    .fetch_all(db)
    .await?;

    for ns in hidden {
        let prefix = format!("{ns}/");
        let mut targets: Vec<String> = rules
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect();
        targets.push(ns);
        for target in targets {
            rules.insert(
                target,
                Rule {
                    visibility: Visibility::Private,
                    user_ids: Vec::new(),
                    teams: Vec::new(),
                    groups: Vec::new(),
                },
            );
        }
    }

    Ok(rules)
}

/// Whether `ns` or `ns/id` is effectively private, and the rules whose share lists apply.
pub(crate) fn effective<'a>(
    rules: &'a HashMap<String, Rule>,
    ns: &str,
    id: Option<&str>,
) -> (bool, Vec<&'a Rule>) {
    let space = rules.get(ns);
    let Some(id) = id else {
        let is_private = space.is_some_and(|rule| rule.visibility == Visibility::Private);
        return (is_private, space.into_iter().collect());
    };

    let own = rules.get(&format!("{ns}/{id}"));
    match own {
        Some(rule) if matches!(rule.visibility, Visibility::Public | Visibility::Private) => {
            (rule.visibility == Visibility::Private, vec![rule])
        }
        _ => {
            let is_private = space.is_some_and(|rule| rule.visibility == Visibility::Private);
            let mut lists = Vec::new();
            if let Some(s) = space {
                lists.push(s);
            }
            if let Some(o) = own {
                lists.push(o);
            }
            (is_private, lists)
        }
    }
}

/// Whether MCP review applies to `ns` or `ns/id`: public, or private shared with any AD group.
pub(crate) fn rule_needs_review(rules: &HashMap<String, Rule>, ns: &str, id: Option<&str>) -> bool {
    let (is_private, lists) = effective(rules, ns, id);
    !is_private || lists.iter().any(|rule| !rule.groups.is_empty())
}

/// Splits `"ns/id"` into `("ns", Some("id"))`, or `"ns"` into `("ns", None)`.
pub(crate) fn split(target: &str) -> (&str, Option<&str>) {
    match target.split_once('/') {
        Some((ns, id)) => (ns, Some(id)),
        None => (target, None),
    }
}

pub(crate) fn valid_namespace(ns: &str) -> bool {
    validate_source_id(ns).is_ok()
}

pub(crate) fn valid_package_id(id: &str) -> bool {
    validate_package_id(id, "package").is_ok()
}

pub(crate) fn parse_semver(text: &str) -> (u64, u64, u64) {
    let mut parts = text.trim().split('.');
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

pub(crate) fn latest_version(package: &PackageRow) -> Option<&VersionRow> {
    if package.revoked_at.is_some() {
        return None;
    }
    package
        .versions
        .iter()
        .filter(|v| !v.yanked && v.purged_at.is_none())
        .max_by_key(|v| parse_semver(&v.version))
}

pub(crate) fn reviewed_version(package: &PackageRow) -> Option<&VersionRow> {
    if package.revoked_at.is_some() {
        return None;
    }
    package
        .versions
        .iter()
        .filter(|v| {
            !v.yanked
                && v.purged_at.is_none()
                && matches!(v.mcp_approval.as_str(), "NotRequired" | "Approved")
        })
        .max_by_key(|v| parse_semver(&v.version))
}

pub(crate) use crate::publish::model::approval_text;

pub(crate) fn parse_skills(json: Option<&serde_json::Value>) -> Vec<SkillFacts> {
    let Some(value) = json else {
        return Vec::new();
    };
    serde_json::from_value(value.clone()).unwrap_or_default()
}

pub(crate) fn parse_mcp_servers(json: Option<&serde_json::Value>) -> Vec<wire::McpServerFacts> {
    let Some(value) = json else {
        return Vec::new();
    };
    let mut servers: Vec<wire::McpServerFacts> =
        serde_json::from_value(value.clone()).unwrap_or_default();
    for server in &mut servers {
        server.remote = matches!(server.transport.as_str(), "streamable-http" | "sse");
    }
    servers
}

pub(crate) fn trust_tier(servers: &[wire::McpServerFacts], config: &Config) -> Option<String> {
    if servers.is_empty() {
        return None;
    }
    if servers.iter().any(|s| !s.remote) {
        return Some("local".to_string());
    }
    let allowed = config.list("Mcp__AllowedRemoteDomains");
    if servers
        .iter()
        .all(|s| is_internal_remote(s.url.as_deref(), &allowed))
    {
        Some("internal-remote".to_string())
    } else {
        Some("external-remote".to_string())
    }
}

pub(crate) fn is_internal_remote(url: Option<&str>, allowed_domains: &[String]) -> bool {
    crate::publish::model::is_internal_url(url, allowed_domains)
}

pub(crate) fn lane(ns: &str, publisher: Option<&PublisherInfo>) -> &'static str {
    if ns == OFFICIAL_NAMESPACE {
        "official"
    } else if publisher.is_some_and(|p| p.kind == "Team") {
        "team"
    } else {
        "personal"
    }
}

pub(crate) fn quality_tier(
    ns: &str,
    official_override: bool,
    publisher: Option<&PublisherInfo>,
) -> &'static str {
    if ns == OFFICIAL_NAMESPACE || official_override {
        "official"
    } else if publisher.is_some_and(|p| p.kind == "Team") {
        "team"
    } else {
        "community"
    }
}

pub(crate) fn is_team_verified(tier: &str, ns: &str, verified_teams: &HashSet<String>) -> bool {
    tier == "official" || verified_teams.contains(ns)
}

pub(crate) fn publisher_of(ns: &str, publisher: Option<&PublisherInfo>) -> PublisherView {
    PublisherView {
        account: publisher
            .and_then(|p| p.owner_account.clone())
            .unwrap_or_else(|| ns.to_string()),
        display_name: publisher
            .map(|p| p.display_name.clone())
            .unwrap_or_else(|| ns.to_string()),
    }
}

pub(crate) fn team_name(publisher: Option<&PublisherInfo>) -> Option<String> {
    publisher
        .filter(|p| matches!(p.kind.as_str(), "Team" | "Official"))
        .map(|p| p.display_name.clone())
}

pub(crate) fn format_dt(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

pub(crate) fn min_utc() -> DateTime<Utc> {
    NaiveDate::from_ymd_opt(1, 1, 1)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|dt| DateTime::<Utc>::from_naive_utc_and_offset(dt, Utc))
        .unwrap_or(DateTime::UNIX_EPOCH)
}

pub(crate) fn not_owner(account: &str, ns: &str) -> Error {
    Error::forbidden(format!("{account} does not own the namespace {ns}."))
}

pub(crate) fn account_username(account: &str) -> &str {
    let trimmed = account.trim();
    if let Some((_, user)) = trimmed.rsplit_once('\\') {
        user
    } else if let Some((user, _)) = trimmed.split_once('@') {
        if user.is_empty() {
            trimmed
        } else {
            user
        }
    } else {
        trimmed
    }
}

pub(crate) async fn load_publishers(
    db: &PgPool,
    namespaces: Option<&[String]>,
) -> Result<HashMap<String, PublisherInfo>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        namespace: String,
        display_name: String,
        kind: String,
        starter_kit_namespace: Option<String>,
        starter_kit_bundle_id: Option<String>,
        owner_account: Option<String>,
    }

    let rows: Vec<Row> = if let Some(ns_list) = namespaces {
        sqlx::query_as(
            r#"SELECT p."Namespace" AS namespace, p."DisplayName" AS display_name,
                      p."Kind" AS kind, p."StarterKitNamespace" AS starter_kit_namespace,
                      p."StarterKitBundleId" AS starter_kit_bundle_id,
                      u."Account" AS owner_account
               FROM "Publishers" p
               LEFT JOIN "Users" u ON u."Id" = p."OwnerUserId"
               WHERE p."Namespace" = ANY($1)"#,
        )
        .bind(ns_list)
        .fetch_all(db)
        .await?
    } else {
        sqlx::query_as(
            r#"SELECT p."Namespace" AS namespace, p."DisplayName" AS display_name,
                      p."Kind" AS kind, p."StarterKitNamespace" AS starter_kit_namespace,
                      p."StarterKitBundleId" AS starter_kit_bundle_id,
                      u."Account" AS owner_account
               FROM "Publishers" p
               LEFT JOIN "Users" u ON u."Id" = p."OwnerUserId""#,
        )
        .fetch_all(db)
        .await?
    };

    Ok(rows
        .into_iter()
        .map(|r| {
            let info = PublisherInfo {
                display_name: r.display_name,
                kind: r.kind,
                starter_kit_namespace: r.starter_kit_namespace,
                starter_kit_bundle_id: r.starter_kit_bundle_id,
                owner_account: r.owner_account,
            };
            (r.namespace, info)
        })
        .collect())
}

#[derive(sqlx::FromRow)]
struct RawPackage {
    id: i32,
    namespace: String,
    package_id: String,
    name: String,
    description: String,
    tags: Vec<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
    revoked_by_admin: bool,
    managed_by_git: bool,
    official_override: bool,
    deprecated_at: Option<DateTime<Utc>>,
    deprecated_replaced_by: Option<String>,
    deprecation_message: Option<String>,
    listing_revision: i32,
    listing_digest: Option<String>,
    listing_json: Option<serde_json::Value>,
    content_digest: Option<String>,
}

#[derive(sqlx::FromRow)]
struct RawVersion {
    id: i32,
    package_id: i32,
    version: String,
    storage_path: String,
    archive_digest: String,
    size_bytes: i64,
    component_kinds: Vec<String>,
    published_by: String,
    published_at: DateTime<Utc>,
    changelog: Option<String>,
    yanked: bool,
    mcp_servers_json: Option<serde_json::Value>,
    skills_json: Option<serde_json::Value>,
    mcp_approval: String,
    mcp_review_note: Option<String>,
    purged_at: Option<DateTime<Utc>>,
    readme: Option<String>,
    source_repo_url: Option<String>,
    source_branch: Option<String>,
    source_path: Option<String>,
    source_commit: Option<String>,
    managed_by_git: bool,
    content_digest: Option<String>,
    listing_digest: Option<String>,
    listing_json: Option<serde_json::Value>,
    listing_revision: i32,
    source_root: Option<String>,
    run_url: Option<String>,
    provenance_mode: String,
}

impl From<RawVersion> for VersionRow {
    fn from(v: RawVersion) -> Self {
        Self {
            id: v.id,
            version: v.version,
            storage_path: v.storage_path,
            archive_digest: v.archive_digest,
            size_bytes: v.size_bytes,
            component_kinds: v.component_kinds,
            published_by: v.published_by,
            published_at: v.published_at,
            changelog: v.changelog,
            yanked: v.yanked,
            mcp_servers_json: v.mcp_servers_json,
            skills_json: v.skills_json,
            mcp_approval: v.mcp_approval,
            mcp_review_note: v.mcp_review_note,
            purged_at: v.purged_at,
            readme: v.readme,
            source_repo_url: v.source_repo_url,
            source_branch: v.source_branch,
            source_path: v.source_path,
            source_commit: v.source_commit,
            managed_by_git: v.managed_by_git,
            content_digest: v.content_digest,
            listing_digest: v.listing_digest,
            listing_json: v.listing_json,
            listing_revision: v.listing_revision,
            source_root: v.source_root,
            run_url: v.run_url,
            provenance_mode: v.provenance_mode,
        }
    }
}

/// Loads all packages ordered by `(Namespace, PackageId)` with non-yanked, non-purged versions (no ManifestJson/Readme).
pub(crate) async fn load_catalog_packages(db: &PgPool) -> Result<Vec<PackageRow>> {
    let raw_packages: Vec<RawPackage> = sqlx::query_as(
        r#"SELECT "Id" AS id, "Namespace" AS namespace, "PackageId" AS package_id,
                  "Name" AS name, "Description" AS description, "Tags" AS tags,
                  "CreatedAt" AS created_at, "UpdatedAt" AS updated_at,
                  "RevokedAt" AS revoked_at, "RevokedByAdmin" AS revoked_by_admin,
                  "ManagedByGit" AS managed_by_git, "OfficialOverride" AS official_override,
                  "DeprecatedAt" AS deprecated_at,
                  "DeprecatedReplacedBy" AS deprecated_replaced_by,
                  "DeprecationMessage" AS deprecation_message,
                  "ListingRevision" AS listing_revision,
                  "ListingDigest" AS listing_digest,
                  "ListingJson" AS listing_json,
                  "ContentDigest" AS content_digest
           FROM "Packages"
           ORDER BY "Namespace", "PackageId""#,
    )
    .fetch_all(db)
    .await?;

    let raw_versions: Vec<RawVersion> = sqlx::query_as(
        r#"SELECT "Id" AS id, "PackageId" AS package_id, "Version" AS version,
                  "StoragePath" AS storage_path, "ArchiveDigest" AS archive_digest,
                  "SizeBytes" AS size_bytes, "ComponentKinds" AS component_kinds,
                  "PublishedBy" AS published_by, "PublishedAt" AS published_at,
                  "Changelog" AS changelog, "Yanked" AS yanked,
                  "McpServersJson" AS mcp_servers_json, "SkillsJson" AS skills_json,
                  "McpApproval" AS mcp_approval, NULL::text AS mcp_review_note,
                  "PurgedAt" AS purged_at, NULL::text AS readme,
                  "SourceRepoUrl" AS source_repo_url, "SourceBranch" AS source_branch,
                  "SourcePath" AS source_path, "SourceCommit" AS source_commit,
                  "ManagedByGit" AS managed_by_git,
                  "ContentDigest" AS content_digest, "ListingDigest" AS listing_digest,
                  "ListingJson" AS listing_json, "ListingRevision" AS listing_revision,
                  "SourceRoot" AS source_root, "RunUrl" AS run_url,
                  "ProvenanceMode" AS provenance_mode
           FROM "PackageVersions"
           WHERE NOT "Yanked" AND "PurgedAt" IS NULL"#,
    )
    .fetch_all(db)
    .await?;

    let mut versions_by_pkg: HashMap<i32, Vec<VersionRow>> = HashMap::new();
    for v in raw_versions {
        versions_by_pkg
            .entry(v.package_id)
            .or_default()
            .push(v.into());
    }

    Ok(raw_packages
        .into_iter()
        .map(|p| {
            let versions = versions_by_pkg.remove(&p.id).unwrap_or_default();
            PackageRow {
                id: p.id,
                namespace: p.namespace,
                package_id: p.package_id,
                name: p.name,
                description: p.description,
                tags: p.tags,
                created_at: p.created_at,
                updated_at: p.updated_at,
                revoked_at: p.revoked_at,
                revoked_by_admin: p.revoked_by_admin,
                managed_by_git: p.managed_by_git,
                official_override: p.official_override,
                deprecated_at: p.deprecated_at,
                deprecated_replaced_by: p.deprecated_replaced_by,
                deprecation_message: p.deprecation_message,
                listing_revision: p.listing_revision,
                listing_digest: p.listing_digest,
                listing_json: p.listing_json,
                content_digest: p.content_digest,
                versions,
            }
        })
        .collect())
}

/// Loads a single package and ALL its versions (including yanked/purged/readme/reviewNote).
pub(crate) async fn load_one_package(
    db: &PgPool,
    ns: &str,
    package_id: &str,
) -> Result<Option<PackageRow>> {
    let raw: Option<RawPackage> = sqlx::query_as(
        r#"SELECT "Id" AS id, "Namespace" AS namespace, "PackageId" AS package_id,
                  "Name" AS name, "Description" AS description, "Tags" AS tags,
                  "CreatedAt" AS created_at, "UpdatedAt" AS updated_at,
                  "RevokedAt" AS revoked_at, "RevokedByAdmin" AS revoked_by_admin,
                  "ManagedByGit" AS managed_by_git, "OfficialOverride" AS official_override,
                  "DeprecatedAt" AS deprecated_at,
                  "DeprecatedReplacedBy" AS deprecated_replaced_by,
                  "DeprecationMessage" AS deprecation_message,
                  "ListingRevision" AS listing_revision,
                  "ListingDigest" AS listing_digest,
                  "ListingJson" AS listing_json,
                  "ContentDigest" AS content_digest
           FROM "Packages"
           WHERE "Namespace" = $1 AND "PackageId" = $2"#,
    )
    .bind(ns)
    .bind(package_id)
    .fetch_optional(db)
    .await?;

    let Some(p) = raw else {
        return Ok(None);
    };

    let raw_versions: Vec<RawVersion> = sqlx::query_as(
        r#"SELECT "Id" AS id, "PackageId" AS package_id, "Version" AS version,
                  "StoragePath" AS storage_path, "ArchiveDigest" AS archive_digest,
                  "SizeBytes" AS size_bytes, "ComponentKinds" AS component_kinds,
                  "PublishedBy" AS published_by, "PublishedAt" AS published_at,
                  "Changelog" AS changelog, "Yanked" AS yanked,
                  "McpServersJson" AS mcp_servers_json, "SkillsJson" AS skills_json,
                  "McpApproval" AS mcp_approval, "McpReviewNote" AS mcp_review_note,
                  "PurgedAt" AS purged_at, "Readme" AS readme,
                  "SourceRepoUrl" AS source_repo_url, "SourceBranch" AS source_branch,
                  "SourcePath" AS source_path, "SourceCommit" AS source_commit,
                  "ManagedByGit" AS managed_by_git,
                  "ContentDigest" AS content_digest, "ListingDigest" AS listing_digest,
                  "ListingJson" AS listing_json, "ListingRevision" AS listing_revision,
                  "SourceRoot" AS source_root, "RunUrl" AS run_url,
                  "ProvenanceMode" AS provenance_mode
           FROM "PackageVersions"
           WHERE "PackageId" = $1"#,
    )
    .bind(p.id)
    .fetch_all(db)
    .await?;

    Ok(Some(PackageRow {
        id: p.id,
        namespace: p.namespace,
        package_id: p.package_id,
        name: p.name,
        description: p.description,
        tags: p.tags,
        created_at: p.created_at,
        updated_at: p.updated_at,
        revoked_at: p.revoked_at,
        revoked_by_admin: p.revoked_by_admin,
        managed_by_git: p.managed_by_git,
        official_override: p.official_override,
        deprecated_at: p.deprecated_at,
        deprecated_replaced_by: p.deprecated_replaced_by,
        deprecation_message: p.deprecation_message,
        listing_revision: p.listing_revision,
        listing_digest: p.listing_digest,
        listing_json: p.listing_json,
        content_digest: p.content_digest,
        versions: raw_versions.into_iter().map(Into::into).collect(),
    }))
}
