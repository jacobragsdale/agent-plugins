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
and never upload when the user only asked for a draft.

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

- Use `agent-plugins author init --kind skill <path> --json` (or `--kind mcp`) to create missing starter files without overwriting existing work, then fill in the empty fields.
- Read the offline schema (`agent-plugins author schema --json`) and approved systems/categories (`agent-plugins author taxonomy --json`).
- Keep portable instructions in `SKILL.md`, MCP connection settings in `<name>.json`, and discovery/review metadata in `discovery.yaml` (or `<name>.discovery.yaml`).
- Remove transcripts, personal data, credentials, machine paths, and one-off workarounds. Reference secrets with `${ENV_VAR}` only.
- Ask only about unresolved decisions that matter (owner namespace, personal vs shared audience, side effects).

### 3. Check locally (offline)

```sh
agent-plugins validate <path> --namespace <ns> --audience shared --json
```

- Use `--audience personal` only when the package will be private under the user's personal namespace ("just me").
- Fix every error it lists. Never bypass the secret scan.
- `capabilities` and `systems` are free-form IDs: when no approved one fits, write your own, such as `postgres`.
- If the user only asked for a draft, stop here and keep everything local.

### 4. Preview and approve

`--preview` uploads the files and returns a plan, without publishing. A request to
publish covers this upload; a request for a draft does not.

```sh
agent-plugins publish <path> --namespace <ns> --visibility private --preview --json
```

Show the user:
- Destination (`id`, `version`, or `metadataOnly: true` for listing-only edits)
- Effective readers (`effectiveReaders`) — note that team-private can be visible to an entire team; use the personal namespace with `--visibility private` for "just me"
- File diff (`files`), `sideEffects`, `contradictions`, review state (`approval`), and who controls the next edit (`nextEditControl`)
- The bound `planId` and `expiresAt`

**Then stop and wait for the user's answer, even when they already asked you to
publish.** Stop for good if the requested audience cannot be represented.

### 5. Release and report

Only in a later turn, after the user has seen that preview and approved it, apply
with `--if-plan`:

```sh
agent-plugins publish <path> --namespace <ns> --visibility private --if-plan <PLAN_ID> --yes --json
```

- Report the marketplace URL (`url`), `version`, `listingRevision`, `metadataOnly`, effective visibility, and whether an admin still has to approve its MCP servers (`approval` is `pending`).
- If the plan drifted or expired (exit 6), run `--preview --json` again for a fresh `planId` and re-confirm.
- If the request times out, check the recorded outcome before retrying:

```sh
agent-plugins publish-status <PLAN_ID> --json
```

## Git repositories and CI

A team repository keeps its packages in one folder, and a pipeline publishes them:

```text
azure-pipelines.yml                  from <marketplaceUrl>/ci/azure-pipelines.yml
plugins/skills/<name>/SKILL.md       and discovery.yaml beside it
plugins/mcp/<name>.json
```

Move skills that are already in the repository into that folder; don't leave a
second copy. Take `marketplaceUrl` from `agent-plugins whoami --json`, download the
pipeline from there instead of writing one, and change the values it marks `PORT:`.
Then check every package:

```sh
agent-plugins validate --repo <dir>/plugins --namespace <ns> --json
```

- Tell the user what a team owner does next in the portal: register the repository
  under the team's CI bindings, and store its token as the pipeline secret
  `AGENT_PLUGINS_TOKEN`.
- To hand an existing package over to the repository, an owner uses **Move to Git**
  on its page.
- Show the local diff before creating a remote or opening a pull request. The
  pipeline on the protected `main` branch previews and publishes; never publish a
  second copy from the desktop.

## Portal actions (lifecycle and access)

Sharing, withdrawing a version, moving a package to Git or detaching it, and a
team's CI repository bindings are in the marketplace web portal
(`agent-plugins show <ns>/<id> --json` prints the package URL).

## Rules

- Publish only under the user's personal namespace or a team listed in `whoami` `namespaces`.
- Never include `.env` files, private keys, tokens, raw AD group IDs, or personal transcripts.
- Never claim a release succeeded without checking the CLI JSON response.
