# Publishing with an agent, from a desktop or Git

**Design proposal.** The [CLI reference](cli.md) and [Git publishing guide](ci.md) describe what ships today. This plan builds on Agent Plugins at `cb68d0c`. New commands, fields and safeguards below are proposed.

A person should be able to tell Cursor “turn what we just did into a guide for the operations team.” The agent drafts a reusable skill, checks for overlap, tests the listing and shows exactly what the team would get. The person chooses the owner and audience, then approves a release or reviews a pull request. The same flow works for an MCP configuration or a package containing both.

**Keep one binary and two explicit publishing commands.** `agent-plugins publish` releases one directly managed package. `agent-plugins publish-repo` reconciles a Git source with a team namespace. Give them one implementation for staging, validation, preview and release. Running a command inside a Git checkout must never silently change who controls future edits. Keep the existing manifest and install model. Leave dotagents out of this work.

## What the agent-cli review changes

I reviewed `agent-cli` at `271c36f`, including `docs/explanation/design.md`, `docs/how-to/run-agent-trials.md`, the command registry, dispatch, output and effect handling. I tried search, help and recovery from a missing verb. For “find failed builds” it offered reads first. Given `ado run 8809` it suggested `ado run get 8809`. The help for that command showed the result fields and a usable example.

The design test here is whether an agent with **only the executable and a task** can find the safe next step. The publishing skill should improve the work it produces. Losing the skill should never leave it guessing how to publish safely.

| Lesson from agent-cli | Decision for Agent Plugins |
| --- | --- |
| Commands describe themselves | Keep the existing short verbs and Clap parser. Put a task index in `--help` for check, share, publish from Git and fix a listing. Keep `search` for packages and bare invocation for desktop setup. Add an effect, return shape and copyable example to each command's help. |
| Recovery is part of the interface | Generate help and hints from command definitions. Test every example, suggested flag and skill command against the parser. Prefer a read or local check on ambiguous input. A Git conflict should point to the owning source. Never suggest a forced publish. |
| Agents pay for every byte | One `validate --repo examples/hello --json` response was 3.3 KB, much of it per-agent compatibility. Add `--fields` with nested selection, warn on misspelled fields and show valid names. Offer a bounded summary plus `--output FILE` for a full redacted CI report. Keep counts, failures and truncation explicit. Never cut JSON mid-document or hide a pending approval. |
| Make effects enforceable | Route publishing through shared code that distinguishes local work, authenticated reads, preview uploads and writes. Set a request deadline. Test which requests each mode can send. Bind approval to the revision and bytes previewed, as `--if-rev` protects edits in agent-cli. |
| IDs flow between commands | Return canonical `namespace/package[/component]` IDs, source paths, version and URL. Accept those IDs in subsequent reads and dependency references. Avoid making an agent reconstruct an ID from a display name. |

Keep existing human output and the `--json` envelope. Preserve [exit codes](cli.md#error-codes-and-exit-codes), including 5 for offline and 6 for conflict. Send diagnostics to stderr and one JSON value to stdout. Add fields without breaking existing pipeline parsers. Start with a compact projection for the publishing skill. Measure output before imposing agent-cli's 12 KB limit on existing consumers. Share design conventions without a runtime dependency on agent-cli.

## The desktop path

Ship the [publishing skill](../marketplace/skills/publish/SKILL.md) with standard setup for explicit use, starting with Cursor. Rewrite it around the following steps. Replace stale instructions such as `withdraw` and `deprecate` with supported actions or portal links. Use the author's existing agent for drafting. No hosted model is needed.

1. **Find the right home.** For a publishing request, check `agent-plugins whoami --json` for the personal namespace and publishable `namespaces`. Team membership alone is insufficient. Search the caller's visible catalog and inspect close matches. Offer to update an existing package or propose a change to its owners. Follow a Git-managed package to its source.
2. **Draft locally.** Extract steps, assumptions, failure cases and sample prompts. Remove transcripts, private data, credentials, machine paths and one-off workarounds. Use environment references for secrets. Show any assumptions about ownership, access or writes. Ask only about unresolved decisions that matter.
3. **Check locally.** Stage in a clean folder, scan secrets, validate and inspect the exact file list. Run local fixtures. Obtain permission to send the candidate to the selected marketplace before remote preview. Keep a request for a draft entirely local.
4. **Preview and approve.** Show the destination, effective readers, file and metadata diff, side effects, version, review state and who controls the next edit. A team-private package can be visible to many people. Use the personal namespace with private visibility for “just me.” Stop if the requested audience cannot be represented.
5. **Release and report.** For a direct release, get approval for that preview. Return the URL, version, effective visibility and pending reviews. For Git, open a PR when authorized and let the protected merge trigger publication. Never publish a second copy from the desktop.

These commands already exist. The example assumes a publisher for `operations` who intends a team-private release.

```sh
agent-plugins whoami --json
agent-plugins search "overnight processing" --json
agent-plugins validate skills/overnight --namespace operations --json
```

Both publish commands **upload files even with `--dry-run`**. They check server state without making a release. After local review and permission to upload, the agent can request a preview.

```sh
agent-plugins publish skills/overnight --namespace operations --visibility private --dry-run --json
```

Today an approved direct publish replaces `--dry-run` with `--yes` for noninteractive use. Add a server-issued `planId` to previews and require `--if-plan ID` in the new agent flow. Bind it to the actor, destination, access, source, input digests, live revisions and policy. Recheck those conditions at release. Expiry or drift requires a fresh preview and approval. `--yes` acknowledges the prompt. The server still checks the caller's rights.

The portal is for discovery, review, access controls and editing directly managed items. Offer “Copy prompt for Cursor” and “Edit in Git” where appropriate. Keep existing upload compatibility. Link each Git-managed listing to the exact source revision and to the branch for proposed edits.

## What the CLI should teach

Keep `validate` as the offline entry point for a folder, MCP file or repository. Add the following small surface as tasks require it.

| Proposed command | Contract |
| --- | --- |
| `agent-plugins author init --kind skill skills/overnight` | Write missing starter files and list them. Support `mcp` and `repo` too. Never overwrite work, create a remote or grant access. |
| `agent-plugins author schema --json` | Return the versioned schema, requirements by audience, allowed values and examples from the shared Rust types. Works offline. |
| `agent-plugins author taxonomy --json` | Read approved system IDs, aliases, capabilities and roles with a revision. Allow an exported snapshot for offline CI. |
| `agent-plugins validate --repo plugins --audience shared --json` | Include normalized metadata, staged files, missing fields, warnings and proposed fixes. This covers inspection without a second verb. The audience selects local checks only. |
| `agent-plugins discovery test skills/overnight --json` | Score local fixtures offline. With explicit `--live`, compare the draft against the caller's visible catalog without publishing. Describe what leaves the machine in help. |

A proposed validation failure (exit 8) gives the agent a precise edit and a way to check it.

```json
{
  "ok": false,
  "error": {
    "code": "validation",
    "message": "Shared skills need two distinct requests this skill should decline.",
    "hint": "Add one more near miss, then run agent-plugins validate skills/overnight --audience shared --json",
    "details": {
      "path": "skills/overnight/discovery.yaml",
      "field": "discovery.negativeExamples",
      "required": 2,
      "found": 1
    }
  }
}
```

## Metadata that earns its place

Keep portable instructions in `SKILL.md` and connection settings in the closed MCP JSON format. Add a versioned listing file alongside each component. Use `discovery.yaml` beside a skill and `mcp/warehouse.discovery.yaml` beside `mcp/warehouse.json`. YAML avoids the existing `mcp/*.json` package scan. For a document with several servers, key entries by server ID and reject unknown or duplicate IDs. A bundle keeps each component's behavior and rolls up the most consequential effects for review.

Proposed skill example

```yaml
version: 1
summary: Trace an overnight processing failure to the failed step and its owner.
category: operations
capabilities: [diagnose-job-failure, locate-owner]
systems: [batch-processing]
audience:
  roles: [on-call-engineer, support-analyst]
discovery:
  aliases: [nightly batch, overnight jobs]
  examples:
    - Which step broke last night's processing?
    - Who owns the failed settlement job?
    - Why didn't the overnight load finish?
  negativeExamples:
    - Restart the overnight load.
    - Change the settlement schedule.
  prerequisites: [Read access to job history]
dependencies:
  required: [operations/tools/job-status]
  optional: []
behavior:
  sideEffects: [read]
  invocation: manual
```

| Effective reach | Minimum for new or changed listings |
| --- | --- |
| Personal, visible only to the author | Name, description, declared side effects (including unknown), manual invocation by default for skills. Keep discovery fields optional. |
| Shared, including team-private and individual shares | Add summary, category, capabilities, audience, applicable systems, prerequisites, explicit dependency lists (empty is valid), three distinct realistic examples and two plausible near misses. Explain any unknown effects in review. |
| Official or promoted | Meet the shared rules, resolve unknown effects, pass independent discovery cases and record a review by an authorized person. Retain per-version MCP approval. |

Use the same discovery requirements for skills and MCP. Use a small vocabulary for effects such as `read`, `write`, `delete`, `execute` and `unknown`. For MCP, derive transport, host, auth and environment variable names from the document. Omit skill invocation settings. Distinguish what an author **declares**, what inspection **observes** and what a reviewer **approves**. A read-only claim cannot constrain what an endpoint does. Flag contradictory facts. Keep evidence, reviewer, revision and expiry in server records. Neither examples nor dependency references trigger execution, installation or access grants.

- Extend the [shared inspector](../crates/agent-plugins-package/src/inspection.rs) and [server facts](../server/src/facts.rs). Import existing frontmatter tags, aliases, examples, negative examples and `dependsOnMcp` as defaults. Explicit sidecar fields win, including empty lists. Warn on disagreement. Preserve existing limits for imported fields. Validate lengths, IDs, duplicates and conflicting examples. Require a schema version and point at unknown keys.
- Validate all metadata as untrusted data and scan it before transfer. Exclude the listing from installed files and prompt context. The server repeats checks and resolves references under the caller's permissions. Report unavailable dependencies without revealing hidden packages. A local check can report unresolved references as pending.
- Start with warnings and an agent-assisted backfill. Preserve existing releases and installs. Enforce the floor server-side on new releases, listing edits and any access change that widens reach, including sharing a personal item. A publisher cannot bypass it by labelling a package personal.

### AD, trust and user control

Keep four questions separate.

| Question | Authority |
| --- | --- |
| Who can maintain it? | Namespace roles and the package's source binding |
| Who can see or use it? | Marketplace access rules and the target system's own authorization |
| Who might find it useful? | Declared tasks, roles, system IDs and, optionally, a weak server-side relevance signal |
| Who has vouched for it? | Explicit review, endorsement and official status, each with its own scope |

Maintain a curated server directory mapping stable system IDs to aliases, owning teams and approved AD/Entra group IDs. Agents can suggest system IDs. Keep raw group names, memberships and targeting rules out of packages, prompts and CI reports. Apply access checks before ranking. An inferred match never changes permissions or proves someone has access to a system.

[Current verification](../server/src/access/mod.rs) treats a team with any group binding as verified. Expose that fact as “directory linked” and introduce an independent admin verification record before using trust to recommend packages. Keep directory-based ranking off during the pilot.

Use the [same ranker](../crates/agent-plugins-package/src/search.rs) for local tests, CLI, MCP and the portal. Start by matching aliases, capabilities and system IDs. Reserve example prompts for evaluation so the test cannot pass by matching its own input verbatim. Show the winning component, matched terms, closest alternative and whether the engine would abstain. In live tests, substitute the candidate for its current revision in memory and keep draft prompts out of telemetry.

Start with explicit search and manual invocation. Keep install, automatic suggestions, reading a skill through MCP and permission to invoke it separate. Gate proactive search separately and require an explicit user request before `read_skill` loads instructions. Treat a publisher’s invocation preference as a suggestion. Only the user can opt into automatic use. Honor user overrides on update. Show Cursor users which controls their agent can enforce and how to check availability. Avoid blanket restart instructions. Defer automatic suggestions until users opt in and independent tests demonstrate acceptable precision.

## Git and CI/CD

### One source per package

For “create a repo for our team's tools,” scaffold a dedicated repo or a `plugins/` subtree in an existing app repo. Generate a short `AGENTS.md` with validation and PR instructions, a manifest, sanitized fixtures and the team's pipeline template. Show the user the local diff before creating a remote, pushing or configuring CI.

```text
repo/
  AGENTS.md
  azure-pipelines.yml
  evals/overnight.yaml
  plugins/
    agent-plugins.json
    skills/overnight/SKILL.md
    skills/overnight/discovery.yaml
    mcp/warehouse.json
    mcp/warehouse.discovery.yaml
```

Run both commands against the same root, here `plugins/`. Use the existing [v2 manifest](ci.md#agent-pluginsjson) by default. Declare stable package and component IDs. Group components that must ship together, and give independently updated tools separate packages. Keep implicit discovery for simple repos. Require an explicit package list before allowing pruning. A branch, directory rename or changed display name should never silently transfer control of a package.

For a new source, a team owner registers the pipeline identity, namespace, repository, protected ref and source root once in CI settings. Show a preview of the packages and default readers. Default new team items to team-private and retain existing visibility on updates. Keep one namespace per binding. Teams can share a repo by registering disjoint roots and running one job per root. A publisher credential for one root must never be able to prune another.

Today the first repo publish can take over a direct package. Replace that behavior with owner-approved adoption. Preview the diff against the current release, bind the namespace and package IDs to a trusted repository, ref and source root, and preserve history, access and installs. Reject another source on collision. Return a conflict and source link for direct writes to Git-managed items. Keep **Detach from Git** owner-only and audited. Invalidate outstanding previews and prevent the old pipeline from reclaiming the package. Require approval to move or rebind a source.

### From PR to release

The following invocations work with today's binary. They assume a dedicated, reviewed source folder. The narrower upload and source binding checks below are planned. Update the [Azure Pipelines](../ci/azure-pipelines.yml) template first, then the [other templates](../ci/). Pin and verify the same CLI release used to author the package. A CI job needs neither desktop setup nor a model.

**Untrusted PR job** — use a clean checkout, no marketplace credentials and no access to the release environment. Run the offline check and fixture tests. Publish a sanitized check report to the PR. Configure the repository to require this check before merge.

```sh
agent-plugins validate --repo plugins --namespace operations --json
```

**Protected main job** — validate the merged commit again. Use a trusted pipeline definition, a clean checkout of that commit and an isolated release step. Prefer short-lived OIDC with a narrowly scoped publisher binding. The existing fallback is an expiring namespace-scoped publish token supplied through `AGENT_PLUGINS_TOKEN`. Add a binding restriction to tokens before using that fallback for isolated roots. Set `AGENT_PLUGINS_MARKETPLACE_URL` in trusted configuration. Never execute package content with credentials present.

```sh
set -eu
agent-plugins validate --repo plugins --namespace operations --json
agent-plugins publish-repo plugins --namespace operations --dry-run --json
agent-plugins publish-repo plugins --namespace operations --json
```

A reviewed merge authorizes ordinary releases within the approved binding. CI runs unattended and `publish-repo` has no `--yes` flag. In the proposed flow pass the preview's `planId` to the final command with `--if-plan`. Require separate owner approval for adoption, access expansion and archival. Keep permission and destination settings outside PR-controlled metadata.

### Make retries and removals predictable

1. **Stage once.** The [CLI archiver](../crates/agent-plugins-cli/src/commands/author.rs) currently walks the working folder even with a manifest. Until that changes, use a dedicated clean source root. Build a deterministic archive from declared component inputs, manifest and listing files. In CI use only contents of the reviewed commit. Reject unsafe paths and unexpected inputs inside component folders. Keep fixtures, pipeline files and unrelated code outside the upload. Scan the exact bytes locally, preview and apply those same bytes, then reconstruct and validate the inventory on the server.
2. **Prove origin.** Record canonical repo identity, ref, commit, source root, package paths, run URL and publisher. Treat `--source-*` arguments as provenance claims. Check trusted workload claims where available. If the issuer cannot prove the commit, record the distinction and enforce the protected checkout in CI. Serialize releases per binding, check the branch head before apply and reject a stale plan if a newer run wins.
3. **Compare two digests.** Hash installed content separately from normalized discovery metadata. Identical inputs are a no-op. A listing-only change creates an audited listing revision, reindexes search and rechecks affected reviews without reinstalling. A runtime change starts at `1.0.0` or takes the next unused patch, with the appropriate fresh approvals. Include both digests in [repo preflight](../server/src/publish/repo.rs) before the current unchanged-version shortcut. Record both revisions in the release report.
4. **Preflight the entire set.** Any validation or policy failure stops all writes. Apply can still partially succeed. Return nonzero and report each published, unchanged, metadata-only, failed or skipped package, plus removed IDs, in the job summary and JSON error details. Fix the CLI's current “nothing was published” message for partial failures. On timeout, offer a read-only status lookup by plan ID in the error hint. Repeating the same request returns its recorded result. A fresh plan for the same commit retries only outstanding differences.
5. **Leave missing packages live.** Report removals by default. Restrict explicit `--prune` to a complete, reviewed manifest for that exact binding. Require the approved removal list to match. Skip archival on empty discovery, partial runs, conflicts or any apply failure. Today's pruning guard checks preflight alone. Archival withdraws versions. Revocation remains a distinct incident action. To roll back Git content, revert the change in Git and release the restored content as a new version.

## Delivery and evidence

| Order | Deliverable | Acceptance check |
| --- | --- | --- |
| 1 | CLI help, effect descriptions, actionable errors, example tests and corrected publishing skill | A fresh Cursor agent finds local validation from help alone. A draft never uploads. All documented commands parse. |
| 2 | Shared metadata parser, offline schema, scaffold, warnings and server checks | Desktop and CI produce identical facts for identical inputs. Legacy packages still install. Sharing a thin personal listing identifies the missing fields. |
| 3 | Narrow uploads, bound previews, adoption, release reports and pipeline templates | Exercise a mixed repo, a credential-free PR, a stale merge, replay after timeout, a listing-only edit, partial failure with prune, source collision and detach. Verify the exact archive contents and resulting catalog state. |
| 4 | Portal review, explicit discovery testing and manual invocation controls | A user can inspect why a result matched, decline it and keep that preference after an update. Hidden packages never surface. |

Run two separate evaluations. For CLI usability, borrow agent-cli's blind trials. Give agents an executable and a task, then repeat with the publishing skill. Include “keep this just for me,” “share with my team,” “update this Git-owned guide” and “explain a failed release.” Check correctness and unintended effects first, then calls, retries and bytes read. Turn misses into parser, hint or workflow regression tests.

For discovery, use authored examples for fast feedback and a separate reviewer-owned set of realistic requests, near misses and queries with no good result. Compare against today's search on the same authorized catalog. Track first-result precision, missed useful results and correct abstentions separately for skills and MCP. Inspect false positives before setting a pilot threshold. Passing an author's own examples never enables automatic use.
