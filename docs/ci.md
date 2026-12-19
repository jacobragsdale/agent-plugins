# Publish from Git

A team that keeps its skills and MCP servers in a Git repository lets its pipeline publish them. Every pull request runs `agent-plugins validate --repo plugins --namespace <team> --audience shared --json` with **no credentials**. Every merge to `main` validates again, runs `agent-plugins publish-repo plugins --namespace <team> --source-root plugins --dry-run --json` to obtain a bound `planId`, and applies it with `--if-plan "$PLAN_ID"`. It works the same on Azure Pipelines, GitHub Actions, GitLab CI, Jenkins, or any runner that can execute a Linux binary.

## Listing metadata (`discovery.yaml`)

Keep portable instructions in `SKILL.md` and connection settings in the closed MCP JSON format, and put discovery and review metadata in a versioned sidecar file alongside each component:

- Skills: `discovery.yaml` next to `SKILL.md`
- MCP documents: `<name>.discovery.yaml` next to `<name>.json` (e.g., `mcp/warehouse.discovery.yaml` next to `mcp/warehouse.json`; multi-server documents key entries under `servers.<server-id>`)

[`schemas/v2/discovery.schema.json`](../schemas/v2/discovery.schema.json) and `agent-plugins author schema --json` are generated from the shared Rust types in `crates/agent-plugins-package/src/listing.rs`. Sidecar listing files are **never** copied into installed skill folders or agent prompt context.

```yaml
version: 1
summary: Investigate a failed overnight processing run and identify the responsible team.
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

Existing `SKILL.md` frontmatter `metadata` fields (`tags`, `aliases`, `examples`, `negativeExamples`, `dependsOnMcp`) are imported as defaults; explicit sidecar fields win and disagreements produce warnings. Skills default to manual invocation (`disable-model-invocation: true`) until a user explicitly opts into automatic use.

## Choose who owns a package

Every package has one source of truth, so CI never silently overwrites a direct package and direct publishes never overwrite Git-managed packages.

| Mode               | Where it changes                                                                                                                                          | Versions                                                                         |
| ------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------- |
| **Directly managed** | The web portal or `agent-plugins publish`. Team publishers edit it directly; anyone else sends feedback. | The server takes the next patch unless the publisher names a version (or updates `listingRevision` only on `discovery.yaml`-only changes). |
| **Git-managed**    | The bound repository. The package page shows **Edit in Git** (branch link) and **View exact revision** (commit link), and direct publishes are refused with `409` pointing to the owning source. | The server takes the next patch when installed content changes, or increments `listingRevision` (`metadata-only`) when only `discovery.yaml` changes. |

- **Repository bindings**: A team owner registers each trusted `(repoUrl, protectedRef, sourceRoot)` binding once in the team's **Git & CI Bindings** tab (`POST /api/v2/teams/{ns}/bindings`). New items default to team-private. Multiple teams can share one monorepo by registering disjoint source roots (overlapping roots return `409`), and publish tokens can be pinned to a specific `bindingId` so one root's credential can never publish or prune another.
- **Owner-approved adoption (no silent takeover)**: `publish-repo` refuses to hijack an existing directly managed or previously detached package. A team owner approves adoption explicitly (`POST /api/v2/packages/{ns}/{pkg}/adopt-git`), preserving history, access rules, and installs. Collisions from another repository or binding are rejected with `409`.
- **Audited Detach from Git**: To hand a package back to direct editing, an owner runs **Detach from Git** on the package page (`POST /api/v2/packages/{ns}/{pkg}/detach-git`), which invalidates outstanding CI plans and prevents the old pipeline from silently reclaiming it.

## Lay out the repository

`publish-repo` finds packages in one of two ways.

**With an `agent-plugins.json` at the root**, it publishes exactly the packages the manifest declares and nothing else. Use a manifest to put a skill and the MCP server it needs into one package, to group several skills, or to name packages yourself. See [`agent-plugins.json`](#agent-pluginsjson).

**Without one**, it publishes:

- **Every folder that holds a `SKILL.md`**, as its own package named after the `name:` in its frontmatter. It searches every folder, including `.claude/skills`, `.github/skills`, and `.agents/skills`, and skips tool leftovers (`.git`, `node_modules`, `.venv`, `venv`, `__pycache__`, `.pytest_cache`, `.mypy_cache`, `.ruff_cache`, `.idea`, `.hg`, `.svn`, `.DS_Store`, `Thumbs.db`, `desktop.ini`). A skill's own subfolders belong to it, so `examples/` inside a skill is never a second skill. `skill.md` and Notepad's `SKILL.md.txt` count too.
- **Every MCP document**: each `*.json` directly inside a folder named `mcp`, and each `*.mcp.json` anywhere, outside skill folders, hidden folders, and `node_modules`. The package ID is the file name: `mcp/warehouse.json` and `warehouse.mcp.json` both publish `warehouse`.

```text
skills-repo/
├── skills/
│   ├── review/
│   │   ├── SKILL.md          → package review
│   │   └── checklist.md
│   └── sql-style/
│       └── SKILL.md          → package sql-style
└── mcp/
    └── warehouse.json        → package warehouse
```

A `<team>-` prefix on a skill's name is dropped, because installed skills are already named `<team>-<skill>`. Two packages with the same ID, a `SKILL.md` whose frontmatter doesn't parse, or an MCP file name that isn't lowercase letters, digits, and hyphens fails the run and names the folder.

### `SKILL.md`

```markdown
---
name: review
description: Reviews a change against the team checklist before it is submitted.
metadata:
  tags: [review, checklist]
---

Follow the checklist in checklist.md.
```

| Field                      | Rules                                                                                                                               |
| -------------------------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| `name`                     | Required. 1–64 lowercase ASCII letters, digits, or single hyphens. Windows device names such as `con` are refused.                  |
| `description`              | Required, at most 1,024 characters. Agents choose skills by it, so say when to use the skill.                                       |
| `disable-model-invocation` | Optional boolean. `true` means the skill runs only when asked.                                                                      |
| `tags` or `metadata.tags`  | Optional. A list or a comma-separated string; lowercased and merged into the package's tags, so CI-published skills rank in search. |
| other keys                 | Kept as written.                                                                                                                    |

### MCP documents

An MCP document uses the closed `mcp.json` 1.0.0 shape: a `$schema` of exactly `https://agent-plugins.org/schemas/1.0.0/mcp.schema.json` and one or more `mcpServers`, each tagged by `type`.

```json
{
  "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
  "mcpServers": { "warehouse": { "type": "streamable-http", "url": "https://mcp.contoso.internal/warehouse", "auth": "negotiate" } }
}
```

| Field                | Applies to               | Rules                                                                                                                                                                                                                                                                                  |
| -------------------- | ------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `type`               | all                      | `streamable-http` (preferred) or `sse`. Local `stdio` MCP servers are refused on publish; use a Skill for local workflows. Every MCP-capable AI agent reaches `streamable-http` servers through `mcp-bridge`.                                                                            |
| `url`                | `streamable-http`, `sse` | `https` (plain `http` only for `localhost`), with a host and no user name or password.                                                                                                                                                                                                 |
| `headers`            | `streamable-http`, `sse` | `Authorization`, `Proxy-Authorization`, `X-API-Key`, and `API-Key` must be an environment reference, `${NAME}` or `Bearer ${NAME}`; a literal secret is refused.                                                                                                                       |
| `auth`               | `streamable-http`, `sse` | `none` (default), `negotiate` (Windows Kerberos), or `entra` (an Entra access token). `mcp-bridge` attaches the user's sign-in only to hosts in the IT allowlist ([`AllowedAuthDomains`](rollout.md#let-mcp-servers-sign-in-as-the-user)), so the user has no key to paste.            |
| `command`            | `stdio`                  | A bare program on `PATH`, such as `uvx` or `npx`. Paths into the package (`./bin/server`, `${PLUGIN_ROOT}`) are refused: publish the server to the internal PyPI or npm registry instead.                                                                                              |
| `args`, `env`, `cwd` | `stdio`                  | Optional. `env` values may reference `${NAME}`.                                                                                                                                                                                                                                        |
| `envMetadata`        | all                      | Optional map from a variable name to `{ "description", "required", "secret", "helpUrl" }`. `required` defaults to `true` and `secret` to `false`. The portal and `agent-plugins mcp env` show it to the person setting the variable, with `helpUrl` linking to where they get a token. |

Each person supplies `${NAME}` values in their own environment (`agent-plugins mcp env set`); no value ever reaches a package or the server.

### `agent-plugins.json`

The root manifest is Manifest v2. [`schemas/v2/source-manifest.schema.json`](../schemas/v2/source-manifest.schema.json) is generated from the Rust types in `crates/agent-plugins-package/src/manifest.rs` and is the authority for the fields below except the V2 additions marked so.

```json
{
  "version": 2,
  "source": { "id": "data-team", "name": "Data team", "description": "Skills and MCP servers from the data team." },
  "packages": [
    {
      "id": "warehouse",
      "name": "Warehouse",
      "description": "Query the warehouse, and the skill that knows its tables.",
      "components": [
        { "kind": "skill", "id": "warehouse-guide", "path": "skills/warehouse-guide" },
        { "kind": "mcpServer", "id": "warehouse", "path": "mcp/warehouse.json" }
      ]
    }
  ]
}
```

| Field                               | Rules                                                                                                                                                                                                           |
| ----------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `version`                           | `2`.                                                                                                                                                                                                            |
| `source.id`                         | 2–16 lowercase letters, digits, or single hyphens, starting with a letter. Replaced by the namespace you publish to.                                                                                            |
| `source.name`, `source.description` | 1–120 and 1–1,024 characters.                                                                                                                                                                                   |
| `packages[].id`                     | 1–64 lowercase letters, digits, and single hyphens; unique in the manifest.                                                                                                                                     |
| `packages[].name`, `description`    | Optional display text, 1–120 and 1–1,024 characters.                                                                                                                                                            |
| `packages[].components[]`           | One or more `{ "kind": "skill" \| "mcpServer", "id", "path" }`. A skill's `path` is a folder with a `SKILL.md`; an MCP server's is a document as above. `id` is required when a package has several components. |
| `packages[].conflictsWith`          | Optional list of `ns/package` IDs that can't be installed beside this one.                                                                                                                                      |
| `packages[].tags`                   | Optional list of tags, at most 10, each up to 32 lowercase letters, digits, and hyphens.                                                                                                                        |
| `packages[].deprecated`             | Optional `{ "replacedBy": "ns/new-package", "message": "…" }`. Hides the package from default search and offers the replacement, without uninstalling it.                                                       |

`auth` and `envMetadata` live in the MCP document, not in the manifest. The document is limited to 1 MB, and unknown fields are refused.

### What the checks refuse

Every package is staged the way `agent-plugins publish` stages it, then validated and scanned. A package fails when it has:

- a credential file: `.env` or `.env.*` (except `.env.example`, `.env.sample`, `.env.template`, `.env.dist`), `id_rsa`, `id_ed25519`, `id_ecdsa`, `.netrc`, or a `.key`, `.p12`, `.pfx`, `.keytab`, or `.jks` file;
- an `.npmrc` with `_authToken`, `_auth=`, or `_password`;
- a private key block, or a token-shaped string (`ghp_`, `gho_`, `github_pat_`, `xoxb-`, `xoxp-`, `sk-ant-`, `sk-proj-`, `AKIA…`) in a file up to 2 MB;
- an MCP `env` or `headers` entry whose name says token, secret, password, key, auth, or cookie, with a literal value instead of `${NAME}`;
- a symbolic link, a path outside the package, or more than 2,000 files or 50 MB.

## Two digests, bound previews, and safe pruning

1. **Narrow deterministic uploads**: `publish-repo` stages only declared/discovered component inputs, `agent-plugins.json`, and sidecar listing files — never `.git`, `evals/`, pipeline YAML, `AGENTS.md`, or unrelated application code — and scans those exact staged bytes locally before upload.
2. **Two digests**: Installed runtime files (`contentDigest`) are hashed separately from normalized listing metadata (`listingDigest`):

| The package in the repository | What `publish-repo` does |
| --- | --- |
| Isn't in the marketplace yet | Publishes `1.0.0` (listing rev `1`). |
| Both `contentDigest` and `listingDigest` match live | `unchanged` (no-op). |
| `contentDigest` matches, `listingDigest` changed | `metadata-only`: updates listing metadata, search index, and `listingRevision` without bumping the runtime version or causing client reinstalls. |
| `contentDigest` changed | Publishes the next unused patch (`1.2.0` → `1.2.1`) with fresh approvals where required. |

3. **Bound preview plans (`--if-plan`)**: `--dry-run` returns a server-issued `planId` bound to the actor, destination, input digests, live revisions, removal list, and policy. Pass `--if-plan "$PLAN_ID"` on the apply step. Stale or drifted plans fail with `409`; replaying an already-applied `planId` after a timeout returns its recorded result; `agent-plugins publish-status <plan-id> --json` checks the recorded status read-only.
4. **Preflight and partial failures**: Any preflight failure blocks all writes. If an apply step partially fails, the CLI exits `8` and reports the exact counts of `published`, `metadata-only`, `unchanged`, `failed`, and `skipped` packages (never falsely claiming nothing was published when some packages went out).
5. **Safe `--prune`**: Missing packages stay live and are reported by default. `--prune` requires an explicit `agent-plugins.json` manifest, verifies the approved removal list matches the bound plan, scopes strictly to `(sourceRepoUrl, sourceRoot)`, and skips archival on empty discovery, conflicts, or any apply failure.

### The report

`publish-repo` prints a Markdown summary that the templates append to the job summary. This one is from `publish-repo --dry-run`; `validate --repo` runs only the local checks and prints the same table without live versions.

```text
### data-team: 1 to publish, 1 unchanged (dry run)

| Package | Version | Change |
| --- | --- | --- |
| [review](https://marketplace.contoso.internal/p/data-team/review) | 1.2.0 → 1.2.1 | changed `skills/review/checklist.md` |
| [sql-style](https://marketplace.contoso.internal/p/data-team/sql-style) | 1.0.0 | unchanged |
```

With `--json`, the same report is `data`: `packages[]` with `packageId`, `path`, `action` (`published`, `unchanged`, `would-publish`, or `failed`), `version`, `liveVersion`, `tags`, `errors`, `files`, and `warnings`, and `removed[]` with `packageId` and `action` (`reported` or `archived`).

## Set up sign-in

Pull requests need no credentials, so keep publish credentials on `main`. A merge build signs in one of two ways; both can only read, publish to the team, and report usage.

### A scoped publish token

A team owner creates the token, and the pipeline stores it as the secret `AGENT_PLUGINS_TOKEN`.

1. Open the team in the portal, choose **CI settings** (`/teams/<ns>/ci`), and create a token: a name such as the pipeline's, **Publish (ap_pub\_)**, and a lifetime of 90 days, 1 year, or never. The page shows the secret once, and only its SHA-256 is stored.
2. Store it in the pipeline as the secret the template names. The CI settings page shows the snippet for each system with your marketplace and namespace filled in.

The API equivalent is `POST /api/v2/tokens` with `{ "namespace": "data-team", "scope": "publish", "name": "jenkins", "expiresAt": "2027-12-01T00:00:00Z" }`. `GET /api/v2/tokens?namespace=data-team` lists a team's tokens with when each was last used, and `DELETE /api/v2/tokens/{id}` revokes one; the next run that uses it fails with `The token ap_pub_… was revoked`.

A read token (`ap_read_…`) is for containers and sandbox VMs, not CI; it can be narrowed to one of the team's bundles.

### An OIDC identity (no stored secret)

The pipeline's own identity provider mints a short-lived token for the marketplace, and the team trusts that pipeline by name.

1. **The marketplace admins trust the issuer, once.** Ask them whether `Auth:Machines` already has an entry for your issuer. Each `Auth:Machines` entry names one issuer. The server reads its keys from `<Authority>/.well-known/openid-configuration`, and the caller's name is `Prefix` plus the `AccountClaim` value:

   ```json
   {
     "Auth": {
       "Machines": [
         { "Authority": "https://token.actions.githubusercontent.com", "Audience": "https://marketplace.contoso.internal", "AccountClaim": "repository", "Prefix": "github:" },
         { "Authority": "https://login.microsoftonline.com/<tenant-id>/v2.0", "Audience": "<marketplace-app-id>", "AccountClaim": "oid", "Prefix": "app:" }
       ]
     }
   }
   ```

   `<marketplace-app-id>` is the client ID of the Entra app registration that stands for the marketplace; it must equal the `aud` claim of the tokens pipelines get for it. A token with an `scp` claim belongs to a person and is refused: pipelines need app-only tokens.

2. **A team owner adds the pipeline** as `Prefix` plus its claim: `github:<owner>/<repo>` for GitHub Actions, or `app:<object ID of the pipeline's service principal>` for Entra. Add it on the CI settings page or with `PUT /api/v2/teams/{ns}/oidc-publishers` and `{ "subject": "github:contoso/skills" }`. `DELETE /api/v2/teams/{ns}/oidc-publishers?subject=…` removes it.

3. **The pipeline puts the token in `AGENT_PLUGINS_TOKEN`.** The GitHub Actions template does this when no secret is set (below). On Azure Pipelines, an Azure CLI step with a workload identity federation service connection can get one with `az account get-access-token --resource <marketplace-app-id> --query accessToken -o tsv` and export it as `AGENT_PLUGINS_TOKEN` before `publish-repo` in the same step, in place of the secret mapping below.

## Add a pipeline

Each template in [`ci/`](../ci/) downloads the Linux CLI from the marketplace, validates on pull requests, and publishes on `main`. Copy one into the repository and edit the two variables at its top: `NAMESPACE` (your team) and `AGENT_PLUGINS_MARKETPLACE_URL` (`https://marketplace.contoso.internal`, with no trailing slash, because the GitHub template also uses it as the OIDC audience). The runner must reach the marketplace: hosted runners on the public internet usually can't, so use a self-hosted runner or an internal agent pool.

### GitHub Actions

Copy [`ci/github-actions.yml`](../ci/github-actions.yml) to `.github/workflows/agent-plugins.yml`. Without an `AGENT_PLUGINS_TOKEN` secret, it signs in with GitHub's OIDC token; the template already grants the job `id-token: write`:

```yaml
- name: Publish
  if: github.event_name == 'push'
  env:
    AGENT_PLUGINS_TOKEN: ${{ secrets.AGENT_PLUGINS_TOKEN }}
  run: |
    if [ -z "$AGENT_PLUGINS_TOKEN" ]; then
      AGENT_PLUGINS_TOKEN=$(curl -fsS -H "Authorization: bearer $ACTIONS_ID_TOKEN_REQUEST_TOKEN" \
        "$ACTIONS_ID_TOKEN_REQUEST_URL&audience=$AGENT_PLUGINS_MARKETPLACE_URL" | jq -r .value)
      echo "::add-mask::$AGENT_PLUGINS_TOKEN"
      export AGENT_PLUGINS_TOKEN
    fi
    agent-plugins publish-repo . --namespace "$NAMESPACE" >> "$GITHUB_STEP_SUMMARY"
```

The audience it asks for is the marketplace URL, so the server's GitHub entry uses that `Audience`. Add `github:<owner>/<repo>` as the team's OIDC publisher.

### Azure Pipelines

Copy [`ci/azure-pipelines.yml`](../ci/azure-pipelines.yml) and create a pipeline from it. Store the token as the secret pipeline variable `AGENT_PLUGINS_TOKEN`; the publish step maps it in explicitly, because Azure Pipelines doesn't expose secrets to scripts otherwise:

```yaml
- script: agent-plugins publish-repo . --namespace "$(NAMESPACE)"
  displayName: Publish
  condition: and(succeeded(), eq(variables['Build.SourceBranch'], 'refs/heads/main'), ne(variables['Build.Reason'], 'PullRequest'))
  env:
    AGENT_PLUGINS_TOKEN: $(AGENT_PLUGINS_TOKEN)
```

Azure Repos runs pull request builds through branch policy: add the pipeline under **Repos > Branches > main > Branch policies > Build validation**.

### Jenkins

Copy [`ci/Jenkinsfile`](../ci/Jenkinsfile). Store the token as the secret-text credential `agent-plugins-token`; only the `main` stage binds it:

```groovy
    stage('Publish') {
      when { branch 'main' }
      steps {
        withCredentials([string(credentialsId: 'agent-plugins-token', variable: 'AGENT_PLUGINS_TOKEN')]) {
          sh '"$WORKSPACE_TMP/agent-plugins" publish-repo . --namespace "$NAMESPACE"'
        }
      }
    }
```

Change requests run the `Validate` stage (`when { changeRequest() }`) with no credentials.

### GitLab CI

Include or copy [`ci/gitlab-ci.yml`](../ci/gitlab-ci.yml). Store the token as a masked CI/CD variable `AGENT_PLUGINS_TOKEN`, protected so only `main` sees it. Merge requests run `agent-plugins:validate`; `main` runs `agent-plugins:publish`:

```yaml
agent-plugins:publish:
  extends: .agent-plugins
  rules:
    - if: $CI_COMMIT_BRANCH == "main"
  script:
    - agent-plugins publish-repo . --namespace "$NAMESPACE"
```

### Any other runner

The steps are the same everywhere:

```bash
curl -fsSL -o ./agent-plugins "$AGENT_PLUGINS_MARKETPLACE_URL/downloads/linux-x64/agent-plugins"
chmod +x ./agent-plugins
./agent-plugins validate --repo .                              # pull requests, no credentials
./agent-plugins publish-repo . --namespace "$NAMESPACE"        # main, with AGENT_PLUGINS_TOKEN set
```

## When a run fails

The CLI's exit code says what kind of failure it was, and the log or job summary says which package and why. With `--json`, `error.code` carries the same meaning; see [the CLI reference](cli.md#error-codes-and-exit-codes).

| Exit | What happened                                                                                                                                                                                                                                                                           | What to do                                                                                                                                                            |
| ---- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `8`  | A package failed validation or the credential scan. Nothing was published.                                                                                                                                                                                                              | The summary names each folder and the problem, the same messages `agent-plugins validate --repo .` prints locally. Fix them and push again.                           |
| `7`  | The marketplace refused the sign-in or the namespace: an unknown, revoked, or expired token; a token for another team; an untrusted issuer or wrong audience; a pipeline the team hasn't added; a person's token instead of an app-only one; a namespace the caller may not publish to. | Read the message: it names the cause. Ask a team owner for a new token, or to add the pipeline's subject under **CI settings**, or the admins to fix `Auth:Machines`. |
| `6`  | A conflict: the package was revoked, or another publish took the version at the same moment.                                                                                                                                                                                            | Rerun for a race; it publishes only what is still different. A revoked package must be restored first: by an owner, or by an admin if an admin revoked it.            |
| `5`  | The runner couldn't reach the marketplace.                                                                                                                                                                                                                                              | Run on a runner inside the network (a self-hosted runner, an internal agent pool), and check the proxy.                                                               |
| `2`  | The command line is wrong.                                                                                                                                                                                                                                                              | Compare with the template.                                                                                                                                            |
| `1`  | Anything else.                                                                                                                                                                                                                                                                          | Read the message.                                                                                                                                                     |

Two server answers carry their own advice: `The repository is larger than the 50 MB limit` (point `publish-repo` at the folder that holds the packages), and `Too many changes in a short time. Wait N seconds` after more than `RateLimits:UploadsPerHour` (default 60) publishing requests from one account in an hour; a whole `publish-repo` run is one request.
