use super::actions::DiscoveryProfile;
use super::guidance::{
    index_skills, mcp_fingerprint, ordinal_cmp, read_guidance, read_zip_files, verified_files,
    McpServerFacts, SkillFacts,
};
use crate::access::View;
use crate::{AppState, Error, Identity, Result};
use agent_plugins_package::hash::sha256_hex;
use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

const MAX_REVIEW_PREVIEW_BYTES: usize = 256 * 1024;
const MAX_SEARCH_RESULTS: usize = 5;
const MAX_PURPOSE_UTF16_LEN: usize = 180;
const OFFICIAL_NAMESPACE: &str = "official";

const NOISE_WORDS: &[&str] = &[
    "an", "the", "my", "and", "our", "to", "for", "it", "how", "do", "you", "can", "me", "why",
    "with", "are", "what", "is", "did", "in", "of", "on", "this", "please", "help", "show", "find",
    "we",
];

#[derive(Clone, Debug)]
pub(crate) struct DiscoveryPackage {
    pub id: i32,
    pub namespace: String,
    pub package_id: String,
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub deprecated_at: Option<DateTime<Utc>>,
    pub versions: Vec<DiscoveryVersion>,
}

impl DiscoveryPackage {
    pub(crate) fn canonical_id(&self) -> String {
        format!("{}/{}", self.namespace, self.package_id)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct DiscoveryVersion {
    pub id: i32,
    pub version: String,
    pub storage_path: String,
    pub archive_digest: String,
    pub tags: Vec<String>,
    pub yanked: bool,
    pub purged_at: Option<DateTime<Utc>>,
    pub mcp_approval: String,
    pub mcp_servers_json: Option<Value>,
    pub skills_json: Option<Value>,
}

#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    pub package: DiscoveryPackage,
    pub version: DiscoveryVersion,
    pub component: String,
    pub fingerprint: String,
    pub description: String,
    pub skill: Option<SkillFacts>,
    pub source: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CandidateSummary {
    pub id: String,
    pub kind: &'static str,
    pub version: String,
    pub purpose: String,
    pub source: String,
    pub selection: String,
    pub dependency_count: usize,
}

pub(crate) struct ReadRequest<'a> {
    pub id: &'a str,
    pub selection: Option<&'a str>,
    pub reference: Option<&'a str>,
    pub offset: i32,
}

impl Candidate {
    pub(crate) fn id(&self) -> String {
        format!("{}/{}", self.package.canonical_id(), self.component)
    }

    pub(crate) fn kind(&self) -> &'static str {
        if self.skill.is_none() {
            "mcp"
        } else {
            "skill"
        }
    }

    /// A selection identifies immutable bytes bound to the caller. It never grants access to them.
    pub(crate) fn selection(&self, user: &Identity) -> String {
        let payload = format!(
            "{}\n{}\n{}\n{}\n{}\n{}",
            user.subject(),
            self.id(),
            self.kind(),
            self.version.version,
            self.version.archive_digest,
            self.fingerprint
        );
        sha256_hex(payload.as_bytes())
    }

    pub(crate) fn summary(&self, user: &Identity) -> CandidateSummary {
        let purpose = truncate_purpose(&self.description);
        let dependency_count = self
            .skill
            .as_ref()
            .and_then(|skill| skill.depends_on_mcp.as_ref())
            .map_or(0, Vec::len);
        CandidateSummary {
            id: self.id(),
            kind: self.kind(),
            version: self.version.version.clone(),
            purpose,
            source: self.source.clone(),
            selection: self.selection(user),
            dependency_count,
        }
    }
}

fn truncate_purpose(description: &str) -> String {
    if description.encode_utf16().count() <= MAX_PURPOSE_UTF16_LEN {
        return description.to_string();
    }
    let mut out = String::new();
    let mut units = 0usize;
    for ch in description.chars() {
        let next = ch.len_utf16();
        if units + next > MAX_PURPOSE_UTF16_LEN - 1 {
            break;
        }
        out.push(ch);
        units += next;
    }
    out.push('\u{2026}');
    out
}

fn word_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[\p{L}\p{N}]+").expect("valid word regex"))
}

pub(crate) fn tokens(text: &str) -> HashSet<String> {
    let lowered = text.to_lowercase();
    word_regex()
        .find_iter(&lowered)
        .map(|m| m.as_str())
        .filter(|word| word.encode_utf16().count() > 1 && !NOISE_WORDS.contains(word))
        .map(str::to_string)
        .collect()
}

pub(crate) fn score(candidate: &Candidate, query: &HashSet<String>) -> i32 {
    let skill = candidate.skill.as_ref();

    let mut name_parts: Vec<&str> = Vec::new();
    name_parts.push(&candidate.component);
    name_parts.push(&candidate.package.package_id);
    if let Some(aliases) = skill.and_then(|s| s.aliases.as_deref()) {
        name_parts.extend(aliases.iter().map(String::as_str));
    }
    let names = tokens(&name_parts.join(" "));

    let mut keyword_parts: Vec<&str> = Vec::new();
    keyword_parts.push(&candidate.description);
    let tag_slice = skill
        .and_then(|s| s.tags.as_deref())
        .unwrap_or(&candidate.version.tags);
    keyword_parts.extend(tag_slice.iter().map(String::as_str));
    if let Some(examples) = skill.and_then(|s| s.examples.as_deref()) {
        keyword_parts.extend(examples.iter().map(String::as_str));
    }
    let keywords = tokens(&keyword_parts.join(" "));

    let negative: Vec<HashSet<String>> = skill
        .and_then(|s| s.negative_examples.as_deref())
        .unwrap_or(&[])
        .iter()
        .map(|example| tokens(example))
        .filter(|words| !words.is_empty())
        .collect();

    if negative.iter().any(|words| words == query) {
        return 0;
    }

    let mut count = 0usize;
    let mut total = 0i32;
    for word in query {
        let weight = if names.contains(word) {
            5
        } else if keywords.contains(word) {
            3
        } else if word.encode_utf16().count() >= 4
            && keywords.iter().any(|term| term.starts_with(word.as_str()))
        {
            1
        } else {
            0
        };
        if weight > 0 {
            count += 1;
        }
        let penalty = if weight == 0 && negative.iter().any(|words| words.contains(word)) {
            3
        } else {
            0
        };
        total += weight - penalty;
    }

    if count * 3 < query.len() || total < 3 {
        0
    } else {
        total
    }
}

pub(crate) fn eligible(version: &DiscoveryVersion) -> bool {
    !version.yanked
        && version.purged_at.is_none()
        && matches!(version.mcp_approval.as_str(), "Approved" | "NotRequired")
}

pub(crate) fn parse_semver(text: &str) -> (u64, u64, u64) {
    let mut parts = text.trim().split('.');
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

pub(crate) fn components(package: &DiscoveryPackage, version: &DiscoveryVersion) -> Vec<Candidate> {
    let mut out = Vec::new();
    for skill in SkillFacts::from_json(version.skills_json.as_ref()) {
        if !skill.has_scripts && skill.manual == Some(false) {
            if let Some(fingerprint) = skill.fingerprint.as_ref().filter(|fp| fp.len() == 64) {
                let description = skill
                    .description
                    .clone()
                    .unwrap_or_else(|| skill.name.clone());
                let component = skill.name.clone();
                let fingerprint = fingerprint.clone();
                out.push(Candidate {
                    package: package.clone(),
                    version: version.clone(),
                    component,
                    fingerprint,
                    description,
                    skill: Some(skill),
                    source: String::new(),
                });
            }
        }
    }
    for server in McpServerFacts::from_json(version.mcp_servers_json.as_ref()) {
        if server.transport == "streamable-http" {
            let fingerprint = mcp_fingerprint(&server);
            out.push(Candidate {
                package: package.clone(),
                version: version.clone(),
                component: server.name,
                fingerprint,
                description: package.description.clone(),
                skill: None,
                source: String::new(),
            });
        }
    }
    out
}

pub(crate) fn live_version<'a>(
    view: &View,
    user: &Identity,
    package: &'a DiscoveryPackage,
) -> Option<&'a DiscoveryVersion> {
    if package.revoked_at.is_some() {
        return None;
    }
    let canonical = package.canonical_id();
    if let Some(members) = &view.token_bundle_members {
        if !members.contains(&canonical) {
            return None;
        }
    }
    let latest = || {
        package
            .versions
            .iter()
            .filter(|v| !v.yanked && v.purged_at.is_none())
            .max_by_key(|v| parse_semver(&v.version))
    };
    let reviewed = || {
        package
            .versions
            .iter()
            .filter(|v| eligible(v))
            .max_by_key(|v| parse_semver(&v.version))
    };

    if user.insider(&package.namespace) {
        return latest();
    }
    match view.review_applies(&package.namespace, &package.package_id) {
        None => None,
        Some(true) => reviewed(),
        Some(false) => latest(),
    }
}

pub(crate) async fn visible_package(
    state: &AppState,
    view: &View,
    user: &Identity,
    ns: &str,
    package_id: &str,
) -> Result<(DiscoveryPackage, Option<DiscoveryVersion>)> {
    let Some(package) = load_one_package(&state.db, ns, package_id).await? else {
        return Err(Error::not_found(&format!("The package {ns}/{package_id}")));
    };
    let canonical = package.canonical_id();
    if view
        .token_bundle_members
        .as_ref()
        .is_some_and(|members| !members.contains(&canonical))
    {
        return Err(Error::not_found(&format!("The package {ns}/{package_id}")));
    }
    let live = live_version(view, user, &package).cloned();
    if live.is_some() || user.insider(ns) {
        Ok((package, live))
    } else {
        Err(Error::not_found(&format!("The package {ns}/{package_id}")))
    }
}

/// Resolves an explicit endorsement target, backfilling legacy `manual: null` skill metadata from
/// the verified stored archive only when an owner explicitly starts or confirms a review.
pub(crate) async fn review_target(
    state: &AppState,
    user: &Identity,
    id: &str,
) -> Result<Candidate> {
    let parts: Vec<&str> = id.split('/').collect();
    if parts.len() != 3 {
        return Err(Error::invalid("Specify namespace/package/component."));
    }
    let (ns, pkg_id, comp) = (parts[0], parts[1], parts[2]);
    let view = View::load(state, user).await?;
    let (mut package, mut live) = visible_package(state, &view, user, ns, pkg_id).await?;

    if let Some(live_ver) = live.as_mut() {
        let needs_backfill = eligible(live_ver)
            && SkillFacts::from_json(live_ver.skills_json.as_ref())
                .iter()
                .any(|skill| skill.name == comp && skill.manual.is_none());

        if needs_backfill {
            let archive = state.store.get(&live_ver.storage_path).await?;
            if !sha256_hex(&archive).eq_ignore_ascii_case(&live_ver.archive_digest) {
                return Err(Error::conflict("The stored archive could not be verified."));
            }
            let ns_owned = package.namespace.clone();
            let pkg_owned = package.package_id.clone();
            let facts_json =
                crate::blocking(move || backfill_skills(&ns_owned, &pkg_owned, &archive)).await?;

            let updated = sqlx::query(
                r#"UPDATE "PackageVersions"
                   SET "SkillsJson" = $1
                   WHERE "Id" = $2 AND "ArchiveDigest" = $3 AND NOT "Yanked" AND "PurgedAt" IS NULL"#,
            )
            .bind(sqlx::types::Json(&facts_json))
            .bind(live_ver.id)
            .bind(&live_ver.archive_digest)
            .execute(&state.db)
            .await?
            .rows_affected();
            if updated != 1 {
                return Err(Error::conflict("The release changed during inspection."));
            }
            live_ver.skills_json = Some(facts_json.clone());
            if let Some(ver_slot) = package.versions.iter_mut().find(|v| v.id == live_ver.id) {
                ver_slot.skills_json = Some(facts_json);
            }
        }
    }

    if package.deprecated_at.is_none() {
        if let Some(live_ver) = live.as_ref().filter(|v| eligible(v)) {
            let mut matches: Vec<Candidate> = components(&package, live_ver)
                .into_iter()
                .filter(|candidate| candidate.id() == id)
                .collect();
            if matches.len() == 1 {
                return Ok(matches.remove(0));
            }
        }
    }

    Err(Error::invalid(
        "Choose a unique, available guidance skill or approved remote server.",
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InspectPackageOut {
    package_id: String,
    #[serde(default)]
    skills: Vec<SkillFacts>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InspectOut {
    #[serde(default)]
    fatal: Option<String>,
    #[serde(default)]
    errors: Vec<Value>,
    #[serde(default)]
    valid_installs: usize,
    #[serde(default)]
    source_id: Option<String>,
    #[serde(default)]
    packages: Vec<InspectPackageOut>,
}

fn backfill_skills(ns: &str, package_id: &str, archive: &[u8]) -> Result<Value> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source");
    agent_plugins_package::archive::extract(archive, &source).map_err(Error::invalid)?;
    let inspected_val = agent_plugins_package::inspection::inspect(&source)
        .map_err(|msg| Error::invalid(format!("The package failed validation: {msg}")))?;
    let inspected: InspectOut = serde_json::from_value(inspected_val)
        .map_err(|_| Error::internal("Inspection output error."))?;
    if inspected.fatal.is_some() || !inspected.errors.is_empty() || inspected.valid_installs == 0 {
        return Err(Error::invalid("The package failed validation."));
    }
    if inspected.source_id.as_deref() != Some(ns) {
        return Err(Error::invalid(format!(
            "agent-plugins.json declares source.id {}; the namespace is {ns}.",
            inspected.source_id.as_deref().unwrap_or("")
        )));
    }
    let mut packages = inspected.packages;
    if packages.len() != 1 {
        return Err(Error::invalid(
            "A marketplace upload must contain exactly one package.",
        ));
    }
    let pkg = packages.remove(0);
    if pkg.package_id != package_id {
        return Err(Error::invalid(format!(
            "agent-plugins.json declares package {}; the request names {package_id}.",
            pkg.package_id
        )));
    }
    let files = read_zip_files(archive)?;
    let mut indexed = index_skills(&pkg.skills, &files);
    for skill in &mut indexed {
        if skill.tags.is_none() {
            skill.tags = Some(Vec::new());
        }
    }
    Ok(serde_json::to_value(&indexed)?)
}

/// Loads review diff/contents only for the signed-in owner after rechecking visibility.
pub(crate) async fn review_contents(
    state: &AppState,
    item: &Candidate,
    previous: Option<&str>,
) -> Result<String> {
    let Some(skill) = item.skill.as_ref() else {
        let servers = McpServerFacts::from_json(item.version.mcp_servers_json.as_ref());
        let remote = servers
            .into_iter()
            .find(|s| s.name == item.component)
            .ok_or_else(|| Error::not_found("The remote server"))?;
        return Ok(format!(
            "Remote server {}\nSign-in: {}\nEach user must approve their own connection.",
            remote.url.as_deref().unwrap_or(""),
            remote.auth.as_deref().unwrap_or("")
        ));
    };

    let current = load_skill_files(state, skill, &item.version).await?;
    let prior = previous.and_then(|prev_fp| {
        item.package
            .versions
            .iter()
            .filter(|v| eligible(v))
            .flat_map(|v| components(&item.package, v))
            .find(|c| c.id() == item.id() && c.skill.is_some() && c.fingerprint == prev_fp)
    });
    let baseline = match prior {
        Some(prev) => {
            if let Some(prev_skill) = prev.skill.as_ref() {
                load_skill_files(state, prev_skill, &prev.version).await?
            } else {
                BTreeMap::new()
            }
        }
        None => BTreeMap::new(),
    };

    let mut preview = String::new();
    let mut removed: Vec<&String> = baseline
        .keys()
        .filter(|path| !current.contains_key(*path))
        .collect();
    removed.sort_by(|a, b| ordinal_cmp(a, b));
    for path in removed {
        preview.push_str("Removed ");
        preview.push_str(path);
        preview.push('\n');
    }

    let mut ordered_current: Vec<(&String, &Vec<u8>)> = current.iter().collect();
    ordered_current.sort_by(|(a, _), (b, _)| ordinal_cmp(a, b));
    for (path, bytes) in ordered_current {
        let label = match baseline.get(path) {
            None => "New",
            Some(old) if old == bytes => "Unchanged",
            Some(_) => "Changed",
        };
        preview.push_str(label);
        preview.push(' ');
        preview.push_str(path);
        preview.push('\n');
        if label != "Unchanged" || path == "SKILL.md" {
            if bytes.len() > MAX_REVIEW_PREVIEW_BYTES
                || preview.encode_utf16().count() + bytes.len() > MAX_REVIEW_PREVIEW_BYTES
            {
                return Err(Error::invalid(
                    "This guide is too large to review here. Split it into smaller components.",
                ));
            }
            let text = std::str::from_utf8(bytes)
                .map_err(|_| Error::conflict("The selected skill changed. Discover it again."))?;
            preview.push_str(text);
            preview.push('\n');
        }
    }

    Ok(preview)
}

async fn load_skill_files(
    state: &AppState,
    skill: &SkillFacts,
    version: &DiscoveryVersion,
) -> Result<BTreeMap<String, Vec<u8>>> {
    let archive = state.store.get(&version.storage_path).await?;
    let skill_owned = skill.clone();
    let digest = version.archive_digest.clone();
    crate::blocking(move || {
        let files = verified_files(&skill_owned, &archive, &digest)?;
        let root = skill_owned
            .path
            .as_deref()
            .ok_or_else(|| Error::conflict("The selected skill changed. Discover it again."))?;
        let prefix = format!("{}/", root.trim_end_matches('/'));
        Ok(files
            .into_iter()
            .filter_map(|(path, bytes)| {
                path.strip_prefix(&prefix)
                    .map(|relative| (relative.to_string(), bytes))
            })
            .collect())
    })
    .await
}

#[derive(sqlx::FromRow)]
struct EndorsementRow {
    #[sqlx(rename = "Team")]
    team: String,
    #[sqlx(rename = "PackageId")]
    package_id: i32,
    #[sqlx(rename = "Component")]
    component: String,
    #[sqlx(rename = "Fingerprint")]
    fingerprint: String,
    #[sqlx(rename = "ReviewedVersion")]
    reviewed_version: String,
}

async fn candidates(
    state: &AppState,
    user: &Identity,
    settings: &DiscoveryProfile,
    id: Option<&str>,
) -> Result<Vec<Candidate>> {
    if !state.config.flag("Server__DiscoveryEnabled", true) {
        return Err(Error::forbidden(
            "Discovery is paused. Use explicit marketplace search.",
        ));
    }
    if !settings.automatic {
        return Err(Error::forbidden(
            "Automatic discovery is off. Use explicit marketplace search or open discovery settings.",
        ));
    }

    let excluded: HashSet<&str> = settings.exclusions.iter().map(String::as_str).collect();
    let teams: Vec<String> = user
        .teams
        .iter()
        .map(|t| t.namespace.as_str())
        .chain(std::iter::once(OFFICIAL_NAMESPACE))
        .filter(|team| {
            (!settings.official_only || *team == OFFICIAL_NAMESPACE)
                && !excluded.contains(format!("team:{team}").as_str())
        })
        .map(str::to_string)
        .collect();

    let mut endorsement_rows: Vec<EndorsementRow> = if teams.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as(
            r#"SELECT "Team", "PackageId", "Component", "Fingerprint", "ReviewedVersion"
               FROM "Endorsements"
               WHERE "Team" = ANY($1)
               ORDER BY "Team""#,
        )
        .bind(&teams)
        .fetch_all(&state.db)
        .await?
    };
    endorsement_rows.sort_by(|a, b| ordinal_cmp(&a.team, &b.team));

    let mut endorsements: HashMap<i32, Vec<EndorsementRow>> = HashMap::new();
    for row in endorsement_rows {
        endorsements.entry(row.package_id).or_default().push(row);
    }

    let view = View::load(state, user).await?;
    let packages = match id {
        None => {
            let publishers: Vec<String> = if settings.official_only {
                vec![OFFICIAL_NAMESPACE.to_string()]
            } else {
                vec![OFFICIAL_NAMESPACE.to_string(), user.namespace.clone()]
            };
            let endorsed_ids: Vec<i32> = endorsements.keys().copied().collect();
            load_discovery_packages(&state.db, &publishers, &endorsed_ids).await?
        }
        Some(target_id) => {
            let parts: Vec<&str> = target_id.split('/').collect();
            if parts.len() != 3 {
                return Err(Error::invalid("Specify namespace/package/component."));
            }
            let (pkg, _) = visible_package(state, &view, user, parts[0], parts[1]).await?;
            vec![pkg]
        }
    };

    let mut result = Vec::new();
    for package in packages {
        let direct = package.namespace == OFFICIAL_NAMESPACE
            || (!settings.official_only && package.namespace == user.namespace);
        let routes = endorsements
            .get(&package.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let pub_excluded = excluded.contains(format!("publisher:{}", package.namespace).as_str());
        let pkg_excluded = excluded.contains(package.canonical_id().as_str());
        let Some(live) = live_version(&view, user, &package) else {
            continue;
        };
        if (!direct && routes.is_empty())
            || package.deprecated_at.is_some()
            || pub_excluded
            || pkg_excluded
        {
            continue;
        }

        let live_id = live.id;
        let mut eligible_versions: Vec<&DiscoveryVersion> =
            package.versions.iter().filter(|v| eligible(v)).collect();
        eligible_versions.sort_by_key(|v| std::cmp::Reverse(parse_semver(&v.version)));

        // An unchanged sibling survives a CI release. A changed one may use only
        // its previously reviewed version, while that version remains accessible.
        let mut seen: HashSet<String> = HashSet::new();
        for version in eligible_versions {
            let is_live = version.id == live_id;
            if !is_live && !routes.iter().any(|e| e.reviewed_version == version.version) {
                continue;
            }
            for mut item in components(&package, version) {
                let item_id = item.id();
                if id.is_some_and(|want| item_id != want)
                    || excluded.contains(item_id.as_str())
                    || seen.contains(&item_id)
                {
                    continue;
                }
                let route = routes.iter().find(|e| {
                    e.component == item.component
                        && e.fingerprint == item.fingerprint
                        && (is_live || e.reviewed_version == version.version)
                });
                if route.is_none() && (!direct || !is_live) {
                    continue;
                }
                seen.insert(item_id);
                item.source = match route {
                    Some(endorsed) => format!("endorsed by {}", endorsed.team),
                    None => package.namespace.clone(),
                };
                result.push(item);
            }
        }
    }

    Ok(result)
}

/// Explicit marketplace search works in both Manual and Automatic modes and never issues selections.
pub(crate) async fn search(state: &AppState, user: &Identity, query: &str) -> Result<Value> {
    let view = View::load(state, user).await?;
    let words = tokens(query);
    let base = state
        .config
        .value("Server__PublicBaseUrl", "https://localhost:8080");
    let base = base.trim_end_matches('/');

    let mut ranked: Vec<(usize, String, String)> = Vec::new();
    if !words.is_empty() {
        let packages = load_searchable_packages(&state.db).await?;
        for package in packages {
            if package.deprecated_at.is_some() || live_version(&view, user, &package).is_none() {
                continue;
            }
            let canonical = package.canonical_id();
            let text = format!(
                "{canonical} {} {} {}",
                package.name,
                package.description,
                package.tags.join(" ")
            );
            let terms = tokens(&text);
            let overlap = terms.iter().filter(|t| words.contains(*t)).count();
            if overlap > 0 {
                ranked.push((overlap, canonical, package.name));
            }
        }
    }

    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| ordinal_cmp(&a.1, &b.1)));
    ranked.truncate(MAX_SEARCH_RESULTS);

    let items: Vec<Value> = ranked
        .into_iter()
        .map(|(_, canonical, name)| {
            json!({
                "id": canonical,
                "name": name,
                "url": format!("{base}/p/{canonical}"),
            })
        })
        .collect();

    Ok(json!({ "packages": items }))
}

pub(crate) async fn discover(
    state: &AppState,
    user: &Identity,
    settings: &DiscoveryProfile,
    query: &str,
) -> Result<Value> {
    let terms = tokens(query);
    let list = candidates(state, user, settings, None).await?;
    let mut scored: Vec<(i32, Candidate)> = list
        .into_iter()
        .filter_map(|item| {
            let s = score(&item, &terms);
            (s > 0).then_some((s, item))
        })
        .collect();

    scored.sort_by(|(score_a, item_a), (score_b, item_b)| {
        score_b
            .cmp(score_a)
            .then_with(|| {
                let end_a = item_a.source.starts_with("endorsed by ");
                let end_b = item_b.source.starts_with("endorsed by ");
                end_b.cmp(&end_a)
            })
            .then_with(|| ordinal_cmp(&item_a.id(), &item_b.id()))
    });
    scored.truncate(MAX_SEARCH_RESULTS);

    let matches: Vec<CandidateSummary> = scored
        .into_iter()
        .map(|(_, item)| item.summary(user))
        .collect();

    Ok(json!({ "matches": matches }))
}

async fn dependencies(state: &AppState, user: &Identity, skill: &SkillFacts) -> Result<Vec<Value>> {
    let deps = skill.depends_on_mcp.as_deref().unwrap_or(&[]);
    if deps.is_empty() {
        return Ok(Vec::new());
    }
    let view = View::load(state, user).await?;
    let mut results = Vec::with_capacity(deps.len());
    for dep_id in deps {
        let parts: Vec<&str> = dep_id.split('/').collect();
        let mut resolved = None;
        if parts.len() == 3 {
            match visible_package(state, &view, user, parts[0], parts[1]).await {
                Ok((package, Some(live))) if package.deprecated_at.is_none() && eligible(&live) => {
                    if let Some(remote) = McpServerFacts::from_json(live.mcp_servers_json.as_ref())
                        .into_iter()
                        .find(|m| m.name == parts[2] && m.transport == "streamable-http")
                    {
                        resolved = Some(json!({
                            "id": dep_id,
                            "status": "check-host-connection",
                            "version": live.version,
                            "auth": remote.auth,
                        }));
                    }
                }
                Ok(_) => {}
                Err(err) if err.status == 404 => {
                    // A private dependency looks the same as an absent one.
                }
                Err(err) => return Err(err),
            }
        }
        results.push(resolved.unwrap_or_else(|| {
            json!({
                "id": dep_id,
                "status": "unavailable",
            })
        }));
    }
    Ok(results)
}

pub(crate) async fn read(
    state: &AppState,
    user: &Identity,
    settings: &DiscoveryProfile,
    req: ReadRequest<'_>,
) -> Result<Value> {
    let mut matched = candidates(state, user, settings, Some(req.id)).await?;
    if matched.len() != 1 {
        return Err(Error::not_found("An eligible component"));
    }
    let item = matched.remove(0);

    let Some(selection) = req.selection else {
        return Ok(serde_json::to_value(item.summary(user))?);
    };
    let Some(skill) = item.skill.clone() else {
        return Err(Error::conflict(
            "Select a current skill from discovery. MCP connections require separate setup.",
        ));
    };
    if item.selection(user) != selection {
        return Err(Error::conflict(
            "Select a current skill from discovery. MCP connections require separate setup.",
        ));
    }

    let archive = state.store.get(&item.version.storage_path).await?;
    let deps = dependencies(state, user, &skill).await?;
    let digest = item.version.archive_digest.clone();
    let reference_owned = req.reference.map(str::to_string);
    let offset = req.offset;

    let guidance_doc = crate::blocking(move || {
        read_guidance(
            &skill,
            &archive,
            &digest,
            reference_owned.as_deref(),
            offset,
            deps,
        )
    })
    .await?;

    Ok(json!({
        "id": item.id(),
        "version": item.version.version,
        "source": item.source,
        "guidance": guidance_doc,
    }))
}

#[derive(sqlx::FromRow)]
struct RawPackage {
    id: i32,
    namespace: String,
    package_id: String,
    name: String,
    description: String,
    tags: Vec<String>,
    revoked_at: Option<DateTime<Utc>>,
    deprecated_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct RawVersion {
    id: i32,
    package_id: i32,
    version: String,
    storage_path: String,
    archive_digest: String,
    tags: Vec<String>,
    yanked: bool,
    purged_at: Option<DateTime<Utc>>,
    mcp_approval: String,
    mcp_servers_json: Option<Value>,
    skills_json: Option<Value>,
}

impl From<RawVersion> for DiscoveryVersion {
    fn from(v: RawVersion) -> Self {
        Self {
            id: v.id,
            version: v.version,
            storage_path: v.storage_path,
            archive_digest: v.archive_digest,
            tags: v.tags,
            yanked: v.yanked,
            purged_at: v.purged_at,
            mcp_approval: v.mcp_approval,
            mcp_servers_json: v.mcp_servers_json,
            skills_json: v.skills_json,
        }
    }
}

async fn attach_active_versions(
    db: &PgPool,
    raw_packages: Vec<RawPackage>,
) -> Result<Vec<DiscoveryPackage>> {
    if raw_packages.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<i32> = raw_packages.iter().map(|p| p.id).collect();
    let raw_versions: Vec<RawVersion> = sqlx::query_as(
        r#"SELECT "Id" AS id, "PackageId" AS package_id, "Version" AS version,
                  "StoragePath" AS storage_path, "ArchiveDigest" AS archive_digest,
                  "Tags" AS tags, "Yanked" AS yanked, "PurgedAt" AS purged_at,
                  "McpApproval" AS mcp_approval, "McpServersJson" AS mcp_servers_json,
                  "SkillsJson" AS skills_json
           FROM "PackageVersions"
           WHERE "PackageId" = ANY($1) AND NOT "Yanked" AND "PurgedAt" IS NULL"#,
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;

    let mut versions_by_pkg: HashMap<i32, Vec<DiscoveryVersion>> = HashMap::new();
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
            DiscoveryPackage {
                id: p.id,
                namespace: p.namespace,
                package_id: p.package_id,
                name: p.name,
                description: p.description,
                tags: p.tags,
                revoked_at: p.revoked_at,
                deprecated_at: p.deprecated_at,
                versions,
            }
        })
        .collect())
}

async fn load_discovery_packages(
    db: &PgPool,
    publishers: &[String],
    endorsed_ids: &[i32],
) -> Result<Vec<DiscoveryPackage>> {
    let raw_packages: Vec<RawPackage> = sqlx::query_as(
        r#"SELECT "Id" AS id, "Namespace" AS namespace, "PackageId" AS package_id,
                  "Name" AS name, "Description" AS description, "Tags" AS tags,
                  "RevokedAt" AS revoked_at, "DeprecatedAt" AS deprecated_at
           FROM "Packages"
           WHERE "RevokedAt" IS NULL AND "DeprecatedAt" IS NULL
             AND ("Namespace" = ANY($1) OR "Id" = ANY($2))
           ORDER BY "Namespace", "PackageId""#,
    )
    .bind(publishers)
    .bind(endorsed_ids)
    .fetch_all(db)
    .await?;

    attach_active_versions(db, raw_packages).await
}

async fn load_searchable_packages(db: &PgPool) -> Result<Vec<DiscoveryPackage>> {
    let raw_packages: Vec<RawPackage> = sqlx::query_as(
        r#"SELECT "Id" AS id, "Namespace" AS namespace, "PackageId" AS package_id,
                  "Name" AS name, "Description" AS description, "Tags" AS tags,
                  "RevokedAt" AS revoked_at, "DeprecatedAt" AS deprecated_at
           FROM "Packages"
           WHERE "RevokedAt" IS NULL AND "DeprecatedAt" IS NULL
           ORDER BY "Namespace", "PackageId""#,
    )
    .fetch_all(db)
    .await?;

    attach_active_versions(db, raw_packages).await
}

async fn load_one_package(
    db: &PgPool,
    ns: &str,
    package_id: &str,
) -> Result<Option<DiscoveryPackage>> {
    let raw: Option<RawPackage> = sqlx::query_as(
        r#"SELECT "Id" AS id, "Namespace" AS namespace, "PackageId" AS package_id,
                  "Name" AS name, "Description" AS description, "Tags" AS tags,
                  "RevokedAt" AS revoked_at, "DeprecatedAt" AS deprecated_at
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
                  "Tags" AS tags, "Yanked" AS yanked, "PurgedAt" AS purged_at,
                  "McpApproval" AS mcp_approval, "McpServersJson" AS mcp_servers_json,
                  "SkillsJson" AS skills_json
           FROM "PackageVersions"
           WHERE "PackageId" = $1"#,
    )
    .bind(p.id)
    .fetch_all(db)
    .await?;

    Ok(Some(DiscoveryPackage {
        id: p.id,
        namespace: p.namespace,
        package_id: p.package_id,
        name: p.name,
        description: p.description,
        tags: p.tags,
        revoked_at: p.revoked_at,
        deprecated_at: p.deprecated_at,
        versions: raw_versions.into_iter().map(Into::into).collect(),
    }))
}
