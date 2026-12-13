---
name: agent-plugins
description: Find, install, update, and troubleshoot skills, MCP servers, and bundles from the company marketplace with the agent-plugins CLI. Use when the user asks whether a skill or MCP server exists for a task, wants to search the marketplace, install or remove something by name, check what is installed, set up an MCP server's environment variables, or test why an MCP server does not connect.
---

# Agent Plugins CLI

`agent-plugins` is the company marketplace's headless command line. It installs
skills and MCP servers into every AI app on this machine (Claude Desktop and
Cowork, Cursor, Grok Build, GitHub Copilot, and others) in one transaction.
Authentication is the user's Windows logon, or `AGENT_PLUGINS_TOKEN` in
containers and CI.

## Find the command

Run `agent-plugins --version`. If it is not on PATH on Windows, use
`"%LOCALAPPDATA%\Agent Plugins\agent-plugins.exe"`.

Always pass `--json` and read the envelope: `{ "ok": true, "data": … }` or
`{ "ok": false, "error": { "code", "message", "hint", "details" } }`. Exit
codes: 0 ok, 1 internal, 2 usage, 3 approval required, 4 not found,
5 offline, 6 conflict, 7 auth, 8 validation. The CLI never waits for input
with `--json` or when it is not attached to a terminal: it fails and names
the flag it needs instead (`error.details.flag`).

## Set up discovery when asked

Run `agent-plugins onboard --json` and explain both choices. Keep the current
mode unless the user asks for a change. Use `preferences show` and
`preferences set --mode automatic|manual`. For exit 3 with a review URL, give
the person that link and wait for them to approve. Never approve it yourself.

For an explicitly enabled Automatic workflow, use `discover <topic words>`,
then `use <namespace/package/component> --selection <selection>`. Add
`--reference <listed-path>` only when needed. Send only short, nonsensitive
keywords. If blocked or empty, stop. Keep the user's pins and invocation choices.
Use existing approved connections only. For an explicit marketplace request
in either mode, use search and show below.

## Find something

```
agent-plugins search <words> [--kind skill|mcp|bundle] [--tag <t>] [--team <ns>] --json
agent-plugins show <ns>/<id> --json        # components, MCP spec, env status, compatibility
```

Summarize the best matches and say who published each one; prefer the
`official` namespace when several match. Deprecated packages are hidden; if the
user names one, `show` says what replaced it.

## Install, update, remove

```
agent-plugins install <ns>/<id>[@<version>] [--dry-run] --json
agent-plugins update <ns>/<id> --json      # or update --all --json
agent-plugins uninstall <ns>/<id> --json
agent-plugins list [--updates] --json
```

- Install only what the user asked for.
- `@<version>` pins that version until `update <ns>/<id>` releases it.
  `--target <app>` or `--exclude-app <app>` keeps an MCP server out of some
  apps (`agent-plugins agents --json` lists the app ids); skills go to every
  app.
- Skills install without further approval. An MCP server needs
  `--approve-mcp`. Remote MCP servers connect the user's AI apps to a URL; local
  (`stdio`) ones run a program on this PC. Describe which it is, from `show`,
  and get the user's explicit yes before adding the flag.
- If files Agent Plugins did not install are in the way (exit 6), ask before
  re-running with `--replace`, which backs them up first.
- Installed skills are kept exactly as published: edits inside them are backed
  up to `~/.agents/.agent-plugins-backups` and undone at the next sync. To
  change a skill, the owner publishes a new version.
- Tell the user which apps were configured and that a running app may need a
  restart.

## MCP server settings

```
agent-plugins mcp env <ns>/<id> --json      # which variables are set (never their values)
agent-plugins mcp env set <NAME> --prompt   # the user types the secret; never pass it yourself
agent-plugins mcp test <ns>/<id> --json     # runtime, env vars, and a real connection check
```

Never ask the user to paste a token into the chat, and never put a secret on a
command line. `mcp env set` reads the value from the terminal (`--prompt`) or
from standard input (`--from-stdin`), and refuses a value given as an
argument. `--prompt` needs a terminal: when you have none it exits 2, so ask
the user to run that command in their own terminal. `mcp test` exits 0 only
when the server connects.

## When something is wrong

`agent-plugins doctor --json` checks uv, the internal Python package index,
TLS and proxy settings, PATH, and the detected AI apps. `doctor --fix` repairs
what it can. If the user wants to tell a package's owners about a problem, use
the `feedback` skill.
