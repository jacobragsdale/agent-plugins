---
name: publish
description: Draft, validate, preview, and publish a skill, MCP server configuration, or team repository to the company marketplace with the agent-plugins CLI. Use only when the user explicitly asks to turn work into a skill, share a guide or MCP server, update a published package, or set up Git publishing.
disable-model-invocation: true
---

# Publish to the marketplace

`agent-plugins` is the single binary for authoring and publishing skills, MCP
servers, and team repositories. Two explicit publishing commands exist:

- `agent-plugins publish` releases one directly managed package.
- `agent-plugins publish-repo` reconciles a Git source with a team namespace (usually run by CI on `main`).

Never silently transfer control between direct publishing and Git publishing,
and never upload a draft without the user's permission.

## Find the command

Run `agent-plugins --version`. If it is not on PATH:

- Windows: `"%LOCALAPPDATA%\agent-plugins\bin\agent-plugins.exe"`
- Linux / WSL: `~/.local/share/agent-plugins/bin/agent-plugins`

Pass `--json` and `--fields` to keep responses compact.

## Desktop publishing steps

### 1. Find the right home

Check who the caller can publish as and whether a similar package already exists:

```sh
agent-plugins whoami --json
agent-plugins search "<topic>" --json
```

- Check `namespaces` in `whoami` (team membership alone is not enough to publish).
- Inspect close matches with `agent-plugins show <ns>/<id> --json`.
- If a matching package already exists, offer to update it or suggest a change to its owners instead of publishing a duplicate.
- If `managedByGit` is `true`, follow `provenance.sourceRepoUrl` / `sourceBranch` and edit it through Git instead of publishing directly from the desktop.

### 2. Draft locally

Draft or update the files locally without contacting the marketplace:

- Use `agent-plugins author init --kind skill <path> --json` (or `--kind mcp` / `--kind repo`) to create missing starter files without overwriting existing work.
- Read the offline schema (`agent-plugins author schema --json`) and approved systems/categories (`agent-plugins author taxonomy --json`).
- Keep portable instructions in `SKILL.md`, MCP connection settings in `<name>.json`, and discovery/review metadata in `discovery.yaml` (or `<name>.discovery.yaml`).
- Remove transcripts, personal data, credentials, machine paths, and one-off workarounds. Reference secrets with `${ENV_VAR}` only.
- Ask only about unresolved decisions that matter (owner namespace, personal vs shared audience, side effects).

### 3. Check locally (offline)

Validate and run local discovery fixtures before uploading anything:

```sh
agent-plugins validate <path> --namespace <ns> --audience shared --json
agent-plugins discovery test <path> --json
```

- Use `--audience personal` only when the package will be private under the user's personal namespace ("just me").
- Inspect `stagedFiles`, `installedFiles`, `rolledUpSideEffects`, `contradictions`, `warnings`, and `proposedFixes`.
- Fix every validation error or secret finding locally. Never bypass the secret scan.
- Optional: with the user's permission, run `agent-plugins discovery test <path> --live --json` to compare the draft in memory against their visible catalog (never publishes or logs draft prompts).
- If the user only asked for a draft, stop here and keep everything local.

### 4. Preview and approve

**`--dry-run` uploads files** to check server state without publishing. Obtain
permission to send the candidate to the marketplace first, then run:

```sh
agent-plugins publish <path> --namespace <ns> --visibility private --dry-run --json
```

Show the user:
- Destination (`id`, `version`, or `metadataOnly: true` for listing-only edits)
- Effective readers (`effectiveReaders`) — note that team-private can be visible to an entire team; use the personal namespace with `--visibility private` for "just me"
- File diff (`files`), `sideEffects`, `contradictions`, review state (`approval`), and who controls the next edit (`nextEditControl`)
- The bound `planId` and `expiresAt`

Stop if the requested audience cannot be represented.

### 5. Release and report

Only after the user explicitly approves that preview, apply with `--if-plan`:

```sh
agent-plugins publish <path> --namespace <ns> --visibility private --if-plan <PLAN_ID> --yes --json
```

- Report the marketplace URL (`url`), `version`, `listingRevision`, `metadataOnly`, effective visibility, and whether an admin still has to approve its MCP servers (`approval` is `pending`).
- If the plan drifted or expired (exit 6), run `--dry-run --json` again for a fresh `planId` and re-confirm.
- If the request times out, check the recorded outcome before retrying:

```sh
agent-plugins publish-status <PLAN_ID> --json
```

## Git repositories and CI

For a team repository, scaffold with `agent-plugins author init --kind repo <dir> --namespace <ns> --json`, check locally with:

```sh
agent-plugins validate --repo <dir> --namespace <ns> --audience shared --json
```

Show the local diff before creating a remote or opening a pull request. Let the
protected `main` branch pipeline run `publish-repo --dry-run` and
`publish-repo --if-plan <PLAN_ID>`. Never publish a second copy from the desktop.

## Portal actions (lifecycle and access)

Manage package visibility/sharing, version withdrawal (yank), deprecation, Git
adoption, Detach from Git, and team CI repository bindings in the marketplace
web portal (`agent-plugins show <ns>/<id> --json` prints the package URL).

## Rules

- Publish only under the user's personal namespace or a team listed in `whoami` `namespaces`.
- Never include `.env` files, private keys, tokens, raw AD group IDs, or personal transcripts.
- Never claim a release succeeded without checking the CLI JSON response.
