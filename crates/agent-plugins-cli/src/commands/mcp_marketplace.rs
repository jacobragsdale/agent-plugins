//! Lean 3-tool local MCP server (`agent-plugins mcp-marketplace`).
//!
//! Speaks newline-delimited JSON-RPC 2.0 on stdio so Claude Desktop, Cursor,
//! GitHub Copilot, Grok Build, Claude Code, Codex, and OpenCode can:
//!   1. `search_marketplace` — find RBAC-authorized skills & MCP servers (with portal links)
//!   2. `read_skill`         — read `SKILL.md` or an exact file inside a skill package into context
//!   3. `install_skill`      — return a non-mutating marketplace review/install link for the user

use agent_plugins_core::artifact;
use agent_plugins_core::catalog::CatalogComponentKind;
use agent_plugins_core::delivery::{self, Catalog, CatalogPackage};
use agent_plugins_core::locator;
use agent_plugins_core::paths::SystemPaths;
use agent_plugins_core::search::{
    rank_packages, SearchMode, SearchOptions, NUDGE_MAX_RESULTS, PEER_PRIVACY_FLOOR,
};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{self, BufRead, Write};
use std::path::Path;

const PROTOCOL_VERSION: &str = "2025-03-26";
const DEFAULT_PORTAL_BASE: &str = "https://marketplace.contoso.internal";

pub fn run() -> i32 {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(error) => {
                write_json(
                    &mut out,
                    &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("Invalid JSON: {error}")}}),
                );
                continue;
            }
        };
        let id = request.get("id").cloned();
        let method = request
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if id.is_none() || method.starts_with("notifications/") {
            continue;
        }
        let params = request.get("params").cloned().unwrap_or(Value::Null);
        let reply = handle(id.unwrap(), method, &params);
        write_json(&mut out, &reply);
    }
    0
}

fn write_json(out: &mut impl Write, value: &Value) {
    if let Ok(text) = serde_json::to_string(value) {
        let _ = writeln!(out, "{text}");
        let _ = out.flush();
    }
}

fn handle(id: Value, method: &str, params: &Value) -> Value {
    match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "agent-plugins-marketplace",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "instructions": "Use search_marketplace to look up company skills and MCP servers the user has access to. Use mode 'explicit' when the user asks to search; mode 'nudge' is gated off until the user explicitly opts in via `agent-plugins config suggestions --on` and is limited to official and admin-verified team packages. Always include the returned marketplaceUrl as a Markdown link so the user can review details. Only call read_skill with userRequested=true after the user explicitly asks to inspect or apply that skill. Users always review and confirm installations in the marketplace themselves; install_skill returns a review link and does not install files automatically."
            }
        }),
        "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "tools": tool_schemas() }
        }),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let args = params.get("arguments").unwrap_or(&Value::Null);
            let result = match name {
                "search_marketplace" => tool_search(args),
                "read_skill" => tool_read_skill(args),
                "install_skill" => tool_install_skill(args),
                other => Err(format!("Unknown tool: {other}")),
            };
            match result {
                Ok(payload) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": payload }],
                        "isError": false
                    }
                }),
                Err(message) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": message }],
                        "isError": true
                    }
                }),
            }
        }
        other => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Method not found: {other}") }
        }),
    }
}

fn tool_schemas() -> Value {
    json!([
        {
            "name": "search_marketplace",
            "description": "Search the company Agent Plugins marketplace for skills and MCP servers the user has role-based access to. Supports mode 'explicit' (default, user-requested search) and mode 'nudge' (contextual suggestion limited to official and verified team packages, max 2 results). Returns ranked matches with qualityTier, reason, and clickable marketplaceUrl links.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Short topic or keywords (e.g. 'sql migration', 'incident triage', 'jira'). Leave empty in explicit mode to list popular items." },
                    "kind": { "type": "string", "enum": ["skill", "mcp"], "description": "Optional filter by kind." },
                    "mode": { "type": "string", "enum": ["explicit", "nudge"], "default": "explicit", "description": "Use 'explicit' for direct user searches or 'nudge' for high-confidence contextual suggestions restricted to official and verified team packages." }
                }
            }
        },
        {
            "name": "read_skill",
            "description": "Read a skill's SKILL.md (or an exact relative file inside the skill package, excluding discovery.yaml) directly into context, along with its file list, qualityTier, and marketplaceUrl link. Requires an explicit user request (userRequested: true).",
            "inputSchema": {
                "type": "object",
                "required": ["id", "userRequested"],
                "properties": {
                    "id": { "type": "string", "description": "Package id as namespace/package (e.g. official/sql-migration-review)." },
                    "file": { "type": "string", "description": "Optional exact relative file path inside the skill package (defaults to SKILL.md)." },
                    "userRequested": { "type": "boolean", "description": "Must be true, confirming the user explicitly asked to read or use this skill." }
                }
            }
        },
        {
            "name": "install_skill",
            "description": "Return the marketplace review and install link for a skill or MCP server so the user can inspect and confirm installation themselves. Does not install packages or modify files on the computer.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": {
                    "id": { "type": "string", "description": "Package id as namespace/package (e.g. official/sql-migration-review)." }
                }
            }
        }
    ])
}

fn portal_url(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

fn is_access_or_not_found_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("http 401")
        || lower.contains("http 403")
        || lower.contains("http 404")
        || lower.contains("http 410")
        || lower.contains("unauthorized")
        || lower.contains("forbidden")
}

/// Only fall back to the cached catalog on offline/network failures — never
/// when the marketplace answered with an authorization or not-found denial.
fn should_fallback_to_cache(error: &str) -> bool {
    !is_access_or_not_found_error(error) && artifact::is_unreachable(error)
}

fn fetch_catalog_or_offline_cache(
    paths: &SystemPaths,
    base: &str,
) -> Result<(Catalog, bool), String> {
    match delivery::fetch_catalog(paths, base) {
        Ok(catalog) => Ok((catalog, true)),
        Err(error) if should_fallback_to_cache(&error) => delivery::cached_catalog(paths)
            .map(|c| (c, false))
            .ok_or_else(|| "Could not reach the marketplace.".to_string()),
        Err(error) => Err(error),
    }
}

fn parse_search_mode(args: &Value) -> Result<SearchMode, String> {
    match args.get("mode").and_then(Value::as_str).map(str::trim) {
        None | Some("") | Some("explicit") => Ok(SearchMode::Explicit),
        Some("nudge") => Ok(SearchMode::Nudge),
        Some(other) => Err(format!(
            "Unsupported mode '{other}'. Expected 'explicit' or 'nudge'."
        )),
    }
}

fn search_catalog_with_prefs(
    catalog: &Catalog,
    installed_ids: &HashSet<String>,
    caller_teams: &[String],
    base: &str,
    args: &Value,
    proactive_enabled: bool,
    declined_ids: &[String],
) -> Result<Value, String> {
    let mode = parse_search_mode(args)?;
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let kind_filter = args
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let kind = kind_filter.map(str::to_ascii_lowercase);
    let kind_filter = kind.as_deref();
    let route = match kind_filter {
        Some("mcp") => "mcp",
        Some("skill") => "skills",
        _ => "explore",
    };
    let browse_url = if query.is_empty() {
        portal_url(base, route)
    } else {
        portal_url(
            base,
            &format!(
                "{route}?q={}",
                url::form_urlencoded::byte_serialize(query.as_bytes()).collect::<String>()
            ),
        )
    };

    if mode == SearchMode::Nudge && !proactive_enabled {
        return Ok(json!({
            "mode": "nudge",
            "proactiveEnabled": false,
            "abstain": true,
            "marketplaceBrowseUrl": browse_url,
            "count": 0,
            "results": [],
            "message": "Proactive suggestions are turned off. Use explicit search when the user asks, or let them opt in with `agent-plugins config suggestions --on`.",
        }));
    }

    let limit = match mode {
        SearchMode::Nudge => NUDGE_MAX_RESULTS,
        SearchMode::Explicit => 10,
    };

    let hits = rank_packages(
        &catalog.packages,
        &SearchOptions {
            query,
            kind: kind_filter,
            tier: None,
            team: None,
            mode,
            caller_teams,
            limit,
            directory_ranking: false,
            excluded_ids: declined_ids,
        },
    );

    let results: Vec<Value> = hits
        .into_iter()
        .map(|hit| {
            let pkg = hit.package;
            let peer_users = pkg
                .peer_users_in_department
                .filter(|&count| count >= PEER_PRIVACY_FLOOR);
            json!({
                "id": pkg.id,
                "name": pkg.name,
                "kind": pkg.kind,
                "version": pkg.version,
                "description": pkg.description,
                "summary": pkg.summary,
                "tags": pkg.tags,
                "restricted": pkg.restricted,
                "qualityTier": pkg.effective_quality_tier(),
                "teamVerified": pkg.team_verified,
                "directoryLinked": pkg.directory_linked,
                "peerUsersInDepartment": peer_users,
                "reason": hit.reason,
                "winningComponent": hit.winning_component,
                "matchedTerms": hit.matched_terms,
                "closestAlternative": hit.closest_alternative,
                "abstain": hit.abstain,
                "installed": installed_ids.contains(&pkg.id),
                "marketplaceUrl": portal_url(base, &format!("p/{}", pkg.id)),
            })
        })
        .collect();

    Ok(json!({
        "mode": match mode {
            SearchMode::Explicit => "explicit",
            SearchMode::Nudge => "nudge",
        },
        "marketplaceBrowseUrl": browse_url,
        "count": results.len(),
        "results": results,
    }))
}

#[cfg(test)]
fn search_catalog(
    catalog: &Catalog,
    installed_ids: &HashSet<String>,
    caller_teams: &[String],
    base: &str,
    args: &Value,
) -> Result<Value, String> {
    search_catalog_with_prefs(catalog, installed_ids, caller_teams, base, args, true, &[])
}

fn caller_teams() -> Vec<String> {
    use agent_plugins_core::marketplace;
    marketplace::optional_metadata::<marketplace::Me>("me")
        .map(|me| me.teams.into_iter().map(|team| team.namespace).collect())
        .unwrap_or_default()
}

fn tool_search(args: &Value) -> Result<String, String> {
    let paths = SystemPaths::from_system()?;
    let prefs = agent_plugins_core::preferences::read_or_default(&paths);
    let declined = prefs.declined_list();
    let base = locator::marketplace_base_url().unwrap_or(DEFAULT_PORTAL_BASE);
    let (catalog, online) = fetch_catalog_or_offline_cache(&paths, base)?;
    let ledger = agent_plugins_core::executor::read_ledger(&paths).unwrap_or_default();
    let installed_ids: HashSet<String> = ledger.items.keys().cloned().collect();
    let teams = if online { caller_teams() } else { Vec::new() };
    let payload = search_catalog_with_prefs(
        &catalog,
        &installed_ids,
        &teams,
        base,
        args,
        prefs.proactive_suggestions,
        &declined,
    )?;
    serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())
}

fn validate_relative_file(rel: &str) -> Result<(), String> {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.contains('\\')
        || rel.contains('\0')
        || rel
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(format!(
            "Invalid file path '{rel}'. Provide a relative path inside the skill package without '..', leading '/', or backslashes."
        ));
    }
    Ok(())
}

fn normalize_dir(dir: &str) -> String {
    dir.replace('\\', "/")
        .trim_matches('/')
        .trim_start_matches("./")
        .to_string()
}

fn resolve_skill_file(
    files: &[String],
    skill_dirs: &[String],
    requested: Option<&str>,
    pkg_id: &str,
) -> Result<String, String> {
    match requested.map(str::trim).filter(|s| !s.is_empty()) {
        Some(rel) => {
            validate_relative_file(rel)?;
            if files.iter().any(|f| f == rel) {
                return Ok(rel.to_string());
            }
            let mut component_matches = Vec::new();
            for dir in skill_dirs {
                let norm = normalize_dir(dir);
                if norm.is_empty() || norm == "." {
                    continue;
                }
                let candidate = format!("{norm}/{rel}");
                if files.iter().any(|f| f == &candidate) && !component_matches.contains(&candidate)
                {
                    component_matches.push(candidate);
                }
            }
            match component_matches.as_slice() {
                [only] => Ok(only.clone()),
                [] => Err(format!(
                    "File {rel} was not found in {pkg_id}. Available: {}",
                    files.join(", ")
                )),
                _ => Err(format!(
                    "File {rel} matches multiple skills in {pkg_id}. Specify the exact relative path. Available: {}",
                    files.join(", ")
                )),
            }
        }
        None => {
            if files.iter().any(|f| f == "SKILL.md") {
                return Ok("SKILL.md".to_string());
            }
            for dir in skill_dirs {
                let norm = normalize_dir(dir);
                if !norm.is_empty() && norm != "." {
                    let candidate = format!("{norm}/SKILL.md");
                    if files.iter().any(|f| f == &candidate) {
                        return Ok(candidate);
                    }
                }
            }
            files
                .iter()
                .find(|f| f.ends_with("/SKILL.md"))
                .cloned()
                .ok_or_else(|| format!("{pkg_id} has no SKILL.md. Available: {}", files.join(", ")))
        }
    }
}

fn read_verified_file(root: &Path, relative: &str) -> Result<String, String> {
    let canonical_root = root
        .canonicalize()
        .map_err(|e| format!("Could not resolve package root: {e}"))?;
    let target = root.join(relative);
    let canonical_target = target
        .canonicalize()
        .map_err(|e| format!("Could not resolve {relative}: {e}"))?;
    if !canonical_target.starts_with(&canonical_root) {
        return Err(format!("Refused to read {relative} outside the package."));
    }
    std::fs::read_to_string(&canonical_target)
        .map_err(|e| format!("Could not read {relative}: {e}"))
}

fn tool_read_skill(args: &Value) -> Result<String, String> {
    if args.get("userRequested").and_then(Value::as_bool) != Some(true) {
        return Err(
            "read_skill requires an explicit user request (pass userRequested: true only after the user asks to inspect or apply this skill)."
                .to_string(),
        );
    }
    let id = args
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Provide id as namespace/package.".to_string())?;
    let paths = SystemPaths::from_system()?;
    let base = locator::marketplace_base_url().unwrap_or(DEFAULT_PORTAL_BASE);
    let (catalog, _) = fetch_catalog_or_offline_cache(&paths, base)?;
    let pkg = catalog
        .package(id)
        .ok_or_else(|| format!("{id} was not found or you do not have access to it."))?;
    let snapshot = delivery::fetch_package(
        &paths,
        base,
        &pkg.id,
        &pkg.version,
        &pkg.archive_url,
        &pkg.archive_digest,
    )?;
    let mut files = Vec::new();
    collect_files(&snapshot.root, &snapshot.root, &mut files);
    files.sort();

    let skill_dirs: Vec<String> = snapshot
        .item
        .components
        .iter()
        .filter(|c| c.kind == CatalogComponentKind::Skill)
        .map(|c| c.source.clone())
        .collect();

    let requested = args.get("file").and_then(Value::as_str);
    let chosen = resolve_skill_file(&files, &skill_dirs, requested, id)?;
    let content = read_verified_file(&snapshot.root, &chosen)?;

    serde_json::to_string_pretty(&json!({
        "id": pkg.id,
        "version": pkg.version,
        "qualityTier": pkg.effective_quality_tier(),
        "file": chosen,
        "files": files,
        "marketplaceUrl": portal_url(base, &format!("p/{}", pkg.id)),
        "content": content,
    }))
    .map_err(|e| e.to_string())
}

fn install_review_payload(pkg: &CatalogPackage, base: &str) -> Value {
    let url = portal_url(base, &format!("p/{}", pkg.id));
    let tier = pkg.effective_quality_tier();
    json!({
        "installed": false,
        "requiresHumanApproval": true,
        "id": pkg.id,
        "name": pkg.name,
        "kind": pkg.kind,
        "qualityTier": tier,
        "marketplaceUrl": url,
        "installLink": format!("agent-plugins://install/{}", pkg.id),
        "message": format!(
            "To install {} ({}), open {} in your browser and select Install.",
            pkg.name, tier, url
        ),
    })
}

fn tool_install_skill(args: &Value) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Provide id as namespace/package.".to_string())?;
    let paths = SystemPaths::from_system()?;
    let base = locator::marketplace_base_url().unwrap_or(DEFAULT_PORTAL_BASE);
    let catalog = delivery::fetch_catalog(&paths, base)?;
    let pkg = catalog
        .package(id)
        .ok_or_else(|| format!("{id} was not found or you do not have access to it."))?;
    let payload = install_review_payload(pkg, base);
    serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(root, &path, out);
        } else if path.is_file() {
            if let Ok(rel) = path.strip_prefix(root) {
                let s = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                if s != "agent-plugins.json" && !agent_plugins_core::listing::is_listing_path(&s) {
                    out.push(s);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_package(
        id: &str,
        name: &str,
        desc: &str,
        tags: &[&str],
        tier: &str,
        team_verified: bool,
    ) -> CatalogPackage {
        let (ns, slug) = id.split_once('/').expect("ns/pkg");
        CatalogPackage {
            id: id.to_string(),
            namespace: ns.to_string(),
            package_id: slug.to_string(),
            kind: "skill".to_string(),
            name: name.to_string(),
            description: desc.to_string(),
            version: "1.2.0".to_string(),
            tags: tags.iter().map(|s| s.to_string()).collect(),
            quality_tier: tier.to_string(),
            team_verified,
            ..CatalogPackage::default()
        }
    }

    #[test]
    fn nudge_mode_excludes_unverified_teams_and_community_and_caps_results() {
        let mut official_one = sample_package(
            "official/sql-migration-review",
            "SQL Migration Review",
            "Review PostgreSQL and SQL Server migrations.",
            &["sql", "migration"],
            "official",
            true,
        );
        official_one.peer_users_in_department = Some(12);

        let verified_team = sample_package(
            "data-team/sql-style",
            "SQL Style Guide",
            "SQL migration and query style guide.",
            &["sql", "migration"],
            "team",
            true,
        );
        let official_two = sample_package(
            "official/sql-perf",
            "SQL Performance Tuning",
            "SQL migration indexing and query tuning.",
            &["sql", "migration"],
            "official",
            true,
        );
        let unverified_team = sample_package(
            "rogue-team/sql-helper",
            "SQL Migration Helper",
            "Unverified team SQL migration helper.",
            &["sql", "migration"],
            "team",
            false,
        );
        let community = sample_package(
            "alex/sql-notes",
            "SQL Migration Notes",
            "Personal SQL migration notes.",
            &["sql", "migration"],
            "community",
            false,
        );

        let catalog = Catalog {
            packages: vec![
                unverified_team,
                community,
                official_one,
                verified_team,
                official_two,
            ],
            ..Catalog::default()
        };
        let installed: HashSet<String> = ["official/sql-migration-review".to_string()].into();

        let payload = search_catalog(
            &catalog,
            &installed,
            &[],
            "https://marketplace.contoso.internal",
            &json!({ "query": "sql migration", "mode": "nudge" }),
        )
        .expect("nudge search");

        assert_eq!(payload["mode"], "nudge");
        let results = payload["results"].as_array().expect("results");
        assert!(results.len() <= 2, "nudge caps at 2 results: {results:?}");
        assert!(!results.is_empty());
        for entry in results {
            let id = entry["id"].as_str().expect("id");
            assert_ne!(id, "rogue-team/sql-helper");
            assert_ne!(id, "alex/sql-notes");
            assert!(
                entry["qualityTier"] == "official" || entry["teamVerified"] == true,
                "nudge returned unverified entry: {entry}"
            );
            assert!(entry["reason"].as_str().is_some_and(|r| !r.is_empty()));
            assert!(entry["marketplaceUrl"]
                .as_str()
                .is_some_and(|u| u.starts_with("https://marketplace.contoso.internal/p/")));
        }
        let first = &results[0];
        assert_eq!(first["id"], "official/sql-migration-review");
        assert_eq!(first["installed"], true);
        assert_eq!(first["peerUsersInDepartment"], 12);
    }

    #[test]
    fn browse_link_follows_kind_and_personalizes_verified_results() {
        let catalog = Catalog {
            packages: vec![sample_package(
                "contoso/batch",
                "Batch failure",
                "",
                &[],
                "team",
                true,
            )],
            ..Default::default()
        };
        let base = "https://marketplace.contoso.test";
        for (kind, route) in [
            (Some("MCP"), "mcp"),
            (Some("Skill"), "skills"),
            (Some("mixed"), "explore"),
            (None, "explore"),
        ] {
            for (query, suffix) in [("", ""), ("batch failure", "?q=batch+failure")] {
                let data = search_catalog(
                    &catalog,
                    &HashSet::new(),
                    &["contoso".into()],
                    base,
                    &json!({"kind":kind,"query":query}),
                )
                .unwrap();
                assert_eq!(
                    data["marketplaceBrowseUrl"],
                    format!("{base}/{route}{suffix}")
                );
                if kind.is_none() {
                    let reason = data["results"][0]["reason"].as_str().unwrap_or_default();
                    assert!(
                        reason.starts_with("Verified for your team"),
                        "unexpected reason: {reason}"
                    );
                }
            }
        }
    }

    #[test]
    fn install_skill_returns_non_mutating_review_payload_even_for_pure_skills() {
        let pkg = sample_package(
            "official/sql-migration-review",
            "SQL Migration Review",
            "Review SQL migrations.",
            &["sql"],
            "official",
            true,
        );
        let payload = install_review_payload(&pkg, "https://marketplace.contoso.internal");
        assert_eq!(payload["installed"], false);
        assert_eq!(payload["requiresHumanApproval"], true);
        assert_eq!(payload["id"], "official/sql-migration-review");
        assert_eq!(payload["name"], "SQL Migration Review");
        assert_eq!(payload["kind"], "skill");
        assert_eq!(payload["qualityTier"], "official");
        assert_eq!(
            payload["marketplaceUrl"],
            "https://marketplace.contoso.internal/p/official/sql-migration-review"
        );
        assert_eq!(
            payload["installLink"],
            "agent-plugins://install/official/sql-migration-review"
        );
        assert!(payload["message"]
            .as_str()
            .expect("message")
            .contains("open https://marketplace.contoso.internal/p/official/sql-migration-review in your browser and select Install"));
    }

    #[test]
    fn read_skill_rejects_traversal_and_unrelated_suffix_matching() {
        let files = vec![
            "other/secret.md".to_string(),
            "skills/review/SKILL.md".to_string(),
            "skills/review/references/checklist.md".to_string(),
        ];
        let skill_dirs = vec!["skills/review".to_string()];

        // Default picks SKILL.md inside component dir.
        assert_eq!(
            resolve_skill_file(&files, &skill_dirs, None, "official/review").expect("default"),
            "skills/review/SKILL.md"
        );

        // Exact relative path works.
        assert_eq!(
            resolve_skill_file(
                &files,
                &skill_dirs,
                Some("skills/review/references/checklist.md"),
                "official/review"
            )
            .expect("exact"),
            "skills/review/references/checklist.md"
        );

        // Unambiguous component-relative path works.
        assert_eq!(
            resolve_skill_file(
                &files,
                &skill_dirs,
                Some("references/checklist.md"),
                "official/review"
            )
            .expect("component relative"),
            "skills/review/references/checklist.md"
        );

        // Arbitrary suffix in an unrelated directory is rejected.
        assert!(
            resolve_skill_file(&files, &skill_dirs, Some("secret.md"), "official/review").is_err()
        );

        // Path traversal, leading slash, backslashes, and dot segments are rejected.
        for bad in [
            "../SKILL.md",
            "skills/review/../../etc/passwd",
            "/etc/passwd",
            r"skills\review\SKILL.md",
            "./SKILL.md",
            "skills//review/SKILL.md",
        ] {
            assert!(
                resolve_skill_file(&files, &skill_dirs, Some(bad), "official/review").is_err(),
                "expected rejection for {bad}"
            );
        }
    }

    #[test]
    fn read_skill_rejects_ambiguous_component_relative_file() {
        let files = vec![
            "skills/one/guide.md".to_string(),
            "skills/two/guide.md".to_string(),
        ];
        let skill_dirs = vec!["skills/one".to_string(), "skills/two".to_string()];
        let err = resolve_skill_file(&files, &skill_dirs, Some("guide.md"), "official/pack")
            .expect_err("ambiguous");
        assert!(err.contains("multiple skills"), "{err}");
    }

    #[test]
    fn cache_fallback_refuses_auth_and_not_found_denials() {
        assert!(!should_fallback_to_cache(
            "Could not download the artifact (HTTP 401): Unauthorized"
        ));
        assert!(!should_fallback_to_cache(
            "Could not download the artifact (HTTP 403): Forbidden"
        ));
        assert!(!should_fallback_to_cache(
            "Could not download the artifact (HTTP 404): Not found"
        ));
        assert!(should_fallback_to_cache(
            "Could not connect to https://marketplace.contoso.internal/api/v2/catalog: connection refused"
        ));
        assert!(should_fallback_to_cache(
            "https://marketplace.contoso.internal/api/v2/catalog timed out."
        ));
    }

    #[test]
    fn proactive_nudge_is_gated_off_by_default_and_declines_exclude_results() {
        let pkg = sample_package(
            "official/sql-migration-review",
            "SQL Migration Review",
            "Review PostgreSQL migrations.",
            &["sql", "migration"],
            "official",
            true,
        );
        let catalog = Catalog {
            packages: vec![pkg],
            ..Catalog::default()
        };

        // Proactive suggestions off -> nudge abstains with 0 results.
        let gated = search_catalog_with_prefs(
            &catalog,
            &HashSet::new(),
            &[],
            "https://marketplace.contoso.internal",
            &json!({ "query": "sql migration", "mode": "nudge" }),
            false,
            &[],
        )
        .expect("gated nudge");
        assert_eq!(gated["proactiveEnabled"], false);
        assert_eq!(gated["abstain"], true);
        assert_eq!(gated["count"], 0);

        // Declined package is excluded even in explicit search.
        let declined = search_catalog_with_prefs(
            &catalog,
            &HashSet::new(),
            &[],
            "https://marketplace.contoso.internal",
            &json!({ "query": "sql migration", "mode": "explicit" }),
            true,
            &["official/sql-migration-review".to_string()],
        )
        .expect("declined search");
        assert_eq!(declined["count"], 0);
    }

    #[test]
    fn read_skill_requires_explicit_user_request_and_excludes_discovery_yaml() {
        let err = tool_read_skill(&json!({ "id": "official/sql-migration-review" }))
            .expect_err("must require userRequested");
        assert!(err.contains("userRequested: true"), "{err}");

        let err_false = tool_read_skill(&json!({
            "id": "official/sql-migration-review",
            "userRequested": false
        }))
        .expect_err("must reject userRequested: false");
        assert!(err_false.contains("userRequested: true"), "{err_false}");

        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("SKILL.md"), "# skill").unwrap();
        std::fs::write(dir.path().join("discovery.yaml"), "version: 1\n").unwrap();
        std::fs::write(dir.path().join("agent-plugins.json"), "{}").unwrap();
        let mut files = Vec::new();
        collect_files(dir.path(), dir.path(), &mut files);
        assert_eq!(files, vec!["SKILL.md"]);
    }
}
