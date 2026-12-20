//! Read-only commands: whoami, search, show, list, agents, doctor.

use super::{api, base_url, cached_state, paths, status_word, Target};
use crate::cli::{DoctorArgs, ItemKind, ListArgs, SearchArgs, SearchKind, ShowArgs};
use crate::error::CliError;
use crate::output::{listed, plain, truncate, Report, Text};
use crate::terminal::Session;
use agent_plugins_core::agent_profiles::{self, AgentProfile, TargetId};
use agent_plugins_core::app_state::{CatalogItemState, PackageKind};
use agent_plugins_core::catalog::{CatalogComponent, CatalogComponentKind};
use agent_plugins_core::delivery::{self, Catalog, CatalogPackage};
use agent_plugins_core::env::proxy::ProxySnapshot;
use agent_plugins_core::host_identity::{self, HostIdentity, JoinState};
use agent_plugins_core::install::ItemStatus;
use agent_plugins_core::locator;
use agent_plugins_core::marketplace::{self, ApiError, AuthMode, NetworkFailureKind};
use agent_plugins_core::mcp_bridge::BridgePolicy;
use agent_plugins_core::search::{rank_packages, SearchMode, SearchOptions, PEER_PRIVACY_FLOOR};
use reqwest::Method;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

const DOCTOR_DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
const CLOCK_SKEW_WARN_SECONDS: u64 = 240;

pub fn whoami(session: &Session) -> Result<Report, CliError> {
    let base = base_url()?;
    let mode = marketplace::auth_mode();
    let host = host_identity::current().account;
    let me = match api(Method::GET, "me", None, session.timeout) {
        Ok(me) => me,
        Err(error) => {
            let mut details = match error.problem().details.clone() {
                Some(Value::Object(map)) => map,
                _ => serde_json::Map::new(),
            };
            details.insert("marketplaceUrl".to_string(), json!(base));
            details.insert("authMode".to_string(), json!(mode.describe()));
            details.insert("hostAccount".to_string(), json!(host));
            return Err(error
                .with_hint(
                    "Run `agent-plugins doctor --json` to diagnose network, proxy, TLS, and sign-in.",
                )
                .with_details(Value::Object(details)));
        }
    };
    let mut data = match me {
        Value::Object(map) => Value::Object(map),
        other => json!({ "me": other }),
    };
    data["marketplaceUrl"] = json!(base);
    data["authMode"] = json!(mode.describe());
    data["hostAccount"] = json!(host);

    let mut text = Text::default();
    text.line(format!(
        "account: {} ({})",
        plain(&data["account"]),
        plain(&data["displayName"])
    ));
    text.line(format!("namespace: {}", plain(&data["namespace"])));
    text.line(format!(
        "publishes to: {}",
        listed(&strings(&data["namespaces"]))
    ));
    let teams = data["teams"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|team| {
            let role = team["role"].as_str().unwrap_or(if team["owner"] == true {
                "owner"
            } else {
                "member"
            });
            format!("{} ({role})", plain(&team["namespace"]))
        })
        .collect::<Vec<_>>();
    text.line(format!("teams: {}", listed(&teams)));
    text.line(format!("groups: {}", listed(&strings(&data["groups"]))));
    text.line(format!("admin: {}", data["admin"] == true));
    if let Some(token) = data["token"].as_object() {
        text.line(format!(
            "token: {} ({} on {})",
            plain(&token["name"]),
            plain(&token["scope"]),
            plain(&token["namespace"])
        ));
    }
    text.line(format!("signed in with: {}", mode.describe()));
    text.line(format!("host account: {host}"));
    text.line(format!("marketplace: {base}"));
    Report::new(data, text.into_string())
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str().map(str::to_string))
        .collect()
}

/// The catalog fetched now, or, when the marketplace can't be reached, the
/// copy the last sync saved (`true` when it is that copy).
pub(crate) fn catalog(timeout: Option<Duration>) -> Result<(Catalog, bool), CliError> {
    let paths = paths()?;
    let base = base_url()?;
    match delivery::fetch_catalog_with_timeout(&paths, base, timeout) {
        Ok(catalog) => Ok((catalog, false)),
        Err(message) => {
            let error = CliError::from_core(message);
            match (&error, delivery::cached_catalog(&paths)) {
                (CliError::Offline(_), Some(cached)) => Ok((cached, true)),
                _ => Err(error),
            }
        }
    }
}

fn publisher(package: &CatalogPackage) -> String {
    package
        .publisher
        .as_ref()
        .map(|publisher| {
            publisher
                .display_name
                .clone()
                .unwrap_or_else(|| publisher.account.clone())
        })
        .unwrap_or_default()
}

/// Every word of `query` appears somewhere in `fields`, ignoring case.
fn matches_all_words(fields: &[&str], query: &str) -> bool {
    let haystack = fields.join("\n").to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| haystack.contains(word))
}

pub fn search(args: &SearchArgs, session: &Session) -> Result<Report, CliError> {
    let query = args.query.join(" ");
    let base = base_url()?.trim_end_matches('/');
    let (catalog, stale) = catalog(session.timeout)?;
    let wants_packages = args.kind != Some(SearchKind::Bundle);
    let wants_bundles = matches!(args.kind, None | Some(SearchKind::Bundle));
    let in_team = |namespace: &str| args.team.as_deref().is_none_or(|team| team == namespace);
    let kind_filter = match args.kind {
        Some(SearchKind::Skill) => Some("skill"),
        Some(SearchKind::Mcp) => Some("mcp"),
        _ => None,
    };
    let tagged_packages: Vec<CatalogPackage>;
    let package_pool: &[CatalogPackage] = match args.tag.as_deref() {
        Some(tag) => {
            tagged_packages = catalog
                .packages
                .iter()
                .filter(|package| {
                    package
                        .tags
                        .iter()
                        .any(|candidate| candidate.eq_ignore_ascii_case(tag))
                })
                .cloned()
                .collect();
            &tagged_packages
        }
        None => &catalog.packages,
    };
    let prefs = paths()
        .map(|p| agent_plugins_core::preferences::read_or_default(&p))
        .unwrap_or_default();
    let declined: Vec<String> = prefs.declined_list();
    let mut hits = if wants_packages {
        rank_packages(
            package_pool,
            &SearchOptions {
                query: &query,
                kind: kind_filter,
                tier: None,
                team: args.team.as_deref(),
                mode: SearchMode::Explicit,
                caller_teams: &[],
                limit: usize::MAX,
                directory_ranking: false,
                excluded_ids: &declined,
            },
        )
    } else {
        Vec::new()
    };
    let total_packages = hits.len();
    hits.truncate(args.limit);
    let mut bundles = catalog
        .bundles
        .iter()
        .filter(|_| wants_bundles && args.tag.is_none())
        .filter(|bundle| in_team(&bundle.namespace))
        .filter(|bundle| {
            matches_all_words(&[&bundle.id, &bundle.name, &bundle.description], &query)
        })
        .collect::<Vec<_>>();
    bundles.truncate(args.limit);

    let data = json!({
        "query": query,
        "stale": stale,
        "totalPackages": total_packages,
        "packages": hits.iter().map(|hit| {
            let package = hit.package;
            json!({
                "id": package.id,
                "name": package.name,
                "kind": package.kind,
                "description": package.description,
                "version": package.version,
                "tags": package.tags,
                "publisher": publisher(package),
                "teamName": package.team_name,
                "trustTier": package.trust_tier,
                "qualityTier": package.effective_quality_tier(),
                "teamVerified": package.team_verified,
                "directoryLinked": package.directory_linked,
                "peerUsersInDepartment": package.peer_users_in_department.filter(|&n| n >= PEER_PRIVACY_FLOOR),
                "reason": hit.reason,
                "winningComponent": hit.winning_component,
                "matchedTerms": hit.matched_terms,
                "closestAlternative": hit.closest_alternative,
                "abstain": hit.abstain,
                "installs": package.installs,
                "activeUsers": package.active_users,
                "marketplaceUrl": format!("{base}/p/{}", package.id),
            })
        }).collect::<Vec<_>>(),
        "bundles": bundles.iter().map(|bundle| json!({
            "id": bundle.id,
            "name": bundle.name,
            "description": bundle.description,
            "members": bundle.members,
            "composition": bundle.composition,
            "marketplaceUrl": format!("{base}/bundles/{}", bundle.id),
        })).collect::<Vec<_>>(),
    });
    let mut text = Text::default();
    if stale {
        text.line(
            "note: the marketplace could not be reached; these results come from the last sync.",
        );
    }
    if hits.is_empty() && bundles.is_empty() {
        text.line("Nothing matches.");
    }
    let width = hits
        .iter()
        .map(|hit| hit.package.id.len())
        .chain(bundles.iter().map(|bundle| bundle.id.len()))
        .fold(28, usize::max);
    if !hits.is_empty() {
        text.line(format!(
            "{:<width$} {:<6} {:<10} {:<18} {:>6}",
            "package", "kind", "version", "publisher", "users"
        ));
    }
    for hit in &hits {
        let package = hit.package;
        text.line(format!(
            "{:<width$} {:<6} {:<10} {:<18} {:>6}",
            package.id,
            package.kind,
            package.version,
            truncate(&publisher(package), 18),
            package.active_users
        ));
        text.line(format!("    {}", truncate(&package.description, 100)));
    }
    if total_packages > hits.len() {
        text.line(format!(
            "… and {} more; narrow the search or raise --limit.",
            total_packages - hits.len()
        ));
    }
    if !bundles.is_empty() {
        text.line(format!("{:<width$} contents", "bundle"));
    }
    for bundle in &bundles {
        text.line(format!(
            "{:<width$} {} skills, {} MCP servers",
            bundle.id, bundle.composition.skills, bundle.composition.mcp_servers
        ));
        text.line(format!("    {}", truncate(&bundle.name, 100)));
    }
    Report::new(data, text.into_string())
}

pub fn show(args: &ShowArgs, session: &Session) -> Result<Report, CliError> {
    let target = Target::parse(&args.target)?;
    if target.component.is_some() {
        return Err(CliError::usage(
            "Show a package or bundle as <namespace>/<id>[@<version>].",
        ));
    }
    let base = base_url()?.trim_end_matches('/');
    let id = target.package_id();
    let path = format!("packages/{id}");
    let mut detail = match api(Method::GET, &path, None, session.timeout) {
        Ok(detail) => detail,
        Err(CliError::NotFound(_)) if target.version.is_none() => {
            return show_bundle(&id, base, session.timeout);
        }
        Err(error) => return Err(error),
    };
    detail["marketplaceUrl"] = json!(format!("{base}/p/{id}"));
    let version = target
        .version
        .clone()
        .or_else(|| detail["version"].as_str().map(str::to_string));
    if let Some(version) = &version {
        let listed = detail["versions"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|entry| entry["version"] == version.as_str());
        if !listed {
            return Err(
                CliError::not_found(format!("{id} has no version {version}."))
                    .with_hint(format!("`agent-plugins show {id}` lists its versions.")),
            );
        }
    }
    // Which variables are set, never what they hold.
    if let Some(servers) = detail["mcpServers"].as_array_mut() {
        for server in servers {
            if let Some(env) = server["env"].as_array_mut() {
                for variable in env {
                    let set = variable["name"]
                        .as_str()
                        .is_some_and(agent_plugins_core::env::user_env::is_set);
                    variable["isSet"] = json!(set);
                }
            }
        }
    }
    let paths = paths()?;
    let local = cached_state()
        .ok()
        .and_then(|state| state.items.into_iter().find(|item| item.id == id));
    detail["local"] = local.as_ref().map_or(Value::Null, |item| {
        json!({
            "status": status_word(item.status),
            "installedVersion": item.installed_version,
            "pinnedVersion": item.pinned_version,
        })
    });
    let mut notes = Vec::new();
    if let Some(version) = &version {
        let digest = detail["versions"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|entry| entry["version"] == version.as_str())
            .and_then(|entry| entry["archiveDigest"].as_str())
            .unwrap_or_default()
            .to_string();
        let url = format!(
            "/api/v2/packages/{}/{}/versions/{version}/archive",
            target.namespace, target.id
        );
        match delivery::fetch_package_with_timeout(
            &paths,
            base,
            &id,
            version,
            &url,
            &digest,
            session.timeout,
        ) {
            Ok(package) => {
                let profiles = agent_profiles::read(&paths);
                detail["compatibility"] =
                    compatibility(&package.item.components, &package.root, &profiles)?;
                if args.include_files {
                    detail["skillFiles"] = json!(package
                        .item
                        .components
                        .iter()
                        .filter(|component| component.kind == CatalogComponentKind::Skill)
                        .map(|component| json!({
                            "name": component.effective_name,
                            "skillMd": std::fs::read_to_string(
                                package.root.join(&component.source).join("SKILL.md")
                            ).ok(),
                        }))
                        .collect::<Vec<_>>());
                }
            }
            Err(error) => notes.push(format!(
                "Which agents can use it is unknown: the version could not be downloaded ({error})."
            )),
        }
        if args.include_files {
            detail["files"] = api(
                Method::GET,
                &format!("packages/{id}/versions/{version}/files"),
                None,
                session.timeout,
            )?;
        }
    }
    detail["notes"] = json!(notes);
    let text = show_text(&detail, &id, args.include_files);
    Report::new(detail, text)
}

fn show_bundle(id: &str, base: &str, timeout: Option<Duration>) -> Result<Report, CliError> {
    let bundle = api(Method::GET, &format!("bundles/{id}"), None, timeout)?;
    let url = format!("{base}/bundles/{id}");
    let mut text = Text::default();
    text.line(format!(
        "{} ({id}) by {}",
        plain(&bundle["name"]),
        plain(&bundle["publisher"]["displayName"])
    ));
    if let Some(description) = bundle["description"]
        .as_str()
        .filter(|text| !text.is_empty())
    {
        text.line(format!("  {description}"));
    }
    text.line(format!("  marketplace {url}"));
    text.line(format!(
        "  packages  {}",
        listed(&strings(&bundle["members"]))
    ));
    if bundle["hiddenMembers"].as_u64().unwrap_or(0) > 0 {
        text.line(format!(
            "  and {} you can't see",
            plain(&bundle["hiddenMembers"])
        ));
    }
    text.line(format!("  install   agent-plugins install {id}"));
    let mut data = bundle;
    data["kind"] = json!("bundle");
    data["marketplaceUrl"] = json!(url);
    Report::new(data, text.into_string())
}

fn show_text(detail: &Value, id: &str, include_files: bool) -> String {
    let mut text = Text::default();
    text.line(format!("{} ({id})", plain(&detail["name"])));
    if let Some(description) = detail["description"]
        .as_str()
        .filter(|text| !text.is_empty())
    {
        text.line(format!("  {description}"));
    }
    text.line(format!(
        "  version     {} · {} · by {}",
        plain(&detail["version"]),
        plain(&detail["kind"]),
        plain(&detail["publisher"]["displayName"])
    ));
    if let Some(url) = detail["marketplaceUrl"].as_str() {
        text.line(format!("  marketplace {url}"));
    }
    if !detail["trustTier"].is_null() {
        text.line(format!("  trust tier  {}", plain(&detail["trustTier"])));
    }
    let tags = strings(&detail["tags"]);
    if !tags.is_empty() {
        text.line(format!("  tags        {}", tags.join(", ")));
    }
    if detail["deprecated"].is_object() {
        let replaced = detail["deprecated"]["replacedBy"]
            .as_str()
            .map(|by| format!(": use {by}"))
            .unwrap_or_default();
        text.line(format!("  deprecated{replaced}"));
        if let Some(message) = detail["deprecated"]["message"].as_str() {
            text.line(format!("    {message}"));
        }
    }
    if detail["revoked"] == true {
        text.line("  revoked: removed from every computer");
    }
    text.line(format!(
        "  usage       {} installs, {} active",
        plain(&detail["installs"]),
        plain(&detail["activeUsers"])
    ));
    if detail["provenance"]["managedByGit"] == true {
        text.line(format!(
            "  source      {} ({})",
            plain(&detail["provenance"]["sourceRepoUrl"]),
            plain(&detail["provenance"]["sourcePath"])
        ));
    }
    for component in detail["components"].as_array().into_iter().flatten() {
        text.line(format!(
            "  {:<10} {}  {}",
            plain(&component["kind"]),
            plain(&component["name"]),
            truncate(component["description"].as_str().unwrap_or_default(), 70)
        ));
    }
    for server in detail["mcpServers"].as_array().into_iter().flatten() {
        let endpoint = server["url"]
            .as_str()
            .or(server["command"].as_str())
            .unwrap_or_default();
        text.line(format!(
            "  MCP server {} ({}) {endpoint}",
            plain(&server["name"]),
            plain(&server["transport"])
        ));
        for variable in server["env"].as_array().into_iter().flatten() {
            text.line(format!(
                "    {} {}{}",
                plain(&variable["name"]),
                if variable["isSet"] == true {
                    "set"
                } else {
                    "not set"
                },
                if variable["required"] == false {
                    " (optional)"
                } else {
                    ""
                }
            ));
        }
    }
    for entry in detail["compatibility"].as_array().into_iter().flatten() {
        let verdict = if entry["supported"] == true {
            "yes".to_string()
        } else {
            format!("no: {}", plain(&entry["reason"]))
        };
        let detected = if entry["detected"] == true {
            ""
        } else {
            " (not on this computer)"
        };
        text.line(format!(
            "  {:<18} {:<14} {verdict}{detected}",
            plain(&entry["appName"]),
            plain(&entry["component"])
        ));
    }
    for version in detail["versions"].as_array().into_iter().flatten().take(10) {
        let date = plain(&version["publishedAt"])
            .chars()
            .take(10)
            .collect::<String>();
        let state = if version["yanked"] == true {
            " withdrawn"
        } else if version["approval"] == "pending" {
            " awaiting MCP review"
        } else if version["approval"] == "rejected" {
            " rejected"
        } else {
            ""
        };
        text.line(format!(
            "  {:<12} {date}{state}",
            plain(&version["version"])
        ));
    }
    match detail["local"].as_object() {
        Some(local) => text.line(format!(
            "  this computer {} {}",
            plain(&local["status"]),
            plain(&local["installedVersion"])
        )),
        None => text.line(format!("  install: agent-plugins install {id}")),
    };
    if include_files {
        for file in detail["files"].as_array().into_iter().flatten() {
            text.line(format!(
                "  file {} ({} bytes)",
                plain(&file["path"]),
                plain(&file["size"])
            ));
        }
        for skill in detail["skillFiles"].as_array().into_iter().flatten() {
            text.line(format!("--- {} SKILL.md ---", plain(&skill["name"])));
            text.line(plain(&skill["skillMd"]));
        }
    } else if let Some(readme) = detail["readme"].as_str() {
        text.line("");
        text.line(readme.trim_end());
    }
    for note in strings(&detail["notes"]) {
        text.line(format!("note: {note}"));
    }
    text.into_string()
}

/// Whether each app can use each component, planned against an empty home
/// so the answer doesn't depend on what this computer has installed.
/// `detected` says whether the app is on this computer.
pub(crate) fn compatibility(
    components: &[CatalogComponent],
    source_root: &Path,
    profiles: &[AgentProfile],
) -> Result<Value, CliError> {
    let scratch = scratch_dir("compatibility")?;
    let paths = agent_plugins_core::paths::SystemPaths {
        home: scratch.join("home"),
        config: scratch.join("config"),
        data: scratch.join("data"),
        local_data: scratch.join("local-data"),
        cache: scratch.join("cache"),
    };
    let mcp_servers = components
        .iter()
        .filter(|component| component.kind == CatalogComponentKind::McpServer)
        .count();
    let context = agent_plugins_core::adapters::PlanningContext {
        paths: &paths,
        source_root,
        installation_id: "local/check",
        mcp_servers,
    };
    let mut entries = Vec::new();
    for component in components {
        for target in TargetId::ALL {
            let profile = AgentProfile {
                target_id: target,
                enabled: true,
                scopes: vec!["user".to_string()],
                dialect_id: target.current_dialect(),
            };
            let verdict = agent_plugins_core::adapters::adapter(target)
                .plan(component, &profile, &context)
                .and_then(|plan| match plan.capability {
                    agent_plugins_core::resource::CapabilityResult::Unsupported { reason }
                    | agent_plugins_core::resource::CapabilityResult::Blocked { reason, .. } => {
                        Err(reason)
                    }
                    _ => Ok(()),
                });
            let detected = profiles
                .iter()
                .any(|profile| profile.target_id == target && profile.enabled);
            entries.push(json!({
                "component": component.effective_name,
                "kind": component_kind(component),
                "app": target.as_str(),
                "appName": target.display_name(),
                "tier1": target.is_tier1(),
                "detected": detected,
                "supported": verdict.is_ok(),
                "reason": verdict.err(),
            }));
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
    Ok(Value::Array(entries))
}

pub(crate) fn component_kind(component: &CatalogComponent) -> &'static str {
    match component.kind {
        CatalogComponentKind::Skill => "skill",
        CatalogComponentKind::McpServer => "mcp",
    }
}

/// A fresh folder of this process's own under the temp directory.
pub(crate) fn scratch_dir(label: &str) -> Result<std::path::PathBuf, CliError> {
    let dir = std::env::temp_dir().join(format!(
        "agent-plugins-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos())
    ));
    std::fs::create_dir_all(&dir).map_err(|error| {
        CliError::internal(format!("Could not create {}: {error}", dir.display()))
    })?;
    Ok(dir)
}

/// Whether a package on this computer counts as installed.
pub(crate) fn is_installed(status: ItemStatus) -> bool {
    !matches!(status, ItemStatus::Available | ItemStatus::Conflict)
}

fn kind_word(kind: PackageKind) -> &'static str {
    match kind {
        PackageKind::Skill => "skill",
        PackageKind::Mcp => "mcp",
        PackageKind::Mixed => "mixed",
    }
}

fn item_json(item: &CatalogItemState) -> Value {
    json!({
        "id": item.id,
        "name": item.name,
        "kind": kind_word(item.kind),
        "status": status_word(item.status),
        "installedVersion": item.installed_version,
        "latestVersion": item.version,
        "pinnedVersion": item.pinned_version,
        "origin": item.origin,
        "manualInvocation": item.manual_invocation,
        "components": item.components.iter().map(|component| json!({
            "id": component.id,
            "kind": component.kind,
            "status": status_word(component.status),
            "excludedApps": component.excluded_apps,
        })).collect::<Vec<_>>(),
    })
}

pub fn list(args: &ListArgs) -> Result<Report, CliError> {
    let state = cached_state()?;
    let installed = state
        .items
        .iter()
        .filter(|item| is_installed(item.status))
        .filter(|item| match args.kind {
            Some(ItemKind::Skill) => item.kind != PackageKind::Mcp,
            Some(ItemKind::Mcp) => item.kind != PackageKind::Skill,
            None => true,
        })
        .filter(|item| !args.updates || item.status == ItemStatus::UpdateAvailable)
        .collect::<Vec<_>>();
    let data = installed
        .iter()
        .map(|item| item_json(item))
        .collect::<Vec<_>>();
    let mut text = Text::default();
    if installed.is_empty() {
        text.line(if args.updates {
            "Everything is up to date."
        } else {
            "Nothing is installed."
        });
    } else {
        let width = installed
            .iter()
            .map(|item| item.id.len())
            .fold(28, usize::max);
        text.line(format!(
            "{:<width$} {:<6} {:<16} {:<10} {:<10} name",
            "package", "kind", "status", "version", "latest"
        ));
        for item in &installed {
            let status = match &item.pinned_version {
                Some(pinned) => format!("{} pinned {pinned}", status_word(item.status)),
                None => status_word(item.status),
            };
            text.line(format!(
                "{:<width$} {:<6} {:<16} {:<10} {:<10} {}",
                item.id,
                kind_word(item.kind),
                status,
                item.installed_version.as_deref().unwrap_or("-"),
                item.version.as_deref().unwrap_or("-"),
                item.name
            ));
        }
    }
    Report::new(data, text.into_string())
}

pub fn agents() -> Result<Report, CliError> {
    let paths = paths()?;
    agent_profiles::apply_detected_defaults(&paths);
    let states = agent_profiles::states(&paths).map_err(CliError::from_core)?;
    let mut text = Text::default();
    text.line(format!(
        "{:<18} {:<9} {:<8} {:<12} skills folder",
        "agent", "detected", "tier 1", "version"
    ));
    for state in &states {
        text.line(format!(
            "{:<18} {:<9} {:<8} {:<12} {}",
            state.display_name,
            if state.detected { "yes" } else { "no" },
            if state.tier1 { "yes" } else { "" },
            state.detected_version.as_deref().unwrap_or("-"),
            state.skill_directory
        ));
    }
    if !states.iter().any(|state| state.detected) {
        text.line(agent_profiles::INSTALL_AN_APP);
    }
    Report::new(states, text.into_string())
}

pub fn doctor(args: &DoctorArgs, session: &Session) -> Result<Report, CliError> {
    let environment = agent_plugins_core::env::environment_kind();
    let timeout = session.timeout.unwrap_or(DOCTOR_DEFAULT_TIMEOUT);
    let mut checks = Vec::new();

    // 1. marketplace.config (local, always runs)
    let url_and_source = locator::marketplace_base_url_with_source();
    let marketplace_url = url_and_source.map(|(url, _)| url);
    let url_source = url_and_source.map_or("missing", |(_, source)| source.as_str());
    let host = marketplace_url
        .and_then(|url| url::Url::parse(url).ok())
        .and_then(|parsed| parsed.host_str().map(str::to_string))
        .unwrap_or_else(|| "the marketplace host".to_string());
    let proxy = ProxySnapshot::from_system(marketplace_url);
    let (bridge_policy, auth_domains_source) = BridgePolicy::from_system_with_source();
    let config_details = json!({
        "marketplaceUrl": marketplace_url,
        "source": url_source,
        "proxy": &proxy,
        "allowedAuthDomains": &bridge_policy.allowed_auth_domains,
        "allowedAuthDomainsSource": auth_domains_source,
    });
    let (config_status, config_cause, config_message, config_hint) = match marketplace_url {
        None => (
            "fail",
            Some("missing_marketplace_url"),
            "No marketplace URL is configured.".to_string(),
            Some("Set AGENT_PLUGINS_MARKETPLACE_URL (or the Windows MarketplaceUrl policy) to the marketplace's https address.".to_string()),
        ),
        Some(url) if proxy.pac_configured && !proxy.has_static_proxy() => (
            "warn",
            Some("pac_not_evaluated"),
            format!(
                "Marketplace is {url} (from {url_source}); Windows AutoConfigURL (PAC) is set without a static proxy or HTTPS_PROXY."
            ),
            Some(format!(
                "agent-plugins does not evaluate PAC scripts. If the marketplace fails to connect, set HTTPS_PROXY or a static ProxyServer, or bypass {host} in NO_PROXY."
            )),
        ),
        Some(url) => (
            "pass",
            None,
            format!("Marketplace is {url} (from {url_source})."),
            None,
        ),
    };
    checks.push(json!({
        "id": "marketplace.config",
        "status": config_status,
        "cause": config_cause,
        "message": config_message,
        "hint": config_hint,
        "details": config_details,
    }));

    // 2. marketplace.health (live unauthenticated GET /api/health)
    let download_hint = || match locator::download_url() {
        Some(url) => format!("Update agent-plugins from {url}."),
        None => "Update agent-plugins from your marketplace portal.".to_string(),
    };
    let mut health_ok = false;
    match marketplace_url {
        None => {
            checks.push(json!({
                "id": "marketplace.health",
                "status": "skip",
                "cause": Value::Null,
                "message": "Skipped marketplace health check because no marketplace URL is configured.",
                "hint": Value::Null,
                "details": Value::Null,
            }));
        }
        Some(url) => match marketplace::fetch_health_probe(timeout) {
            Ok(probe) => {
                let clock_skew_seconds = probe
                    .server_epoch_seconds
                    .map(|server| marketplace::epoch_seconds_now().abs_diff(server));
                let details = json!({
                    "marketplaceUrl": url,
                    "serverVersion": probe.health.server_version,
                    "environment": probe.health.environment,
                    "clientVersion": marketplace::CLIENT_VERSION,
                    "minimumClientVersion": probe.health.minimum_client_version,
                    "latestClientVersion": probe.health.latest_client_version,
                    "authSchemes": probe.health.auth_schemes,
                    "clockSkewSeconds": clock_skew_seconds,
                    "downloadUrl": locator::download_url(),
                });
                if marketplace::version_less_than(
                    marketplace::CLIENT_VERSION,
                    &probe.health.minimum_client_version,
                ) {
                    checks.push(json!({
                        "id": "marketplace.health",
                        "status": "fail",
                        "cause": "client_outdated",
                        "message": format!(
                            "agent-plugins {} is older than the marketplace minimum ({}).",
                            marketplace::CLIENT_VERSION,
                            probe.health.minimum_client_version
                        ),
                        "hint": download_hint(),
                        "details": details,
                    }));
                } else if let Some(skew) =
                    clock_skew_seconds.filter(|&s| s > CLOCK_SKEW_WARN_SECONDS)
                {
                    health_ok = true;
                    checks.push(json!({
                        "id": "marketplace.health",
                        "status": "warn",
                        "cause": "clock_skew",
                        "message": format!(
                            "Marketplace is reachable (server {}), but this computer's clock differs from the server by {skew}s.",
                            probe.health.server_version
                        ),
                        "hint": "Kerberos sign-in fails past 5 minutes of clock skew. Turn on \"Set time automatically\" in system settings.",
                        "details": details,
                    }));
                } else {
                    health_ok = true;
                    checks.push(json!({
                        "id": "marketplace.health",
                        "status": "pass",
                        "cause": Value::Null,
                        "message": format!(
                            "Marketplace is reachable (server {}, {}).",
                            probe.health.server_version, probe.health.environment
                        ),
                        "hint": Value::Null,
                        "details": details,
                    }));
                }
            }
            Err(api_err) => {
                let (cause, hint) = classify_health_failure(
                    &api_err,
                    url,
                    &host,
                    &proxy,
                    locator::download_url(),
                    cfg!(windows),
                );
                checks.push(json!({
                    "id": "marketplace.health",
                    "status": "fail",
                    "cause": cause,
                    "message": api_err.message(),
                    "hint": hint,
                    "details": {
                        "marketplaceUrl": url,
                        "host": host,
                        "status": api_err.status(),
                        "error": api_err.message(),
                    },
                }));
            }
        },
    }

    // 3. marketplace.auth (live GET /api/v2/me; skipped if marketplace.health failed)
    let auth_mode = marketplace::auth_mode();
    let identity = host_identity::current();
    let join_state = join_state_label(&identity.join);
    if !health_ok {
        checks.push(json!({
            "id": "marketplace.auth",
            "status": "skip",
            "cause": Value::Null,
            "authMode": auth_mode.describe(),
            "hostAccount": identity.account,
            "joinState": join_state,
            "message": "Skipped sign-in check because marketplace.health did not succeed.",
            "hint": Value::Null,
            "details": Value::Null,
        }));
    } else {
        match marketplace::request_once_with_timeout(Method::GET, "me", None, timeout) {
            Ok(text) => match serde_json::from_str::<Value>(&text) {
                Ok(me) => {
                    checks.push(json!({
                        "id": "marketplace.auth",
                        "status": "pass",
                        "cause": Value::Null,
                        "authMode": auth_mode.describe(),
                        "hostAccount": identity.account,
                        "joinState": join_state,
                        "message": format!(
                            "Signed in as {} via {}.",
                            plain(&me["account"]),
                            auth_mode.describe()
                        ),
                        "hint": Value::Null,
                        "details": {
                            "account": me["account"],
                            "displayName": me["displayName"],
                            "namespace": me["namespace"],
                            "namespaces": me["namespaces"],
                            "admin": me["admin"],
                        },
                    }));
                }
                Err(error) => {
                    checks.push(json!({
                        "id": "marketplace.auth",
                        "status": "fail",
                        "cause": "unexpected_response",
                        "authMode": auth_mode.describe(),
                        "hostAccount": identity.account,
                        "joinState": join_state,
                        "message": format!("The marketplace answered /api/v2/me with unreadable JSON: {error}"),
                        "hint": format!("Verify marketplaceUrl ({}) points to the Agent Plugins marketplace server.", marketplace_url.unwrap_or_default()),
                        "details": { "error": error.to_string() },
                    }));
                }
            },
            Err(api_err) => {
                let (cause, hint) = classify_auth_failure(
                    &api_err,
                    &auth_mode,
                    &identity,
                    &host,
                    &proxy,
                    locator::download_url(),
                    cfg!(windows),
                );
                checks.push(json!({
                    "id": "marketplace.auth",
                    "status": "fail",
                    "cause": cause,
                    "authMode": auth_mode.describe(),
                    "hostAccount": identity.account,
                    "joinState": join_state,
                    "message": api_err.message(),
                    "hint": hint,
                    "details": {
                        "status": api_err.status(),
                        "error": api_err.message(),
                    },
                }));
            }
        }
    }

    // 4. Local readiness checks
    checks.push(path_cli_check(args.fix));

    let paths = paths()?;
    agent_profiles::apply_detected_defaults(&paths);
    let apps = agent_profiles::states(&paths).map_err(CliError::from_core)?;
    let detected = apps
        .iter()
        .filter(|app| app.detected)
        .map(|app| app.display_name.clone())
        .collect::<Vec<_>>();
    let selected: Vec<_> = apps
        .iter()
        .filter(|app| app.selected)
        .map(|app| app.display_name.clone())
        .collect();
    let configured = selected.join(", ");
    let found = detected.join(", ");
    let message = match (selected.is_empty(), detected.is_empty()) {
        (true, true) => "No supported AI agent was found or configured.".to_string(),
        (false, true) => {
            format!("Configured for {configured}, but none were auto-detected in this session.")
        }
        (true, false) => format!("Found {found}. No agents selected in setup."),
        (false, false) if selected == detected => format!("Found and configured {configured}."),
        _ => format!("Configured for {configured}. Detected {found} in this session."),
    };
    let ready = if selected.is_empty() {
        apps.iter().any(|app| app.detected && app.tier1)
    } else {
        apps.iter()
            .filter(|app| app.selected)
            .all(|app| app.detected)
    };
    checks.push(json!({
        "id": "ai-apps",
        "status": if ready { "pass" } else { "warn" },
        "selectedApps": selected,
        "detectedApps": detected,
        "message": message,
        "hint": (selected.is_empty() && detected.is_empty()).then_some(agent_profiles::INSTALL_AN_APP),
    }));

    let sync_scheduled = agent_plugins_core::env::scheduled_sync::status();
    checks.push(json!({
        "id": "scheduled-sync",
        "status": if sync_scheduled { "pass" } else { "warn" },
        "message": if sync_scheduled {
            "Periodic background sync is scheduled.".to_string()
        } else {
            "Periodic background sync is not scheduled.".to_string()
        },
        "hint": (!sync_scheduled).then_some("Run `agent-plugins setup` to enable periodic background sync."),
    }));

    let uv_path = agent_plugins_core::env::find_program("uv");
    checks.push(json!({
        "id": "uv",
        "status": if uv_path.is_some() { "pass" } else { "warn" },
        "message": match &uv_path {
            Some(path) => format!("Found uv at {}.", path.display()),
            None => "uv was not found on PATH (only needed for Python-scripted skills).".to_string(),
        },
        "hint": uv_path.is_none().then_some("Install uv separately if you run Python-scripted skills."),
    }));

    let failed: Vec<&Value> = checks
        .iter()
        .filter(|check| check["status"] == "fail")
        .collect();
    let ok = failed.is_empty();
    let data = json!({
        "ok": ok,
        "environment": environment,
        "checks": checks,
        "apps": apps,
    });
    let text = doctor_text(&data);
    if ok {
        return Report::new(data, text);
    }
    if !session.json {
        crate::output::emit(&text);
    }
    let failed_ids: Vec<&str> = failed
        .iter()
        .filter_map(|check| check["id"].as_str())
        .collect();
    let top = failed[0];
    let top_message = top["message"].as_str().unwrap_or("A doctor check failed.");
    let summary = if failed.len() == 1 {
        format!(
            "{} failed: {top_message}",
            failed_ids.first().copied().unwrap_or("doctor")
        )
    } else {
        format!(
            "{} doctor checks failed ({}): {top_message}",
            failed.len(),
            failed_ids.join(", ")
        )
    };
    let mut error = CliError::validation(summary).with_details(json!({
        "environment": environment,
        "checks": data["checks"],
        "apps": data["apps"],
    }));
    if let Some(hint) = top["hint"].as_str() {
        error = error.with_hint(hint);
    }
    Err(error)
}

fn path_cli_check(fix: bool) -> Value {
    let mut cli_on_path = agent_plugins_core::env::find_program("agent-plugins").is_some();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let mut fixed = false;
    let mut repair_error: Option<String> = None;

    if !cli_on_path && fix {
        if let Some(dir) = &exe_dir {
            match agent_plugins_core::env::user_path::add(dir) {
                Ok(true) => fixed = true,
                Ok(false) => {}
                Err(error) => repair_error = Some(error),
            }
            cli_on_path = agent_plugins_core::env::find_program("agent-plugins").is_some();
        }
    }

    let manual_hint = || match &exe_dir {
        Some(dir) if cfg!(windows) && !fix => format!(
            "Run `agent-plugins doctor --fix` or add {} to your PATH.",
            dir.display()
        ),
        Some(dir) => format!("Add {} to your PATH.", dir.display()),
        None => "Add the folder containing agent-plugins to your PATH.".to_string(),
    };

    if cli_on_path {
        json!({
            "id": "path.cli",
            "status": "pass",
            "message": "agent-plugins is on PATH.",
            "hint": Value::Null,
        })
    } else if fixed {
        let dir_label = exe_dir
            .as_ref()
            .map(|dir| dir.display().to_string())
            .unwrap_or_else(|| "the agent-plugins folder".to_string());
        json!({
            "id": "path.cli",
            "status": "pass",
            "fixed": true,
            "message": format!("Added {dir_label} to the user PATH. Open a new terminal to run agent-plugins by name."),
            "hint": Value::Null,
        })
    } else if let Some(error) = repair_error {
        json!({
            "id": "path.cli",
            "status": "warn",
            "message": format!("agent-plugins is not on PATH, and automatic repair failed: {error}"),
            "hint": manual_hint(),
        })
    } else if exe_dir
        .as_deref()
        .is_some_and(agent_plugins_core::env::user_path::contains)
    {
        json!({
            "id": "path.cli",
            "status": "warn",
            "message": "agent-plugins is already in the saved user PATH, but not in this shell's PATH yet.",
            "hint": "Open a new terminal window so it picks up the updated user PATH.",
        })
    } else {
        json!({
            "id": "path.cli",
            "status": "warn",
            "message": "agent-plugins is not on PATH.",
            "hint": manual_hint(),
        })
    }
}

fn join_state_label(join: &JoinState) -> &'static str {
    match join {
        JoinState::Domain(_) => "domain",
        JoinState::Cloud => "cloud",
        JoinState::Workgroup => "workgroup",
        JoinState::NotApplicable => "not-applicable",
    }
}

fn classify_health_failure(
    error: &ApiError,
    marketplace_url: &str,
    host: &str,
    proxy: &ProxySnapshot,
    download_url: Option<&str>,
    is_windows: bool,
) -> (&'static str, String) {
    let download_hint = || match download_url {
        Some(url) => format!("Update agent-plugins from {url}."),
        None => "Update agent-plugins from your marketplace portal.".to_string(),
    };
    match marketplace::classify_network_failure(error.status(), error.message()) {
        Some(NetworkFailureKind::Dns) => (
            "dns",
            format!(
                "Check your VPN or corporate network connection and verify the marketplace host ({host}). In WSL, check /etc/resolv.conf and Windows VPN DNS."
            ),
        ),
        Some(NetworkFailureKind::TlsUntrustedCert) => {
            let lower = error.message().to_ascii_lowercase();
            let clock_prefix = if lower.contains("expired") || lower.contains("valid yet") {
                "Check that this computer's date and time are right. "
            } else {
                ""
            };
            let ca_guidance = if is_windows {
                format!(
                    "Verify your corporate root CA is in the Windows certificate store or check proxy SSL inspection bypass for {host}."
                )
            } else {
                format!(
                    "On WSL/Linux, install your corporate root CA into /usr/local/share/ca-certificates/ and run `sudo update-ca-certificates`, or check proxy SSL inspection bypass for {host}."
                )
            };
            ("tls_untrusted_cert", format!("{clock_prefix}{ca_guidance}"))
        }
        Some(NetworkFailureKind::ProxyAuthRequired) => (
            "proxy_auth_required",
            format!(
                "Proxy requires authentication (HTTP 407). Check if internal host {host} should be in NO_PROXY or Windows proxy bypass."
            ),
        ),
        Some(NetworkFailureKind::ProxyInterception) => (
            "proxy_interception",
            format!(
                "A proxy block or network sign-in page intercepted the API instead of JSON. Check NO_PROXY / Windows proxy bypass for {host}, or sign in to the network/VPN."
            ),
        ),
        Some(NetworkFailureKind::ConnectFailed) => {
            let mut hint = format!(
                "Check your VPN, firewall, and HTTPS_PROXY / NO_PROXY settings for {host}."
            );
            if proxy.pac_configured && !proxy.has_static_proxy() {
                hint.push_str(" Windows AutoConfigURL (PAC) is set, and agent-plugins does not evaluate PAC scripts.");
            }
            ("connect_failed", hint)
        }
        Some(NetworkFailureKind::Timeout) => (
            "timeout",
            format!(
                "Request timed out reaching {host}. Check VPN or proxy reachability and retry with `agent-plugins doctor --timeout 30 --json`."
            ),
        ),
        Some(NetworkFailureKind::ServerError) => {
            let status_note = error
                .status()
                .map(|status| format!("HTTP {status}"))
                .unwrap_or_else(|| "a server error".to_string());
            (
                "server_error",
                format!(
                    "Local network reached the server, but it answered {status_note}. Retry shortly or contact marketplace admins."
                ),
            )
        }
        Some(NetworkFailureKind::ClientOutdated) => ("client_outdated", download_hint()),
        None => (
            "unexpected_response",
            format!(
                "Verify marketplaceUrl ({marketplace_url}) points to the Agent Plugins marketplace server."
            ),
        ),
    }
}

fn classify_auth_failure(
    error: &ApiError,
    auth_mode: &AuthMode,
    identity: &HostIdentity,
    host: &str,
    proxy: &ProxySnapshot,
    download_url: Option<&str>,
    is_windows: bool,
) -> (&'static str, String) {
    let lower = error.message().to_ascii_lowercase();
    if lower.contains("0x80090311")
        || error
            .message()
            .contains(host_identity::NO_DOMAIN_CONTROLLER)
    {
        return (
            "no_domain_controller",
            "Connect to the corporate VPN or network so Windows can reach Active Directory."
                .to_string(),
        );
    }
    if lower.contains("0x8009030e") || lower.contains("0x8009030c") {
        return (
            "kerberos_ticket",
            "Lock and unlock Windows (or check `klist`) to refresh your Kerberos credentials."
                .to_string(),
        );
    }
    if lower.contains("0x80090303") || lower.contains("0x80090322") {
        return (
            "kerberos_spn",
            format!(
                "Verify the canonical hostname in marketplaceUrl ({host}, not an IP or CNAME) or ask marketplace admins to check the HTTP/{host} SPN."
            ),
        );
    }
    if lower.contains("0x80090324") {
        return (
            "clock_skew",
            "Turn on \"Set time automatically\" in Windows Settings to fix clock skew.".to_string(),
        );
    }
    match error.status() {
        Some(401) => match auth_mode {
            AuthMode::Token(_) => (
                "token_rejected",
                "The token in AGENT_PLUGINS_TOKEN expired or was revoked. Create a new one in the marketplace portal."
                    .to_string(),
            ),
            AuthMode::DevHeader(_) if !is_windows => (
                "wsl_no_token",
                "WSL/Linux cannot use Windows Kerberos SSO directly. Set AGENT_PLUGINS_TOKEN from the marketplace portal or run agent-plugins from Windows."
                    .to_string(),
            ),
            AuthMode::Negotiate(_)
                if proxy.has_static_proxy() && !proxy.marketplace_bypassed_by_no_proxy =>
            {
                (
                    "proxy_stripped_auth",
                    format!(
                        "Your corporate proxy may be stripping Windows Negotiate authentication. Add {host} to NO_PROXY or Windows proxy bypass."
                    ),
                )
            }
            AuthMode::Negotiate(_) => (
                "kerberos_ticket",
                "The marketplace rejected Windows Negotiate sign-in (HTTP 401). Lock and unlock Windows (or check `klist`) to refresh Kerberos credentials."
                    .to_string(),
            ),
            AuthMode::DevHeader(_) => (
                "token_required",
                "This Windows computer is not domain- or Entra-joined, so Kerberos SSO is unavailable. Set AGENT_PLUGINS_TOKEN from the marketplace portal."
                    .to_string(),
            ),
        },
        Some(403) => (
            "forbidden",
            format!(
                "Signed in as {}, but the marketplace denied access (blocked account or missing permissions). Contact marketplace admins.",
                identity.account
            ),
        ),
        _ => {
            if marketplace::classify_network_failure(error.status(), error.message()).is_some() {
                return classify_health_failure(
                    error,
                    host,
                    host,
                    proxy,
                    download_url,
                    is_windows,
                );
            }
            (
                "auth_failed",
                format!(
                    "Could not sign in with {}. Check your corporate network/sign-in or set AGENT_PLUGINS_TOKEN.",
                    auth_mode.describe()
                ),
            )
        }
    }
}

fn doctor_text(data: &Value) -> String {
    let mut text = Text::default();
    for check in data["checks"].as_array().into_iter().flatten() {
        text.line(format!(
            "{:<6} {:<22} {}",
            plain(&check["status"]),
            plain(&check["id"]),
            plain(&check["message"])
        ));
        if let Some(hint) = check["hint"].as_str() {
            text.line(format!("       {hint}"));
        }
    }
    text.into_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_plugins_core::marketplace::TokenKind;

    #[test]
    fn health_failure_classifier_covers_all_causes() {
        let proxy = ProxySnapshot::default();
        let pac_proxy = ProxySnapshot {
            auto_config_url: Some("https://pac.corp.test/proxy.pac".to_string()),
            pac_configured: true,
            ..ProxySnapshot::default()
        };
        let host = "marketplace.contoso.test";
        let url = "https://marketplace.contoso.test";

        let (cause, hint) = classify_health_failure(
            &ApiError::Transport(format!(
                "{} {url}/api/health: dns error: failed to lookup address information",
                marketplace::CONNECT_FAILURE
            )),
            url,
            host,
            &proxy,
            None,
            false,
        );
        assert_eq!(cause, "dns");
        assert!(hint.contains("/etc/resolv.conf"), "{hint}");

        let (cause, hint_win) = classify_health_failure(
            &ApiError::Transport(format!(
                "{} {host} isn't trusted by this computer (it has expired).",
                marketplace::TLS_CERT_UNTRUSTED
            )),
            url,
            host,
            &proxy,
            None,
            true,
        );
        assert_eq!(cause, "tls_untrusted_cert");
        assert!(hint_win.contains("date and time"), "{hint_win}");
        assert!(hint_win.contains("Windows certificate store"), "{hint_win}");

        let (cause, hint_linux) = classify_health_failure(
            &ApiError::Transport(format!(
                "{} {host} isn't trusted by this computer (unknown issuer).",
                marketplace::TLS_CERT_UNTRUSTED
            )),
            url,
            host,
            &proxy,
            None,
            false,
        );
        assert_eq!(cause, "tls_untrusted_cert");
        assert!(
            hint_linux.contains("update-ca-certificates"),
            "{hint_linux}"
        );

        let (cause, hint) = classify_health_failure(
            &ApiError::Status {
                status: 407,
                message: "HTTP 407 Proxy Authentication Required".to_string(),
                body: String::new(),
            },
            url,
            host,
            &proxy,
            None,
            true,
        );
        assert_eq!(cause, "proxy_auth_required");
        assert!(hint.contains("NO_PROXY"), "{hint}");

        let (cause, hint) = classify_health_failure(
            &ApiError::Transport(marketplace::proxy_interception_error(
                &format!("{url}/api/health"),
                Some("text/html"),
            )),
            url,
            host,
            &proxy,
            None,
            true,
        );
        assert_eq!(cause, "proxy_interception");
        assert!(hint.contains("NO_PROXY"), "{hint}");

        let (cause, hint) = classify_health_failure(
            &ApiError::Transport(format!(
                "{} {url}/api/health: connection refused",
                marketplace::CONNECT_FAILURE
            )),
            url,
            host,
            &pac_proxy,
            None,
            true,
        );
        assert_eq!(cause, "connect_failed");
        assert!(hint.contains("PAC"), "{hint}");

        let (cause, hint) = classify_health_failure(
            &ApiError::Transport(format!("{url}/api/health {}.", marketplace::TIMED_OUT)),
            url,
            host,
            &proxy,
            None,
            true,
        );
        assert_eq!(cause, "timeout");
        assert!(hint.contains("--timeout 30"), "{hint}");

        let (cause, hint) = classify_health_failure(
            &ApiError::Status {
                status: 503,
                message: "Service Unavailable".to_string(),
                body: String::new(),
            },
            url,
            host,
            &proxy,
            None,
            true,
        );
        assert_eq!(cause, "server_error");
        assert!(hint.contains("HTTP 503"), "{hint}");

        let (cause, hint) = classify_health_failure(
            &ApiError::Status {
                status: 426,
                message: "Upgrade Required".to_string(),
                body: String::new(),
            },
            url,
            host,
            &proxy,
            Some("https://marketplace.contoso.test/installed"),
            true,
        );
        assert_eq!(cause, "client_outdated");
        assert!(
            hint.contains("https://marketplace.contoso.test/installed"),
            "{hint}"
        );
    }

    #[test]
    fn auth_failure_classifier_covers_sspi_wsl_token_proxy_and_forbidden() {
        let host = "marketplace.contoso.test";
        let identity = HostIdentity {
            account: "CONTOSO\\alice".to_string(),
            join: JoinState::Domain("CONTOSO".to_string()),
        };
        let no_proxy = ProxySnapshot::default();
        let active_proxy = ProxySnapshot {
            https_proxy: Some("http://proxy.corp.test:3128".to_string()),
            marketplace_bypassed_by_no_proxy: false,
            ..ProxySnapshot::default()
        };
        let negotiate = AuthMode::Negotiate("CONTOSO".to_string());

        for (code, expected) in [
            ("0x80090311", "no_domain_controller"),
            ("0x8009030E", "kerberos_ticket"),
            ("0x8009030C", "kerberos_ticket"),
            ("0x80090303", "kerberos_spn"),
            ("0x80090322", "kerberos_spn"),
            ("0x80090324", "clock_skew"),
        ] {
            let (cause, _) = classify_auth_failure(
                &ApiError::Transport(format!("SSPI failed (Windows code {code})")),
                &negotiate,
                &identity,
                host,
                &no_proxy,
                None,
                true,
            );
            assert_eq!(cause, expected, "{code}");
        }

        let err_401 = ApiError::Status {
            status: 401,
            message: "Unauthorized".to_string(),
            body: String::new(),
        };
        let (cause, hint) = classify_auth_failure(
            &err_401,
            &AuthMode::DevHeader("alice".to_string()),
            &HostIdentity {
                account: "alice".to_string(),
                join: JoinState::NotApplicable,
            },
            host,
            &no_proxy,
            None,
            false,
        );
        assert_eq!(cause, "wsl_no_token");
        assert!(hint.contains("AGENT_PLUGINS_TOKEN"), "{hint}");

        let (cause, hint) = classify_auth_failure(
            &err_401,
            &AuthMode::Token(TokenKind::Read),
            &identity,
            host,
            &no_proxy,
            None,
            false,
        );
        assert_eq!(cause, "token_rejected");
        assert!(hint.contains("AGENT_PLUGINS_TOKEN"), "{hint}");

        let (cause, hint) = classify_auth_failure(
            &err_401,
            &negotiate,
            &identity,
            host,
            &active_proxy,
            None,
            true,
        );
        assert_eq!(cause, "proxy_stripped_auth");
        assert!(hint.contains("NO_PROXY"), "{hint}");

        let (cause, hint) = classify_auth_failure(
            &ApiError::Status {
                status: 403,
                message: "Forbidden".to_string(),
                body: String::new(),
            },
            &negotiate,
            &identity,
            host,
            &no_proxy,
            None,
            true,
        );
        assert_eq!(cause, "forbidden");
        assert!(hint.contains("CONTOSO\\alice"), "{hint}");
    }
}
