---
name: agent-plugins
description: Find, install, update, and troubleshoot skills, MCP servers, and bundles from the company marketplace with the agent-plugins CLI. Use when the user asks whether a skill or MCP server exists for a task, wants to search the marketplace, install or remove something by name, check what is installed, set up an MCP server's environment variables, or test why an MCP server does not connect.
---

# Agent Plugins CLI

`agent-plugins` is the company marketplace's headless command line. It installs
skills and MCP servers into detected AI agents on this machine (Cursor, Claude
Desktop and Cowork, Grok Build, GitHub Copilot, Claude Code, Codex, OpenCode)
in one transaction. Authentication is the user's Windows logon, or
`AGENT_PLUGINS_TOKEN` in containers and CI.

## Find the command

Run `agent-plugins --version`. If it is not on PATH on Windows, use
`"%LOCALAPPDATA%\Agent Plugins\agent-plugins.exe"`.

Always pass `--json` (and optionally `--fields`) and read the envelope:
`{ "ok": true, "data": … }` or `{ "ok": false, "error": { "code", "message", "hint", "details" } }`.
Exit codes: 0 ok, 1 internal, 2 usage, 3 approval required, 4 not found,
5 offline, 6 conflict, 7 auth, 8 validation. The CLI never waits for input
with `--json` or when it is not attached to a terminal: it fails and names
the flag it needs instead (`error.details.flag`).

## Find something

```sh
agent-plugins search "<words>" --kind skill --json
agent-plugins show <ns>/<id> --json
```

Summarize the best matches, who published each one, its `qualityTier` /
`teamVerified` status, and why it matched (`reason`, `matchedTerms`). Prefer
the `official` namespace or admin-verified teams when several match.

## Install, update, remove

```sh
agent-plugins install <ns>/<id> --dry-run --json
agent-plugins install <ns>/<id> --json
agent-plugins update <ns>/<id> --json
agent-plugins update --all --json
agent-plugins uninstall <ns>/<id> --json
agent-plugins list --updates --json
```

- Install only what the user asked for.
- `@<version>` pins that version until `update <ns>/<id>` releases it.
  `--target <agent>` or `--exclude-app <agent>` keeps an MCP server out of some
  agents (`agent-plugins agents --json` lists the agent ids).
- Newly installed skills default to **manual invocation** so they only run when
  asked by name. Users can opt into automatic invocation per skill with
  `agent-plugins config invocation <ns>/<id> --auto --json` (or `--manual`);
  their override is preserved across package updates.
- Proactive suggestions are off by default. Users can toggle them with
  `agent-plugins config suggestions --on --json` or `--off`, and permanently
  decline an irrelevant package with `agent-plugins config decline <ns>/<id> --json`
  (or `--undo` to restore).
- An MCP server needs `--approve-mcp`. Describe its transport, endpoint/command,
  and declared side effects from `show` and get the user's explicit yes first.
- If unmanaged files are in the way (exit 6), ask before re-running with `--replace`.
- Check agent-specific availability (for Cursor, verify in Cursor Settings -> Tools & MCP / Skills) rather than assuming a full restart is always required.

## MCP server settings

```sh
agent-plugins mcp env <ns>/<id> --json
agent-plugins mcp env set <NAME> --prompt
agent-plugins mcp test <ns>/<id> --json
```

Never ask the user to paste a token into chat, and never put a secret on a
command line. `mcp env set` reads values via `--prompt` or `--from-stdin`.

## Authoring and publishing

Use the explicit `publish` skill or run `agent-plugins --help` for the task
index (`validate`, `author init`, `author schema`, `author taxonomy`,
`discovery test`, `publish`, `publish-repo`, `publish-status`).

## When something is wrong

`agent-plugins doctor --json` checks uv, the internal Python package index,
TLS and proxy settings, PATH, and the detected AI agents. `doctor --fix` repairs
what it can.
