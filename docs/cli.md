# CLI reference

`agent-plugins` is both the workstation helper and the command line for automation. People using the marketplace can complete [setup and installation](../README.md#get-started) in their browser.

Opening the download on a Windows or Linux desktop starts the setup wizard. Connecting agents installs a per-user copy, registers `agent-plugins://` links (including install-intent continuity via `agent-plugins://setup?install=<ns>/<pkg>`), and schedules periodic background sync every 15 minutes. All local changes require explicit user confirmation. The `mcp-marketplace` server exposes `search_marketplace` (ranked search with `explicit` and `nudge` modes and quality tiers), `read_skill`, and `install_skill` (which returns a non-mutating marketplace review/install link so users always confirm installs themselves).

## Synopsis

```text
agent-plugins [--json] [--fields <a,b.c>] [--timeout <secs>] <command> ...

# Discovery (read-only)
agent-plugins whoami
agent-plugins search [<words>...] [--kind skill|mcp|bundle] [--team <ns>] [--tag <tag>] [--limit <n>]
agent-plugins show <ns>/<id>[@<ver>] [--include-files]
agent-plugins list [--kind skill|mcp] [--updates]
agent-plugins agents
agent-plugins doctor [--fix]

# Workstation integration
agent-plugins setup [--non-interactive --apps <agent,agent>]
agent-plugins handle-link <url>
agent-plugins mcp-marketplace

# Install and local settings
agent-plugins install <ns>/<pkg>[@<ver>] | <ns>/<pkg>/<skill> | <ns>/<bundle> | --local <path>
                      [--dry-run] [--no-sync] [--approve-mcp] [--replace]
                      [--target <agent>...] [--exclude-app <agent>...]
agent-plugins export <ns>/<pkg>[@<ver>] | <ns>/<bundle> | --local <path>
                     --out <dir|file.zip> [--format portable|cowork]
agent-plugins update <ns>/<pkg> | --all [--approve-mcp]
agent-plugins uninstall <ns>/<pkg>[/<component>] [--force]
agent-plugins sync
agent-plugins config invocation <ns>/<pkg>[/<skill>] --manual | --auto
agent-plugins config apps <ns>/<pkg>[/<server>] [--exclude <agent>...] [--include <agent>...] [--approve-mcp]
agent-plugins config suggestions --on | --off
agent-plugins config decline <ns>/<pkg> [--undo]
agent-plugins mcp env <ns>/<pkg>[/<server>]
agent-plugins mcp env set <NAME> --from-stdin | --prompt
agent-plugins mcp test <ns>/<pkg>[/<server>] [--app <agent>]
agent-plugins mcp-bridge --server <ns>/<pkg>[/<server>] [--app <agent>]

# Authoring, discovery tests, and CI
agent-plugins author init --kind skill|mcp|repo <path> [--namespace <ns>]
agent-plugins author schema
agent-plugins author taxonomy [--snapshot <file>] [--export <file>]
agent-plugins discovery test [<path>] [--fixtures <file>] [--live] [--namespace <ns>] [--package-id <id>]
agent-plugins validate [<path>] [--repo] [--namespace <ns>] [--package-id <id>]
                       [--audience personal|shared|official] [--taxonomy <file>] [--output <file>]
agent-plugins publish <path> [--namespace <ns>] [--package-id <id>] [--version <major.minor.patch>]
                      [--private | --visibility inherit|public|private] [--tags <a,b>]
                      [--changelog <text> | --changelog-file <path>] [--dry-run | --if-plan <plan-id>] [-y|--yes]
agent-plugins publish-repo [<path>] --namespace <ns> [--dry-run | --if-plan <plan-id>] [--prune]
                           [--changelog <text>] [--source-repo-url <url>] [--source-branch <branch>]
                           [--source-commit <sha>] [--source-root <path>] [--run-url <url>] [--output <file>]
agent-plugins publish-status <plan-id>
```

`@<ver>` pins an exact version, which keeps a container image reproducible. A component (`/<skill>`, `/<server>`) narrows a command to one skill or MCP server of a package. `<agent>` is an id that `agents --json` lists: `claude-desktop`, `cursor`, `grok-build`, `github-copilot`, `claude-code`, `opencode`, `pi`, `codex`, or `chatgpt`. An `<entry>` is an account, `team:<ns>`, or `group:<name>`.

`--target`, `--exclude-app`, `--exclude`, and `--include` take one or more values, so name the package before them: `install data-team/warehouse --target claude-code cursor`.

## Machine contract

Agents and scripts should always pass `--json`. It is accepted anywhere before a `--`, by every command; `mcp-bridge` ignores it, because its stdout is JSON-RPC.

### JSON envelope

With `--json`, stdout carries exactly one JSON document, and nothing else. Success:

```json
{ "ok": true, "data": { "…": "…" } }
```

Failure, including a command line the parser refused:

```json
{
  "ok": false,
  "error": {
    "code": "approval_required",
    "message": "data-team/warehouse includes MCP servers: they connect your AI agents to a URL or run a program on this computer.",
    "hint": "Show the user what each server runs (…) and, with their explicit yes, run again with --approve-mcp.",
    "details": { "id": "data-team/warehouse", "mcpServers": [], "flag": "--approve-mcp" }
  }
}
```

`message` is a sentence for a person; `hint` names the next step or the flag to add, or is `null`; `details` holds data an agent can act on, or `null`. A failed marketplace call puts its HTTP status in `details.status`. Use `--fields a,b.c` with `--json` to project nested fields (misspelled field names print valid field names to stderr without cutting stdout JSON, and error envelopes are never stripped). Use `--timeout SECS` to override request deadlines. Without `--json`, a command prints words on stdout, and a failure prints `error: …` and `hint: …` on stderr. `validate` and `publish-repo` print their report as Markdown and support `--output FILE` for a full redacted JSON report.

Every command's `--help` states its effect (`local-only`, `local-write`, `read (marketplace)`, `preview-upload`, or `write (marketplace)`), return fields, and a copyable example. Top-level `--help` includes a task index for local validation, listing scaffolds, direct publishing, and Git CI.

### Error codes and exit codes

The exit code is chosen from the error's type, never from its text. `--help` and `--version` exit `0`; a command group named without its subcommand (`agent-plugins team`) prints its help and exits `2`.

| Exit | `error.code`        | Meaning                                                                                                                                                                                |
| ---- | ------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `0`  | (none)              | Success.                                                                                                                                                                               |
| `1`  | `internal`          | Anything else, including a marketplace that needs a newer client (`426`) and a build with no marketplace configured.                                                                   |
| `2`  | `usage`             | An unknown command or option, a missing argument, a malformed name, a request the server called bad (`400`), or a confirmation that needs `--yes`.                                     |
| `3`  | `approval_required` | An MCP server needs `--approve-mcp` or a proposed change needs browser review.                                                                                                         |
| `4`  | `not_found`         | An unknown package, bundle, team, or version, one the caller may not see, one not installed, or an AI agent not detected on this computer (`404`, `410`).                                |
| `5`  | `offline`           | The marketplace or the MCP server under test could not be reached, timed out, or answered `429`, `502`, `503`, or `504`.                                                               |
| `6`  | `conflict`          | Files Agent Plugins did not install are in the way (`--replace`), local edits block a removal (`--force`), a file is locked, or the server refused a conflicting change (`409`).       |
| `7`  | `auth`              | The marketplace refused the identity (`401`, `403`), or the MCP server under test refused its sign-in.                                                                                 |
| `8`  | `validation`        | A package failed validation, the credential scan, or the size limits (`413`, `422`); a repository has a failing package; a `doctor` check failed; or `mcp test` found a setup problem. |

### No prompts without a terminal

A command asks a `[y/N]` question only when stdin and stderr are both terminals and `--json` was not given. Otherwise it exits at once with an error whose `hint` and `details.flag` name the flag that answers the question: `--approve-mcp` (exit `3`), `--yes` (exit `2`), or `--replace` or `--force` (exit `6`). An agent should show the user what the flag would allow and ask before re-running with it.

`publish` without `--yes` or `--dry-run` fails before it reads or uploads anything. `feedback` without `--yes` sends nothing: it prints what would be sent (`sent: false`) and exits `0`.

### Secrets stay out of argv and output

`mcp env` reports only whether each variable is set (`isSet: true|false`), never its value. `mcp env set <NAME>` reads the value from standard input (`--from-stdin`) or from the terminal without echo (`--prompt`). A value on the command line (a second argument, `--value`, or `NAME=value`) is refused with exit `2`, without being printed, so a secret never lands in shell history, process lists, or an agent's context. `--prompt` without a terminal exits `2` and names `--from-stdin`.

## Sign-in and environment

| Variable                             | Meaning                                                                                                                                                                                                                                                                                                                                                                                       |
| ------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `AGENT_PLUGINS_MARKETPLACE_URL`      | The marketplace base URL, for example `https://marketplace.contoso.internal`: an `https://` address, or `http://` on `localhost` or `127.0.0.1`. Any other value is ignored, with a note on stderr. On a managed Windows PC the `MarketplaceUrl` policy wins over it.                                                                                                                         |
| `AGENT_PLUGINS_TOKEN`                | A credential sent as `Authorization: Bearer <token>`, only to the marketplace: a team's scoped token (`ap_pub_…` to publish, `ap_read_…` to read and install), or an OIDC JWT from an issuer the server trusts (GitHub Actions, Entra workload identity). It wins over every other identity. Without it, a Windows PC joined to a domain or to Entra ID signs in with Kerberos (`Negotiate`). |
| `AGENT_PLUGINS_PYPI_INDEX`           | The internal PyPI simple index that `doctor` points `uv` at, when no `PyPIIndex` machine policy is set.                                                                                                                                                                                                                                                                                       |
| `AGENT_PLUGINS_ALLOWED_AUTH_DOMAINS` | Hosts `mcp-bridge` may send corporate sign-in to, comma- or semicolon-separated (`*.contoso.internal`). Used only where the `AllowedAuthDomains` machine policy is not set: Linux, WSL, and development.                                                                                                                                                                                      |
| `AGENT_PLUGINS_ENTRA_TOKEN`          | An Entra access token `mcp-bridge` sends to `"auth": "entra"` servers. A stopgap until the Windows broker flow lands.                                                                                                                                                                                                                                                                         |
| `AGENT_PLUGINS_DEV_USER`             | Development only: sends `X-Dev-User` with this account instead of Kerberos, which only a Development server trusts. `AGENT_PLUGINS_DEV_GROUPS` adds comma-separated groups as `X-Dev-Groups`; `AGENT_PLUGINS_DEV_DEPARTMENT` and `AGENT_PLUGINS_DEV_TITLE` add optional `X-Dev-Department` and `X-Dev-Title` headers. |

`whoami` shows which of these this computer signs in with (`authMode`). A token or pipeline identity can only read, publish within its scope, and report usage; anything else (sharing, team changes, revoking) takes a person signed in. [Publish from Git](ci.md#set-up-sign-in) shows how a team owner creates tokens and pipeline identities.

## Discovery and inspection

| Command                  | What it does                                                                                                                                                                                                                                                                                                                                                   |
| ------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `whoami`                 | The account the marketplace sees, its namespace, the namespaces it may publish to, its teams and roles, its groups, whether it is an admin, and with a token the token's name and scope. Adds `authMode`, `hostAccount`, and `marketplaceUrl`.                                                                                                                 |
| `search [<words>...]`    | Ranked search across skills, MCP servers, and bundles with stemming, prefix, and typo tolerance, quality tiers (`official`, `team`, `community`), and usage affinity. `--kind` filters to `skill`, `mcp`, or `bundle`; `--team` to one namespace; `--tag` to a tag; `--limit` caps the results (default 20). Deprecated packages are left out. Offline, it answers from the catalog the last sync saved and sets `stale: true`. |
| `show <ns>/<id>[@<ver>]` | One package or bundle: its components, `SKILL.md`, MCP servers with each variable's `isSet`, trust tier, versions, deprecation, its status on this computer, and which detected agent can use each component. `--include-files` adds the version's files and every skill's `SKILL.md`.                                                                           |
| `list`                   | What is installed on this computer, as the last sync left it. `--kind skill\|mcp` filters; `--updates` shows only packages with a newer version.                                                                                                                                                                                                               |
| `agents`                 | The AI agents this computer has, and whether Agent Plugins configures each one.                                                                                                                                                                                                                                                                                  |
| `doctor [--fix]`         | Checks the host environment; `--fix` repairs what it can and checks again. A failing check exits `8`. See [doctor checks](#doctor-checks).                                                                                                                                                                                                                     |

## Install and local settings

| Command                                       | What it does                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| --------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `install <target>`                            | Syncs, then installs into every detected AI agent in one transaction. `<ns>/<pkg>/<skill>` installs one skill; a bundle installs each package it holds, with one approval for all their MCP servers. `@<ver>` pins the version until `update <ns>/<pkg>` releases it. `--dry-run` says what would happen, including whether approval or `--replace` is needed. `--no-sync` installs from the catalog the last sync saved. `--approve-mcp` approves the MCP servers. `--replace` backs up files or settings entries Agent Plugins did not install that are in the way, then installs. `--target <agent>...` configures MCP servers only for those agents and `--exclude-app <agent>...` keeps them out of some; skills always go to the shared skills folders. Naming an agent that isn't detected exits `4`. |
| `install --local <path>`                      | Installs a skill folder, folder of skills, MCP document, or source tree as `local/<id>`, the same way a published package installs, without publishing it. Installing the same folder again reports `alreadyInstalled`; uninstall it first to pick up changes.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `export <target> --out <dir>`                 | Writes a package or bundle (or with `--local <path>`, a folder on this computer) without touching any AI agent. `--format portable` (the default) writes `skills/<name>/`, an `mcp.json` in the common `mcpServers` shape with `${VAR}` placeholders kept, and `agent-plugins-export.json` saying what came from where, for a custom agent runtime. `--format cowork` writes a Claude Cowork plugin `.zip` holding `.claude-plugin/plugin.json`, `skills/`, and `.mcp.json`, to upload under **Customize > Plugins**; `--out` names the `.zip`, or a folder for `<name>-cowork.zip`.                                                                                                                                                                                                                 |
| `update <ns>/<pkg> \| --all`                  | `update <ns>/<pkg>` releases a pin and installs the current version; `--all` updates every package with a newer version and leaves pinned ones where they are. A version whose MCP servers need approval exits `3` unless `--approve-mcp` is given.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `uninstall <ns>/<pkg>[/<component>]`          | Removes exactly what Agent Plugins wrote, for a package or one component, from every agent. If files in it were edited, it exits `6` unless `--force`, which backs the edits up first.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| `sync`                                        | Fetches the catalog, updates installed packages, restores edited or missing managed skills (backing up the edits to `~/.agents/.agent-plugins-backups`), removes revoked packages, and adds installed packages to newly detected agents. Interactive `setup` schedules this automatically every 15 minutes (per-user Scheduled Task `AgentPluginsSync` on Windows, user systemd timer on Linux). |
| `config invocation <target> --manual\|--auto` | Whether the AI agent may use a package's skills, or one skill, on its own (`--auto`) or only when asked for by name (`--manual`). Newly installed skills default to `--manual`, and explicit overrides survive updates. |
| `config apps <target> --exclude\|--include`   | Keeps a package's MCP servers, or one server, out of some agents (`--exclude <agent>...`) or lets them back in (`--include <agent>...`); both may be given. Letting a server into an agent needs `--approve-mcp`. |
| `config suggestions --on\|--off`              | Toggles proactive `nudge` suggestions in `mcp-marketplace` (default `--off`; explicit search remains available). |
| `config decline <ns>/<pkg> [--undo]`          | Hides a package from future search/suggestions locally and on the marketplace (persists across package updates); `--undo` restores it. |
| `mcp env <ns>/<pkg>[/<server>]`               | The environment variables a package's MCP servers read, with each one's description, help link, whether it is required or secret, and `isSet`; `data.missing` lists required ones not set.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| `mcp env set <NAME> --from-stdin\|--prompt`   | Saves one variable where AI agents read it: the user environment on Windows, the env file Agent Plugins manages elsewhere. AI agents started afterwards see it. See [secrets](#secrets-stay-out-of-argv-and-output).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `mcp test <ns>/<pkg>[/<server>]`              | Starts or connects to an installed MCP server as `--app` would (default `claude-desktop`), runs an MCP `initialize` and `tools/list`, and stops it. Exits `0` only when that works; `5` for a timeout, proxy, or `5xx`; `7` for a refused sign-in; `8` for a missing variable or runtime or another setup problem.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| `mcp-bridge --server <ns>/<pkg>[/<server>]`   | See [mcp-bridge](#mcp-bridge).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |

## Authoring, discovery tests, and CI

| Command                                           | What it does |
| ------------------------------------------------- | ------------ |
| `author init --kind skill\|mcp\|repo <path>`      | Local-write only. Creates missing starter files (`SKILL.md`, `discovery.yaml`, `<name>.json`, `<name>.discovery.yaml`, or full repo layout with `AGENTS.md`, `azure-pipelines.yml`, `evals/`, and `plugins/`). Never overwrites existing work, creates remotes, or grants access. |
| `author schema`                                   | Local-only. Prints the versioned `discovery.yaml` schema, audience floor requirements, allowed side effects/categories/roles, JSON Schema, and examples offline. |
| `author taxonomy [--snapshot FILE] [--export FILE]` | Reads curated system IDs, aliases, categories, capabilities, and roles with a revision from the marketplace (or offline from `--snapshot FILE`). Raw AD group IDs are never returned. `--export FILE` saves a snapshot for offline CI. |
| `discovery test [<path>] [--fixtures FILE] [--live]` | Local-only by default: evaluates authored examples/near misses and optional YAML fixtures offline against the shared ranker (examples are never indexed). With explicit `--live`, reads the caller's authorized catalog and evaluates the local candidate in memory without publishing or sending draft prompts to telemetry. |
| `validate [<path>]`                               | Local-only (never sends HTTP). Stages `<path>` (default `.`) and runs the shared inspector, secret scan, size limits, compatibility checks, and `discovery.yaml` checks. Returns `stagedFiles`, `installedFiles` (excluding listing files), `contentDigest`, `listingDigest`, `rolledUpSideEffects`, `contradictions`, `pendingDependencies`, `warnings`, and `proposedFixes`. `--audience personal\|shared\|official` enforces that local audience floor; `--taxonomy FILE` checks against an exported snapshot; `--output FILE` writes the full redacted JSON report. |
| `publish <path>`                                  | Publishes one directly managed package. `--dry-run` uploads files to check server state and returns a bound `planId`, `expiresAt`, `effectiveReaders`, `nextEditControl`, `sideEffects`, `contentDigest`, `listingDigest`, `listingRevision`, and `metadataOnly` without publishing. Pass `--if-plan <PLAN_ID> --yes` to apply that exact preview. Editing only `discovery.yaml` creates a `metadata-only` listing revision without bumping runtime version or reinstalling. |
| `publish-repo [<path>] --namespace <ns>`          | Narrow deterministic upload: stages only declared/discovered component inputs, manifest, and listing files (excluding `.git`, `evals/`, pipeline templates, and unrelated code), scans staged bytes locally, and reconciles with the team namespace. `--dry-run` returns a bound `planId`; pass `--if-plan <PLAN_ID>` to apply. `--source-root` scopes monorepo bindings; `--prune` requires an explicit `agent-plugins.json` manifest and skips removal on any error. `--output FILE` writes the full redacted report. |
| `publish-status <plan-id>`                        | Read-only lookup (`GET /api/v2/publish-plans/{planId}`) to check whether a timed-out or retried publish plan completed. |

### What `publish` takes

| `<path>`                                | Publishes                                                                                              |
| --------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| A folder with a `SKILL.md`              | One skill package, named by the frontmatter `name` with a `<namespace>-` prefix dropped.               |
| A folder of skill folders               | A skill pack: one package with one skill per subfolder, named after the folder.                        |
| An MCP document in the `mcp.json` shape | One MCP server package named after the file.                                                           |
| A tree with `agent-plugins.json`        | The package it declares; only the declared paths are published, and `source.id` becomes the namespace. |

Versions are release versions (`major.minor.patch`); a pre-release such as `1.0.0-beta.1` is refused, and a version number is never reused, even after a withdrawal. A package takes at most 10 tags, each up to 32 lowercase letters, digits, and hyphens. Tool leftovers such as `.git`, `node_modules`, `.venv`, and `__pycache__` are left out. [Publish from Git](ci.md#what-the-checks-refuse) lists what the checks refuse.

## doctor checks

`doctor` reports whether the helper and optional Python runner are on PATH, which supported AI agents it detects, and whether periodic background sync is scheduled. Its JSON check IDs are `path.cli`, `uv`, `ai-apps`, and `scheduled-sync`. The optional `--fix` flag attempts to add the helper’s directory to the user PATH.

## mcp-bridge

`agent-plugins mcp-bridge --server <ns>/<pkg> --app <agent>` is the command every MCP-capable adapter writes into its agent's settings file, by absolute path, in place of a remote `streamable-http` server itself (for example, in `claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "data-team-warehouse": { "command": "C:\\Users\\alex\\AppData\\Local\\Agent Plugins\\agent-plugins.exe", "args": ["mcp-bridge", "--server", "data-team/warehouse", "--app", "claude-desktop"] }
  }
}
```

`--server` may name one server of a package as `<ns>/<pkg>/<server>`. `--app` (default `claude-desktop`) names the agent that started it, for usage counts (`claude-desktop`, `cursor`, `grok-build`, `github-copilot`, `claude-code`, `opencode`, `codex`). It resolves `--server` only from the locally approved installation, never from a URL on the command line, and refuses to start for a server that is not installed or was revoked.

Each newline-delimited JSON-RPC message on stdin goes out as an HTTPS `POST` to the server's `streamable-http` URL; JSON and server-sent-event answers come back as one line each. It keeps the `Mcp-Session-Id` and sends `DELETE` when stdin closes. A server that declares `"auth": "negotiate"` gets a Windows Kerberos token, and `"auth": "entra"` an Entra access token, only when its host is in the IT allowlist ([`AllowedAuthDomains`](rollout.md#let-mcp-servers-sign-in-as-the-user)); HTTP redirects are never followed. Only remote `streamable-http` MCP servers are bridged.

Stdout carries nothing but JSON-RPC, so `--json` changes nothing; diagnostics go to stderr. A failure the server can't explain (sign-in refused, session expired, network or proxy error) comes back as a JSON-RPC error rather than a hang. Tool calls are counted per tool name for [telemetry](../README.md#telemetry), never with their arguments or results.

The Windows uninstaller also runs a hidden command, `agent-plugins remove-from-path`, which takes the CLI's folder off the user `PATH`.

## Install in a container

The static Linux binary needs nothing but `curl` and CA certificates. Download it from the marketplace and give it a read token at run time, or at build time through a build secret so the token never lands in an image layer:

```dockerfile
FROM debian:bookworm-slim
ARG AGENT_PLUGINS_MARKETPLACE_URL=https://marketplace.contoso.internal
ENV AGENT_PLUGINS_MARKETPLACE_URL=$AGENT_PLUGINS_MARKETPLACE_URL
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates && rm -rf /var/lib/apt/lists/* \
 && curl -fsSL -o /usr/local/bin/agent-plugins "$AGENT_PLUGINS_MARKETPLACE_URL/downloads/linux-x64/agent-plugins" \
 && chmod +x /usr/local/bin/agent-plugins
RUN --mount=type=secret,id=agent_plugins_token \
    AGENT_PLUGINS_TOKEN="$(cat /run/secrets/agent_plugins_token)" \
    agent-plugins export data-team/bot-kit@1.2.0 --out /opt/agent/plugins --json
```

```bash
docker build --secret id=agent_plugins_token,env=AGENT_PLUGINS_TOKEN -t contoso/support-bot .
```

`export` writes for a custom agent runtime. For a standard AI agent inside the container, use `install <ns>/<pkg>@<ver> --target <agent>` instead. In WSL, the same binary installs into the Linux home's `~/.agents/skills`.
