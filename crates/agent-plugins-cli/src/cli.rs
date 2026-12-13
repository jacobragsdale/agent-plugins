//! The command line, as clap reads it.

use clap::{ArgGroup, Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

const AFTER_HELP: &str = "\
Discovery: whoami, search, show, list, agents, doctor, onboard, preferences, discover, explain, use
Install and settings: install, export, update, uninstall, sync, config, mcp, mcp-bridge,
  setup-discovery, discovery-bridge
Authoring, CI, and governance: validate, publish, publish-repo, withdraw, deprecate, revoke,
  feedback, inbox, resolve, endorse, team, bundle, share

--json prints one envelope on stdout: {\"ok\":true,\"data\":...} or
{\"ok\":false,\"error\":{\"code\",\"message\",\"hint\",\"details\"}}.
Exit status: 0 ok, 1 internal, 2 usage, 3 approval required, 4 not found,
5 offline, 6 conflict, 7 auth, 8 validation.
Without a terminal (or with --json) nothing waits for an answer: the command
returns a review link or names the flag it needs (--yes, --approve-mcp, --replace, --force).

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
pub enum PreferenceAction {
    Show,
    /// Broader access requires review in your browser. Exclude a team:name,
    /// publisher:name, namespace/package or namespace/package/component.
    Set {
        #[arg(long, value_parser = ["manual", "automatic"])]
        mode: Option<String>,
        #[arg(long, action = clap::ArgAction::Set)]
        official_only: Option<bool>,
        #[arg(long, conflicts_with = "include")]
        exclude: Option<String>,
        #[arg(long)]
        include: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Who the marketplace thinks you are, and how this computer signs in.
    Whoami,
    /// Show the first-run choice without changing anything.
    Onboard,
    /// Show or change account-wide discovery settings.
    Preferences {
        #[command(subcommand)]
        command: PreferenceAction,
    },
    /// Rank up to five eligible components for short topic keywords (Automatic only).
    Discover {
        #[arg(required = true)]
        query: Vec<String>,
    },
    /// Explain the source and version of an eligible namespace/package/component.
    Explain { id: String },
    /// Read a discovered skill or named reference inline, without installing it.
    Use {
        id: String,
        #[arg(long)]
        selection: String,
        #[arg(long)]
        reference: Option<String>,
        #[arg(long)]
        offset: Option<u32>,
    },
    /// Review a recommendation for a team you own.
    Endorse {
        team: String,
        id: String,
        #[arg(long)]
        remove: bool,
    },
    /// Read a team feedback inbox, newest first.
    Inbox {
        team: String,
        #[arg(long)]
        before: Option<i64>,
        #[arg(long, default_value = "open", value_parser = ["open", "resolved"])]
        status: String,
    },
    /// Resolve a feedback report or reopen it.
    Resolve {
        id: i64,
        #[arg(long)]
        reopen: bool,
    },
    /// Serve the marketplace discovery tools to a local MCP host over stdio.
    DiscoveryBridge,
    /// Preview the local discovery connection for one app. Use --apply to save.
    SetupDiscovery {
        #[arg(value_parser = ["claude-desktop", "cursor", "grok-build", "claude-code"])]
        app: String,
        #[arg(long)]
        remove: bool,
        #[arg(long)]
        apply: bool,
    },
    /// Search the marketplace catalog.
    Search(SearchArgs),
    /// A package or bundle in detail: components, SKILL.md, MCP servers,
    /// variables, trust tier, versions, and which apps can use it.
    Show(ShowArgs),
    /// What is installed on this computer.
    List(ListArgs),
    /// The AI apps on this computer and whether Agent Plugins configures them.
    Agents,
    /// Check uv, the Python package index, TLS and proxy settings, PATH, and the AI apps.
    Doctor(DoctorArgs),

    /// Install a package, one of its skills, or a bundle into every detected AI app.
    Install(InstallArgs),
    /// Write a package or bundle out for a custom agent runtime or Claude Cowork.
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
    /// Withdraw a published version (or put it back with --undo).
    Withdraw(WithdrawArgs),
    /// Mark a package deprecated, optionally naming its replacement.
    Deprecate(DeprecateArgs),
    /// Remove a package from every computer that has it (owners only).
    Revoke(RevokeArgs),
    /// Send feedback or a bug report to a package's owners.
    Feedback(FeedbackArgs),
    /// Teams: members and roles, AD groups, starter kit, CI tokens, OIDC publishers.
    Team(TeamArgs),
    /// Bundles: curated sets of packages that install together.
    Bundle(BundleArgs),
    /// Who can see a namespace or package.
    Share(ShareArgs),

    /// Take this program's folder off the user PATH (the uninstaller runs it).
    #[command(hide = true)]
    RemoveFromPath,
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

#[derive(Debug, Args)]
pub struct WithdrawArgs {
    /// <ns>/<package>
    pub target: String,
    pub version: String,
    /// Put the version back.
    #[arg(long)]
    pub undo: bool,
}

#[derive(Debug, Args)]
pub struct DeprecateArgs {
    /// <ns>/<package>
    pub target: String,
    /// The package that replaces it, <ns>/<package>.
    #[arg(long, value_name = "NS/ID")]
    pub replaced_by: Option<String>,
    #[arg(long)]
    pub message: Option<String>,
    /// No longer deprecated.
    #[arg(long, conflicts_with_all = ["replaced_by", "message"])]
    pub undo: bool,
}

#[derive(Debug, Args)]
pub struct RevokeArgs {
    /// <ns>/<package>
    pub target: String,
    /// Offer it again (computers that removed it don't reinstall it on their own).
    #[arg(long)]
    pub undo: bool,
    #[arg(long, short = 'y')]
    pub yes: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum FeedbackKind {
    Bug,
    Improvement,
}

#[derive(Debug, Args)]
pub struct FeedbackArgs {
    /// <ns>/<package>
    pub target: String,
    /// What you tried, what happened, and what you expected (no secrets or code).
    pub text: String,
    #[arg(long, value_enum, default_value_t = FeedbackKind::Bug)]
    pub kind: FeedbackKind,
    /// Attach a sanitized `mcp test` result (status, error kind, missing runtime; no secrets).
    #[arg(long)]
    pub include_mcp_test: bool,
    /// The AI app it was used in, such as claude-desktop.
    #[arg(long)]
    pub app: Option<String>,
    /// Send it; without this the command only shows what would be sent.
    #[arg(long, short = 'y')]
    pub yes: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum Role {
    Owner,
    Publisher,
    Member,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Publisher => "publisher",
            Role::Member => "member",
        }
    }
}

#[derive(Debug, Args)]
pub struct TeamArgs {
    #[command(subcommand)]
    pub command: TeamCommand,
}

#[derive(Debug, Subcommand)]
pub enum TeamCommand {
    /// Your teams.
    List,
    /// A team: members and roles, AD groups, starter kit, OIDC publishers.
    Show { namespace: String },
    Create {
        namespace: String,
        /// The team's name as people see it.
        #[arg(long)]
        name: String,
        /// Everyone can see the team's packages (default: members only).
        #[arg(long)]
        public: bool,
    },
    Rename {
        namespace: String,
        #[arg(long)]
        name: String,
    },
    Delete {
        namespace: String,
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Add, change, or remove a member.
    Members {
        #[command(subcommand)]
        command: MembersCommand,
    },
    /// Bind an AD / Entra group to a team role.
    Groups {
        #[command(subcommand)]
        command: GroupsCommand,
    },
    /// Pin the bundle the team's members are offered first, or clear it.
    #[command(group(ArgGroup::new("kit").required(true).args(["bundle", "clear"])))]
    StarterKit {
        namespace: String,
        /// <ns>/<bundle>
        bundle: Option<String>,
        #[arg(long)]
        clear: bool,
    },
    /// Scoped tokens for CI (publish) and containers (read).
    Tokens {
        #[command(subcommand)]
        command: TokensCommand,
    },
    /// OIDC workload identities that may publish (zero-secret CI).
    OidcPublishers {
        #[command(subcommand)]
        command: OidcCommand,
    },
    /// Feedback on the team's packages.
    Feedback {
        namespace: String,
        #[arg(long, value_parser = ["open", "resolved"])]
        status: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum MembersCommand {
    Add {
        namespace: String,
        account: String,
        #[arg(long, value_enum, default_value_t = Role::Member)]
        role: Role,
    },
    Remove {
        namespace: String,
        account: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum GroupsCommand {
    Add {
        namespace: String,
        group: String,
        #[arg(long, value_enum, default_value_t = Role::Member)]
        role: Role,
    },
    Remove {
        namespace: String,
        group: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum TokenScope {
    Publish,
    Read,
}

#[derive(Debug, Subcommand)]
pub enum TokensCommand {
    /// Create a token; it is shown once.
    Create {
        namespace: String,
        #[arg(long, value_enum)]
        scope: TokenScope,
        /// What it is for, such as jenkins.
        #[arg(long)]
        name: String,
        /// Limit a read token to one bundle, <ns>/<bundle>.
        #[arg(long)]
        bundle: Option<String>,
        /// When it stops working (ISO 8601, such as 2027-06-30T00:00:00Z).
        #[arg(long, value_name = "WHEN")]
        expires: Option<String>,
    },
    List {
        namespace: String,
    },
    Revoke {
        id: u64,
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum OidcCommand {
    Add { namespace: String, subject: String },
    Remove { namespace: String, subject: String },
}

#[derive(Debug, Args)]
pub struct BundleArgs {
    #[command(subcommand)]
    pub command: BundleCommand,
}

#[derive(Debug, Subcommand)]
pub enum BundleCommand {
    Show {
        /// <ns>/<bundle>
        target: String,
    },
    /// Create a bundle or replace its contents.
    #[command(visible_aliases = ["create", "update"])]
    Set {
        /// <ns>/<bundle>
        target: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        description: Option<String>,
        /// Let the bundle's audience install its namespace's private items.
        #[arg(long)]
        grant_team_items: bool,
        /// The packages in it, <ns>/<package>.
        #[arg(required = true)]
        members: Vec<String>,
    },
    Delete {
        target: String,
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Which members the bundle's audience (or the given entries) could not install.
    AccessCheck {
        target: String,
        /// An account, team:<ns>, or group:<name> to check for.
        #[arg(long = "with", value_name = "ENTRY")]
        with: Vec<String>,
    },
}

#[derive(Debug, Args)]
#[command(group(ArgGroup::new("visibility").args(["public", "private", "inherit"])))]
pub struct ShareArgs {
    /// <ns> or <ns>/<package-or-bundle>
    pub target: String,
    #[arg(long)]
    pub public: bool,
    /// Only the namespace's members and the share list.
    #[arg(long)]
    pub private: bool,
    /// Follow the namespace's visibility.
    #[arg(long)]
    pub inherit: bool,
    /// An account, team:<ns>, or group:<name>.
    #[arg(long, value_name = "ENTRY")]
    pub add: Vec<String>,
    #[arg(long, value_name = "ENTRY")]
    pub remove: Vec<String>,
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
