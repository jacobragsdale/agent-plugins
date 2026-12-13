//! Claude Cowork export: one `.zip` plugin per package or bundle.
//!
//! Claude Cowork loads plugins from `Customize > Plugins` rather than from
//! `~/.agents/skills`. A Cowork plugin is a zip holding
//! `.claude-plugin/plugin.json`, a `skills/` folder, and, when the plugin
//! carries MCP servers, `.mcp.json`. The export reads Manifest v2 package
//! roots (the same immutable per-version archives the marketplace serves), so
//! the web portal, the desktop app, and the CLI produce the same bytes.

use crate::catalog::{materialize_agent_skill, read_manifest_catalog, CatalogComponentKind};
use crate::mcp::McpServer;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// A plugin's identity in `.claude-plugin/plugin.json`.
#[derive(Clone, Debug)]
pub struct CoworkPlugin {
    /// `<ns>-<id>`: a package's or bundle's installed-style name.
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: Option<String>,
}

/// What an export wrote, for `--json` output and the window.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoworkSummary {
    pub path: String,
    pub skills: Vec<String>,
    pub mcp_servers: Vec<String>,
}

/// Writes a Cowork plugin zip at `out` from extracted package roots. Each
/// root is a Manifest v2 package (`agent-plugins.json` at its top). Skills
/// keep their installed names (`<ns>-<skill>`), so a skill exported to
/// Cowork and installed into `~/.agents/skills` is recognisably the same one.
pub fn export(
    plugin: &CoworkPlugin,
    package_roots: &[PathBuf],
    out: &Path,
) -> Result<CoworkSummary, String> {
    validate_plugin_name(&plugin.name)?;
    if package_roots.is_empty() {
        return Err("Nothing to export: the plugin has no packages.".to_string());
    }
    let staging = tempdir_beside(out)?;
    let result = stage(plugin, package_roots, &staging).and_then(|summary| {
        let bytes = crate::staging::zip_tree(&staging)?;
        fs::write(out, bytes)
            .map_err(|error| format!("Could not write {}: {error}", out.display()))?;
        Ok(CoworkSummary {
            path: out.display().to_string(),
            ..summary
        })
    });
    // The staging folder is ours alone; failing to tidy it never fails the export.
    let _ = fs::remove_dir_all(&staging);
    result
}

fn stage(
    plugin: &CoworkPlugin,
    package_roots: &[PathBuf],
    staging: &Path,
) -> Result<CoworkSummary, String> {
    let mut summary = CoworkSummary::default();
    let mut servers = Map::new();
    let mut seen = BTreeSet::new();
    for root in package_roots {
        let catalog = read_manifest_catalog(root)?;
        for item in catalog.items.values() {
            for component in &item.components {
                if !seen.insert(component.effective_name.clone()) {
                    return Err(format!(
                        "Two packages in this export both provide {}.",
                        component.effective_name
                    ));
                }
                match component.kind {
                    CatalogComponentKind::Skill => {
                        let skills = staging.join("skills");
                        fs::create_dir_all(&skills).map_err(|error| {
                            format!("Could not create {}: {error}", skills.display())
                        })?;
                        let target = skills.join(&component.effective_name);
                        materialize_agent_skill(
                            &root.join(&component.source),
                            &target,
                            &component.effective_name,
                            None,
                        )?;
                        summary.skills.push(component.effective_name.clone());
                    }
                    CatalogComponentKind::McpServer => {
                        let Some(server) = &component.mcp_server else {
                            continue;
                        };
                        servers.insert(component.effective_name.clone(), cowork_server(server));
                        summary.mcp_servers.push(component.effective_name.clone());
                    }
                }
            }
        }
    }
    let manifest_dir = staging.join(".claude-plugin");
    fs::create_dir_all(&manifest_dir)
        .map_err(|error| format!("Could not create {}: {error}", manifest_dir.display()))?;
    let mut manifest = json!({
        "name": plugin.name,
        "version": plugin.version,
        "description": plugin.description,
    });
    if let Some(author) = &plugin.author {
        manifest["author"] = json!({ "name": author });
    }
    write_json(&manifest_dir.join("plugin.json"), &manifest)?;
    if !servers.is_empty() {
        write_json(
            &staging.join(".mcp.json"),
            &json!({ "mcpServers": Value::Object(servers) }),
        )?;
    }
    Ok(summary)
}

/// Claude's plugin `.mcp.json` dialect. `${VAR}` placeholders stay verbatim:
/// Cowork asks for them, and no secret is ever written into the export.
pub fn cowork_server(server: &McpServer) -> Value {
    match server {
        McpServer::Stdio {
            command, args, env, ..
        } => {
            let mut entry = json!({ "command": command });
            if !args.is_empty() {
                entry["args"] = json!(args);
            }
            if !env.is_empty() {
                entry["env"] = json!(env);
            }
            entry
        }
        McpServer::StreamableHttp { url, headers, .. } => remote("http", url, headers),
        McpServer::Sse { url, headers, .. } => remote("sse", url, headers),
    }
}

fn remote(kind: &str, url: &str, headers: &std::collections::BTreeMap<String, String>) -> Value {
    let mut entry = json!({ "type": kind, "url": url });
    if !headers.is_empty() {
        entry["headers"] = json!(headers);
    }
    entry
}

fn validate_plugin_name(name: &str) -> Result<(), String> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    if valid {
        Ok(())
    } else {
        Err(format!(
            "{name:?} is not a valid Cowork plugin name: use lowercase letters, digits, and hyphens."
        ))
    }
}

fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(value)
        .map_err(|error| format!("Could not serialize {}: {error}", path.display()))?;
    text.push('\n');
    fs::write(path, text).map_err(|error| format!("Could not write {}: {error}", path.display()))
}

fn tempdir_beside(out: &Path) -> Result<PathBuf, String> {
    let parent = out
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    let staging = crate::sources::temporary_path(parent, "cowork-export");
    fs::create_dir_all(&staging)
        .map_err(|error| format!("Could not create {}: {error}", staging.display()))?;
    Ok(staging)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read as _;

    fn package(root: &Path, namespace: &str) {
        fs::create_dir_all(root.join("skills/query")).expect("skill dir");
        fs::write(
            root.join("skills/query/SKILL.md"),
            "---\nname: query\ndescription: Query the warehouse.\n---\n\nRun read-only SQL.\n",
        )
        .expect("skill");
        fs::write(root.join("skills/query/notes.md"), "extra file\n").expect("notes");
        fs::create_dir_all(root.join("mcp")).expect("mcp dir");
        fs::write(
            root.join("mcp/warehouse.json"),
            r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json","mcpServers":{"warehouse":{"type":"streamable-http","url":"https://mcp.contoso.internal/warehouse","headers":{"Authorization":"Bearer ${WAREHOUSE_TOKEN}"}}}}"#,
        )
        .expect("mcp");
        fs::write(
            root.join("agent-plugins.json"),
            format!(
                r#"{{"version":2,"source":{{"id":"{namespace}","name":"Data","description":"Data team."}},"packages":[{{"id":"warehouse","name":"Warehouse","description":"Warehouse tools.","components":[{{"kind":"skill","id":"query","path":"skills/query"}},{{"kind":"mcpServer","id":"warehouse","path":"mcp/warehouse.json"}}]}}]}}"#
            ),
        )
        .expect("manifest");
    }

    fn entries(zip_path: &Path) -> BTreeSet<String> {
        let file = fs::File::open(zip_path).expect("zip");
        let mut archive = zip::ZipArchive::new(file).expect("archive");
        (0..archive.len())
            .map(|index| archive.by_index(index).expect("entry").name().to_string())
            .collect()
    }

    fn read_entry(zip_path: &Path, name: &str) -> String {
        let file = fs::File::open(zip_path).expect("zip");
        let mut archive = zip::ZipArchive::new(file).expect("archive");
        let mut text = String::new();
        archive
            .by_name(name)
            .expect("entry")
            .read_to_string(&mut text)
            .expect("text");
        text
    }

    #[test]
    fn a_package_exports_a_compliant_cowork_plugin() {
        let root = tempfile::tempdir().expect("root");
        let package_root = root.path().join("pkg");
        package(&package_root, "data-team");
        let out = root.path().join("out/data-team-warehouse-cowork.zip");
        let summary = export(
            &CoworkPlugin {
                name: "data-team-warehouse".to_string(),
                version: "1.2.0".to_string(),
                description: "Warehouse tools.".to_string(),
                author: Some("Data Team".to_string()),
            },
            std::slice::from_ref(&package_root),
            &out,
        )
        .expect("export");
        assert_eq!(summary.skills, ["data-team-query"]);
        assert_eq!(summary.mcp_servers, ["data-team-warehouse"]);
        let names = entries(&out);
        for expected in [
            ".claude-plugin/plugin.json",
            "skills/data-team-query/SKILL.md",
            "skills/data-team-query/notes.md",
            ".mcp.json",
        ] {
            assert!(
                names.contains(expected),
                "{expected} missing from {names:?}"
            );
        }
        assert!(!names.iter().any(|name| name.contains("agent-plugins.json")));
        let plugin: Value =
            serde_json::from_str(&read_entry(&out, ".claude-plugin/plugin.json")).expect("json");
        assert_eq!(plugin["name"], "data-team-warehouse");
        assert_eq!(plugin["version"], "1.2.0");
        assert_eq!(plugin["author"]["name"], "Data Team");
        let skill = read_entry(&out, "skills/data-team-query/SKILL.md");
        assert!(skill.contains("name: data-team-query"), "{skill}");
        let mcp: Value = serde_json::from_str(&read_entry(&out, ".mcp.json")).expect("json");
        assert_eq!(
            mcp["mcpServers"]["data-team-warehouse"],
            json!({
                "type": "http",
                "url": "https://mcp.contoso.internal/warehouse",
                "headers": { "Authorization": "Bearer ${WAREHOUSE_TOKEN}" }
            })
        );
        // The staging folder is gone.
        let leftovers = fs::read_dir(root.path().join("out"))
            .expect("out")
            .flatten()
            .filter(|entry| entry.path() != out)
            .count();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn a_bundle_refuses_two_packages_providing_the_same_name() {
        let root = tempfile::tempdir().expect("root");
        let first = root.path().join("one");
        let second = root.path().join("two");
        package(&first, "data-team");
        package(&second, "data-team");
        let error = export(
            &CoworkPlugin {
                name: "data-team-starter".to_string(),
                version: "1.0.0".to_string(),
                description: "Starter kit.".to_string(),
                author: None,
            },
            &[first, second],
            &root.path().join("bundle.zip"),
        )
        .expect_err("duplicate");
        assert!(error.contains("data-team-query"), "{error}");
    }

    #[test]
    fn stdio_servers_keep_placeholders_and_drop_empty_fields() {
        let server = McpServer::Stdio {
            command: "uvx".to_string(),
            args: vec!["warehouse-mcp".to_string()],
            env: [("TOKEN".to_string(), "${WAREHOUSE_TOKEN}".to_string())].into(),
            cwd: None,
            env_metadata: Default::default(),
        };
        assert_eq!(
            cowork_server(&server),
            json!({ "command": "uvx", "args": ["warehouse-mcp"], "env": { "TOKEN": "${WAREHOUSE_TOKEN}" } })
        );
        assert!(validate_plugin_name("Data Team").is_err());
    }
}
