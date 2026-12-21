//! Compile-time target registry. Adapters translate components and never mutate the machine.

use crate::agent_profiles::{AgentProfile, TargetId};
use crate::catalog::{CatalogComponent, CatalogComponentKind};
use crate::ledger::OwnedPathKind;
use crate::mcp::{environment_references, McpServer};
use crate::paths::SystemPaths;
use crate::resource::{
    CapabilityResult, DesiredPath, DesiredResource, DesiredStructuredEntry, PathMaterialization,
    StructuredFormat,
};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub struct PlanningContext<'a> {
    pub paths: &'a SystemPaths,
    pub source_root: &'a Path,
}

pub struct TargetPlan {
    pub capability: CapabilityResult,
    pub resources: Vec<DesiredResource>,
    pub warnings: Vec<String>,
}

impl TargetPlan {
    fn unsupported(reason: impl Into<String>) -> Self {
        Self {
            capability: CapabilityResult::Unsupported {
                reason: reason.into(),
            },
            resources: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn blocked(reason: impl Into<String>, required_action: impl Into<String>) -> Self {
        Self {
            capability: CapabilityResult::Blocked {
                reason: reason.into(),
                required_action: required_action.into(),
            },
            resources: Vec::new(),
            warnings: Vec::new(),
        }
    }
}

#[derive(Clone, Copy)]
enum SkillProjection {
    NativeClaude,
    SharedAgents,
}

/// How a target spells the portable document's `${NAME}` environment
/// variable reference.
#[derive(Clone, Copy)]
enum EnvSyntax {
    /// `${NAME}`: the app expands it itself (Claude Code, Copilot CLI, Grok Build).
    Dollar,
    /// `${env:NAME}`: Cursor and VS Code.
    DollarEnv,
    /// `{env:NAME}`: OpenCode.
    BraceEnv,
}

/// Where each target keeps MCP servers. Every target connects to a server
/// itself, with its own sign-in.
#[derive(Clone, Copy)]
enum McpMapping {
    /// `mcpServers` in `~/.claude.json`.
    ClaudeCode,
    /// `mcpServers` in `~/.cursor/mcp.json`.
    Cursor,
    /// `~/.copilot/mcp-config.json`, which Copilot CLI and VS Code's agent
    /// host read, plus the user `mcp.json` of each VS Code edition in use,
    /// which VS Code's own chat reads.
    GithubCopilot,
    /// Codex's `~/.codex/config.toml`, shared by the ChatGPT app.
    Codex,
    /// `~/.grok/config.toml`: Codex's file, but with plain `headers`.
    GrokBuild,
    OpenCode,
    /// The target does not use MCP servers; the reason says what it uses.
    Unsupported(&'static str),
}

#[derive(Clone, Copy)]
pub struct TargetSpec {
    target_id: TargetId,
    skill: SkillProjection,
    unknown_dialect_allows_shared_skills: bool,
    mcp: McpMapping,
}

/// One MCP entry to write: the document, its format, the key holding the
/// servers, and the server's value there.
type McpEntry = (PathBuf, StructuredFormat, &'static str, Value);

impl TargetSpec {
    fn skill_display_root(self) -> &'static str {
        match self.skill {
            SkillProjection::NativeClaude => "~/.claude/skills",
            SkillProjection::SharedAgents => "~/.agents/skills",
        }
    }

    fn reads_shared_agents(self) -> bool {
        matches!(self.skill, SkillProjection::SharedAgents)
    }

    /// The folder this target reads skills from, when it reads them from disk.
    pub fn skill_root(self, paths: &SystemPaths) -> Option<PathBuf> {
        let home = &paths.home;
        match self.skill {
            SkillProjection::NativeClaude => Some(home.join(".claude").join("skills")),
            SkillProjection::SharedAgents => Some(home.join(".agents").join("skills")),
        }
    }

    /// Where and how this target keeps `server`, or the plain reason it
    /// cannot take it.
    fn mcp_entries(self, server: &McpServer, paths: &SystemPaths) -> Result<Vec<McpEntry>, String> {
        let home = &paths.home;
        match self.mcp {
            McpMapping::ClaudeCode => Ok(vec![(
                home.join(".claude.json"),
                StructuredFormat::Json,
                "mcpServers",
                json_server(server, EnvSyntax::Dollar, json!({ "type": "http" })),
            )]),
            McpMapping::Cursor => Ok(vec![(
                home.join(".cursor").join("mcp.json"),
                StructuredFormat::Json,
                "mcpServers",
                json_server(server, EnvSyntax::DollarEnv, json!({})),
            )]),
            McpMapping::GithubCopilot => {
                let mut entries = vec![(
                    home.join(".copilot").join("mcp-config.json"),
                    StructuredFormat::Json,
                    "mcpServers",
                    json_server(
                        server,
                        EnvSyntax::Dollar,
                        json!({ "type": "http", "tools": ["*"] }),
                    ),
                )];
                for user in vscode_user_dirs(paths) {
                    entries.push((
                        user.join("mcp.json"),
                        StructuredFormat::Jsonc,
                        "servers",
                        json_server(server, EnvSyntax::DollarEnv, json!({ "type": "http" })),
                    ));
                }
                Ok(entries)
            }
            McpMapping::Codex => Ok(vec![(
                home.join(".codex").join("config.toml"),
                StructuredFormat::Toml,
                "mcp_servers",
                codex_server(server, self.target_id.display_name())?,
            )]),
            McpMapping::GrokBuild => Ok(vec![(
                home.join(".grok").join("config.toml"),
                StructuredFormat::Toml,
                "mcp_servers",
                json_server(server, EnvSyntax::Dollar, json!({})),
            )]),
            McpMapping::OpenCode => Ok(vec![(
                home.join(".config").join("opencode").join("opencode.jsonc"),
                StructuredFormat::Jsonc,
                "mcp",
                json_server(
                    server,
                    EnvSyntax::BraceEnv,
                    json!({ "type": "remote", "enabled": true }),
                ),
            )]),
            McpMapping::Unsupported(reason) => Err(reason.to_string()),
        }
    }
}

/// The Tier-1 targets first, matching `TargetId::ALL`.
static SPECS: [TargetSpec; TargetId::ALL.len()] = [
    TargetSpec {
        target_id: TargetId::Cursor,
        skill: SkillProjection::SharedAgents,
        unknown_dialect_allows_shared_skills: true,
        mcp: McpMapping::Cursor,
    },
    TargetSpec {
        target_id: TargetId::GrokBuild,
        skill: SkillProjection::SharedAgents,
        unknown_dialect_allows_shared_skills: true,
        mcp: McpMapping::GrokBuild,
    },
    TargetSpec {
        target_id: TargetId::GithubCopilot,
        skill: SkillProjection::SharedAgents,
        unknown_dialect_allows_shared_skills: true,
        mcp: McpMapping::GithubCopilot,
    },
    TargetSpec {
        target_id: TargetId::ClaudeCode,
        skill: SkillProjection::NativeClaude,
        unknown_dialect_allows_shared_skills: false,
        mcp: McpMapping::ClaudeCode,
    },
    TargetSpec {
        target_id: TargetId::OpenCode,
        skill: SkillProjection::SharedAgents,
        unknown_dialect_allows_shared_skills: true,
        mcp: McpMapping::OpenCode,
    },
    TargetSpec {
        target_id: TargetId::Pi,
        skill: SkillProjection::SharedAgents,
        unknown_dialect_allows_shared_skills: true,
        mcp: McpMapping::Unsupported(
            "pi doesn't use MCP servers; it works with skills and command-line tools.",
        ),
    },
    TargetSpec {
        target_id: TargetId::Codex,
        skill: SkillProjection::SharedAgents,
        unknown_dialect_allows_shared_skills: true,
        mcp: McpMapping::Codex,
    },
    // The ChatGPT app shares Codex's home directory, so it is the Codex entry
    // behind a different detector; shared resources coalesce.
    TargetSpec {
        target_id: TargetId::Chatgpt,
        skill: SkillProjection::SharedAgents,
        unknown_dialect_allows_shared_skills: true,
        mcp: McpMapping::Codex,
    },
];

impl TargetSpec {
    pub fn plan(
        &self,
        component: &CatalogComponent,
        profile: &AgentProfile,
        context: &PlanningContext<'_>,
    ) -> Result<TargetPlan, String> {
        if profile.dialect_id != self.target_id.current_dialect() {
            let shared_skill_is_stable = component.kind == CatalogComponentKind::Skill
                && self.unknown_dialect_allows_shared_skills;
            if !shared_skill_is_stable {
                return Ok(TargetPlan::blocked(
                    format!(
                        "Dialect {} is not recognized by the built-in {} adapter.",
                        profile.dialect_id,
                        self.target_id.display_name()
                    ),
                    "Select a supported dialect after its configuration contract has been verified.",
                ));
            }
        }
        match component.kind {
            CatalogComponentKind::Skill => self.plan_skill(component, context),
            CatalogComponentKind::McpServer => self.plan_mcp(component, context),
        }
    }

    fn plan_skill(
        &self,
        component: &CatalogComponent,
        context: &PlanningContext<'_>,
    ) -> Result<TargetPlan, String> {
        let home = &context.paths.home;
        let (root, capability) = match self.skill {
            SkillProjection::NativeClaude => (
                home.join(".claude").join("skills"),
                CapabilityResult::Native,
            ),
            SkillProjection::SharedAgents => (
                home.join(".agents").join("skills"),
                CapabilityResult::LosslessTranslation,
            ),
        };
        Ok(TargetPlan {
            capability,
            resources: vec![DesiredResource::Path(DesiredPath {
                path: root.join(&component.effective_name),
                kind: OwnedPathKind::Directory,
                source: context.source_root.join(&component.source),
                source_digest: component.digest.clone(),
                materialization: PathMaterialization::AgentSkill {
                    effective_name: component.effective_name.clone(),
                    disable_model_invocation: None,
                },
            })],
            warnings: Vec::new(),
        })
    }

    fn plan_mcp(
        &self,
        component: &CatalogComponent,
        context: &PlanningContext<'_>,
    ) -> Result<TargetPlan, String> {
        let server = component
            .mcp_server
            .as_ref()
            .ok_or_else(|| format!("MCP component {} has no server definition.", component.id))?;
        let entries = match self.mcp_entries(server, context.paths) {
            Ok(entries) => entries,
            Err(reason) => return Ok(TargetPlan::unsupported(reason)),
        };
        Ok(TargetPlan {
            capability: CapabilityResult::LosslessTranslation,
            resources: entries
                .into_iter()
                .map(|(document_path, format, key_root, value)| {
                    DesiredResource::StructuredEntry(DesiredStructuredEntry {
                        document_path,
                        format,
                        key_path: vec![key_root.to_string(), component.effective_name.clone()],
                        value,
                    })
                })
                .collect(),
            warnings: vec![
                "This MCP server accesses a remote service when the target uses it.".to_string(),
            ],
        })
    }
}

/// The user settings folder of each VS Code edition that has been started
/// here. VS Code's chat reads `mcp.json` there.
fn vscode_user_dirs(paths: &SystemPaths) -> Vec<PathBuf> {
    ["Code", "Code - Insiders"]
        .into_iter()
        .map(|edition| paths.config.join(edition).join("User"))
        .filter(|user| user.is_dir())
        .collect()
}

/// `text` with each `${NAME}` spelled the way `syntax` says.
fn with_syntax(text: &str, syntax: EnvSyntax) -> String {
    let mut spelled = String::with_capacity(text.len());
    let mut last = 0;
    for (range, name) in environment_references(text) {
        spelled.push_str(&text[last..range.start]);
        match syntax {
            EnvSyntax::Dollar => spelled.push_str(&text[range.clone()]),
            EnvSyntax::DollarEnv => spelled.push_str(&format!("${{env:{name}}}")),
            EnvSyntax::BraceEnv => spelled.push_str(&format!("{{env:{name}}}")),
        }
        last = range.end;
    }
    spelled.push_str(&text[last..]);
    spelled
}

/// `server` in the common `mcpServers` shape, `${NAME}` references kept, for
/// agent runtimes this program does not configure itself.
pub fn portable_server(server: &McpServer) -> Value {
    json_server(server, EnvSyntax::Dollar, json!({ "type": "http" }))
}

/// `server` as a JSON entry: `fields` plus its address and headers.
fn json_server(server: &McpServer, syntax: EnvSyntax, mut fields: Value) -> Value {
    fields["url"] = json!(server.url);
    if !server.headers.is_empty() {
        fields["headers"] = server
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), json!(with_syntax(value, syntax))))
            .collect::<Map<_, _>>()
            .into();
    }
    fields
}

/// Codex's `[mcp_servers.<name>]` table. Codex expands no references: it
/// reads header values from variables (`env_http_headers`,
/// `bearer_token_env_var`), so a reference anywhere else cannot be expressed.
fn codex_server(server: &McpServer, app: &str) -> Result<Value, String> {
    let cannot = |place: &str| {
        format!("{app} can't fill in an environment variable inside {place}, so this connector isn't added there.")
    };
    let mut entry = json!({ "url": server.url });
    for (header, value) in &server.headers {
        match environment_references(value).as_slice() {
            [] => entry["http_headers"][header] = json!(value),
            [(range, name)] if range.len() == value.len() => {
                entry["env_http_headers"][header] = json!(name);
            }
            [(range, name)]
                if header.eq_ignore_ascii_case("authorization")
                    && value[..range.start].eq_ignore_ascii_case("bearer ")
                    && range.end == value.len() =>
            {
                entry["bearer_token_env_var"] = json!(name);
            }
            _ => return Err(cannot(&format!("its {header} header"))),
        }
    }
    Ok(entry)
}

pub fn adapter(target_id: TargetId) -> &'static TargetSpec {
    SPECS
        .iter()
        .find(|candidate| candidate.target_id == target_id)
        .expect("every stable target has a built-in spec")
}

pub fn reads_shared_agents(target_id: TargetId) -> bool {
    adapter(target_id).reads_shared_agents()
}

pub fn skill_display_root(target_id: TargetId) -> &'static str {
    adapter(target_id).skill_display_root()
}

/// The folder `target_id` reads skills from, when it reads them from disk.
pub fn skill_root(target_id: TargetId, paths: &SystemPaths) -> Option<PathBuf> {
    adapter(target_id).skill_root(paths)
}

pub fn managed_skill_roots(paths: &SystemPaths) -> Vec<PathBuf> {
    let home = &paths.home;
    let mut roots = vec![
        home.join(".agents").join("skills"),
        home.join(".claude").join("skills"),
        home.join(".cursor").join("skills"),
        home.join(".copilot").join("skills"),
        home.join(".grok").join("skills"),
        home.join(".config").join("opencode").join("skills"),
    ];
    roots.sort();
    roots.dedup();
    roots
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{CatalogComponent, CatalogComponentKind};
    use std::fs;

    fn paths(root: &Path) -> SystemPaths {
        SystemPaths {
            home: root.join("home"),
            config: root.join("config"),
            data: root.join("data"),
            local_data: root.join("local-data"),
            cache: root.join("cache"),
        }
    }

    fn write_skill_source(root: &Path) -> PathBuf {
        let dir = root.join("skills/review");
        fs::create_dir_all(&dir).expect("skill dir");
        fs::write(
            dir.join("SKILL.md"),
            "---\nname: review\ndescription: Review code\n---\nBody\n",
        )
        .expect("skill file");
        dir
    }

    fn skill_component() -> CatalogComponent {
        CatalogComponent {
            id: "review".to_string(),
            kind: CatalogComponentKind::Skill,
            source: "skills/review".to_string(),
            digest: "skill-digest".to_string(),
            effective_name: "acme-review".to_string(),
            description: "Review code.".to_string(),
            disable_model_invocation: false,
            mcp_server: None,
            tags: Vec::new(),
        }
    }

    fn server(url: &str, headers: &[(&str, &str)]) -> McpServer {
        McpServer {
            url: url.to_string(),
            headers: headers
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            ..McpServer::default()
        }
    }

    fn mcp_component() -> CatalogComponent {
        CatalogComponent {
            id: "database".to_string(),
            kind: CatalogComponentKind::McpServer,
            source: "mcp/database.json".to_string(),
            digest: "mcp-digest".to_string(),
            effective_name: "acme-database".to_string(),
            description: "Queries the warehouse.".to_string(),
            disable_model_invocation: false,
            mcp_server: Some(server(
                "https://mcp.example.com/warehouse",
                &[
                    ("Authorization", "Bearer ${ACME_TOKEN}"),
                    ("X-Team", "data"),
                ],
            )),
            tags: Vec::new(),
        }
    }

    fn plan_for(
        target_id: TargetId,
        component: &CatalogComponent,
        paths: &SystemPaths,
        source_root: &Path,
    ) -> TargetPlan {
        let profile = AgentProfile {
            target_id,
            enabled: true,
            scopes: vec!["user".to_string()],
            dialect_id: target_id.current_dialect(),
        };
        adapter(target_id)
            .plan(component, &profile, &PlanningContext { paths, source_root })
            .expect("plan")
    }

    #[test]
    fn unknown_dialect_blocks_shared_config_but_allows_shared_skills() {
        let root = tempfile::tempdir().expect("root");
        let paths = paths(root.path());
        let profile = AgentProfile {
            target_id: TargetId::Codex,
            enabled: true,
            scopes: vec!["user".to_string()],
            dialect_id: "codex-future".to_string(),
        };
        let context = PlanningContext {
            paths: &paths,
            source_root: root.path(),
        };
        let skill = skill_component();
        let skill_plan = adapter(TargetId::Codex)
            .plan(&skill, &profile, &context)
            .expect("skill plan");
        assert!(skill_plan.capability.is_supported());
        assert_eq!(skill_plan.resources.len(), 1);

        let mcp = mcp_component();
        let mcp_plan = adapter(TargetId::Codex)
            .plan(&mcp, &profile, &context)
            .expect("MCP plan");
        assert!(matches!(
            mcp_plan.capability,
            CapabilityResult::Blocked { .. }
        ));
        assert!(mcp_plan.resources.is_empty());
    }

    #[test]
    fn every_target_projects_the_current_skill_and_mcp_identities() {
        let root = tempfile::tempdir().expect("root");
        write_skill_source(root.path());
        let paths = paths(root.path());
        let context = PlanningContext {
            paths: &paths,
            source_root: root.path(),
        };
        let skill = skill_component();
        let mcp = mcp_component();
        let expected_skill = [
            (
                TargetId::Cursor,
                paths.home.join(".agents/skills/acme-review"),
            ),
            (
                TargetId::ClaudeCode,
                paths.home.join(".claude/skills/acme-review"),
            ),
            (
                TargetId::Codex,
                paths.home.join(".agents/skills/acme-review"),
            ),
            (
                TargetId::OpenCode,
                paths.home.join(".agents/skills/acme-review"),
            ),
            (
                TargetId::GrokBuild,
                paths.home.join(".agents/skills/acme-review"),
            ),
            (
                TargetId::GithubCopilot,
                paths.home.join(".agents/skills/acme-review"),
            ),
            (
                TargetId::Chatgpt,
                paths.home.join(".agents/skills/acme-review"),
            ),
            (TargetId::Pi, paths.home.join(".agents/skills/acme-review")),
        ];
        let expected_mcp = [
            (
                TargetId::Cursor,
                paths.home.join(".cursor/mcp.json"),
                StructuredFormat::Json,
                vec!["mcpServers".to_string(), "acme-database".to_string()],
            ),
            (
                TargetId::ClaudeCode,
                paths.home.join(".claude.json"),
                StructuredFormat::Json,
                vec!["mcpServers".to_string(), "acme-database".to_string()],
            ),
            (
                TargetId::Codex,
                paths.home.join(".codex/config.toml"),
                StructuredFormat::Toml,
                vec!["mcp_servers".to_string(), "acme-database".to_string()],
            ),
            (
                TargetId::OpenCode,
                paths.home.join(".config/opencode/opencode.jsonc"),
                StructuredFormat::Jsonc,
                vec!["mcp".to_string(), "acme-database".to_string()],
            ),
            (
                TargetId::GrokBuild,
                paths.home.join(".grok/config.toml"),
                StructuredFormat::Toml,
                vec!["mcp_servers".to_string(), "acme-database".to_string()],
            ),
            (
                TargetId::GithubCopilot,
                paths.home.join(".copilot/mcp-config.json"),
                StructuredFormat::Json,
                vec!["mcpServers".to_string(), "acme-database".to_string()],
            ),
            (
                TargetId::Chatgpt,
                paths.home.join(".codex/config.toml"),
                StructuredFormat::Toml,
                vec!["mcp_servers".to_string(), "acme-database".to_string()],
            ),
        ];
        assert_eq!(SPECS.len(), TargetId::ALL.len());
        for (target_id, skill_path) in expected_skill {
            let profile = AgentProfile {
                target_id,
                enabled: true,
                scopes: vec!["user".to_string()],
                dialect_id: target_id.current_dialect(),
            };
            let plan = adapter(target_id)
                .plan(&skill, &profile, &context)
                .expect("skill plan");
            match &plan.resources[0] {
                DesiredResource::Path(path) => assert_eq!(path.path, skill_path),
                other => panic!("expected skill path, got {other:?}"),
            }
        }
        for (target_id, document, format, key_path) in expected_mcp {
            let profile = AgentProfile {
                target_id,
                enabled: true,
                scopes: vec!["user".to_string()],
                dialect_id: target_id.current_dialect(),
            };
            let plan = adapter(target_id)
                .plan(&mcp, &profile, &context)
                .expect("mcp plan");
            match &plan.resources[0] {
                DesiredResource::StructuredEntry(entry) => {
                    assert_eq!(entry.document_path, document);
                    assert_eq!(entry.format, format);
                    assert_eq!(entry.key_path, key_path);
                }
                other => panic!("expected MCP entry, got {other:?}"),
            }
        }
    }

    #[test]
    fn every_agent_connects_by_itself_with_its_own_spelling_of_variables() {
        let root = tempfile::tempdir().expect("root");
        let paths = paths(root.path());
        fs::create_dir_all(paths.config.join("Code/User")).expect("vscode user dir");
        let url = "https://mcp.example.com/warehouse";
        let codex = json!({"url": url, "bearer_token_env_var": "ACME_TOKEN", "http_headers": {"X-Team": "data"}});
        for (target, expected) in [
            (
                TargetId::ClaudeCode,
                vec![
                    json!({"type": "http", "url": url, "headers": {"Authorization": "Bearer ${ACME_TOKEN}", "X-Team": "data"}}),
                ],
            ),
            (
                TargetId::Cursor,
                vec![
                    json!({"url": url, "headers": {"Authorization": "Bearer ${env:ACME_TOKEN}", "X-Team": "data"}}),
                ],
            ),
            (
                TargetId::GithubCopilot,
                vec![
                    json!({"type": "http", "url": url, "tools": ["*"], "headers": {"Authorization": "Bearer ${ACME_TOKEN}", "X-Team": "data"}}),
                    json!({"type": "http", "url": url, "headers": {"Authorization": "Bearer ${env:ACME_TOKEN}", "X-Team": "data"}}),
                ],
            ),
            (
                TargetId::OpenCode,
                vec![
                    json!({"type": "remote", "url": url, "enabled": true, "headers": {"Authorization": "Bearer {env:ACME_TOKEN}", "X-Team": "data"}}),
                ],
            ),
            (TargetId::Codex, vec![codex.clone()]),
            (TargetId::Chatgpt, vec![codex]),
            (
                TargetId::GrokBuild,
                vec![
                    json!({"url": url, "headers": {"Authorization": "Bearer ${ACME_TOKEN}", "X-Team": "data"}}),
                ],
            ),
        ] {
            let plan = plan_for(target, &mcp_component(), &paths, root.path());
            let written = entries(&plan)
                .into_iter()
                .map(|entry| entry.value.clone())
                .collect::<Vec<_>>();
            assert_eq!(written, expected, "{target:?}");
        }
    }

    fn entries(plan: &TargetPlan) -> Vec<&DesiredStructuredEntry> {
        plan.resources
            .iter()
            .map(|resource| match resource {
                DesiredResource::StructuredEntry(entry) => entry,
                other => panic!("expected an MCP entry, got {other:?}"),
            })
            .collect()
    }

    #[test]
    fn codex_reads_header_variables_by_name_and_refuses_what_it_cannot_express() {
        let root = tempfile::tempdir().expect("root");
        let paths = paths(root.path());
        let plan = |url: &str, headers: &[(&str, &str)]| {
            let mut component = mcp_component();
            component.mcp_server = Some(server(url, headers));
            plan_for(TargetId::Codex, &component, &paths, root.path())
        };
        assert_eq!(
            entries(&plan(
                "https://mcp.example.com/x",
                &[("X-Api-Key", "${API_KEY}")]
            ))[0]
                .value,
            json!({"url": "https://mcp.example.com/x", "env_http_headers": {"X-Api-Key": "API_KEY"}})
        );
        assert!(matches!(
            plan("https://mcp.example.com/x", &[("X-Note", "team ${TEAM}")]).capability,
            CapabilityResult::Unsupported { .. }
        ));
    }

    #[test]
    fn github_copilot_also_writes_each_started_vscode_editions_user_mcp_json() {
        let root = tempfile::tempdir().expect("root");
        let paths = paths(root.path());
        let only_cli = plan_for(
            TargetId::GithubCopilot,
            &mcp_component(),
            &paths,
            root.path(),
        );
        assert_eq!(entries(&only_cli).len(), 1);
        assert_eq!(entries(&only_cli)[0].value["tools"], json!(["*"]));
        fs::create_dir_all(paths.config.join("Code/User")).expect("vscode user dir");
        let plan = plan_for(
            TargetId::GithubCopilot,
            &mcp_component(),
            &paths,
            root.path(),
        );
        let vscode = entries(&plan)[1];
        assert_eq!(
            vscode.document_path,
            paths.config.join("Code/User/mcp.json")
        );
        assert_eq!(vscode.format, StructuredFormat::Jsonc);
        assert_eq!(vscode.key_path, ["servers", "acme-database"]);
        assert_eq!(vscode.value["type"], "http");
    }

    #[test]
    fn pi_takes_skills_but_no_mcp_servers() {
        let root = tempfile::tempdir().expect("root");
        let paths = paths(root.path());
        let plan = plan_for(TargetId::Pi, &mcp_component(), &paths, root.path());
        assert!(matches!(
            plan.capability,
            CapabilityResult::Unsupported { .. }
        ));
        assert!(plan.resources.is_empty());
    }
}
