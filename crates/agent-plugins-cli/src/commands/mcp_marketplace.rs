//! Lean 3-tool local MCP server (`agent-plugins mcp-marketplace`).
//!
//! Speaks newline-delimited JSON-RPC 2.0 on stdio so Claude Desktop, Cursor,
//! GitHub Copilot, Grok Build, Claude Code, Codex, and OpenCode can:
//!   1. `search_marketplace` — find RBAC-authorized skills & MCP servers (with portal links)
//!   2. `read_skill`         — read `SKILL.md` or a sibling file directly into context
//!   3. `install_skill`      — install a skill locally (MCP servers return a portal link for approval)

use agent_plugins_core::application::{self, RuntimeState};
use agent_plugins_core::delivery;
use agent_plugins_core::locator;
use agent_plugins_core::paths::SystemPaths;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

const PROTOCOL_VERSION: &str = "2025-03-26";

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
                "instructions": "Use search_marketplace to find company skills and MCP servers. Always include the returned marketplaceUrl as a clickable Markdown link when suggesting a skill or MCP server so the user can view details or browse more. Use read_skill to read a skill on the fly, or install_skill to save a skill locally."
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
            "description": "Search the company Agent Plugins marketplace for skills and MCP servers the user has role-based access to. Returns matching packages with direct clickable marketplaceUrl links. Always share the marketplaceUrl with the user when recommending an item.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Short topic or keywords (e.g. 'sql migration', 'incident triage', 'jira'). Leave empty to list popular items." },
                    "kind": { "type": "string", "enum": ["skill", "mcp"], "description": "Optional filter by kind." }
                }
            }
        },
        {
            "name": "read_skill",
            "description": "Read a skill's SKILL.md (or a named file inside the skill folder) directly into context, along with its file list and marketplaceUrl link.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": {
                    "id": { "type": "string", "description": "Package id as namespace/package (e.g. official/sql-migration-review)." },
                    "file": { "type": "string", "description": "Optional relative file path inside the skill (defaults to SKILL.md)." }
                }
            }
        },
        {
            "name": "install_skill",
            "description": "Install a skill from the company marketplace onto this computer so it stays available and synced across chats. Only pure skills auto-install; MCP servers return their marketplaceUrl for the user to review and approve.",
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

fn portal_url(path: &str) -> String {
    let base = locator::marketplace_base_url().unwrap_or("https://marketplace.contoso.internal");
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

fn tool_search(args: &Value) -> Result<String, String> {
    let paths = SystemPaths::from_system()?;
    let base = locator::marketplace_base_url().unwrap_or("https://marketplace.contoso.internal");
    let catalog = delivery::fetch_catalog(&paths, base).or_else(|_| {
        delivery::cached_catalog(&paths)
            .ok_or_else(|| "Could not reach the marketplace.".to_string())
    })?;
    let ledger = agent_plugins_core::executor::read_ledger(&paths).unwrap_or_default();
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let kind_filter = args.get("kind").and_then(Value::as_str);
    let words: Vec<&str> = query.split_whitespace().collect();

    let mut matches: Vec<Value> = catalog
        .packages
        .iter()
        .filter(|pkg| kind_filter.is_none_or(|k| pkg.kind == k))
        .filter(|pkg| {
            if words.is_empty() {
                return true;
            }
            let hay = format!(
                "{} {} {} {} {}",
                pkg.id,
                pkg.name,
                pkg.description,
                pkg.tags.join(" "),
                pkg.namespace
            )
            .to_ascii_lowercase();
            words.iter().all(|w| hay.contains(w))
        })
        .take(10)
        .map(|pkg| {
            json!({
                "id": pkg.id,
                "name": pkg.name,
                "kind": pkg.kind,
                "version": pkg.version,
                "description": pkg.description,
                "tags": pkg.tags,
                "restricted": pkg.restricted,
                "installed": ledger.items.contains_key(&pkg.id),
                "marketplaceUrl": portal_url(&format!("p/{}", pkg.id)),
            })
        })
        .collect();
    if matches.is_empty() && !words.is_empty() {
        matches = Vec::new();
    }
    let browse_url = if query.is_empty() {
        portal_url("skills")
    } else {
        portal_url(&format!(
            "skills?q={}",
            url::form_urlencoded::byte_serialize(query.as_bytes()).collect::<String>()
        ))
    };
    serde_json::to_string_pretty(&json!({
        "marketplaceBrowseUrl": browse_url,
        "count": matches.len(),
        "results": matches,
    }))
    .map_err(|e| e.to_string())
}

fn tool_read_skill(args: &Value) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Provide id as namespace/package.".to_string())?;
    let paths = SystemPaths::from_system()?;
    let base = locator::marketplace_base_url().unwrap_or("https://marketplace.contoso.internal");
    let catalog = delivery::fetch_catalog(&paths, base).or_else(|_| {
        delivery::cached_catalog(&paths)
            .ok_or_else(|| "Could not reach the marketplace.".to_string())
    })?;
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

    let requested = args.get("file").and_then(Value::as_str).map(str::trim);
    let chosen = match requested {
        Some(rel) if !rel.is_empty() => files
            .iter()
            .find(|f| f.as_str() == rel || f.ends_with(&format!("/{rel}")))
            .cloned()
            .ok_or_else(|| {
                format!(
                    "File {rel} was not found in {id}. Available: {}",
                    files.join(", ")
                )
            })?,
        _ => files
            .iter()
            .find(|f| f.ends_with("/SKILL.md") || f.as_str() == "SKILL.md")
            .cloned()
            .ok_or_else(|| format!("{id} has no SKILL.md. Available: {}", files.join(", ")))?,
    };
    let content = std::fs::read_to_string(snapshot.root.join(&chosen))
        .map_err(|e| format!("Could not read {chosen}: {e}"))?;
    serde_json::to_string_pretty(&json!({
        "id": pkg.id,
        "version": pkg.version,
        "file": chosen,
        "files": files,
        "marketplaceUrl": portal_url(&format!("p/{}", pkg.id)),
        "content": content,
    }))
    .map_err(|e| e.to_string())
}

fn tool_install_skill(args: &Value) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Provide id as namespace/package.".to_string())?;
    let paths = SystemPaths::from_system()?;
    let base = locator::marketplace_base_url().unwrap_or("https://marketplace.contoso.internal");
    let catalog = delivery::fetch_catalog(&paths, base)?;
    let pkg = catalog
        .package(id)
        .ok_or_else(|| format!("{id} was not found or you do not have access to it."))?;
    let url = portal_url(&format!("p/{}", pkg.id));
    if pkg.kind != "skill" {
        return Ok(serde_json::to_string_pretty(&json!({
            "installed": false,
            "requiresHumanApproval": true,
            "id": pkg.id,
            "kind": pkg.kind,
            "marketplaceUrl": url,
            "message": format!("{} includes an MCP server and requires your approval. Open {url} in your browser to review and install it.", pkg.name),
        }))
        .unwrap_or_default());
    }
    let runtime = RuntimeState::new();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(application::install_item(&runtime, id, false, None, None))?;
    Ok(serde_json::to_string_pretty(&json!({
        "installed": true,
        "id": pkg.id,
        "name": pkg.name,
        "version": pkg.version,
        "marketplaceUrl": url,
        "message": format!("Installed {} {} into your connected AI apps. View details at {url}.", pkg.name, pkg.version),
    }))
    .unwrap_or_default())
}

fn collect_files(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<String>) {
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
                if s != "agent-plugins.json" {
                    out.push(s);
                }
            }
        }
    }
}
