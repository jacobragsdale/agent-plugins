# Publish from Git

A team that keeps its skills and MCP servers in a Git repository lets its pipeline publish them. Every pull request runs `agent-plugins validate --repo .` with no credentials, and every merge to `main` runs `agent-plugins publish-repo . --namespace <team>`, which publishes each package whose files changed as its next version. It works the same on GitHub Actions, Azure Pipelines, Jenkins, GitLab CI, Bitbucket, or any runner that can run a Linux binary.

## Make a guide discoverable

The server reads optional fields under `metadata` in each SKILL.md. Direct uploads and CI use the same validator. Use a concise description, specific aliases and a few realistic requests. The four new lists after `tags` each keep up to eight distinct values of at most 160 UTF-8 bytes each. Use lowercase component IDs for dependencies.

```yaml
---
name: overnight
description: Investigate a failed overnight processing run and identify the responsible team.
metadata:
  tags: [operations, processing]
  aliases: [nightly batch]
  examples: [what went wrong overnight, investigate a failed batch]
  negativeExamples: [schedule a batch, explain batch processing]
  dependsOnMcp: [operations/tools/job-status]
---
```

`disable-model-invocation: true` keeps a guide out of automatic discovery. Put optional reading under `references/` in the same directory. Use Markdown or UTF-8 plain text. Put executable helpers in separate components. A changed file anywhere in the skill directory changes its fingerprint. Team owners can review one component with `agent-plugins endorse <team> <namespace>/<package>/<component>`. See [discovery and release behavior](discovery.md).

## Choose who owns a package

Every package has one source of truth, so CI never overwrites an edit someone made in the portal.

| Mode               | Where it changes                                                                                                                                          | Versions                                                                         |
| ------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------- |
| **Portal-managed** | The web portal (skill editor, MCP server editor, folder upload) or `agent-plugins publish`. Team publishers edit it directly; anyone else sends feedback. | The server takes the next patch unless the publisher names a version.            |
| **Git-managed**    | The repository. The package page shows **Managed in Git** with a link to the repository folder, and the server refuses any other publish with `409`.      | The server takes the next patch whenever the files differ from the live version. |

A package becomes Git-managed the first time `publish-repo` publishes it, including a package the team first published from the portal under the same ID: the repository takes it over and publishes the next patch if its files differ. To hand it back to the portal, for example when a team retires the repository, an owner uses **Detach from Git** on the package page (`POST /api/v2/packages/{ns}/{pkg}/detach-git`).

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
| `type`               | all                      | `streamable-http` (preferred) or `sse`. Local `stdio` MCP servers are refused on publish; use a Skill for local workflows. Every MCP-capable AI app reaches `streamable-http` servers through `mcp-bridge`.                                                                            |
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

## Versions and provenance

The server picks every version, so the repository holds no version numbers.

| The package in the repository          | What `publish-repo` does                                                    |
| -------------------------------------- | --------------------------------------------------------------------------- |
| Isn't in the marketplace yet           | Publishes `1.0.0`.                                                          |
| Has the same files as the live version | Nothing. Running the same commit again changes nothing.                     |
| Has different files                    | Publishes the patch after the highest version ever used: `1.2.0` → `1.2.1`. |

`publish-repo` checks every package before it publishes any, and publishes nothing if one fails a check, so a broken package never ships beside its neighbours. A failure after the checks is different: if another publish takes the same version at the same moment, that one package fails, the others still go out, and a rerun publishes what is still different.

Each version records where it came from: the repository URL, branch, the package's folder, and the commit. The package page links to the exact folder, and the audit log shows the commit.

### Packages that left the repository

When a package this repository published before is no longer in it, `publish-repo` lists it as **no longer in the repository** and leaves it published. The templates don't prune; add `--prune` to the `publish-repo` line to archive such packages instead: every version is withdrawn, so it leaves the catalog, but machines that installed it keep it until an owner revokes it. A package counts as this repository's when its newest version records the same repository URL.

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
