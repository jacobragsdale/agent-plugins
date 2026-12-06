# CLI reference

`agent-plugins` is the headless command line for people, agents, CI pipelines, containers, and sandbox VMs. It finds, installs, updates, and exports skills, MCP servers, and bundles from the marketplace, writes each AI app's own configuration in one transaction, validates and publishes packages, and runs `mcp-bridge` for Claude Desktop and Cowork. It links the same core library as the desktop app, so a CLI install and an app install are the same operation.

| Platform                         | Where it is                                                                                                                                                                                        |
| -------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Windows                          | `agent-plugins.exe` in the app's install folder (per-user installs: `%LOCALAPPDATA%\Agent Plugins\agent-plugins.exe`), beside `agent-plugins-app.exe`. The app puts the folder on the user `PATH`. |
| Linux (containers, VMs, WSL, CI) | A static `x86_64` binary the marketplace serves without sign-in at `<marketplace>/downloads/linux-x64/agent-plugins`.                                                                              |

`agent-plugins <command> --help` prints the flags of each command; this page is the contract behind them.

## Synopsis

```text
# Discovery & inspection (read-only)
agent-plugins whoami [--json]
agent-plugins search [query] [--kind skill|mcp|bundle] [--team <ns>] [--tag <t>] [--limit N] [--json]
agent-plugins show <ns>/<id>[@<ver>] [--include-files] [--json]
agent-plugins list [--kind skill|mcp] [--updates] [--json]
agent-plugins agents [--json]
agent-plugins doctor [--fix] [--json]

# Install, containers & local settings
agent-plugins install <target>[@<ver>] [--dry-run] [--no-sync] [--approve-mcp] [--replace]
                                       [--target <app>...] [--exclude-app <app>...] [--json]
agent-plugins export <target>[@<ver>] --out <dir> [--format portable|cowork] [--json]
agent-plugins update [<target> | --all] [--approve-mcp] [--json]
agent-plugins uninstall <target> [--force] [--json]
agent-plugins sync [--json]
agent-plugins config invocation <ns>/<pkg>[/<skill>] --manual|--auto [--json]
agent-plugins config apps <ns>/<pkg> --exclude <app> | --include <app> [--json]
agent-plugins mcp env <ns>/<pkg> [--json]
agent-plugins mcp env set <NAME> --from-stdin | --prompt
agent-plugins mcp test <ns>/<pkg> [--json]
agent-plugins mcp-bridge --server <ns>/<pkg>

# Authoring, CI & governance
agent-plugins validate <path> [--repo] [--json]
agent-plugins publish <path> [--namespace <ns>] [--version <v>] [--visibility ...] [--tags ...] [--dry-run] [--yes] [--json]
agent-plugins publish-repo <path> --namespace <ns> [--dry-run] [--prune] [--json]
agent-plugins feedback <ns>/<pkg> "<text>" [--kind bug|improvement] [--include-mcp-test] [--yes] [--json]
agent-plugins team ... [--json]
agent-plugins bundle ... [--json]
agent-plugins share ... [--json]
```

A `<target>` is a package (`<ns>/<pkg>`) or a bundle (`<ns>/<bundle>`). `@<ver>` pins an exact version, which keeps a container image reproducible.

## Machine contract

Agents and scripts should always pass `--json`; every command accepts it.

### JSON envelope

With `--json`, stdout carries exactly one JSON document, and nothing else. Success:

```json
{ "ok": true, "data": { "…": "…" } }
```

Failure:

```json
{ "ok": false, "error": { "code": "approval_required", "message": "data-team/warehouse runs a program on this computer.", "hint": "Run again with --approve-mcp to allow it.", "details": {} } }
```

`message` is a sentence for a person; `hint` names the next step or the flag to add. Without `--json`, errors go to stderr as text.

### Error codes and exit codes

The exit code is chosen from the error's type, never from its text.

| Exit | `error.code`        | Meaning                                                                                                                                         |
| ---- | ------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| `0`  | (none)              | Success.                                                                                                                                        |
| `1`  | `internal`          | Anything unexpected.                                                                                                                            |
| `2`  | `usage`             | An unknown command or flag, a missing argument, or a flag without its value.                                                                    |
| `3`  | `approval_required` | An MCP server needs `--approve-mcp`.                                                                                                            |
| `4`  | `not_found`         | An unknown package, bundle, or version, one the caller may not see, or one not installed.                                                       |
| `5`  | `offline`           | The marketplace or another server could not be reached.                                                                                         |
| `6`  | `conflict`          | Local drift or files Agent Plugins did not install are in the way (`--replace`, `--force`), or the server refused a conflicting change (`409`). |
| `7`  | `auth`              | Sign-in failed, or the caller may not do this (`401`, `403`).                                                                                   |
| `8`  | `validation`        | A package failed validation or the credential scan.                                                                                             |

### No prompts without a terminal

When stdin is not a terminal, the CLI never waits on a `[y/N]` question. It exits at once with a structured error whose `hint` names the flag that answers the question: `--yes`, `--approve-mcp`, `--replace`, or `--force`. An agent should show the user what the flag would allow and ask before re-running with it.

### Secrets stay out of argv and output

`mcp env` reports only whether each variable is set (`isSet: true|false`), never its value. `mcp env set <NAME>` reads the value from `--from-stdin` or from an interactive `--prompt`; there is no `--value` flag, so a secret never lands in shell history, process lists, or an agent's context.

## Sign-in and environment

| Variable                             | Meaning                                                                                                                                                                                                                                                                                                                           |
| ------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `AGENT_PLUGINS_MARKETPLACE_URL`      | The marketplace base URL, for example `https://marketplace.contoso.internal`. On a managed Windows PC the `MarketplaceUrl` policy names it instead.                                                                                                                                                                               |
| `AGENT_PLUGINS_TOKEN`                | A credential sent as `Authorization: Bearer <token>`: a team's scoped token (`ap_pub_…` to publish, `ap_read_…` to read and install), or an OIDC JWT from an issuer the server trusts (GitHub Actions, Entra workload identity). Without it, a Windows PC joined to a domain or to Entra ID signs in with Kerberos (`Negotiate`). |
| `AGENT_PLUGINS_PYPI_INDEX`           | The internal PyPI simple index that `doctor` points `uv` at, when no `PyPIIndex` machine policy is set.                                                                                                                                                                                                                           |
| `AGENT_PLUGINS_ALLOWED_AUTH_DOMAINS` | Hosts `mcp-bridge` may send corporate sign-in to, comma- or semicolon-separated (`*.contoso.internal`). Used only where the `AllowedAuthDomains` machine policy is not set: Linux, WSL, and development.                                                                                                                          |
| `AGENT_PLUGINS_ENTRA_TOKEN`          | An Entra access token `mcp-bridge` sends to `"auth": "entra"` servers. A stopgap until the Windows broker flow lands.                                                                                                                                                                                                             |

A token or pipeline identity can only read, publish within its scope, and report usage; anything else (sharing, team changes, revoking) takes a person signed in. [Publish from Git](ci.md#set-up-sign-in) shows how a team owner creates tokens and pipeline identities.

## Discovery and inspection

| Command                  | What it does                                                                                                                                                                                                                                             |
| ------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `whoami`                 | The account the marketplace sees, the namespaces it may publish to, its teams and roles, and whether it is an admin.                                                                                                                                     |
| `search [query]`         | Searches skills, MCP servers, and bundles by text, kind, transport, tags, team, and publisher. `--kind` filters to `skill`, `mcp`, or `bundle`; `--team` to one namespace; `--tag` to a tag; `--limit` caps the results. Deprecated packages are hidden. |
| `show <ns>/<id>[@<ver>]` | One package: its components, `SKILL.md`, MCP server spec and trust tier, which environment variables are set, compatibility with each detected app, provenance, and deprecation. `--include-files` lists the archive's files.                            |
| `list`                   | What is installed on this machine. `--kind` filters; `--updates` shows only packages with a newer version.                                                                                                                                               |
| `agents`                 | The AI apps detected on this machine.                                                                                                                                                                                                                    |
| `doctor [--fix]`         | Checks the host environment; `--fix` repairs what it can and checks again. See [doctor checks](#doctor-checks).                                                                                                                                          |

## Install and local settings

| Command                                                     | What it does                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| ----------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `install <target>[@<ver>]`                                  | Syncs, then installs into every detected AI app that can use it, in one transaction. A bundle installs each package it holds. `--dry-run` prints the plan and changes nothing. `--no-sync` skips the sync first. `--approve-mcp` approves the MCP servers being installed. `--replace` backs up files or settings entries Agent Plugins did not install that are in the way, then installs. `--target <app>` installs only into the named apps; `--exclude-app <app>` skips apps. |
| `export <target>[@<ver>] --out <dir>`                       | Writes a package or bundle to a folder without touching any AI app. `--format portable` (the default) writes the skills and rendered MCP definitions for a custom agent runtime. `--format cowork` writes a Claude Cowork plugin `.zip` holding `.claude-plugin/plugin.json`, `skills/`, and `.mcp.json`, to upload under **Customize > Plugins**.                                                                                                                                |
| `update [<target> \| --all]`                                | Updates one installed package or all of them. A version whose MCP servers launch something different needs `--approve-mcp` again.                                                                                                                                                                                                                                                                                                                                                 |
| `uninstall <target>`                                        | Removes exactly what Agent Plugins wrote. `--force` is what a run without a terminal passes where an interactive uninstall would ask for confirmation.                                                                                                                                                                                                                                                                                                                            |
| `sync`                                                      | Fetches the catalog, updates installed packages, restores edited or missing managed skills (backing up the edits to `~/.agents/.agent-plugins-backups`), removes revoked packages, and adds installed packages to newly detected apps.                                                                                                                                                                                                                                            |
| `config invocation <ns>/<pkg>[/<skill>] --manual \| --auto` | Whether the AI app may use a skill on its own (`--auto`) or only when asked (`--manual`).                                                                                                                                                                                                                                                                                                                                                                                         |
| `config apps <ns>/<pkg> --exclude <app> \| --include <app>` | Keeps a package out of one AI app, or puts it back.                                                                                                                                                                                                                                                                                                                                                                                                                               |
| `mcp env <ns>/<pkg>`                                        | The environment variables a package's MCP servers read, with each one's description, help link, whether it is required or secret, and `isSet`.                                                                                                                                                                                                                                                                                                                                    |
| `mcp env set <NAME> --from-stdin \| --prompt`               | Saves one variable in the user's environment.                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `mcp test <ns>/<pkg>`                                       | Checks the runtime (`uv`, `node`, `docker`), the variables, and a real connection: an MCP `initialize` and `tools/list` over HTTP, or through the `stdio` command.                                                                                                                                                                                                                                                                                                                |
| `mcp-bridge --server <ns>/<pkg>`                            | See [mcp-bridge](#mcp-bridge).                                                                                                                                                                                                                                                                                                                                                                                                                                                    |

`<app>` is one of `claude-desktop`, `cursor`, `grok-build`, `github-copilot`, `claude-code`, `opencode`, `pi`, `codex`, or `chatgpt`.

## Authoring, CI, and governance

| Command                                | What it does                                                                                                                                                                                                                                                                                                                                                |
| -------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `validate <path>`                      | Runs the publish checks locally, with no credentials: `SKILL.md`, the MCP document schema, the credential scan, size limits, and compatibility with each AI app. `--repo` treats `<path>` as a repository and checks every package in it the way `publish-repo` finds them, printing a Markdown summary for a pull request.                                 |
| `publish <path>`                       | Publishes one skill folder, folder of skills, MCP document, or source tree. `--namespace` picks a team or `official` (default: your own). Without `--version` the server takes the next patch. `--visibility` and `--tags` set the listing. `--dry-run` runs every check, locally and on the server, and publishes nothing. `--yes` skips the confirmation. |
| `publish-repo <path> --namespace <ns>` | Publishes every package in a Git repository whose files changed, recording the repository, branch, folder, and commit. `--dry-run` returns the plan. `--prune` archives packages this repository published before and no longer holds. See [Publish from Git](ci.md).                                                                                       |
| `feedback <ns>/<pkg> "<text>"`         | Sends a bug report (`--kind bug`) or an improvement (`--kind improvement`) to the package's owners, with the installed version, calling AI app, OS, and client version attached. `--include-mcp-test` attaches a sanitized `mcp test` summary. It shows the payload first; `--yes` sends without asking.                                                    |
| `team …`, `bundle …`, `share …`        | Team membership and roles, bundles, and who can see a namespace, package, or bundle. There are no share links.                                                                                                                                                                                                                                              |

### What `publish` takes

| `<path>`                                | Publishes                                                                                              |
| --------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| A folder with a `SKILL.md`              | One skill package, named by the frontmatter `name` with a `<namespace>-` prefix dropped.               |
| A folder of skill folders               | A skill pack: one package with one skill per subfolder, named after the folder.                        |
| An MCP document in the `mcp.json` shape | One MCP server package named after the file.                                                           |
| A tree with `agent-plugins.json`        | The package it declares; only the declared paths are published, and `source.id` becomes the namespace. |

Versions are release versions (`major.minor.patch`); a pre-release such as `1.0.0-beta.1` is refused, and a version number is never reused, even after a withdrawal. A package takes at most 10 tags, each up to 32 lowercase letters, digits, and hyphens. Tool leftovers such as `.git`, `node_modules`, `.venv`, and `__pycache__` are left out. [Publish from Git](ci.md#what-the-checks-refuse) lists what the checks refuse.

## doctor checks

`doctor` checks what the environment crate sets up on Windows and Linux. With `--json`, `data.checks` lists `{ id, status, message, hint }`, where `status` is `pass`, `warn`, `fail`, or `fixed` (failing until `--fix` repaired it).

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

The index comes from the `HKLM\Software\Policies\AgentPlugins\PyPIIndex` policy, then `AGENT_PLUGINS_PYPI_INDEX`, then the value the build was made with.

## mcp-bridge

`agent-plugins mcp-bridge --server <ns>/<pkg>` is the command the Claude Desktop adapter writes into `claude_desktop_config.json`, by absolute path, in place of the server itself:

```json
{ "mcpServers": { "data-team-warehouse": { "command": "C:\\Users\\alex\\AppData\\Local\\Agent Plugins\\agent-plugins.exe", "args": ["mcp-bridge", "--server", "data-team/warehouse"] } } }
```

It resolves `--server` only from the locally approved installation, never from a URL on the command line, and refuses to start for a revoked server. Then it runs in one of two modes:

- **Remote.** Each newline-delimited JSON-RPC message on stdin goes out as an HTTPS `POST` to the server's `streamable-http` URL; JSON and server-sent-event answers come back as one line each. It keeps the `Mcp-Session-Id` and sends `DELETE` when stdin closes. A server that declares `"auth": "negotiate"` gets a Windows Kerberos token, and `"auth": "entra"` an Entra access token, only when its host is in the IT allowlist ([`AllowedAuthDomains`](rollout.md#let-mcp-servers-sign-in-as-the-user)). The legacy `sse` transport is not bridged.
- **Local.** For a `stdio` server whose settings read `${VAR}` references, which Claude Desktop does not expand, it fills in only the declared variables from the user's environment and starts the approved command.

Stdout carries nothing but JSON-RPC; diagnostics go to stderr. A failure the server can't explain (sign-in refused, session expired, network or proxy error) comes back as a JSON-RPC error rather than a hang. Tool calls are counted per tool name for [telemetry](../README.md#telemetry), never with their arguments or results. [The mcp-bridge proposal](mcp-bridge-proposal.md) has the design and security model.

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

`export` writes for a custom agent runtime. For a standard AI app inside the container, use `install <target>@<ver> --target <app>` instead. In WSL, the same binary installs into the Linux home's `~/.agents/skills`.
