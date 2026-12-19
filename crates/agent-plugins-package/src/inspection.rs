//! Shared package inspection used by both `agent-plugins validate` and the
//! marketplace server so desktop and CI produce identical facts for identical inputs.

use crate::listing::{
    content_digest_dir, is_listing_path, listing_digest_value, mcp_listing_path,
    normalize_and_validate_mcp_server, normalize_and_validate_skill, parse_mcp_listing,
    parse_skill_listing, roll_up_side_effects, AudienceFloor, IssueSeverity, ListingIssue,
    SideEffect, SkillFrontmatterDefaults, TaxonomySnapshot, SKILL_LISTING_FILE,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;

/// Inspects a staged source folder with the default `personal` audience floor.
pub fn inspect(root: &Path) -> Result<Value, String> {
    inspect_with_options(root, AudienceFloor::Personal, ".", None)
}

/// Inspects a staged source folder under `audience` and optional `taxonomy`,
/// producing normalized metadata, declared/observed review facts, contradictions,
/// warnings, structured listing issues, and content vs listing digests.
pub fn inspect_with_options(
    root: &Path,
    audience: AudienceFloor,
    validate_target: &str,
    taxonomy: Option<&TaxonomySnapshot>,
) -> Result<Value, String> {
    let files = walk_files(root)?;
    let total_bytes = files
        .iter()
        .map(|path| std::fs::metadata(path).map_or(0, |metadata| metadata.len()))
        .sum::<u64>();
    let staged_files = files
        .iter()
        .filter_map(|p| crate::catalog::relative_path(root, p).ok())
        .collect::<Vec<_>>();
    let report = crate::validate::validate_source(&root.display().to_string())?;
    let mut errors = report
        .errors
        .iter()
        .map(|error| json!({ "path": error.path, "message": error.message }))
        .collect::<Vec<_>>();
    for finding in crate::staging::scan_for_secrets(root)? {
        errors.push(json!({
            "path": finding.path,
            "message": format!("Looks like a credential ({}); remove it before publishing.", finding.reason),
        }));
    }
    let manifest =
        read_json(&root.join(crate::manifest::SOURCE_MANIFEST_FILE)).unwrap_or(Value::Null);
    let content_digest = content_digest_dir(root)?;
    let mut listing_issues: Vec<ListingIssue> = Vec::new();
    let mut packages = Vec::new();
    if errors.is_empty() {
        let source_id = report.source_id.as_str();
        if let Some(pkg_list) = manifest["packages"].as_array() {
            for package in pkg_list {
                let (facts, pkg_issues) = package_facts(
                    root,
                    source_id,
                    package,
                    audience,
                    validate_target,
                    taxonomy,
                );
                listing_issues.extend(pkg_issues);
                packages.push(facts);
            }
        }
    }

    let mut listing_errors = Vec::new();
    let mut listing_warnings = Vec::new();
    let mut proposed_fixes = Vec::new();
    for issue in &listing_issues {
        if issue.severity == IssueSeverity::Error {
            listing_errors.push(issue.clone());
            errors.push(json!({
                "path": issue.path,
                "field": issue.field,
                "code": issue.code,
                "message": issue.message,
                "hint": issue.hint,
                "required": issue.required,
                "found": issue.found,
            }));
        } else {
            listing_warnings.push(issue.clone());
        }
        if let Some(hint) = &issue.hint {
            proposed_fixes.push(json!({
                "path": issue.path,
                "field": issue.field,
                "severity": issue.severity,
                "action": hint,
            }));
        }
    }

    let listing_digest = listing_digest_value(&json!(packages
        .iter()
        .map(|p| json!({
            "packageId": p["packageId"],
            "name": p["name"],
            "description": p["description"],
            "tags": p["tags"],
            "listing": p["listing"],
            "skills": p["skills"].as_array().map(|list| list.iter().map(|s| json!({
                "name": s["name"],
                "listing": s["listing"],
                "aliases": s["aliases"],
                "examples": s["examples"],
                "negativeExamples": s["negativeExamples"],
                "dependsOnMcp": s["dependsOnMcp"],
            })).collect::<Vec<_>>()),
            "mcpServers": p["mcpServers"].as_array().map(|list| list.iter().map(|s| json!({
                "name": s["name"],
                "listing": s["listing"],
            })).collect::<Vec<_>>()),
        }))
        .collect::<Vec<_>>()));

    let installed_files = staged_files
        .iter()
        .filter(|path| !is_listing_path(path))
        .cloned()
        .collect::<Vec<_>>();

    Ok(json!({
        "fatal": null,
        "errors": errors,
        "warnings": listing_warnings.iter().map(|w| w.message.clone()).collect::<Vec<_>>(),
        "listingErrors": listing_errors,
        "listingWarnings": listing_warnings,
        "proposedFixes": proposed_fixes,
        "validInstalls": report.valid_installs,
        "fileCount": files.len(),
        "totalBytes": total_bytes,
        "stagedFiles": staged_files,
        "installedFiles": installed_files,
        "contentDigest": content_digest,
        "listingDigest": listing_digest,
        "audience": audience.as_str(),
        "sourceId": report.source_id,
        "packages": packages,
    }))
}

fn walk_files(root: &Path) -> Result<Vec<std::path::PathBuf>, String> {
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

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn package_facts(
    root: &Path,
    source_id: &str,
    package: &Value,
    audience: AudienceFloor,
    validate_target: &str,
    taxonomy: Option<&TaxonomySnapshot>,
) -> (Value, Vec<ListingIssue>) {
    let pkg_id = package["id"].as_str().unwrap_or_default();
    let canonical_pkg_id = format!("{source_id}/{pkg_id}");
    let components = package["components"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut tags = tag_list(&package["tags"]);
    let mut skills = Vec::new();
    let mut servers = Vec::new();
    let mut issues = Vec::new();
    let mut all_effects: Vec<SideEffect> = Vec::new();
    let mut contradictions: Vec<String> = Vec::new();
    let mut pending_dependencies: Vec<String> = Vec::new();
    let mut summaries: Vec<String> = Vec::new();
    let mut categories: Vec<String> = Vec::new();
    let mut capabilities: Vec<String> = Vec::new();
    let mut systems: Vec<String> = Vec::new();
    let mut roles: Vec<String> = Vec::new();
    let mut aliases: Vec<String> = Vec::new();
    let mut examples: Vec<String> = Vec::new();
    let mut negative_examples: Vec<String> = Vec::new();

    for component in &components {
        let path = component["path"]
            .as_str()
            .unwrap_or_default()
            .trim_start_matches('/');
        match component["kind"].as_str() {
            Some("skill") => {
                let skill_dir = root.join(path);
                let header = skill_header(&skill_dir.join("SKILL.md"));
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
                            .filter(|s| s.len() <= crate::listing::MAX_FRONTMATTER_ITEM_BYTES)
                            .take(crate::listing::MAX_FRONTMATTER_LIST_ITEMS)
                            .collect::<Vec<_>>()
                    })
                };
                let manual = header.as_ref().and_then(|header| {
                    header
                        .get("disable-model-invocation")
                        .and_then(Value::as_bool)
                });
                let has_scripts = crate::staging::contains_scripts(&skill_dir).unwrap_or(true);
                let fm_aliases = metadata("aliases");
                let fm_examples = metadata("examples");
                let fm_negative = metadata("negativeExamples");
                let fm_depends = metadata("dependsOnMcp");

                let listing_rel = format!("{}/{SKILL_LISTING_FILE}", path.trim_end_matches('/'));
                let listing_file = skill_dir.join(SKILL_LISTING_FILE);
                let sidecar = if listing_file.is_file() {
                    match std::fs::read(&listing_file) {
                        Ok(bytes) => match parse_skill_listing(&bytes, &listing_rel) {
                            Ok(parsed) => Some(parsed),
                            Err(parse_issues) => {
                                issues.extend(parse_issues);
                                None
                            }
                        },
                        Err(err) => {
                            issues.push(ListingIssue {
                                path: listing_rel.clone(),
                                field: None,
                                code: "listing_read".to_string(),
                                message: format!("Could not read {listing_rel}: {err}"),
                                hint: None,
                                required: None,
                                found: None,
                                severity: IssueSeverity::Error,
                            });
                            None
                        }
                    }
                } else {
                    None
                };

                let defaults = SkillFrontmatterDefaults {
                    aliases: fm_aliases,
                    examples: fm_examples,
                    negative_examples: fm_negative,
                    depends_on_mcp: fm_depends,
                    manual,
                    has_scripts,
                };
                let (norm, review, comp_issues) = normalize_and_validate_skill(
                    &listing_rel,
                    validate_target,
                    sidecar.as_ref(),
                    &defaults,
                    audience,
                    taxonomy,
                );
                issues.extend(comp_issues);
                all_effects.extend(norm.declared_side_effects.iter().copied());
                contradictions.extend(review.contradictions.iter().cloned());
                pending_dependencies.extend(norm.required_dependencies.iter().cloned());
                pending_dependencies.extend(norm.optional_dependencies.iter().cloned());
                if let Some(s) = &norm.summary {
                    summaries.push(s.clone());
                }
                if let Some(c) = &norm.category {
                    categories.push(c.clone());
                }
                capabilities.extend(norm.capabilities.iter().cloned());
                systems.extend(norm.systems.iter().cloned());
                roles.extend(norm.roles.iter().cloned());
                aliases.extend(norm.aliases.iter().cloned());
                examples.extend(norm.examples.iter().cloned());
                negative_examples.extend(norm.negative_examples.iter().cloned());

                let skill_name = component["id"]
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| text("name"))
                    .or_else(|| path.rsplit('/').next().map(str::to_string))
                    .unwrap_or_default();
                let canonical_comp_id = format!("{canonical_pkg_id}/{skill_name}");

                skills.push(json!({
                    "id": canonical_comp_id,
                    "name": skill_name,
                    "description": text("description"),
                    "tags": dedupe(skill_tags),
                    "path": path,
                    "hasScripts": has_scripts,
                    "manual": manual.unwrap_or(false),
                    "aliases": norm.aliases,
                    "examples": norm.examples,
                    "negativeExamples": norm.negative_examples,
                    "dependsOnMcp": norm.required_dependencies,
                    "listing": norm,
                    "review": review,
                }));
            }
            Some("mcpServer") => {
                let document = read_json(&root.join(path)).unwrap_or(Value::Null);
                let server_entries: Vec<(String, Value)> = document["mcpServers"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                let server_ids: Vec<String> =
                    server_entries.iter().map(|(k, _)| k.clone()).collect();
                let listing_rel =
                    mcp_listing_path(path).unwrap_or_else(|| format!("{path}.discovery.yaml"));
                let listing_file = root.join(&listing_rel);
                let parsed_servers = if listing_file.is_file() {
                    match std::fs::read(&listing_file) {
                        Ok(bytes) => match parse_mcp_listing(&bytes, &listing_rel, &server_ids) {
                            Ok(map) => Some(map),
                            Err(parse_issues) => {
                                issues.extend(parse_issues);
                                None
                            }
                        },
                        Err(err) => {
                            issues.push(ListingIssue {
                                path: listing_rel.clone(),
                                field: None,
                                code: "listing_read".to_string(),
                                message: format!("Could not read {listing_rel}: {err}"),
                                hint: None,
                                required: None,
                                found: None,
                                severity: IssueSeverity::Error,
                            });
                            None
                        }
                    }
                } else {
                    None
                };

                for (name, server) in &server_entries {
                    let mut facts = server_facts(name, server, path);
                    let transport = facts["transport"].as_str().unwrap_or("unknown");
                    let url = facts["url"].as_str();
                    let auth = facts["auth"].as_str();
                    let env_names: Vec<String> = facts["env"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|e| e["name"].as_str().map(str::to_string))
                        .collect();
                    let entry = parsed_servers.as_ref().and_then(|m| m.get(name));
                    let (norm, review, comp_issues) = normalize_and_validate_mcp_server(
                        &listing_rel,
                        validate_target,
                        name,
                        entry,
                        transport,
                        url,
                        auth,
                        &env_names,
                        audience,
                        taxonomy,
                    );
                    issues.extend(comp_issues);
                    all_effects.extend(norm.declared_side_effects.iter().copied());
                    contradictions.extend(review.contradictions.iter().cloned());
                    pending_dependencies.extend(norm.required_dependencies.iter().cloned());
                    pending_dependencies.extend(norm.optional_dependencies.iter().cloned());
                    if let Some(s) = &norm.summary {
                        summaries.push(s.clone());
                    }
                    if let Some(c) = &norm.category {
                        categories.push(c.clone());
                    }
                    capabilities.extend(norm.capabilities.iter().cloned());
                    systems.extend(norm.systems.iter().cloned());
                    roles.extend(norm.roles.iter().cloned());
                    aliases.extend(norm.aliases.iter().cloned());
                    examples.extend(norm.examples.iter().cloned());
                    negative_examples.extend(norm.negative_examples.iter().cloned());

                    facts["id"] = json!(format!("{canonical_pkg_id}/{name}"));
                    facts["listing"] = json!(norm);
                    facts["review"] = json!(review);
                    servers.push(facts);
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
        json!({
            "replacedBy": deprecated.get("replacedBy").and_then(Value::as_str),
            "message": deprecated.get("message").and_then(Value::as_str),
        })
    });
    let rolled_up_effects = roll_up_side_effects(all_effects);
    let pending_deps = dedupe(pending_dependencies);
    let rolled_up_listing = json!({
        "summary": summaries.first().cloned(),
        "category": categories.first().cloned(),
        "capabilities": dedupe(capabilities),
        "systems": dedupe(systems),
        "roles": dedupe(roles),
        "aliases": dedupe(aliases),
        "examples": dedupe(examples),
        "negativeExamples": dedupe(negative_examples),
        "sideEffects": rolled_up_effects,
    });
    let value = json!({
        "id": canonical_pkg_id,
        "packageId": package["id"],
        "name": package["name"],
        "description": package["description"],
        "tags": dedupe(tags),
        "kind": kind,
        "deprecated": deprecated,
        "skills": skills,
        "mcpServers": servers,
        "listing": rolled_up_listing,
        "rolledUpSideEffects": rolled_up_effects,
        "contradictions": dedupe(contradictions),
        "pendingDependencies": pending_deps,
    });
    (value, issues)
}

/// What one MCP server runs or connects to: names only, never header or environment values.
fn server_facts(name: &str, server: &Value, path: &str) -> Value {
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
            json!({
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
    json!({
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
fn skill_header(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    let (frontmatter, _) = crate::catalog::split_skill_markdown(&text).ok()?;
    let value = serde_yaml_ng::from_str::<Value>(frontmatter).ok()?;
    value.is_object().then_some(value)
}

/// Tags written as a list or as one comma-separated string, lowercased.
fn tag_list(value: &Value) -> Vec<String> {
    let items = match value {
        Value::Array(items) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        Value::String(text) => text.split(',').map(str::to_string).collect(),
        _ => Vec::new(),
    };
    items
        .into_iter()
        .map(|tag| tag.trim().to_lowercase())
        .filter(|tag| !tag.is_empty())
        .collect()
}

fn dedupe(items: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    items
        .into_iter()
        .filter(|item| seen.insert(item.clone()))
        .collect()
}
