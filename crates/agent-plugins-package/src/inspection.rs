pub fn inspect(root: &std::path::Path) -> Result<serde_json::Value, String> {
    let files = walk_files(root)?;
    let total_bytes = files
        .iter()
        .map(|path| std::fs::metadata(path).map_or(0, |metadata| metadata.len()))
        .sum::<u64>();
    let report = crate::validate::validate_source(&root.display().to_string())?;
    let mut errors = report
        .errors
        .iter()
        .map(|error| serde_json::json!({ "path": error.path, "message": error.message }))
        .collect::<Vec<_>>();
    for finding in crate::staging::scan_for_secrets(root)? {
        errors.push(serde_json::json!({
            "path": finding.path,
            "message": format!("Looks like a credential ({}); remove it before publishing.", finding.reason),
        }));
    }
    let manifest = read_json(&root.join(crate::manifest::SOURCE_MANIFEST_FILE))
        .unwrap_or(serde_json::Value::Null);
    let packages = if errors.is_empty() {
        manifest["packages"]
            .as_array()
            .map(|packages| {
                packages
                    .iter()
                    .map(|package| package_facts(root, package))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    Ok(serde_json::json!({
        "fatal": null,
        "errors": errors,
        "validInstalls": report.valid_installs,
        "fileCount": files.len(),
        "totalBytes": total_bytes,
        "sourceId": report.source_id,
        "packages": packages,
    }))
}

fn walk_files(root: &std::path::Path) -> Result<Vec<std::path::PathBuf>, String> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in
            std::fs::read_dir(&dir).map_err(|error| format!("{}: {error}", dir.display()))?
        {
            let entry = entry.map_err(|error| error.to_string())?;
            let kind = entry.file_type().map_err(|error| error.to_string())?;
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() {
                files.push(entry.path());
            }
        }
    }
    files.sort();
    Ok(files)
}

fn read_json(path: &std::path::Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn package_facts(root: &std::path::Path, package: &serde_json::Value) -> serde_json::Value {
    let components = package["components"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut tags = tag_list(&package["tags"]);
    let mut skills = Vec::new();
    let mut servers = Vec::new();
    for component in &components {
        let path = component["path"]
            .as_str()
            .unwrap_or_default()
            .trim_start_matches('/');
        match component["kind"].as_str() {
            Some("skill") => {
                let header = skill_header(&root.join(path).join("SKILL.md"));
                let skill_tags = header
                    .as_ref()
                    .map(|header| {
                        let mut found = tag_list(&header["tags"]);
                        found.extend(tag_list(&header["metadata"]["tags"]));
                        found
                    })
                    .unwrap_or_default();
                tags.extend(skill_tags.iter().cloned());
                let text = |field: &str| {
                    header
                        .as_ref()
                        .and_then(|header| header[field].as_str().map(str::to_string))
                };
                let metadata = |key: &str| {
                    header.as_ref().map_or_else(Vec::new, |header| {
                        dedupe(tag_list(&header["metadata"][key]))
                            .into_iter()
                            .filter(|s| s.len() <= 160)
                            .take(8)
                            .collect::<Vec<_>>()
                    })
                };
                let manual = header.as_ref().and_then(|header| {
                    header
                        .get("disable-model-invocation")
                        .map_or(Some(false), serde_json::Value::as_bool)
                });
                let scripts = crate::staging::contains_scripts(&root.join(path)).ok();
                skills.push(serde_json::json!({
                    "name": component["id"].as_str().map(str::to_string).or_else(|| text("name"))
                        .or_else(|| path.rsplit('/').next().map(str::to_string)),
                    "description": text("description"),
                    "tags": dedupe(skill_tags),
                    "path": path,
                    "hasScripts": scripts.unwrap_or(true),
                    "manual": manual,
                    "aliases": metadata("aliases"),
                    "examples": metadata("examples"),
                    "negativeExamples": metadata("negativeExamples"),
                    "dependsOnMcp": metadata("dependsOnMcp"),
                }));
            }
            Some("mcpServer") => {
                let document = read_json(&root.join(path)).unwrap_or(serde_json::Value::Null);
                for (name, server) in document["mcpServers"].as_object().into_iter().flatten() {
                    servers.push(server_facts(name, server, path));
                }
            }
            _ => {}
        }
    }
    let has = |kind: &str| components.iter().any(|component| component["kind"] == kind);
    let kind = match (has("skill"), has("mcpServer")) {
        (true, true) => "mixed",
        (false, true) => "mcp",
        _ => "skill",
    };
    let deprecated = package["deprecated"].as_object().map(|deprecated| {
        serde_json::json!({
            "replacedBy": deprecated.get("replacedBy").and_then(serde_json::Value::as_str),
            "message": deprecated.get("message").and_then(serde_json::Value::as_str),
        })
    });
    serde_json::json!({
        "packageId": package["id"],
        "name": package["name"],
        "description": package["description"],
        "tags": dedupe(tags),
        "kind": kind,
        "deprecated": deprecated,
        "skills": skills,
        "mcpServers": servers,
    })
}

/// What one MCP server runs or connects to: names only, never header or environment values.
fn server_facts(name: &str, server: &serde_json::Value, path: &str) -> serde_json::Value {
    let transport = server["type"].as_str().unwrap_or("unknown");
    let remote = matches!(transport, "streamable-http" | "sse");
    let command = server["command"].as_str();
    let runtime = command.and_then(|command| {
        let program = command
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(command)
            .to_ascii_lowercase();
        let program = [".exe", ".cmd", ".bat"]
            .iter()
            .find_map(|suffix| program.strip_suffix(suffix))
            .unwrap_or(&program)
            .to_string();
        match program.as_str() {
            "uv" | "uvx" => Some("uv"),
            "node" | "npx" => Some("node"),
            "docker" => Some("docker"),
            _ => None,
        }
    });
    let keys = |field: &str| {
        server[field]
            .as_object()
            .map(|map| map.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default()
    };
    // Environment variables: the stdio env keys, every ${VAR} the server reads, and any declared metadata.
    let mut names = keys("env");
    let mut texts = vec![server["url"].as_str().unwrap_or_default().to_string()];
    texts.extend(
        server["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|arg| arg.as_str().map(str::to_string)),
    );
    texts.extend(
        server["headers"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(_, value)| value.as_str().map(str::to_string)),
    );
    if remote {
        for text in &texts {
            names.extend(placeholders(text));
        }
    }
    names.extend(keys("envMetadata"));
    let env = dedupe(names)
        .into_iter()
        .map(|variable| {
            let metadata = &server["envMetadata"][&variable];
            serde_json::json!({
                "name": variable,
                "required": metadata["required"].as_bool().unwrap_or(true),
                "secret": metadata["secret"].as_bool().unwrap_or(false),
                "description": metadata["description"].as_str(),
                "helpUrl": metadata["helpUrl"].as_str(),
            })
        })
        .collect::<Vec<_>>();
    let mut header_names = keys("headers");
    header_names.sort();
    serde_json::json!({
        "name": name,
        "transport": transport,
        "url": server["url"].as_str(),
        "command": command,
        "args": server["args"].as_array().cloned().unwrap_or_default(),
        "auth": if remote { Some(server["auth"].as_str().unwrap_or("none")) } else { None },
        "runtime": runtime,
        "headerNames": header_names,
        "env": env,
        "path": path,
    })
}

/// The `NAME` of every `${NAME}` in `text`.
fn placeholders(text: &str) -> Vec<String> {
    text.split("${")
        .skip(1)
        .filter_map(|rest| rest.split_once('}').map(|(name, _)| name.to_string()))
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        })
        .collect()
}

/// A SKILL.md header as JSON, or None when the file has none or it is not valid YAML.
fn skill_header(path: &std::path::Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next().map(str::trim) != Some("---") {
        return None;
    }
    let mut header = String::new();
    for line in lines {
        if line.trim() == "---" {
            let value = serde_yaml_ng::from_str::<serde_json::Value>(&header).ok()?;
            return value.is_object().then_some(value);
        }
        header.push_str(line);
        header.push('\n');
    }
    None
}

/// Tags written as a list or as one comma-separated string, lowercased.
fn tag_list(value: &serde_json::Value) -> Vec<String> {
    let items = match value {
        serde_json::Value::Array(items) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        serde_json::Value::String(text) => text.split(',').map(str::to_string).collect(),
        _ => Vec::new(),
    };
    items
        .into_iter()
        .map(|tag| tag.trim().to_lowercase())
        .filter(|tag| !tag.is_empty())
        .collect()
}

fn dedupe(items: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    items
        .into_iter()
        .filter(|item| seen.insert(item.clone()))
        .collect()
}
