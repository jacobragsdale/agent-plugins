# CLI reference

`agent-plugins` is the headless command line for people, agents, CI pipelines, containers, and sandbox VMs. It finds, installs, updates, and exports skills, MCP servers, and bundles from the marketplace, writes each AI app's own configuration in one transaction, validates and publishes packages, governs teams, bundles, and sharing, and runs `mcp-bridge` so every MCP-capable AI app reaches remote `streamable-http` servers with corporate sign-in and TLS/proxy handling. It links the same core library as the desktop app, so a CLI install and an app install are the same operation.

| Platform                         | Where it is                                                                                                                                                                                        |
| -------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Windows                          | `agent-plugins.exe` in the app's install folder (per-user installs: `%LOCALAPPDATA%\Agent Plugins\agent-plugins.exe`), beside `agent-plugins-app.exe`. The app puts the folder on the user `PATH`. |
| Linux (containers, VMs, WSL, CI) | A static `x86_64` binary the marketplace serves without sign-in at `<marketplace>/downloads/linux-x64/agent-plugins`.                                                                              |

`agent-plugins <command> --help` prints the options of each command, and `agent-plugins --version` the version; this page is the contract behind them.

For the opt-in MCP bridge, browser approvals and the Windows pilot, see [Company guidance](discovery.md). A pending browser review returns exit 3 and `error.details.reviewUrl`. Give that link to the signed-in person. Retrying with `--yes` cannot approve it.

## Synopsis

```text
agent-plugins [--json] <command> ...

# Discovery (read-only)
agent-plugins whoami
agent-plugins search [<words>...] [--kind skill|mcp|bundle] [--team <ns>] [--tag <tag>] [--limit <n>]
agent-plugins show <ns>/<id>[@<ver>] [--include-files]
agent-plugins list [--kind skill|mcp] [--updates]
agent-plugins agents
agent-plugins doctor [--fix]

# Company guidance
agent-plugins onboard
agent-plugins preferences show
agent-plugins preferences set [--mode automatic|manual] [--official-only true|false] [--exclude <source> | --include <source>]
agent-plugins discover <topic words>...
agent-plugins explain <ns>/<pkg>/<component>
agent-plugins use <ns>/<pkg>/<skill> --selection <selection> [--reference <path>] [--offset <nextOffset>]
agent-plugins endorse <team|official> <ns>/<pkg>/<component> [--remove]
agent-plugins inbox <team> [--status open|resolved] [--before <nextBefore>]
agent-plugins resolve <feedback-id> [--reopen]
agent-plugins setup-discovery claude-desktop|cursor|grok-build|claude-code [--remove] [--apply]
agent-plugins discovery-bridge

# Install and local settings
agent-plugins install <ns>/<pkg>[@<ver>] | <ns>/<pkg>/<skill> | <ns>/<bundle> | --local <path>
                      [--dry-run] [--no-sync] [--approve-mcp] [--replace]
                      [--target <app>...] [--exclude-app <app>...]
agent-plugins export <ns>/<pkg>[@<ver>] | <ns>/<bundle> | --local <path>
                     --out <dir|file.zip> [--format portable|cowork]
agent-plugins update <ns>/<pkg> | --all [--approve-mcp]
agent-plugins uninstall <ns>/<pkg>[/<component>] [--force]
agent-plugins sync
agent-plugins config invocation <ns>/<pkg>[/<skill>] --manual | --auto
agent-plugins config apps <ns>/<pkg>[/<server>] [--exclude <app>...] [--include <app>...] [--approve-mcp]
agent-plugins mcp env <ns>/<pkg>[/<server>]
agent-plugins mcp env set <NAME> --from-stdin | --prompt
agent-plugins mcp test <ns>/<pkg>[/<server>] [--app <app>]
agent-plugins mcp-bridge --server <ns>/<pkg>[/<server>] [--app <app>]

# Authoring and CI
agent-plugins validate [<path>] [--repo] [--namespace <ns>] [--package-id <id>]
agent-plugins publish <path> [--namespace <ns>] [--package-id <id>] [--version <major.minor.patch>]
                      [--private | --visibility inherit|public|private] [--tags <a,b>]
                      [--changelog <text> | --changelog-file <path>] [--dry-run] [-y|--yes]
agent-plugins publish-repo [<path>] --namespace <ns> [--dry-run] [--prune] [--changelog <text>]
                           [--source-repo-url <url>] [--source-branch <branch>] [--source-commit <sha>]
agent-plugins withdraw <ns>/<pkg> <version> [--undo]
agent-plugins deprecate <ns>/<pkg> [--replaced-by <ns>/<pkg>] [--message <text>] [--undo]
agent-plugins revoke <ns>/<pkg> [--undo] [-y|--yes]
agent-plugins feedback <ns>/<pkg> "<text>" [--kind bug|improvement] [--include-mcp-test] [--app <app>] [-y|--yes]

# Governance
agent-plugins team list | show <ns> | create <ns> --name <name> [--public] | rename <ns> --name <name> | delete <ns> [-y]
agent-plugins team members add <ns> <account> [--role owner|publisher|member] | members remove <ns> <account>
agent-plugins team groups add <ns> <group> [--role owner|publisher|member] | groups remove <ns> <group>
agent-plugins team starter-kit <ns> <ns>/<bundle> | --clear
agent-plugins team tokens create <ns> --scope publish|read --name <name> [--bundle <ns>/<bundle>] [--expires <when>]
agent-plugins team tokens list <ns> | tokens revoke <id> [-y]
agent-plugins team oidc-publishers add <ns> <subject> | oidc-publishers remove <ns> <subject>
agent-plugins team feedback <ns> [--status open|resolved]
agent-plugins bundle show <ns>/<bundle>
agent-plugins bundle set <ns>/<bundle> --name <name> [--description <text>] [--grant-team-items] <ns>/<pkg>...
agent-plugins bundle delete <ns>/<bundle> [-y]
agent-plugins bundle access-check <ns>/<bundle> [--with <entry>]...
agent-plugins share <ns> | <ns>/<pkg-or-bundle> [--public | --private | --inherit] [--add <entry>]... [--remove <entry>]...
```

`@<ver>` pins an exact version, which keeps a container image reproducible. A component (`/<skill>`, `/<server>`) narrows a command to one skill or MCP server of a package. `<app>` is an id that `agents --json` lists: `claude-desktop`, `cursor`, `grok-build`, `github-copilot`, `claude-code`, `opencode`, `pi`, `codex`, or `chatgpt`. An `<entry>` is an account, `team:<ns>`, or `group:<name>`.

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
    "message": "data-team/warehouse includes MCP servers: they connect your AI apps to a URL or run a program on this computer.",
    "hint": "Show the user what each server runs (…) and, with their explicit yes, run again with --approve-mcp.",
    "details": { "id": "data-team/warehouse", "mcpServers": [], "flag": "--approve-mcp" }
  }
}
```

`message` is a sentence for a person; `hint` names the next step or the flag to add, or is `null`; `details` holds data an agent can act on, or `null`. A failed marketplace call puts its HTTP status in `details.status`. Without `--json`, a command prints words on stdout, and a failure prints `error: …` and `hint: …` on stderr. `validate` and `publish-repo` print their report as Markdown, so a CI job can append it to its summary (`>> "$GITHUB_STEP_SUMMARY"`).

### Error codes and exit codes

The exit code is chosen from the error's type, never from its text. `--help` and `--version` exit `0`; a command group named without its subcommand (`agent-plugins team`) prints its help and exits `2`.

| Exit | `error.code`        | Meaning                                                                                                                                                                                |
| ---- | ------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `0`  | (none)              | Success.                                                                                                                                                                               |
| `1`  | `internal`          | Anything else, including a marketplace that needs a newer client (`426`) and a build with no marketplace configured.                                                                   |
| `2`  | `usage`             | An unknown command or option, a missing argument, a malformed name, a request the server called bad (`400`), or a confirmation that needs `--yes`.                                     |
| `3`  | `approval_required` | An MCP server needs `--approve-mcp` or a proposed change needs browser review.                                                                                                         |
| `4`  | `not_found`         | An unknown package, bundle, team, or version, one the caller may not see, one not installed, or an AI app not detected on this computer (`404`, `410`).                                |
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
| `AGENT_PLUGINS_DEV_USER`             | Development only: sends `X-Dev-User` with this account instead of Kerberos, which only a Development server trusts. `AGENT_PLUGINS_DEV_GROUPS` adds comma-separated groups as `X-Dev-Groups`.                                                                                                                                                                                                 |

`whoami` shows which of these this computer signs in with (`authMode`). A token or pipeline identity can only read, publish within its scope, and report usage; anything else (sharing, team changes, revoking) takes a person signed in. [Publish from Git](ci.md#set-up-sign-in) shows how a team owner creates tokens and pipeline identities.

## Discovery and inspection

| Command                  | What it does                                                                                                                                                                                                                                                                                                                                                   |
| ------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `whoami`                 | The account the marketplace sees, its namespace, the namespaces it may publish to, its teams and roles, its groups, whether it is an admin, and with a token the token's name and scope. Adds `authMode`, `hostAccount`, and `marketplaceUrl`.                                                                                                                 |
| `search [<words>...]`    | Skills, MCP servers, and bundles whose id, name, description, tags, or publisher contain every word. `--kind` filters to `skill`, `mcp`, or `bundle`; `--team` to one namespace; `--tag` to a tag; `--limit` caps the results (default 20). Deprecated packages are left out. Offline, it answers from the catalog the last sync saved and sets `stale: true`. |
| `show <ns>/<id>[@<ver>]` | One package or bundle: its components, `SKILL.md`, MCP servers with each variable's `isSet`, trust tier, versions, deprecation, its status on this computer, and which detected app can use each component. `--include-files` adds the version's files and every skill's `SKILL.md`.                                                                           |
| `list`                   | What is installed on this computer, as the last sync left it. `--kind skill\|mcp` filters; `--updates` shows only packages with a newer version.                                                                                                                                                                                                               |
| `agents`                 | The AI apps this computer has, and whether Agent Plugins configures each one.                                                                                                                                                                                                                                                                                  |
| `doctor [--fix]`         | Checks the host environment; `--fix` repairs what it can and checks again. A failing check exits `8`. See [doctor checks](#doctor-checks).                                                                                                                                                                                                                     |

## Install and local settings

| Command                                       | What it does                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| --------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `install <target>`                            | Syncs, then installs into every detected AI app in one transaction. `<ns>/<pkg>/<skill>` installs one skill; a bundle installs each package it holds, with one approval for all their MCP servers. `@<ver>` pins the version until `update <ns>/<pkg>` releases it. `--dry-run` says what would happen, including whether approval or `--replace` is needed. `--no-sync` installs from the catalog the last sync saved. `--approve-mcp` approves the MCP servers. `--replace` backs up files or settings entries Agent Plugins did not install that are in the way, then installs. `--target <app>...` configures MCP servers only for those apps and `--exclude-app <app>...` keeps them out of some; skills always go to the shared skills folders. Naming an app that isn't detected exits `4`. |
| `install --local <path>`                      | Installs a skill folder, folder of skills, MCP document, or source tree as `local/<id>`, the same way a published package installs, without publishing it. Installing the same folder again reports `alreadyInstalled`; uninstall it first to pick up changes.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `export <target> --out <dir>`                 | Writes a package or bundle (or with `--local <path>`, a folder on this computer) without touching any AI app. `--format portable` (the default) writes `skills/<name>/`, an `mcp.json` in the common `mcpServers` shape with `${VAR}` placeholders kept, and `agent-plugins-export.json` saying what came from where, for a custom agent runtime. `--format cowork` writes a Claude Cowork plugin `.zip` holding `.claude-plugin/plugin.json`, `skills/`, and `.mcp.json`, to upload under **Customize > Plugins**; `--out` names the `.zip`, or a folder for `<name>-cowork.zip`.                                                                                                                                                                                                                 |
| `update <ns>/<pkg> \| --all`                  | `update <ns>/<pkg>` releases a pin and installs the current version; `--all` updates every package with a newer version and leaves pinned ones where they are. A version whose MCP servers need approval exits `3` unless `--approve-mcp` is given.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `uninstall <ns>/<pkg>[/<component>]`          | Removes exactly what Agent Plugins wrote, for a package or one component, from every app. If files in it were edited, it exits `6` unless `--force`, which backs the edits up first.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| `sync`                                        | Fetches the catalog, updates installed packages, restores edited or missing managed skills (backing up the edits to `~/.agents/.agent-plugins-backups`), removes revoked packages, and adds installed packages to newly detected apps.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `config invocation <target> --manual\|--auto` | Whether the AI app may use a package's skills, or one skill, on its own (`--auto`) or only when asked for by name (`--manual`).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| `config apps <target> --exclude\|--include`   | Keeps a package's MCP servers, or one server, out of some apps (`--exclude <app>...`) or lets them back in (`--include <app>...`); both may be given. Letting a server into an app needs `--approve-mcp`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `mcp env <ns>/<pkg>[/<server>]`               | The environment variables a package's MCP servers read, with each one's description, help link, whether it is required or secret, and `isSet`; `data.missing` lists required ones not set.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| `mcp env set <NAME> --from-stdin\|--prompt`   | Saves one variable where AI apps read it: the user environment on Windows, the env file Agent Plugins manages elsewhere. AI apps started afterwards see it. See [secrets](#secrets-stay-out-of-argv-and-output).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `mcp test <ns>/<pkg>[/<server>]`              | Starts or connects to an installed MCP server as `--app` would (default `claude-desktop`), runs an MCP `initialize` and `tools/list`, and stops it. Exits `0` only when that works; `5` for a timeout, proxy, or `5xx`; `7` for a refused sign-in; `8` for a missing variable or runtime or another setup problem.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| `mcp-bridge --server <ns>/<pkg>[/<server>]`   | See [mcp-bridge](#mcp-bridge).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |

## Authoring and CI

| Command                                  | What it does                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| ---------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `validate [<path>]`                      | Stages `<path>` (default `.`) the way `publish` would and runs the publish checks locally, with no credentials: `SKILL.md`, the MCP document schema, the credential scan, size limits (2,000 files, 50 MB), and compatibility with each AI app. `--namespace` names the namespace to check under (default: a source tree's `source.id`, else `local`); `--package-id` picks one package of a source tree that declares several. `--repo` checks every package `publish-repo` would find in the repository and prints a Markdown summary for a pull request.                                                                             |
| `publish <path>`                         | Publishes one skill folder, folder of skills, MCP document, or source tree as a new version. `--namespace` picks one of your teams (default: your own namespace). `--package-id` picks one package of a source tree. Without `--version` the marketplace takes the next patch. `--visibility` (or `--private`) and `--tags` set the listing; `--changelog` or `--changelog-file` the release note. `--dry-run` has the marketplace check everything and list the files added, changed, or removed, and publishes nothing. `--yes` publishes without asking. A version that is taken or too low fails with a hint naming one that works. |
| `publish-repo [<path>] --namespace <ns>` | Uploads the repository at `<path>` (default `.`, without `.git`, `node_modules`, caches, and links) and publishes every package whose files changed, recording the repository, branch, and commit. They come from GitHub Actions, Azure Pipelines, GitLab CI, Jenkins, or Bitbucket variables, or from `--source-repo-url`, `--source-branch`, and `--source-commit`. `--dry-run` returns the plan. `--prune` archives packages this repository published before and no longer holds. `--changelog` sets the release note. A failing package exits `8` with the full report. See [Publish from Git](ci.md).                             |
| `withdraw <ns>/<pkg> <version>`          | Takes a version back; computers that have it move to the newest version left at their next sync. `--undo` puts it back. The version number is never reused.                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `deprecate <ns>/<pkg>`                   | Marks a package deprecated, so it drops out of search; `--replaced-by <ns>/<pkg>` names its replacement and `--message` says why. `--undo` clears it.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `revoke <ns>/<pkg>`                      | Owners only: removes the package from every computer that has it, at their next sync. Needs `--yes` without a terminal. `--undo` offers it again; computers that removed it don't reinstall it on their own.                                                                                                                                                                                                                                                                                                                                                                                                                            |
| `feedback <ns>/<pkg> "<text>"`           | Sends a bug report (`--kind bug`, the default) or an improvement (`--kind improvement`) to the package's owners, with the installed version, the AI app (`--app`), the OS, and the client version attached. `--include-mcp-test` attaches a sanitized `mcp test` result (status, error kind, missing runtime; no messages, addresses, or variables). Without `--yes` it only shows what would be sent.                                                                                                                                                                                                                                  |

### What `publish` takes

| `<path>`                                | Publishes                                                                                              |
| --------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| A folder with a `SKILL.md`              | One skill package, named by the frontmatter `name` with a `<namespace>-` prefix dropped.               |
| A folder of skill folders               | A skill pack: one package with one skill per subfolder, named after the folder.                        |
| An MCP document in the `mcp.json` shape | One MCP server package named after the file.                                                           |
| A tree with `agent-plugins.json`        | The package it declares; only the declared paths are published, and `source.id` becomes the namespace. |

Versions are release versions (`major.minor.patch`); a pre-release such as `1.0.0-beta.1` is refused, and a version number is never reused, even after a withdrawal. A package takes at most 10 tags, each up to 32 lowercase letters, digits, and hyphens. Tool leftovers such as `.git`, `node_modules`, `.venv`, and `__pycache__` are left out. [Publish from Git](ci.md#what-the-checks-refuse) lists what the checks refuse.

## Governance

`team`, `bundle`, and `share` each make one marketplace call, and the marketplace decides who may. Deleting a team or bundle and revoking a token need `--yes` without a terminal.

| Command                                                       | What it does                                                                                                                                                                                                                                                     |
| ------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `team list`                                                   | Your teams.                                                                                                                                                                                                                                                      |
| `team show <ns>`                                              | A team: members and roles, AD groups, starter kit, and OIDC publishers.                                                                                                                                                                                          |
| `team create <ns> --name <name> [--public]`                   | Creates a team. Its packages are visible to members only, unless `--public`.                                                                                                                                                                                     |
| `team rename <ns> --name <name>`                              | Changes the name people see.                                                                                                                                                                                                                                     |
| `team delete <ns>`                                            | Deletes a team whose packages are gone.                                                                                                                                                                                                                          |
| `team members add\|remove <ns> <account>`                     | Adds a member, changes a member's `--role` (`owner`, `publisher`, or `member`, the default), or removes one.                                                                                                                                                     |
| `team groups add\|remove <ns> <group>`                        | Binds an AD or Entra group to a team `--role`, or unbinds it.                                                                                                                                                                                                    |
| `team starter-kit <ns> <ns>/<bundle>` / `--clear`             | Pins the bundle the team's members are offered first, or clears it.                                                                                                                                                                                              |
| `team tokens create <ns> --scope publish\|read --name <name>` | Creates a scoped token for CI (`publish`) or containers (`read`) and prints it once: store it as `AGENT_PLUGINS_TOKEN`. `--bundle` limits a read token to one bundle; `--expires` takes an ISO 8601 time.                                                        |
| `team tokens list <ns>` / `team tokens revoke <id>`           | Lists a team's tokens, or revokes one; whatever uses it stops working.                                                                                                                                                                                           |
| `team oidc-publishers add\|remove <ns> <subject>`             | Lets an OIDC workload identity (such as `github:<owner>/<repo>`) publish for the team without a secret, or stops it.                                                                                                                                             |
| `team feedback <ns> [--status open\|resolved]`                | Feedback on the team's packages.                                                                                                                                                                                                                                 |
| `bundle show <ns>/<bundle>`                                   | A bundle and its packages.                                                                                                                                                                                                                                       |
| `bundle set <ns>/<bundle> --name <name> <ns>/<pkg>...`        | Creates a bundle or replaces its contents (aliases `create`, `update`). `--description` describes it; `--grant-team-items` lets its audience install the namespace's private packages in it.                                                                     |
| `bundle delete <ns>/<bundle>`                                 | Deletes a bundle.                                                                                                                                                                                                                                                |
| `bundle access-check <ns>/<bundle> [--with <entry>]...`       | Which packages the bundle's audience, or the `--with` entries, could not install.                                                                                                                                                                                |
| `share <ns>` / `share <ns>/<pkg-or-bundle>`                   | Shows who can see a namespace, package, or bundle. `--public`, `--private` (the namespace's members and the share list), or `--inherit` (follow the namespace) changes it; `--add <entry>` and `--remove <entry>` edit the share list. There are no share links. |

## doctor checks

`doctor` checks what the environment crate sets up on Windows and Linux. With `--json`, `data.checks` lists `{ id, status, message, hint }`, where `status` is `pass`, `warn`, `fail`, or `fixed` (failing until `--fix` repaired it). When a check fails, the command exits `8` and the same report is in `error.details`.

| ID                | Checks                                                                                                                                                          | `--fix`                                       |
| ----------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------- |
| `path.tools`      | The bundled tools folder (`tools` beside the executable) is on this process's `PATH` and the user `PATH`. Only when that folder exists.                         | Adds it.                                      |
| `uv`              | `uv --version` runs, from the bundled tools folder or `PATH`. Security software blocking it shows up here.                                                      |                                               |
| `uvx`             | `uvx --version` runs.                                                                                                                                           |                                               |
| `uv.system-certs` | `UV_SYSTEM_CERTS=1`, so `uv` trusts the system certificate store (and a TLS-inspecting proxy). On Windows it must also be saved in the user environment.        | Sets and saves it.                            |
| `uv.index`        | `UV_DEFAULT_INDEX` and the default index in the user `uv.toml` name the configured internal PyPI index. Passes when no index is configured.                     | Writes both.                                  |
| `proxy`           | `HTTPS_PROXY`, `HTTP_PROXY`, and their lowercase twins are valid proxy URLs and agree with each other.                                                          | Mirrors them and adds loopback to `NO_PROXY`. |
| `path.cli`        | The CLI's own folder is on `PATH`. Windows release builds only.                                                                                                 | Adds it.                                      |
| `pypi.reachable`  | An HTTPS `GET` of the configured index returns `2xx`. A failure names its kind (TLS or corporate CA, proxy, DNS, timeout, connect, or HTTP status) and the fix. |                                               |
| `ai-apps`         | A Tier-1 AI app is installed; otherwise a warning that says how to get one.                                                                                     |                                               |

The index comes from the `HKLM\Software\Policies\AgentPlugins\PyPIIndex` policy, then `AGENT_PLUGINS_PYPI_INDEX`, then the value the build was made with.

## mcp-bridge

`agent-plugins mcp-bridge --server <ns>/<pkg> --app <app>` is the command every MCP-capable adapter writes into its app's settings file, by absolute path, in place of a remote `streamable-http` server itself (for example, in `claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "data-team-warehouse": { "command": "C:\\Users\\alex\\AppData\\Local\\Agent Plugins\\agent-plugins.exe", "args": ["mcp-bridge", "--server", "data-team/warehouse", "--app", "claude-desktop"] }
  }
}
```

`--server` may name one server of a package as `<ns>/<pkg>/<server>`. `--app` (default `claude-desktop`) names the app that started it, for usage counts (`claude-desktop`, `cursor`, `grok-build`, `github-copilot`, `claude-code`, `opencode`, `codex`). It resolves `--server` only from the locally approved installation, never from a URL on the command line, and refuses to start for a server that is not installed or was revoked.

Each newline-delimited JSON-RPC message on stdin goes out as an HTTPS `POST` to the server's `streamable-http` URL; JSON and server-sent-event answers come back as one line each. It keeps the `Mcp-Session-Id` and sends `DELETE` when stdin closes. A server that declares `"auth": "negotiate"` gets a Windows Kerberos token, and `"auth": "entra"` an Entra access token, only when its host is in the IT allowlist ([`AllowedAuthDomains`](rollout.md#let-mcp-servers-sign-in-as-the-user)); HTTP redirects are never followed. Local `stdio` MCP servers and the legacy `sse` transport are not bridged.

Stdout carries nothing but JSON-RPC, so `--json` changes nothing; diagnostics go to stderr. A failure the server can't explain (sign-in refused, session expired, network or proxy error) comes back as a JSON-RPC error rather than a hang. Tool calls are counted per tool name for [telemetry](../README.md#telemetry), never with their arguments or results. [The mcp-bridge proposal](mcp-bridge-proposal.md) has the design and security model.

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

`export` writes for a custom agent runtime. For a standard AI app inside the container, use `install <ns>/<pkg>@<ver> --target <app>` instead. In WSL, the same binary installs into the Linux home's `~/.agents/skills`.
