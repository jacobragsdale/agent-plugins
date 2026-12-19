//! Read-only commands: whoami, search, show, list, agents, doctor.

use super::{api, base_url, cached_state, paths, status_word, Target};
use crate::cli::{DoctorArgs, ItemKind, ListArgs, SearchArgs, SearchKind, ShowArgs};
use crate::error::CliError;
use crate::output::{listed, plain, truncate, Report, Text};
use agent_plugins_core::agent_profiles::{self, AgentProfile, TargetId};
use agent_plugins_core::app_state::{CatalogItemState, PackageKind};
use agent_plugins_core::catalog::{CatalogComponent, CatalogComponentKind};
use agent_plugins_core::delivery::{self, Catalog, CatalogPackage};
use agent_plugins_core::install::ItemStatus;
use agent_plugins_core::search::{rank_packages, SearchMode, SearchOptions, PEER_PRIVACY_FLOOR};
use agent_plugins_core::{host_identity, marketplace};
use reqwest::Method;
use serde_json::{json, Value};
use std::path::Path;

pub fn whoami() -> Result<Report, CliError> {
    let base = base_url()?;
    let mode = marketplace::auth_mode();
    let host = host_identity::current().account;
    let me = api(Method::GET, "me", None)?;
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
            plain(&token["name"].clone()),
            plain(&token["scope"].clone()),
            plain(&token["namespace"].clone())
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
pub(crate) fn catalog() -> Result<(Catalog, bool), CliError> {
    let paths = paths()?;
    let base = base_url()?;
    match delivery::fetch_catalog(&paths, base) {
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

pub fn search(args: &SearchArgs) -> Result<Report, CliError> {
    let query = args.query.join(" ");
    let (catalog, stale) = catalog()?;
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
            })
        }).collect::<Vec<_>>(),
        "bundles": bundles.iter().map(|bundle| json!({
            "id": bundle.id,
            "name": bundle.name,
            "description": bundle.description,
            "members": bundle.members,
            "composition": bundle.composition,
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

pub fn show(args: &ShowArgs) -> Result<Report, CliError> {
    let target = Target::parse(&args.target)?;
    if target.component.is_some() {
        return Err(CliError::usage(
            "Show a package or bundle as <namespace>/<id>[@<version>].",
        ));
    }
    let id = target.package_id();
    let path = format!("packages/{id}");
    let mut detail = match api(Method::GET, &path, None) {
        Ok(detail) => detail,
        Err(CliError::NotFound(_)) if target.version.is_none() => {
            return show_bundle(&id);
        }
        Err(error) => return Err(error),
    };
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
        match delivery::fetch_package(&paths, base_url()?, &id, version, &url, &digest) {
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
            )?;
        }
    }
    detail["notes"] = json!(notes);
    let text = show_text(&detail, &id, args.include_files);
    Report::new(detail, text)
}

fn show_bundle(id: &str) -> Result<Report, CliError> {
    let bundle = api(Method::GET, &format!("bundles/{id}"), None)?;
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

pub fn doctor(args: &DoctorArgs, _json_output: bool) -> Result<Report, CliError> {
    let mut checks = Vec::new();
    let cli_on_path = agent_plugins_core::env::find_program("agent-plugins").is_some();
    if !cli_on_path && args.fix {
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
        {
            let _ = agent_plugins_core::env::user_path::add(&dir);
        }
    }
    checks.push(json!({
        "id": "path.cli",
        "status": if cli_on_path { "pass" } else { "warn" },
        "message": if cli_on_path {
            "agent-plugins is on PATH.".to_string()
        } else {
            "agent-plugins is not on PATH.".to_string()
        },
        "hint": (!cli_on_path).then_some("Add the folder containing agent-plugins to your PATH."),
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
        "selectedApps":selected, "detectedApps":detected, "message":message,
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
    let data = json!({
        "ok": true,
        "environment": agent_plugins_core::env::environment_kind(),
        "checks": checks,
        "apps": apps,
    });
    let text = doctor_text(&data);
    Report::new(data, text)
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
