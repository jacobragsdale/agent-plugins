---
name: agent-plugins
description: Find skills, MCP servers, and bundles in the company marketplace, and manage the ones installed on this computer. Use when the user asks to find or install a plugin or skill, check what is installed or out of date, make an installed skill run on its own or only when named, fix an MCP server that is unauthorized or missing its token, or debug agent-plugins.
---

# Agent Plugins CLI

`agent-plugins` is the company marketplace's headless command line. Authentication
uses the user's Windows sign-in (Kerberos/Entra), or `AGENT_PLUGINS_TOKEN` in
WSL, containers, and CI.

## Find the command

Run `agent-plugins --version`. If it is not on PATH:

- Windows: `"%LOCALAPPDATA%\agent-plugins\bin\agent-plugins.exe"`
- Linux / WSL: `~/.local/share/agent-plugins/bin/agent-plugins`

Always pass `--json` (and optionally `--fields`) and read the envelope:
`{ "ok": true, "data": … }` or `{ "ok": false, "error": { "code", "message", "hint", "details" } }`.
Exit codes: 0 ok, 1 internal, 2 usage, 3 approval required, 4 not found,
5 offline, 6 conflict, 7 auth, 8 validation.

## Find and inspect plugins

```sh
agent-plugins search "<words>" --kind skill --json
agent-plugins show <ns>/<id> --json
```

- **Do not run `install`, `update`, or `uninstall` on the user's behalf.**
  Installing, updating, and removing plugins happens in the marketplace web
  portal so the user can review permissions and confirm in one click.
- Summarize the best matches, who published each one, its `qualityTier` /
  `teamVerified` status, and why it matched (`reason`, `matchedTerms`). Prefer
  the `official` namespace or admin-verified teams when several match.
- Always return the clickable `marketplaceUrl` from `search` or `show`
  (`https://.../p/<ns>/<id>` or `https://.../bundles/<ns>/<id>`) so the user
  can open it and click **Install**.

## Check installed plugins and local settings

Never edit an installed skill's files: the next sync restores them. Use the commands below.

```sh
agent-plugins list --json
agent-plugins list --updates --json
agent-plugins agents --json
agent-plugins sync --json
agent-plugins config invocation <ns>/<id> --auto --json
agent-plugins config invocation <ns>/<id> --manual --json
agent-plugins config decline <ns>/<id> --json
agent-plugins config decline <ns>/<id> --undo --json
```

- Newly installed skills default to **manual invocation** so they only run when
  asked by name. Users can opt into automatic invocation per skill with
  `agent-plugins config invocation <ns>/<id> --auto --json` (or `--manual`);
  their override is preserved across package updates.
- Hide an irrelevant package from future search results with
  `agent-plugins config decline <ns>/<id> --json` (or restore with `--undo`).
- Check agent-specific availability (for Cursor, verify in Cursor Settings ->
  Tools & MCP / Skills) rather than assuming a full restart is always required.

## MCP server settings

```sh
agent-plugins mcp env <ns>/<id> --json
```

- Every MCP server here is remote, and your agent connects to it directly. If it
  asks for a sign-in, complete it in the agent (for Cursor: Settings -> Tools &
  MCP).
- Never ask the user to paste a token or secret into chat, and never put a
  secret value on a command line.
- On Windows, `agent-plugins mcp env set <NAME> --prompt` saves a variable. It
  requires a real interactive terminal and fails when run inside an agent shell.
  Give the user `agent-plugins mcp env set <NAME> --prompt` to run in their own
  terminal, or the `agent-plugins://configure/<ns>/<id>` link to set variables
  in the local helper window. Then reopen the agent.
- On Linux and WSL nothing is saved: `howToSet` says what to export in the shell
  profile that starts the agent.

## Troubleshooting

```sh
agent-plugins doctor --json
agent-plugins whoami --json
```

- Start with `agent-plugins doctor --json` for network, proxy, TLS certificate,
  clock skew, sign-in, PATH, or detected-agent issues. Read each check's
  `status`, `cause`, `message`, and `hint`, and guide the user through the
  suggested fix.
- Run `agent-plugins whoami --json` to confirm the active marketplace account,
  teams, and publishable namespaces.
- If one MCP server fails, check its variables with
  `agent-plugins mcp env <ns>/<id> --json`, then the agent's own MCP status.

## Authoring and publishing

Use the explicit `/publish` skill or run `agent-plugins --help` for the task
index (`validate`, `author init`, `author schema`, `author taxonomy`,
`publish`, `publish-repo`, `publish-status`).
