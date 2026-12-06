# Agent Plugins

Agent Plugins is an internal marketplace for the skills, MCP servers, and bundles that AI apps use. A team publishes once, from the web portal, the CLI, or a Git pipeline, and everyone else installs it into Claude Desktop, Cursor, GitHub Copilot, and the other AI apps on their machine. The company runs the server, so identity, access, review, usage data, and the ability to pull a package back all stay in-house.

It has four parts:

- a **Windows desktop app** that installs packages into every AI app on the PC and keeps them in sync;
- a **headless CLI**, `agent-plugins`, for Windows and static Linux, which people, agents, CI pipelines, containers, and sandbox VMs drive;
- a **web portal** for browsing, publishing, teams, bundles, and administration; and
- a **.NET marketplace server** that holds the index in PostgreSQL and every published version in Artifact Keeper.

## What it distributes

| Item           | What it is                                                                                                                                                                                                     |
| -------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Skill**      | A folder with a `SKILL.md`, and optionally scripts or templates, that teaches an assistant one job: writing a migration the house way, triaging an incident, turning notes into a standup update.              |
| **MCP server** | A connection from an assistant to a system such as a ticket tracker, a data warehouse, or an internal API. Remote servers (`streamable-http`) are preferred; local ones (`stdio`) run a command such as `uvx`. |
| **Bundle**     | A curated starter kit of skills and MCP servers, across teams. A team can pin one bundle as its starter kit, and new users are offered the `official` onboarding bundle.                                       |

A package is the atomic, versioned unit: usually one skill or one MCP server, or a skill with the MCP server it needs. Every package lives in a namespace: `official`, a team (`data-team`), or a person.

## Problems it solves

| Problem                                         | Without a marketplace                                                                                                                                                | With Agent Plugins                                                                                                                                                                                   |
| ----------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Good skills stay with the person who wrote them | They live in one home folder, a wiki page, or a chat thread, and the copies drift apart.                                                                             | A skill is published once, found by search in the portal, the app, and the CLI, and kept identical on every machine that installed it.                                                               |
| Every AI app stores them differently            | Nine apps read skills from two folders and MCP servers from eight settings files in JSON, JSONC, and TOML, each with its own spelling. Many users aren't developers. | The app and CLI write each AI app's own format in one transaction and record what they own.                                                                                                          |
| MCP servers run code with employees' access     | Nobody knows who runs what, and a bad one can't be recalled.                                                                                                         | Each MCP server version is placed in a trust tier, an admin approves the riskier ones before they reach everyone, each person approves what installs, and an owner can remove it from every machine. |
| API keys end up in config files                 | Keys get pasted into settings files that are then shared.                                                                                                            | Publishing refuses anything that looks like a credential, locally and again on the server. Internal remote servers sign in with the user's Windows or Entra identity, so there is no key.            |
| Nobody can see adoption                         | License counts show who has a seat, not who uses AI or which help is worth having.                                                                                   | Active users, installs per package and AI app, and real MCP tool-call counts, error rates, and latency.                                                                                              |

## Supported AI apps

| Tier      | App                              | Skills                                                                                                      | MCP servers                                                                                                                     |
| --------- | -------------------------------- | ----------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| 1         | Claude Desktop and Claude Cowork | Exported as a Cowork plugin `.zip` (`.claude-plugin/plugin.json` + `skills/`), from the portal, app, or CLI | `claude_desktop_config.json`, through `agent-plugins mcp-bridge`, which reaches remote servers and fills in `${VAR}` references |
| 1         | Cursor                           | `~/.agents/skills`                                                                                          | `~/.cursor/mcp.json`                                                                                                            |
| 1         | Grok Build                       | `~/.agents/skills`                                                                                          | `~/.grok/config.toml`                                                                                                           |
| 1         | GitHub Copilot                   | `~/.agents/skills`                                                                                          | `~/.copilot/mcp-config.json`, and the user `mcp.json` of each VS Code edition                                                   |
| Long tail | Claude Code                      | `~/.claude/skills`                                                                                          | `~/.claude.json`                                                                                                                |
| Long tail | OpenCode                         | `~/.agents/skills`                                                                                          | `~/.config/opencode/opencode.jsonc`                                                                                             |
| Long tail | pi                               | `~/.agents/skills`                                                                                          | None: pi doesn't use MCP servers                                                                                                |
| Long tail | Codex, and ChatGPT's Codex mode  | `~/.agents/skills`                                                                                          | `~/.codex/config.toml`                                                                                                          |

Tier 1 apps lead every list and compatibility matrix and are verified before each release. Long-tail apps keep working through the same adapters on a best-effort basis.

## How it works

```mermaid
---
config:
  flowchart:
    wrappingWidth: 400
---
flowchart TB
  accTitle: Agent Plugins components
  accDescr: The company runs one marketplace server container, which keeps its index in PostgreSQL, stores every published version in Artifact Keeper, and accepts Windows sign-in through Active Directory, Entra ID tokens from pipelines, and scoped team tokens. Windows PCs run the desktop app and CLI, which install skills and MCP settings into the AI apps there. Containers, sandbox VMs, and CI runners download the static Linux CLI from the server and sign in with a token. Dashed borders mark what a company usually runs already.

  subgraph infra["Company infrastructure"]
    db[("PostgreSQL<br/>index, teams, usage")]
    store[("Artifact Keeper<br/>every published version")]
    ad["Active Directory / Entra ID"]
    server["Marketplace server<br/>API, portal, validator,<br/>Linux CLI download"]
  end

  subgraph pc["Each employee's Windows PC"]
    browser["Web portal"]
    app["Desktop app and CLI"]
    ai["AI apps: Claude Desktop and Cowork,<br/>Cursor, Grok Build, GitHub Copilot, …"]
  end

  subgraph linux["Containers, sandbox VMs, CI, WSL"]
    cli["agent-plugins<br/>static Linux CLI"]
  end

  db <--> server
  store <--> server
  ad -.- server
  server <-->|"browse, publish,<br/>teams, admin"| browser
  server <-->|"catalog, archives,<br/>usage events"| app
  server <-->|"catalog, archives,<br/>publish-repo"| cli
  app -->|"skills and<br/>MCP settings"| ai

  classDef existing stroke-dasharray: 5 4
  class db,store,ad,ai existing
```

### Per-package delivery

Clients poll one lightweight document, `GET /api/v2/catalog`, every 15 minutes. It lists every skill, MCP server, and bundle the caller may see, with each package's live version, its `archiveDigest` (the SHA-256 of that version's zip), tags, MCP transport facts, provenance, install counts, starter kits, and a `revoked` list. Its `ETag` is the hash of exactly what the caller gets, so an unchanged catalog costs a `304`.

A client downloads a package only to install or update it: `GET /api/v2/packages/{ns}/{pkg}/versions/{ver}/archive` streams the immutable zip from Artifact Keeper with the digest as a strong `ETag` and immutable cache headers. The client checks the bytes against the digest before it writes anything.

### Always-in-sync managed skills

An installed skill is desired state. When someone edits a file inside a managed skill folder, the next sync puts the published version back, after copying the edited folder to `~/.agents/.agent-plugins-backups`. To change a skill, its owners publish a new version. A folder Agent Plugins did not install is never overwritten silently: installing over it needs an explicit replace, which backs it up first.

Installs are transactional. The app and CLI plan a package against every detected AI app, stage every file and settings change, write a recovery journal, and then apply them together; an error rolls the whole change back. Settings files are edited through their syntax tree, so other entries keep their order, formatting, and comments.

### MCP trust tiers

Every MCP server version falls into one tier, and a package with several servers takes the most restrictive one.

| Tier              | What it is                                                                                           | Admin review before it reaches people outside its team          | What the user approves                   |
| ----------------- | ---------------------------------------------------------------------------------------------------- | --------------------------------------------------------------- | ---------------------------------------- |
| `internal-remote` | A remote server on an HTTPS host the server lists in `Mcp:AllowedRemoteDomains`. Runs no local code. | None while `Mcp:AutoApproveInternalRemote` is on (the default). | The endpoint, and any variables it needs |
| `external-remote` | Any other remote server.                                                                             | Yes.                                                            | The endpoint                             |
| `local`           | A `stdio` server: a command run on the user's machine.                                               | Yes.                                                            | The exact command                        |

Approval belongs to a version, so while version 2 waits for review, version 1 stays live and installable. A later version that launches exactly what an approved one did keeps the approval.

### Containers and sandbox VMs

The server hosts the static Linux CLI at `/downloads/linux-x64/agent-plugins`, without sign-in. A `Dockerfile` or a VM boot script installs it with one `curl` and signs in with a read token that a team owner created:

```dockerfile
ARG AGENT_PLUGINS_MARKETPLACE_URL=https://marketplace.contoso.internal
RUN curl -fsSL -o /usr/local/bin/agent-plugins "$AGENT_PLUGINS_MARKETPLACE_URL/downloads/linux-x64/agent-plugins" \
 && chmod +x /usr/local/bin/agent-plugins
RUN --mount=type=secret,id=agent_plugins_token \
    AGENT_PLUGINS_TOKEN="$(cat /run/secrets/agent_plugins_token)" \
    agent-plugins export data-team/bot-kit@1.2.0 --out /opt/agent/plugins --json
```

`AGENT_PLUGINS_TOKEN` holds an `ap_read_…` token, optionally narrowed to one bundle, or an OIDC token (such as an Entra workload identity token) from an issuer the server trusts. Pinned versions keep an image reproducible. [The CLI reference](docs/cli.md#install-in-a-container) covers the rest.

## Guardrails

| Control                   | What it does                                                                                                                                                                                                                 |
| ------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Identity                  | People sign in with Windows (Kerberos). Pipelines sign in with an OIDC token from a trusted issuer or a scoped team token (`ap_pub_…`, `ap_read_…`, stored only as a SHA-256 hash). Every change is audited.                 |
| Team roles                | `Owner` manages members, AD/Entra group bindings, tokens, pipelines, and revocation. `Publisher` publishes, withdraws versions, manages bundles, and resolves feedback. `Member` sees and installs the team's private items. |
| Credential scan           | The CLI and the server refuse credential files, private keys, token-shaped strings, and literal secrets in an MCP server's settings.                                                                                         |
| One validator             | The CLI and the server check packages with the same Rust code; the server runs it once per upload.                                                                                                                           |
| MCP review                | Trust tiers and per-version approval, above.                                                                                                                                                                                 |
| Corporate sign-in for MCP | `mcp-bridge` attaches Windows Kerberos or an Entra token only to HTTPS hosts in the IT allowlist (`HKLM\Software\Policies\AgentPlugins\AllowedAuthDomains`), and never writes a secret into an AI app's config.              |
| Kill switch               | **Revoke** removes a package from every machine at its next sync. **Yank** withdraws one version. **Deprecate** hides a package from search and points to its replacement without breaking anyone.                           |
| Git ownership             | A package published from Git refuses edits from the portal (`409`) until an owner detaches it, so CI never overwrites a portal edit by surprise.                                                                             |
| Admin tools               | Block an account, purge a leaked version, hand a departed person's namespace to a colleague, and export the audit log.                                                                                                       |
| No package code runs      | Agent Plugins writes files and settings; it never runs package content. The AI app runs a skill's scripts or starts an MCP server. `mcp-bridge` is Agent Plugins' own signed binary forwarding JSON-RPC.                     |

## Telemetry

Clients report install, update, and uninstall events and a heartbeat with the AI apps present and the environment (`windows-vdi`, `wsl`, `linux-container`, plain `windows` or `linux`). `mcp-bridge` adds daily `mcp_usage` rollups per server, tool name, and calling AI app: call counts, error classes (`auth_401`, `forbidden_403`, `timeout`, `http_5xx`, `rpc_error`, `proxy_error`), and latency percentiles. Nothing captures prompts, tool arguments, tool output, code, or file paths.

The Admin page shows active users, installs, and the installed base of every package. The server also exports Prometheus metrics at `/metrics`: `agent_plugins_mcp_calls_total`, `agent_plugins_mcp_errors_total`, `agent_plugins_mcp_latency_ms`, `agent_plugins_installs_total`, and `agent_plugins_active_users`.

## What a rollout takes

| Piece           | Requirement                                                                                                                                                                 |
| --------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Server          | One container image (the .NET 10 API, the portal, the validator, and the Linux CLI) behind a TLS reverse proxy or ingress. Database migrations run when it starts.          |
| Database        | PostgreSQL 16.                                                                                                                                                              |
| Package storage | Artifact Keeper with a generic repository and one service account.                                                                                                          |
| Sign-in         | An Active Directory service account with an SPN and a keytab. Optionally Entra ID or GitHub as OIDC issuers for pipelines.                                                  |
| PCs             | Windows 10 or 11 with WebView2. A per-user NSIS installer and an MSI, both carrying `agent-plugins.exe` and a bundled `uv`. Registry policy points the fleet at the server. |

[Roll out Agent Plugins](docs/rollout.md) walks through it.

## Documentation

- [CLI reference](docs/cli.md): every command, the JSON envelope, exit codes, `doctor`, `mcp-bridge`, and installing in a container.
- [Publish from Git](docs/ci.md): repository layout, `agent-plugins.json`, tokens and OIDC publishers, and the pipeline templates in [`ci/`](ci/).
- [Roll out Agent Plugins](docs/rollout.md): the server, upgrading from V1, the Windows fleet, containers, telemetry, incidents, and backups.
- [Work on Agent Plugins](docs/development.md): the workspace, the verification loop, and the recurring changes.
- [`mcp-bridge` proposal](docs/mcp-bridge-proposal.md): why and how Claude Desktop and Cowork reach remote MCP servers.
- [V2 plan](V2_PLAN.md): the architecture and decisions behind this release.
- [`server/openapi.json`](server/openapi.json): the marketplace API, generated from the server. [`server/README.md`](server/README.md) and [`website/README.md`](website/README.md) cover the server and portal dev loops.

## Develop

The repository is one Cargo workspace (`crates/agent-plugins-core`, `crates/agent-plugins-env`, `crates/agent-plugins-cli`, and the Tauri app in `src-tauri`), the React window in `src/`, the Angular portal in `website/`, and the .NET server in `server/`.

```bash
pnpm install
pnpm tauri dev
```

[Work on Agent Plugins](docs/development.md) has the full verification loop and the rules for adapters, the executor, the IPC surface, and the server.

## License

[MIT](LICENSE).
