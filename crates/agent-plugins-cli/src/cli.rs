//! The command line, as clap reads it.

use crate::cli_meta;
use clap::{ArgGroup, Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "agent-plugins",
    version,
    about = "Find, install, and publish skills, MCP servers, and bundles from the company marketplace.",
    after_help = cli_meta::ROOT_AFTER_HELP
)]
pub struct Cli {
    /// Print one JSON envelope on stdout instead of words.
    #[arg(long, global = true)]
    pub json: bool,
    /// Select specific dot-separated fields in --json output (comma-separated, e.g. valid,packages.packageId).
    #[arg(long, global = true, value_delimiter = ',', value_name = "FIELDS")]
    pub fields: Vec<String>,
    /// Override the marketplace request deadline in seconds.
    #[arg(long, global = true, value_name = "SECS")]
    pub timeout: Option<u64>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Guided setup wizard: connect your detected AI agents to the marketplace.
    #[command(after_help = cli_meta::HELP_SETUP)]
    Setup(SetupArgs),
    /// Handle an agent-plugins:// link from the web portal.
    #[command(after_help = cli_meta::HELP_HANDLE_LINK)]
    HandleLink(HandleLinkArgs),
    /// Run the 3-tool marketplace MCP server over stdio (AI agents start this).
    McpMarketplace,

    /// Who the marketplace thinks you are, and how this computer signs in.
    #[command(after_help = cli_meta::HELP_WHOAMI)]
    Whoami,
    /// Search the marketplace catalog.
    #[command(after_help = cli_meta::HELP_SEARCH)]
    Search(SearchArgs),
    /// A package or bundle in detail: components, SKILL.md, MCP servers, and compatibility.
    #[command(after_help = cli_meta::HELP_SHOW)]
    Show(ShowArgs),
    /// What is installed on this computer.
    #[command(after_help = cli_meta::HELP_LIST)]
    List(ListArgs),
    /// The AI agents on this computer and whether Agent Plugins configures them.
    #[command(after_help = cli_meta::HELP_AGENTS)]
    Agents,
    /// Check PATH, optional uv availability, and detected AI agents.
    #[command(after_help = cli_meta::HELP_DOCTOR)]
    Doctor(DoctorArgs),

    /// Install a package, one of its skills, or a bundle into every detected AI agent.
    #[command(after_help = cli_meta::HELP_INSTALL)]
    Install(InstallArgs),
    /// Write a package or bundle out for a container or custom agent runtime.
    #[command(after_help = cli_meta::HELP_EXPORT)]
    Export(ExportArgs),
    /// Update installed packages to the marketplace's current versions.
    #[command(after_help = cli_meta::HELP_UPDATE)]
    Update(UpdateArgs),
    /// Remove a package, or one of its components, from every agent.
    #[command(after_help = cli_meta::HELP_UNINSTALL)]
    Uninstall(UninstallArgs),
    /// Fetch the catalog and bring every installed package in line with it.
    #[command(after_help = cli_meta::HELP_SYNC)]
    Sync,
    /// Local settings: skill invocation, agent targets, proactive suggestions, and declined packages.
    Config(ConfigArgs),
    /// MCP server variables and connection tests.
    Mcp(McpArgs),
    /// Run an installed MCP server for an AI agent over stdio (agents start this).
    McpBridge(BridgeArgs),

    /// Authoring helpers: scaffold starter files, read the offline schema, and inspect taxonomy.
    Author(AuthorArgs),
    /// Test how a draft listing matches example prompts offline or against your visible catalog.
    Discovery(DiscoveryArgs),
    /// Check a package (or with --repo, a repository) offline the way the marketplace will.
    #[command(after_help = cli_meta::HELP_VALIDATE)]
    Validate(ValidateArgs),
    /// Publish a skill, skill pack, MCP document, or source tree as a new version.
    #[command(after_help = cli_meta::HELP_PUBLISH)]
    Publish(PublishArgs),
    /// Publish every changed package of a repository (for CI on the main branch).
    #[command(after_help = cli_meta::HELP_PUBLISH_REPO)]
    PublishRepo(PublishRepoArgs),
    /// Check the recorded status of a server-issued publish plan after a timeout or retry.
    #[command(after_help = cli_meta::HELP_PUBLISH_STATUS)]
    PublishStatus(PublishStatusArgs),

    /// Take this program's folder off the user PATH (the uninstaller runs it).
    #[command(hide = true)]
    RemoveFromPath,
}

#[derive(Debug, Args)]
pub struct SetupArgs {
    /// Connect agents without opening the browser wizard.
    #[arg(long)]
    pub non_interactive: bool,
    /// Specific AI agents to connect when running with --non-interactive.
    #[arg(long, value_delimiter = ',')]
    pub apps: Vec<String>,
    /// Local port for the one-shot browser wizard (0 picks an ephemeral port).
    #[arg(long, default_value_t = 0)]
    pub port: u16,
}

#[derive(Debug, Args)]
pub struct HandleLinkArgs {
    /// An agent-plugins:// URL (e.g. agent-plugins://install/official/sql-migration-review).
    pub url: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum SearchKind {
    Skill,
    Mcp,
    Bundle,
}

#[derive(Debug, Args)]
pub struct SearchArgs {
    /// Words that must all appear in the id, name, description, tags, or publisher.
    pub query: Vec<String>,
    #[arg(long, value_enum)]
    pub kind: Option<SearchKind>,
    /// Only this namespace (team).
    #[arg(long, value_name = "NS")]
    pub team: Option<String>,
    #[arg(long)]
    pub tag: Option<String>,
    #[arg(long, default_value_t = 20)]
    pub limit: usize,
}

#[derive(Debug, Args)]
pub struct ShowArgs {
    /// <ns>/<id>[@<version>]
    pub target: String,
    /// Also list the version's files and print every skill's SKILL.md.
    #[arg(long)]
    pub include_files: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum ItemKind {
    Skill,
    Mcp,
}

#[derive(Debug, Args)]
pub struct ListArgs {
    #[arg(long, value_enum)]
    pub kind: Option<ItemKind>,
    /// Only packages with a newer version available.
    #[arg(long)]
    pub updates: bool,
}

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Repair what can be repaired: uv settings, the package index, PATH, NO_PROXY.
    #[arg(long)]
    pub fix: bool,
}

#[derive(Debug, Args)]
pub struct InstallArgs {
    /// <ns>/<package>[@<version>], <ns>/<package>/<skill>, or <ns>/<bundle>.
    #[arg(required_unless_present = "local", conflicts_with = "local")]
    pub target: Option<String>,
    /// Install a package folder on this computer (for authors), as local/<id>.
    #[arg(long, value_name = "PATH")]
    pub local: Option<PathBuf>,
    /// Say what would be installed, and what needs approval, without changing anything.
    #[arg(long)]
    pub dry_run: bool,
    /// Install from the catalog saved at the last sync instead of syncing first.
    #[arg(long)]
    pub no_sync: bool,
    /// Allow the MCP servers in it (remote URLs or programs run on this computer).
    #[arg(long)]
    pub approve_mcp: bool,
    /// Back up and replace files or settings Agent Plugins didn't install.
    #[arg(long)]
    pub replace: bool,
    /// Configure MCP servers only for these agents (by id, such as claude-desktop).
    #[arg(long = "target", value_name = "AGENT", num_args = 1..)]
    pub targets: Vec<String>,
    /// Keep MCP servers out of these agents.
    #[arg(long = "exclude-app", value_name = "AGENT", num_args = 1..)]
    pub exclude_apps: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum ExportFormat {
    /// skills/<name>/ folders and an mcp.json, for custom agent runtimes.
    Portable,
    /// A Claude Cowork plugin zip.
    Cowork,
}

#[derive(Debug, Args)]
pub struct ExportArgs {
    /// <ns>/<package>[@<version>] or <ns>/<bundle>.
    #[arg(required_unless_present = "local", conflicts_with = "local")]
    pub target: Option<String>,
    /// Export a package folder on this computer instead.
    #[arg(long, value_name = "PATH")]
    pub local: Option<PathBuf>,
    /// The folder to write into (or, for cowork, a .zip file path).
    #[arg(long, value_name = "DIR")]
    pub out: PathBuf,
    #[arg(long, value_enum, default_value_t = ExportFormat::Portable)]
    pub format: ExportFormat,
}

#[derive(Debug, Args)]
#[command(group(ArgGroup::new("which").required(true).args(["target", "all"])))]
pub struct UpdateArgs {
    /// <ns>/<package>: update it, releasing a version pin.
    pub target: Option<String>,
    /// Every installed package with a newer version (pinned ones stay).
    #[arg(long)]
    pub all: bool,
    #[arg(long)]
    pub approve_mcp: bool,
}

#[derive(Debug, Args)]
pub struct UninstallArgs {
    /// <ns>/<package> or <ns>/<package>/<component>.
    pub target: String,
    /// When edits in the installed copy block the removal: back them up,
    /// restore the managed copy, and remove it.
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub command: ConfigCommand,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Whether a package's skills run on their own or only when asked by name.
    #[command(
        group(ArgGroup::new("mode").required(true).args(["manual", "auto"])),
        after_help = cli_meta::HELP_CONFIG_INVOCATION
    )]
    Invocation {
        /// <ns>/<package>[/<skill>]
        target: String,
        /// Only when asked for by name (default for new installs).
        #[arg(long)]
        manual: bool,
        /// Whenever the agent judges it useful.
        #[arg(long)]
        auto: bool,
    },
    /// Which agents get a package's MCP servers.
    #[command(
        group(ArgGroup::new("change").required(true).multiple(true).args(["exclude", "include"])),
        after_help = cli_meta::HELP_CONFIG_APPS
    )]
    Apps {
        /// <ns>/<package>[/<server>]
        target: String,
        #[arg(long, value_name = "AGENT", num_args = 1..)]
        exclude: Vec<String>,
        #[arg(long, value_name = "AGENT", num_args = 1..)]
        include: Vec<String>,
        /// Allow the MCP server in the agents it is added to.
        #[arg(long)]
        approve_mcp: bool,
    },
    /// Enable or disable proactive marketplace suggestions in MCP (default off).
    #[command(
        group(ArgGroup::new("toggle").required(true).args(["on", "off"])),
        after_help = cli_meta::HELP_CONFIG_SUGGESTIONS
    )]
    Suggestions {
        /// Opt into proactive suggestions for official and admin-verified team packages.
        #[arg(long)]
        on: bool,
        /// Disable proactive suggestions (explicit search remains available).
        #[arg(long)]
        off: bool,
    },
    /// Decline a package from future suggestions (persists across package updates).
    #[command(after_help = cli_meta::HELP_CONFIG_DECLINE)]
    Decline {
        /// <ns>/<package>
        target: String,
        /// Restore a previously declined package.
        #[arg(long)]
        undo: bool,
    },
}

#[derive(Debug, Args)]
pub struct McpArgs {
    #[command(subcommand)]
    pub command: McpCommand,
}

#[derive(Debug, Subcommand)]
pub enum McpCommand {
    /// Which variables a package's MCP servers read and whether each is set (never values).
    #[command(after_help = cli_meta::HELP_MCP_ENV)]
    Env(EnvArgs),
    /// Start an installed MCP server, list its tools, and stop it.
    #[command(after_help = cli_meta::HELP_MCP_TEST)]
    Test {
        /// <ns>/<package>[/<server>]
        target: String,
        /// The AI agent to test as.
        #[arg(long, default_value = "claude-desktop")]
        app: String,
    },
}

#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct EnvArgs {
    #[command(subcommand)]
    pub command: Option<EnvCommand>,
    /// <ns>/<package>
    pub target: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum EnvCommand {
    /// Save a variable where your AI agents read it. The value never goes on the command line.
    #[command(
        group(ArgGroup::new("source").args(["from_stdin", "prompt"])),
        after_help = cli_meta::HELP_MCP_ENV_SET
    )]
    Set {
        /// The variable, such as WAREHOUSE_TOKEN.
        name: String,
        /// Read the value from standard input.
        #[arg(long)]
        from_stdin: bool,
        /// Type the value at the terminal, without it showing.
        #[arg(long)]
        prompt: bool,
        /// Refused: a value on the command line ends up in shell history and agent logs.
        #[arg(hide = true, allow_hyphen_values = true)]
        rejected: Vec<String>,
        #[arg(long = "value", hide = true, num_args = 0..=1, allow_hyphen_values = true)]
        rejected_flag: Option<Option<String>>,
    },
}

#[derive(Debug, Args)]
pub struct BridgeArgs {
    /// <ns>/<package>[/<server>]
    #[arg(long)]
    pub server: String,
    /// The AI agent that started it, for usage counts.
    #[arg(long, default_value = "claude-desktop")]
    pub app: String,
}

#[derive(Debug, Args)]
pub struct AuthorArgs {
    #[command(subcommand)]
    pub command: AuthorCommand,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum ScaffoldKind {
    Skill,
    Mcp,
    Repo,
}

#[derive(Debug, Subcommand)]
pub enum AuthorCommand {
    /// Write missing starter files for a skill, MCP server, or team repository.
    #[command(after_help = cli_meta::HELP_AUTHOR_INIT)]
    Init(AuthorInitArgs),
    /// Return the versioned discovery.yaml schema, audience floors, allowed values, and examples offline.
    #[command(after_help = cli_meta::HELP_AUTHOR_SCHEMA)]
    Schema,
    /// Read approved system IDs, aliases, categories, capabilities, and roles with a revision.
    #[command(after_help = cli_meta::HELP_AUTHOR_TAXONOMY)]
    Taxonomy(AuthorTaxonomyArgs),
}

#[derive(Debug, Args)]
pub struct AuthorInitArgs {
    /// What to scaffold: skill, mcp, or repo.
    #[arg(long, value_enum)]
    pub kind: ScaffoldKind,
    /// Target directory (or MCP JSON file path for --kind mcp).
    pub path: PathBuf,
    /// Team namespace placeholder when scaffolding a repo.
    #[arg(long, value_name = "NS")]
    pub namespace: Option<String>,
}

#[derive(Debug, Args)]
pub struct AuthorTaxonomyArgs {
    /// Read taxonomy from a local exported JSON snapshot instead of calling the marketplace.
    #[arg(long, value_name = "FILE")]
    pub snapshot: Option<PathBuf>,
    /// Export the fetched taxonomy snapshot to a JSON file for offline CI.
    #[arg(long, value_name = "FILE")]
    pub export: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct DiscoveryArgs {
    #[command(subcommand)]
    pub command: DiscoveryCommand,
}

#[derive(Debug, Subcommand)]
pub enum DiscoveryCommand {
    /// Score local discovery examples and near misses offline, or against your visible catalog with --live.
    #[command(after_help = cli_meta::HELP_DISCOVERY_TEST)]
    Test(DiscoveryTestArgs),
}

#[derive(Debug, Args)]
pub struct DiscoveryTestArgs {
    /// Path to a skill folder, MCP document, or source tree.
    #[arg(default_value = ".")]
    pub path: PathBuf,
    /// Optional YAML fixture file containing additional positive/negative/abstain queries.
    #[arg(long, value_name = "FILE")]
    pub fixtures: Option<PathBuf>,
    /// Compare the local candidate in memory against your visible marketplace catalog (never publishes or sends draft prompts to telemetry).
    #[arg(long)]
    pub live: bool,
    /// Namespace used when constructing the local candidate's canonical ID.
    #[arg(long, value_name = "NS")]
    pub namespace: Option<String>,
    /// Package ID when a source tree declares several packages.
    #[arg(long, value_name = "ID")]
    pub package_id: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum AudienceArg {
    Personal,
    Shared,
    Official,
}

impl AudienceArg {
    pub fn to_floor(self) -> agent_plugins_core::listing::AudienceFloor {
        match self {
            AudienceArg::Personal => agent_plugins_core::listing::AudienceFloor::Personal,
            AudienceArg::Shared => agent_plugins_core::listing::AudienceFloor::Shared,
            AudienceArg::Official => agent_plugins_core::listing::AudienceFloor::Official,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            AudienceArg::Personal => "personal",
            AudienceArg::Shared => "shared",
            AudienceArg::Official => "official",
        }
    }
}

#[derive(Debug, Args)]
pub struct ValidateArgs {
    /// A skill folder, a folder of skills, an MCP document, or a source tree.
    #[arg(default_value = ".")]
    pub path: PathBuf,
    /// Check every package the repository would publish with publish-repo.
    #[arg(long)]
    pub repo: bool,
    #[arg(long, value_name = "NS")]
    pub namespace: Option<String>,
    /// Which package of a source tree that declares several.
    #[arg(long, value_name = "ID")]
    pub package_id: Option<String>,
    /// Enforce local listing checks for this intended reach (personal, shared, or official).
    #[arg(long, value_enum)]
    pub audience: Option<AudienceArg>,
    /// Optional exported taxonomy snapshot JSON to check system IDs and categories offline.
    #[arg(long, value_name = "FILE")]
    pub taxonomy: Option<PathBuf>,
    /// Write the full redacted validation report as JSON to FILE while keeping stdout concise.
    #[arg(long, value_name = "FILE")]
    pub output: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum Visibility {
    Inherit,
    Public,
    Private,
}

impl Visibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Visibility::Inherit => "inherit",
            Visibility::Public => "public",
            Visibility::Private => "private",
        }
    }
}

#[derive(Debug, Args)]
pub struct PublishArgs {
    pub path: PathBuf,
    /// Your namespace unless you name one of your teams.
    #[arg(long, value_name = "NS")]
    pub namespace: Option<String>,
    #[arg(long, value_name = "ID")]
    pub package_id: Option<String>,
    /// major.minor.patch; the marketplace takes the next patch when omitted.
    #[arg(long)]
    pub version: Option<String>,
    #[arg(long, value_enum, conflicts_with = "private")]
    pub visibility: Option<Visibility>,
    /// Same as --visibility private.
    #[arg(long)]
    pub private: bool,
    /// Comma-separated search tags.
    #[arg(long, value_delimiter = ',')]
    pub tags: Vec<String>,
    #[arg(long, conflicts_with = "changelog_file")]
    pub changelog: Option<String>,
    #[arg(long, value_name = "PATH")]
    pub changelog_file: Option<PathBuf>,
    /// Upload files to check server state and get a bound planId, without publishing.
    #[arg(long)]
    pub dry_run: bool,
    /// Bind this release to a server-issued planId returned by --dry-run.
    #[arg(long, value_name = "PLAN_ID", conflicts_with = "dry_run")]
    pub if_plan: Option<String>,
    /// Publish without asking.
    #[arg(long, short = 'y')]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct PublishRepoArgs {
    #[arg(default_value = ".")]
    pub path: PathBuf,
    #[arg(long, value_name = "NS")]
    pub namespace: String,
    /// Stage narrow component inputs, upload preview, and get a bound planId without publishing.
    #[arg(long)]
    pub dry_run: bool,
    /// Bind this release to a server-issued planId returned by --dry-run.
    #[arg(long, value_name = "PLAN_ID", conflicts_with = "dry_run")]
    pub if_plan: Option<String>,
    /// Archive packages this repository published before and no longer holds (requires manifest).
    #[arg(long)]
    pub prune: bool,
    #[arg(long)]
    pub changelog: Option<String>,
    /// Defaults to the CI system's repository URL.
    #[arg(long, value_name = "URL")]
    pub source_repo_url: Option<String>,
    #[arg(long, value_name = "BRANCH")]
    pub source_branch: Option<String>,
    #[arg(long, value_name = "SHA")]
    pub source_commit: Option<String>,
    /// Source root within the repository (for monorepos with disjoint team bindings).
    #[arg(long, value_name = "PATH")]
    pub source_root: Option<String>,
    /// CI run URL recorded for provenance (defaults to CI environment variables).
    #[arg(long, value_name = "URL")]
    pub run_url: Option<String>,
    /// Write the full redacted repository publish report as JSON to FILE.
    #[arg(long, value_name = "FILE")]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct PublishStatusArgs {
    /// The server-issued planId returned by --dry-run.
    pub plan_id: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory as _;

    #[test]
    fn the_command_line_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn every_help_example_parses_cleanly() {
        for example in cli_meta::ALL_HELP_EXAMPLES {
            let tokens = split_shell_words(example);
            Cli::try_parse_from(&tokens)
                .unwrap_or_else(|err| panic!("help example failed to parse `{example}`: {err}"));
        }
    }

    #[test]
    fn every_skill_document_command_parses_cleanly() {
        let docs = [
            (
                "marketplace/skills/publish/SKILL.md",
                include_str!("../../../marketplace/skills/publish/SKILL.md"),
            ),
            (
                "marketplace/skills/agent-plugins/SKILL.md",
                include_str!("../../../marketplace/skills/agent-plugins/SKILL.md"),
            ),
        ];
        let mut checked = 0usize;
        for (file, content) in docs {
            for (cmd, is_block) in extract_cli_commands(content) {
                if cmd.contains("--version") || cmd.contains("--help") {
                    continue;
                }
                let normalized = cmd
                    .replace("<path>", "skills/sample")
                    .replace("<dir>", "plugins")
                    .replace("<ns>", "contoso")
                    .replace("<id>", "sample")
                    .replace("<PLAN_ID>", "00000000-0000-0000-0000-000000000000")
                    .replace("<NAME>", "WAREHOUSE_TOKEN")
                    .replace("<topic>", "overnight")
                    .replace("<words>", "overnight");
                let tokens = split_shell_words(&normalized);
                if !is_block && tokens.len() == 2 {
                    // Inline prose naming a verb like `agent-plugins publish`: verify verb exists.
                    assert!(
                        Cli::command().find_subcommand(&tokens[1]).is_some(),
                        "unknown verb referenced in {file}: `{cmd}`"
                    );
                } else {
                    Cli::try_parse_from(&tokens).unwrap_or_else(|err| {
                        panic!("skill command in {file} failed to parse `{cmd}` -> `{normalized}`: {err}")
                    });
                }
                checked += 1;
            }
        }
        assert!(
            checked >= 15,
            "expected at least 15 skill commands, checked {checked}"
        );
    }

    fn extract_cli_commands(markdown: &str) -> Vec<(String, bool)> {
        let mut commands = Vec::new();
        let mut in_fence = false;
        for line in markdown.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("```") {
                in_fence = !in_fence;
                continue;
            }
            if in_fence && trimmed.starts_with("agent-plugins ") {
                let without_comment = trimmed.split(" # ").next().unwrap_or(trimmed).trim();
                commands.push((without_comment.to_string(), true));
            } else if !in_fence {
                // Also check inline backtick commands starting with `agent-plugins `.
                let mut rest = trimmed;
                while let Some(start) = rest.find("`agent-plugins ") {
                    let after = &rest[start + 1..];
                    if let Some(end) = after.find('`') {
                        commands.push((after[..end].trim().to_string(), false));
                        rest = &after[end + 1..];
                    } else {
                        break;
                    }
                }
            }
        }
        commands
    }

    fn split_shell_words(cmd: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut in_quotes = false;
        for ch in cmd.chars() {
            match ch {
                '"' => in_quotes = !in_quotes,
                c if c.is_whitespace() && !in_quotes => {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                }
                c => cur.push(c),
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        out
    }
}
