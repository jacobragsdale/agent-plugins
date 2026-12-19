//! Single source of truth for command effect labels, return-shape summaries,
//! copyable examples, and top-level task index.
//!
//! Clap help strings pull directly from these constants, and integration tests
//! parse every example command here through `Cli::try_parse_from` so help and
//! skills can never drift from the parser.

/// Top-level `--help` footer with a task index so an agent holding only the
/// executable can immediately pick the safe next command.
pub const ROOT_AFTER_HELP: &str = "\
Tasks:
  Check locally (offline):
    agent-plugins validate <path> --audience shared --json
    agent-plugins discovery test <path> --json
  Start or fix a listing (offline):
    agent-plugins author init --kind skill <path>
    agent-plugins author schema --json
    agent-plugins author taxonomy --json
  Share or publish directly:
    agent-plugins whoami --json
    agent-plugins search \"<topic>\" --json
    agent-plugins publish <path> --namespace <ns> --visibility private --dry-run --json
    agent-plugins publish <path> --namespace <ns> --if-plan <PLAN_ID> --yes --json
  Publish from Git / CI:
    agent-plugins validate --repo <dir> --namespace <ns> --audience shared --json
    agent-plugins publish-repo <dir> --namespace <ns> --dry-run --json
    agent-plugins publish-repo <dir> --namespace <ns> --if-plan <PLAN_ID> --json
    agent-plugins publish-status <PLAN_ID> --json

Command groups:
  Setup & discovery: setup, whoami, search, show, list, agents, doctor, discovery
  Install & runtime: install, update, uninstall, sync, export, config, mcp, mcp-bridge,
    mcp-marketplace, handle-link
  Authoring & CI: author, validate, publish, publish-repo, publish-status

--json prints one envelope on stdout: {\"ok\":true,\"data\":...} or
{\"ok\":false,\"error\":{\"code\",\"message\",\"hint\",\"details\"}}.
Use --fields a,b.c with --json to select nested fields (unknown fields warn on stderr).
Use --timeout SECS to override the marketplace request deadline.
Exit status: 0 ok, 1 internal, 2 usage, 3 approval required, 4 not found,
5 offline, 6 conflict, 7 auth, 8 validation.

Environment: AGENT_PLUGINS_TOKEN signs in with a scoped token (ap_pub_..., ap_read_...)
or an OIDC JWT; AGENT_PLUGINS_MARKETPLACE_URL names the marketplace.";

pub const HELP_WHOAMI: &str = "\
Effect: read (marketplace) — sends no package files.
Returns: account, displayName, namespace, namespaces, teams, groups, admin, authMode, marketplaceUrl.
Example:
  agent-plugins whoami --json";

pub const HELP_SEARCH: &str = "\
Effect: read (marketplace, falls back to cached catalog when offline).
Returns: query, stale, totalPackages, packages[].{id,name,kind,version,qualityTier,teamVerified,directoryLinked,reason,matchedTerms}, bundles[].
Example:
  agent-plugins search \"overnight processing\" --kind skill --json";

pub const HELP_SHOW: &str = "\
Effect: read (marketplace) — inspects one package or bundle by canonical id.
Returns: id, version, kind, qualityTier, teamVerified, directoryLinked, managedByGit, provenance, listing, components, mcpServers, versions, compatibility.
Example:
  agent-plugins show official/sql-migration-review --json";

pub const HELP_LIST: &str = "\
Effect: local-only (reads local install ledger; no network calls).
Returns: installed[].{id,kind,version,latestVersion,updateAvailable,manualInvocation}.
Example:
  agent-plugins list --updates --json";

pub const HELP_AGENTS: &str = "\
Effect: local-only (detects AI agents installed on this computer).
Returns: apps[].{id,name,detected,enabled,version}.
Example:
  agent-plugins agents --json";

pub const HELP_DOCTOR: &str = "\
Effect: local-only (local-write when --fix is passed).
Returns: checks[].{name,ok,message,fixable}.
Example:
  agent-plugins doctor --json";

pub const HELP_INSTALL: &str = "\
Effect: local-write (reads marketplace unless --local or --no-sync; --dry-run makes no changes).
Returns: id, version, apps, requiresApproval, backups, warnings.
Example:
  agent-plugins install official/sql-migration-review --dry-run --json";

pub const HELP_EXPORT: &str = "\
Effect: local-write (reads marketplace unless --local; writes files to --out).
Returns: format, out, packages[].
Example:
  agent-plugins export official/sql-migration-review --out ./exported --json";

pub const HELP_UPDATE: &str = "\
Effect: local-write (fetches catalog and updates installed packages).
Returns: updated[], unchanged[], warnings[].
Example:
  agent-plugins update --all --json";

pub const HELP_UNINSTALL: &str = "\
Effect: local-write (removes installed files and agent registrations).
Returns: id, removed, backups.
Example:
  agent-plugins uninstall official/sql-migration-review --json";

pub const HELP_SYNC: &str = "\
Effect: local-write (syncs catalog and reconciles installed packages).
Returns: connectivity, updatedItems, removedItems, repairedItems.
Example:
  agent-plugins sync --json";

pub const HELP_CONFIG_INVOCATION: &str = "\
Effect: local-write (saves your per-skill manual/auto override; survives updates).
Returns: id, component, manualInvocation, backups.
Example:
  agent-plugins config invocation official/sql-migration-review --manual --json";

pub const HELP_CONFIG_APPS: &str = "\
Effect: local-write (updates which AI agents receive a package's MCP servers).
Returns: id, servers[].{component,excludedApps}.
Example:
  agent-plugins config apps official/warehouse --exclude claude-desktop --json";

pub const HELP_CONFIG_SUGGESTIONS: &str = "\
Effect: local-write (toggles proactive marketplace suggestions in MCP; default off).
Returns: proactiveSuggestions, declinedPackages.
Example:
  agent-plugins config suggestions --off --json";

pub const HELP_CONFIG_DECLINE: &str = "\
Effect: local-write (and optional marketplace preference sync when online; survives updates).
Returns: id, declined, declinedPackages, synced.
Example:
  agent-plugins config decline data-team/overnight-triage --json";

pub const HELP_MCP_ENV: &str = "\
Effect: local-only (lists env var names and whether set; never prints secret values).
Returns: id, servers[].{name,env[].{name,required,secret,set}}.
Example:
  agent-plugins mcp env official/warehouse --json";

pub const HELP_MCP_ENV_SET: &str = "\
Effect: local-write (stores secret in user profile via --prompt or --from-stdin).
Returns: name, stored.
Example:
  agent-plugins mcp env set WAREHOUSE_TOKEN --prompt";

pub const HELP_MCP_TEST: &str = "\
Effect: local-only (starts installed MCP server, lists tools, and stops it).
Returns: id, server, ok, tools[].
Example:
  agent-plugins mcp test official/warehouse --json";

pub const HELP_VALIDATE: &str = "\
Effect: local-only — never uploads files or contacts the marketplace.
Returns: path, repo, namespace, audience, valid, total, omitted, truncated, packages[].{packageId,path,valid,stagedFiles,installedFiles,contentDigest,listingDigest,rolledUpSideEffects,contradictions,pendingDependencies,warnings,proposedFixes,errors}, errors[].
Example:
  agent-plugins validate examples/hello --namespace contoso --audience shared --json";

pub const HELP_AUTHOR_INIT: &str = "\
Effect: local-write — creates missing starter files only; never overwrites existing files, creates remotes, or grants access.
Returns: kind, root, created[], skipped[].
Example:
  agent-plugins author init --kind skill skills/overnight --json";

pub const HELP_AUTHOR_SCHEMA: &str = "\
Effect: local-only — returns the versioned discovery.yaml schema, audience requirements, allowed values, and examples offline.
Returns: schemaVersion, listingFileNames, audienceFloors, sideEffects, categories, roles, jsonSchema, examples.
Example:
  agent-plugins author schema --json";

pub const HELP_AUTHOR_TAXONOMY: &str = "\
Effect: read (marketplace) by default, or local-only when --snapshot FILE is given. Never exposes raw AD group IDs.
Returns: revision, categories[], capabilities[], roles[], systems[].{id,name,aliases,owningTeam}, source.
Example:
  agent-plugins author taxonomy --json";

pub const HELP_DISCOVERY_TEST: &str = "\
Effect: local-only by default (scores local fixtures offline). With explicit --live, reads your visible catalog from the marketplace and evaluates the candidate in memory without publishing or sending draft prompts to telemetry.
Returns: mode, candidateId, totalCases, passed, failed, precision, missedUseful, correctAbstentions, byKind, cases[].{query,kind,expect,passed,winningComponent,matchedTerms,closestAlternative,abstain}.
Example:
  agent-plugins discovery test examples/hello --json";

pub const HELP_PUBLISH: &str = "\
Effect: preview-upload with --dry-run (uploads files to check server state and returns a bound planId without publishing); write (marketplace) when applying with --yes or --if-plan ID.
Returns: id, package, version, url, dryRun, planId, expiresAt, effectiveReaders, nextEditControl, sideEffects, contentDigest, listingDigest, listingRevision, metadataOnly, warnings, files[].
Example:
  agent-plugins publish examples/hello --namespace contoso --visibility private --dry-run --json";

pub const HELP_PUBLISH_REPO: &str = "\
Effect: preview-upload with --dry-run (stages only declared component inputs and listing files, scans locally, uploads preview, returns planId without publishing); write (marketplace) when applying (pass --if-plan ID from preview).
Returns: namespace, dryRun, planId, expiresAt, sourceRoot, provenanceMode, failed, packages[], removed[], provenance.
Example:
  agent-plugins publish-repo examples/hello --namespace contoso --dry-run --json";

pub const HELP_PUBLISH_STATUS: &str = "\
Effect: read (marketplace) — checks the recorded status of a server-issued publish plan after a timeout or retry.
Returns: planId, kind, status, namespace, packageId, expiresAt, createdAt, appliedAt, result.
Example:
  agent-plugins publish-status 00000000-0000-0000-0000-000000000000 --json";

pub const HELP_SETUP: &str = "\
Effect: local-write (connects detected AI agents to the marketplace MCP server and installs the explicit publish skill).
Returns: connected[], synced, warnings[].
Example:
  agent-plugins setup --non-interactive --apps cursor --json";

pub const HELP_HANDLE_LINK: &str = "\
Effect: local-write (opens interactive approval for an agent-plugins:// link).
Returns: action, id, installed.
Example:
  agent-plugins handle-link agent-plugins://install/official/sql-migration-review";

/// Every copyable example emitted by `--help`, verified by parser tests.
#[cfg(test)]
pub const ALL_HELP_EXAMPLES: &[&str] = &[
    "agent-plugins whoami --json",
    "agent-plugins search \"overnight processing\" --kind skill --json",
    "agent-plugins show official/sql-migration-review --json",
    "agent-plugins list --updates --json",
    "agent-plugins agents --json",
    "agent-plugins doctor --json",
    "agent-plugins install official/sql-migration-review --dry-run --json",
    "agent-plugins export official/sql-migration-review --out ./exported --json",
    "agent-plugins update --all --json",
    "agent-plugins uninstall official/sql-migration-review --json",
    "agent-plugins sync --json",
    "agent-plugins config invocation official/sql-migration-review --manual --json",
    "agent-plugins config apps official/warehouse --exclude claude-desktop --json",
    "agent-plugins config suggestions --off --json",
    "agent-plugins config decline data-team/overnight-triage --json",
    "agent-plugins config decline data-team/overnight-triage --undo --json",
    "agent-plugins mcp env official/warehouse --json",
    "agent-plugins mcp env set WAREHOUSE_TOKEN --prompt",
    "agent-plugins mcp test official/warehouse --json",
    "agent-plugins validate examples/hello --namespace contoso --audience shared --json",
    "agent-plugins validate --repo examples/hello --namespace contoso --audience shared --output report.json --json",
    "agent-plugins author init --kind skill skills/overnight --json",
    "agent-plugins author init --kind mcp mcp/warehouse.json --json",
    "agent-plugins author init --kind repo team-plugins --json",
    "agent-plugins author schema --json",
    "agent-plugins author taxonomy --json",
    "agent-plugins author taxonomy --snapshot taxonomy.json --json",
    "agent-plugins discovery test examples/hello --json",
    "agent-plugins discovery test examples/hello --live --json",
    "agent-plugins publish examples/hello --namespace contoso --visibility private --dry-run --json",
    "agent-plugins publish examples/hello --namespace contoso --if-plan 00000000-0000-0000-0000-000000000000 --yes --json",
    "agent-plugins publish-repo examples/hello --namespace contoso --dry-run --json",
    "agent-plugins publish-repo examples/hello --namespace contoso --if-plan 00000000-0000-0000-0000-000000000000 --json",
    "agent-plugins publish-status 00000000-0000-0000-0000-000000000000 --json",
    "agent-plugins setup --non-interactive --apps cursor --json",
    "agent-plugins handle-link agent-plugins://install/official/sql-migration-review",
];
