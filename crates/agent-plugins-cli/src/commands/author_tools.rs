//! Offline authoring scaffolds, schema, and taxonomy commands:
//! `author init`, `author schema`, `author taxonomy`.

use super::effects::AuthenticatedRead;
use crate::cli::{AuthorCommand, AuthorInitArgs, ScaffoldKind};
use crate::error::CliError;
use crate::output::{Report, Text};
use crate::terminal::Session;
use agent_plugins_core::listing::author_schema_document;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub fn dispatch(command: AuthorCommand, session: &Session) -> Result<Report, CliError> {
    match command {
        AuthorCommand::Init(args) => init(&args),
        AuthorCommand::Schema => schema(),
        AuthorCommand::Taxonomy => taxonomy(session),
    }
}

fn slug_from_path(path: &Path, fallback: &str) -> String {
    let raw = path
        .file_stem()
        .or_else(|| path.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or(fallback);
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            slug.push(lower);
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-').to_string();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed
    }
}

/// Writes `content` to `path` only if it does not already exist. Never overwrites user work.
fn write_if_missing(
    root: &Path,
    path: &Path,
    content: &str,
    created: &mut Vec<String>,
    skipped: &mut Vec<String>,
) -> Result<(), CliError> {
    let rel = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    let display = if rel.is_empty() {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string())
    } else {
        rel
    };
    if path.exists() {
        skipped.push(display);
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            CliError::internal(format!("Could not create {}: {e}", parent.display()))
        })?;
    }
    std::fs::write(path, content)
        .map_err(|e| CliError::internal(format!("Could not write {}: {e}", path.display())))?;
    created.push(display);
    Ok(())
}

fn skill_md_template(name: &str) -> String {
    format!(
        "---\nname: {name}\ndescription: Describe what this skill does and when to run it.\n---\n\n# {name}\n\n## When to use\n\n- Describe the exact task and inputs.\n\n## Steps\n\n1. Inspect the relevant files or data without making unintended changes.\n2. Present findings and ask before any mutating step.\n\n## Edge cases\n\n- Note prerequisites, failure modes, and what this skill should decline.\n"
    )
}

/// The required fields are left empty, so an untouched starter never passes `validate`.
fn discovery_template(invocation: &str) -> String {
    format!(
        "version: 1\n# One sentence: what it does, for whom.\nsummary:\n# Values: agent-plugins author taxonomy --json\ncategory:\n# What it can do, as short ids such as diagnose-job-failure.\ncapabilities: []\nsystems: []\naudience:\n  roles: []\ndiscovery:\n  # Other words people search for.\n  aliases: []\nbehavior:\n  # Any of: read, write, delete, execute.\n  sideEffects: []\n{invocation}"
    )
}

fn mcp_json_template(server_id: &str) -> String {
    format!(
        "{{\n  \"$schema\": \"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json\",\n  \"mcpServers\": {{\n    \"{server_id}\": {{\n      \"type\": \"streamable-http\",\n      \"url\": \"https://mcp.contoso.internal/{server_id}\",\n      \"headers\": {{\n        \"Authorization\": \"Bearer ${{SERVICE_API_TOKEN}}\"\n      }}\n    }}\n  }}\n}}\n"
    )
}

/// `agent-plugins author init --kind skill|mcp <path>`: creates missing starter files and never
/// overwrites existing work.
fn init(args: &AuthorInitArgs) -> Result<Report, CliError> {
    let mut created = Vec::new();
    let mut skipped = Vec::new();

    let (root, kind_str, next_cmd) = match args.kind {
        ScaffoldKind::Skill => {
            let root = args.path.clone();
            let name = slug_from_path(&root, "my-skill");
            write_if_missing(
                &root,
                &root.join("SKILL.md"),
                &skill_md_template(&name),
                &mut created,
                &mut skipped,
            )?;
            write_if_missing(
                &root,
                &root.join("discovery.yaml"),
                &discovery_template("  invocation: manual\n"),
                &mut created,
                &mut skipped,
            )?;
            let next = format!("agent-plugins validate {} --json", root.display());
            (root, "skill", next)
        }
        ScaffoldKind::Mcp => {
            let (mcp_file, root) = if args
                .path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            {
                let parent = args
                    .path
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."));
                (args.path.clone(), parent)
            } else {
                let server = slug_from_path(&args.path, "service");
                (args.path.join(format!("{server}.json")), args.path.clone())
            };
            let server_id = slug_from_path(&mcp_file, "service");
            let sidecar_name = agent_plugins_core::listing::mcp_listing_filename(
                mcp_file
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("service.json"),
            )
            .unwrap_or_else(|| format!("{server_id}.discovery.yaml"));
            let sidecar_path = mcp_file
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(sidecar_name);
            write_if_missing(
                &root,
                &mcp_file,
                &mcp_json_template(&server_id),
                &mut created,
                &mut skipped,
            )?;
            write_if_missing(
                &root,
                &sidecar_path,
                &discovery_template(""),
                &mut created,
                &mut skipped,
            )?;
            let next = format!("agent-plugins validate {} --json", mcp_file.display());
            (root, "mcp", next)
        }
    };

    let data = json!({
        "kind": kind_str,
        "root": root.display().to_string(),
        "created": created,
        "skipped": skipped,
        "nextStep": next_cmd,
    });
    let mut text = Text::default();
    text.line(format!("Scaffolded {kind_str} at {}:", root.display()));
    for file in &created {
        text.line(format!("  created  {file}"));
    }
    for file in &skipped {
        text.line(format!("  skipped  {file} (already exists)"));
    }
    text.line(format!(
        "Next: fill in the empty fields, then run {next_cmd}"
    ));
    Report::new(data, text.into_string())
}

/// `agent-plugins author schema` — works completely offline from the shared Rust types.
fn schema() -> Result<Report, CliError> {
    let doc = author_schema_document();
    let mut text = Text::default();
    text.line(format!(
        "Discovery listing schema version {}",
        doc["schemaVersion"]
    ));
    text.line("Sidecar file names: discovery.yaml (skills) or <name>.discovery.yaml (MCP)");
    text.line("Run with --json to inspect full audience requirements, JSON Schema, and examples.");
    Report::new(doc, text.into_string())
}

/// `agent-plugins author taxonomy`: the marketplace's approved systems, categories, and roles.
fn taxonomy(session: &Session) -> Result<Report, CliError> {
    let data = AuthenticatedRead::new(session.timeout).get_json("taxonomy")?;
    let mut text = Text::default();
    text.line(format!(
        "Taxonomy {}",
        data["revision"].as_str().unwrap_or("unknown")
    ));
    let systems = data["systems"].as_array().cloned().unwrap_or_default();
    text.line(format!(
        "  categories:   {}",
        join_array(&data["categories"])
    ));
    text.line(format!("  roles:        {}", join_array(&data["roles"])));
    text.line(format!(
        "  capabilities: {}",
        join_array(&data["capabilities"])
    ));
    text.line(format!("  systems ({}):", systems.len()));
    for sys in &systems {
        text.line(format!(
            "    {} ({}) aliases: {}",
            sys["id"].as_str().unwrap_or("-"),
            sys["name"].as_str().unwrap_or("-"),
            join_array(&sys["aliases"])
        ));
    }
    Report::new(data, text.into_string())
}

fn join_array(val: &Value) -> String {
    let items: Vec<&str> = val
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if items.is_empty() {
        "none".to_string()
    } else {
        items.join(", ")
    }
}
