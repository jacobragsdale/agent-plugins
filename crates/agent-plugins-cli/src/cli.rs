//! The command line, as clap reads it.

use clap::{ArgGroup, Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

const AFTER_HELP: &str = "\
Setup & discovery: setup, whoami, search, show, list, agents, doctor
Install & runtime: install, update, uninstall, sync, export, config, mcp, mcp-bridge,
  mcp-marketplace, handle-link
Authoring & CI: validate, publish, publish-repo

--json prints one envelope on stdout: {\"ok\":true,\"data\":...} or
{\"ok\":false,\"error\":{\"code\",\"message\",\"hint\",\"details\"}}.
Exit status: 0 ok, 1 internal, 2 usage, 3 approval required, 4 not found,
5 offline, 6 conflict, 7 auth, 8 validation.

Environment: AGENT_PLUGINS_TOKEN signs in with a scoped token (ap_pub_..., ap_read_...)
or an OIDC JWT; AGENT_PLUGINS_MARKETPLACE_URL names the marketplace.";

#[derive(Debug, Parser)]
#[command(
    name = "agent-plugins",
    version,
    about = "Find, install, and publish skills, MCP servers, and bundles from the company marketplace.",
    after_help = AFTER_HELP
)]
pub struct Cli {
    /// Print one JSON envelope on stdout instead of words.
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Guided setup wizard: connect your detected AI apps to the marketplace.
    Setup(SetupArgs),
    /// Handle an agent-plugins:// link from the web portal.
    HandleLink(HandleLinkArgs),
    /// Run the 3-tool marketplace MCP server over stdio (AI apps start this).
    McpMarketplace,

    /// Who the marketplace thinks you are, and how this computer signs in.
    Whoami,
    /// Search the marketplace catalog.
    Search(SearchArgs),
    /// A package or bundle in detail: components, SKILL.md, MCP servers, and compatibility.
    Show(ShowArgs),
    /// What is installed on this computer.
    List(ListArgs),
    /// The AI apps on this computer and whether Agent Plugins configures them.
    Agents,
    /// Check PATH, optional uv availability, and detected AI apps.
    Doctor(DoctorArgs),

    /// Install a package, one of its skills, or a bundle into every detected AI app.
    Install(InstallArgs),
    /// Write a package or bundle out for a container or custom agent runtime.
    Export(ExportArgs),
    /// Update installed packages to the marketplace's current versions.
    Update(UpdateArgs),
    /// Remove a package, or one of its components, from every app.
    Uninstall(UninstallArgs),
    /// Fetch the catalog and bring every installed package in line with it.
    Sync,
    /// Local settings: when skills run, and which apps get an MCP server.
    Config(ConfigArgs),
    /// MCP server variables and connection tests.
    Mcp(McpArgs),
    /// Run an installed MCP server for an AI app over stdio (apps start this).
    McpBridge(BridgeArgs),

    /// Check a package (or with --repo, a repository) the way the marketplace will.
    Validate(ValidateArgs),
    /// Publish a skill, skill pack, MCP document, or source tree as a new version.
    Publish(PublishArgs),
    /// Publish every changed package of a repository (for CI on the main branch).
    PublishRepo(PublishRepoArgs),

    /// Take this program's folder off the user PATH (the uninstaller runs it).
    #[command(hide = true)]
    RemoveFromPath,
}

#[derive(Debug, Args)]
pub struct SetupArgs {
    /// Connect apps without opening the browser wizard.
    #[arg(long)]
    pub non_interactive: bool,
    /// Specific AI apps to connect when running with --non-interactive.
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
    /// Configure MCP servers only for these apps (by id, such as claude-desktop).
    #[arg(long = "target", value_name = "APP", num_args = 1..)]
    pub targets: Vec<String>,
    /// Keep MCP servers out of these apps.
    #[arg(long = "exclude-app", value_name = "APP", num_args = 1..)]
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
    #[command(group(ArgGroup::new("mode").required(true).args(["manual", "auto"])))]
    Invocation {
        /// <ns>/<package>[/<skill>]
        target: String,
        /// Only when asked for by name.
        #[arg(long)]
        manual: bool,
        /// Whenever the app judges it useful.
        #[arg(long)]
        auto: bool,
    },
    /// Which apps get a package's MCP servers.
    #[command(group(ArgGroup::new("change").required(true).multiple(true).args(["exclude", "include"])))]
    Apps {
        /// <ns>/<package>[/<server>]
        target: String,
        #[arg(long, value_name = "APP", num_args = 1..)]
        exclude: Vec<String>,
        #[arg(long, value_name = "APP", num_args = 1..)]
        include: Vec<String>,
        /// Allow the MCP server in the apps it is added to.
        #[arg(long)]
        approve_mcp: bool,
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
    Env(EnvArgs),
    /// Start an installed MCP server, list its tools, and stop it.
    Test {
        /// <ns>/<package>[/<server>]
        target: String,
        /// The AI app to test as.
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
    /// Save a variable where your AI apps read it. The value never goes on the command line.
    #[command(group(ArgGroup::new("source").args(["from_stdin", "prompt"])))]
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
    /// The AI app that started it, for usage counts.
    #[arg(long, default_value = "claude-desktop")]
    pub app: String,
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
    /// Check everything and show what would change, without publishing.
    #[arg(long)]
    pub dry_run: bool,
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
    #[arg(long)]
    pub dry_run: bool,
    /// Archive packages this repository published before and no longer holds.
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory as _;

    #[test]
    fn the_command_line_is_consistent() {
        Cli::command().debug_assert();
    }
}
