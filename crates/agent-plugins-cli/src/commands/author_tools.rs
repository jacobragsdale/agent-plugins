//! Offline authoring scaffolds, schema, and taxonomy commands:
//! `author init`, `author schema`, `author taxonomy`.

use super::effects::{AuthenticatedRead, LocalOnly};
use crate::cli::{AuthorCommand, AuthorInitArgs, AuthorTaxonomyArgs, ScaffoldKind};
use crate::error::CliError;
use crate::output::{Report, Text};
use crate::terminal::Session;
use agent_plugins_core::listing::{author_schema_document, TaxonomySnapshot};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub fn dispatch(command: AuthorCommand, session: &Session) -> Result<Report, CliError> {
    match command {
        AuthorCommand::Init(args) => init(&args),
        AuthorCommand::Schema => schema(),
        AuthorCommand::Taxonomy(args) => taxonomy(&args, session),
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

fn skill_discovery_template(name: &str) -> String {
    format!(
        "version: 1\nsummary: Run the {name} workflow and checklist for your team.\ncategory: operations\ncapabilities:\n  - {name}\n  - {name}-status\n  - {name}-checklist\nsystems:\n  - internal-docs\naudience:\n  roles:\n    - engineer\ndiscovery:\n  aliases:\n    - {name}\n    - {name} report\n    - {name} checklist\n  examples:\n    - Run {name} report\n    - Check {name} status\n    - Walk through {name} checklist\n  negativeExamples:\n    - Reset my corporate password\n    - Provision a new production database\n  prerequisites: []\ndependencies:\n  required: []\n  optional: []\nbehavior:\n  sideEffects:\n    - read\n  invocation: manual\n"
    )
}

fn mcp_json_template(server_id: &str) -> String {
    format!(
        "{{\n  \"$schema\": \"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json\",\n  \"mcpServers\": {{\n    \"{server_id}\": {{\n      \"type\": \"streamable-http\",\n      \"url\": \"https://mcp.contoso.internal/{server_id}\",\n      \"headers\": {{\n        \"Authorization\": \"Bearer ${{SERVICE_API_TOKEN}}\"\n      }}\n    }}\n  }}\n}}\n"
    )
}

fn mcp_discovery_template(server_id: &str) -> String {
    format!(
        "version: 1\nsummary: Query records, status, and schema metadata from the {server_id} MCP service.\ncategory: data\ncapabilities:\n  - query-{server_id}\n  - inspect-{server_id}-schema\nsystems:\n  - {server_id}\naudience:\n  roles:\n    - engineer\ndiscovery:\n  aliases:\n    - {server_id} server\n    - {server_id} records\n    - {server_id} schema\n  examples:\n    - Query {server_id} records\n    - Check {server_id} status\n    - Inspect {server_id} schema metadata\n  negativeExamples:\n    - Edit local git branches\n    - Reset laptop VPN settings\n  prerequisites:\n    - Service token configured in SERVICE_API_TOKEN\ndependencies:\n  required: []\n  optional: []\nbehavior:\n  sideEffects:\n    - read\n"
    )
}

fn repo_agents_md(ns: &str) -> String {
    format!(
        "# Team Plugins Repository (`{ns}`)\n\nThis repository is the single source of truth for packages published to the `{ns}` namespace.\n\n## Local checks before opening a PR\n\n```sh\nagent-plugins validate --repo plugins --namespace {ns} --audience shared --json\nagent-plugins discovery test plugins/skills/example --fixtures evals/example.yaml --json\n```\n\n## Rules\n\n- Keep skills and MCP documents under `plugins/`.\n- Update `plugins/agent-plugins.json` whenever adding or removing packages.\n- Never commit credentials, tokens, or personal transcripts. Reference secrets via environment variables.\n- Do not publish directly from a desktop checkout; merge a reviewed PR to `main` so CI publishes.\n"
    )
}

fn repo_azure_pipeline(ns: &str) -> String {
    format!(
        "trigger:\n  branches:\n    include: [main]\n  paths:\n    include: [plugins/**]\n\npr:\n  branches:\n    include: [main]\n  paths:\n    include: [plugins/**]\n\nvariables:\n  NAMESPACE: {ns}\n  PLUGINS_ROOT: plugins\n  CLI_VERSION: '2.1.0'\n\nstages:\n  - stage: Validate\n    jobs:\n      - job: OfflineCheck\n        pool:\n          vmImage: ubuntu-latest\n        steps:\n          - checkout: self\n            clean: true\n          - bash: |\n              set -euo pipefail\n              agent-plugins validate --repo \"$PLUGINS_ROOT\" --namespace \"$NAMESPACE\" --audience shared --output validation-report.json --json\n            displayName: Validate plugins offline (no credentials)\n  - stage: Release\n    dependsOn: Validate\n    condition: and(succeeded(), eq(variables['Build.SourceBranch'], 'refs/heads/main'))\n    jobs:\n      - job: PublishMain\n        pool:\n          vmImage: ubuntu-latest\n        steps:\n          - checkout: self\n            clean: true\n          - bash: |\n              set -euo pipefail\n              agent-plugins validate --repo \"$PLUGINS_ROOT\" --namespace \"$NAMESPACE\" --audience shared --json\n              PLAN_ID=$(agent-plugins publish-repo \"$PLUGINS_ROOT\" --namespace \"$NAMESPACE\" --source-root \"$PLUGINS_ROOT\" --dry-run --json | jq -r '.data.planId')\n              agent-plugins publish-repo \"$PLUGINS_ROOT\" --namespace \"$NAMESPACE\" --source-root \"$PLUGINS_ROOT\" --if-plan \"$PLAN_ID\" --output release-report.json --json\n            displayName: Preview and publish changed packages\n            env:\n              AGENT_PLUGINS_MARKETPLACE_URL: $(AGENT_PLUGINS_MARKETPLACE_URL)\n              AGENT_PLUGINS_TOKEN: $(AGENT_PLUGINS_TOKEN)\n"
    )
}

fn repo_eval_yaml(skill: &str) -> String {
    format!(
        "cases:\n  - query: Help me run {skill} for today's report\n    expected: match\n  - query: Walk through the {skill} checklist\n    expected: match\n  - query: Reset my corporate password\n    expected: decline\n  - query: Book a conference room on floor 4\n    expected: abstain\n"
    )
}

fn repo_manifest_json(ns: &str, skill: &str) -> String {
    format!(
        "{{\n  \"version\": 2,\n  \"source\": {{\n    \"id\": \"{ns}\",\n    \"name\": \"{ns} plugins\",\n    \"description\": \"Team skills and MCP servers for {ns}.\"\n  }},\n  \"packages\": [\n    {{\n      \"id\": \"{skill}\",\n      \"name\": \"{skill}\",\n      \"description\": \"Starter skill package for {ns}.\",\n      \"components\": [\n        {{ \"kind\": \"skill\", \"id\": \"{skill}\", \"path\": \"skills/{skill}\" }}\n      ]\n    }},\n    {{\n      \"id\": \"warehouse\",\n      \"name\": \"Warehouse MCP\",\n      \"description\": \"Starter MCP server package for {ns}.\",\n      \"components\": [\n        {{ \"kind\": \"mcpServer\", \"id\": \"warehouse\", \"path\": \"mcp/warehouse.json\" }}\n      ]\n    }}\n  ]\n}}\n"
    )
}

/// `agent-plugins author init --kind skill|mcp|repo <path>`
/// Local-write only: creates missing starter files and never overwrites existing work,
/// creates remotes, or grants access.
pub fn init(args: &AuthorInitArgs) -> Result<Report, CliError> {
    let _guard = LocalOnly::new();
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
                &skill_discovery_template(&name),
                &mut created,
                &mut skipped,
            )?;
            let next = format!(
                "agent-plugins validate {} --audience shared --json",
                root.display()
            );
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
                &mcp_discovery_template(&server_id),
                &mut created,
                &mut skipped,
            )?;
            let next = format!(
                "agent-plugins validate {} --audience shared --json",
                mcp_file.display()
            );
            (root, "mcp", next)
        }
        ScaffoldKind::Repo => {
            let root = args.path.clone();
            let ns = args
                .namespace
                .clone()
                .unwrap_or_else(|| "contoso".to_string());
            let skill = "example";
            write_if_missing(
                &root,
                &root.join("AGENTS.md"),
                &repo_agents_md(&ns),
                &mut created,
                &mut skipped,
            )?;
            write_if_missing(
                &root,
                &root.join("azure-pipelines.yml"),
                &repo_azure_pipeline(&ns),
                &mut created,
                &mut skipped,
            )?;
            write_if_missing(
                &root,
                &root.join("evals").join(format!("{skill}.yaml")),
                &repo_eval_yaml(skill),
                &mut created,
                &mut skipped,
            )?;
            write_if_missing(
                &root,
                &root.join("plugins").join("agent-plugins.json"),
                &repo_manifest_json(&ns, skill),
                &mut created,
                &mut skipped,
            )?;
            write_if_missing(
                &root,
                &root
                    .join("plugins")
                    .join("skills")
                    .join(skill)
                    .join("SKILL.md"),
                &skill_md_template(skill),
                &mut created,
                &mut skipped,
            )?;
            write_if_missing(
                &root,
                &root
                    .join("plugins")
                    .join("skills")
                    .join(skill)
                    .join("discovery.yaml"),
                &skill_discovery_template(skill),
                &mut created,
                &mut skipped,
            )?;
            write_if_missing(
                &root,
                &root.join("plugins").join("mcp").join("warehouse.json"),
                &mcp_json_template("warehouse"),
                &mut created,
                &mut skipped,
            )?;
            write_if_missing(
                &root,
                &root
                    .join("plugins")
                    .join("mcp")
                    .join("warehouse.discovery.yaml"),
                &mcp_discovery_template("warehouse"),
                &mut created,
                &mut skipped,
            )?;
            let next = format!(
                "agent-plugins validate --repo {} --namespace {ns} --audience shared --json",
                root.join("plugins").display()
            );
            (root, "repo", next)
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
    text.line(format!("Next: {next_cmd}"));
    Report::new(data, text.into_string())
}

/// `agent-plugins author schema` — works completely offline from the shared Rust types.
pub fn schema() -> Result<Report, CliError> {
    let _guard = LocalOnly::new();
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

/// `agent-plugins author taxonomy` — reads curated taxonomy from the marketplace or a local snapshot.
pub fn taxonomy(args: &AuthorTaxonomyArgs, session: &Session) -> Result<Report, CliError> {
    let (mut data, source) = if let Some(snapshot_path) = &args.snapshot {
        let _guard = LocalOnly::new();
        let raw = std::fs::read_to_string(snapshot_path)
            .map_err(|e| CliError::not_found(format!("{}: {e}", snapshot_path.display())))?;
        let parsed: TaxonomySnapshot = serde_json::from_str(&raw).map_err(|e| {
            CliError::validation(format!(
                "{} is not a valid taxonomy snapshot: {e}",
                snapshot_path.display()
            ))
        })?;
        let val = serde_json::to_value(parsed).map_err(|e| CliError::internal(e.to_string()))?;
        (val, format!("snapshot:{}", snapshot_path.display()))
    } else {
        let reader = AuthenticatedRead::new(session.timeout);
        let val = reader.get_json("taxonomy")?;
        (val, "marketplace".to_string())
    };

    if let Some(export_path) = &args.export {
        if let Some(parent) = export_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| {
                CliError::internal(format!("Could not create {}: {e}", parent.display()))
            })?;
        }
        let pretty =
            serde_json::to_string_pretty(&data).map_err(|e| CliError::internal(e.to_string()))?;
        std::fs::write(export_path, pretty).map_err(|e| {
            CliError::internal(format!("Could not write {}: {e}", export_path.display()))
        })?;
    }

    if let Value::Object(ref mut map) = data {
        map.insert("source".to_string(), json!(source));
        if let Some(export_path) = &args.export {
            map.insert(
                "exportedTo".to_string(),
                json!(export_path.display().to_string()),
            );
        }
    }

    let mut text = Text::default();
    text.line(format!(
        "Taxonomy {} ({})",
        data["revision"].as_str().unwrap_or("unknown"),
        source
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
