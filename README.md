# Agent Plugins

An internal marketplace for AI agent skills and remote MCP servers.

[View the 10-slide overview (PDF)](docs/agent-plugins-overview.pdf)

## Parts

- **Web portal (`website/`)** — Browse and search plugins, manage connected devices and installed plugins (**My setup**), publish packages, manage teams and access rules, and review external MCP servers.
- **Local helper & CLI (`agent-plugins`)** — Single Rust binary. Runs one-time setup, keeps itself up to date ([how to release it](docs/release-helper.md)), handles `agent-plugins://` portal links with browser-verified reviews, keeps installed skills synced in the background every 15 minutes, adds approved remote MCP servers to each agent's own settings, and provides a JSON CLI for people, agents, CI, and containers.
- **Marketplace server (`server/`)** — One Rust container serves the V2 API, static portal, JSON schemas, and client downloads. PostgreSQL 16 holds the catalog and access rules. [Azure Blob Storage](docs/azure-blob-storage.md) holds one ZIP archive per package version.

## How it works

### Employees

1. Open the marketplace portal, search **Discover**, and click **Install**.
2. On first use, download and run `agent-plugins` to choose detected AI agents. Setup installs the binary per user, registers `agent-plugins://` links, schedules background sync, and installs the bundled `agent-plugins` and `publish` skills.
3. Confirm installs and changes inline in the portal. Background sync updates managed skills, restores edited copies (after backing them up to `~/.agents/.agent-plugins-backups`), and removes revoked packages.

### Supported AI agents

| Agent | Skills | Remote MCP servers |
| --- | --- | --- |
| Cursor | `~/.agents/skills` | `~/.cursor/mcp.json` |
| Grok Build | `~/.agents/skills` | `~/.grok/config.toml` |
| GitHub Copilot | `~/.agents/skills` | `~/.copilot/mcp-config.json` and VS Code user `mcp.json` |
| Claude Code | `~/.claude/skills` | `~/.claude.json` |
| OpenCode | `~/.agents/skills` | `~/.config/opencode/opencode.jsonc` |
| pi | `~/.agents/skills` | — (skills only) |
| Codex / ChatGPT | `~/.agents/skills` | `~/.codex/config.toml` |

### Authors, CI, and containers

- **Desktop authoring**: Ask your agent to `/publish`, or use `agent-plugins author init`, `validate`, `publish --preview`, and `publish --if-plan <PLAN_ID> --yes`. Run `agent-plugins --help` for the full command index.
- **Git publishing**: Copy [`ci/azure-pipelines.yml`](ci/azure-pipelines.yml) and register the team's repository binding in the portal. PRs run offline `validate --repo`; `main` runs `publish-repo --preview` followed by `publish-repo --if-plan`. **Move to Git** on a package's page hands an already published package to the repository. A publish token restricted to a binding only works for that repository, folder and branch.
- **Containers & WSL**: Download the static Linux binary from `/downloads/linux-x64/agent-plugins`, set `AGENT_PLUGINS_MARKETPLACE_URL` and `AGENT_PLUGINS_TOKEN` (a scoped `ap_read_*` token), and run `agent-plugins export <ns>/<pkg>@<ver> --out <dir>`.

## Guardrails

- **Identity & RBAC**: Windows Kerberos/Entra SSO for people; hashed scoped team tokens (`ap_pub_*`, `ap_read_*`) for CI and containers. The API also accepts OIDC pipeline identities, but the portal has no screen to set them up. Teams (`Owner`, `Publisher`, `Member`) and AD/Entra group bindings control visibility and publishing.
- **Shared validation**: CLI and server run the same Rust validator (`agent-plugins-package`), refusing secrets, compiled binaries, and any MCP server that is not remote `streamable-http`.
- **MCP review & auth**: Servers on `Mcp__AllowedRemoteDomains` are `internal-remote`; others wait for an admin's approval, and until then nobody can install them, the publishing team included. An approval covers the address, headers and variables, so changing any of them asks again. Each agent connects and signs in to a server by itself (OAuth, or a header such as `Bearer ${SERVICE_TOKEN}`), so secrets stay in the person's environment and never go into agent config files. `${NAME}` is the only expansion a definition may use.
- **Lifecycle controls**: Revoke removes a package from every machine on next sync; yank withdraws a version; Git-managed packages refuse direct portal edits until detached.

## Run locally

Build and run the local development stack (needs the packed `@basis/ui`, [step 1 below](#porting-to-work)):

```sh
docker compose -f server/compose.yaml up --build
curl -H 'X-Dev-User: CONTOSO\alice' http://127.0.0.1:8080/api/v2/me
```

Compose stores archives on disk by default. Set `MARKETPLACE_STORAGE=Blob` to use [Azurite](docs/azure-blob-storage.md#local-development-with-azurite), the local Azure Blob Storage emulator.

Development mode (`ASPNETCORE_ENVIRONMENT=Development`) seeds sample data and accepts `X-Dev-User` / `X-Dev-Groups`. Never enable it in production.

Run the isolated workflow tests with `python3 -m evals smoke --build`. See [`evals/README.md`](evals/README.md) for prerequisites and what it covers.

## Deploy

Build the single runtime container from the repo root:

```sh
docker build -f server/Dockerfile --build-context basis-dist=../basis-ui-dist -t marketplace-api .
```

Production requires PostgreSQL 16, a private Azure Blob Storage container, and a Kerberos keytab/SPN (`KRB5_KTNAME`, `krb5.conf`) readable by UID `1654` with a writable `/tmp`. Database migrations run on startup unless `Database__MigrateOnStartup=false`. **Run exactly one replica** because device reviews and rate limits live in the server's memory.

Set `Storage__Provider=Blob` explicitly. If the deployment already has archives in another store, [copy and verify them](docs/azure-blob-storage.md#cutover) before switching providers.

Key environment variables (`Section__Key`):

| Variable | Purpose |
| --- | --- |
| `ConnectionStrings__Marketplace` (or `DATABASE_URL`) | PostgreSQL 16 connection string |
| `Server__PublicBaseUrl` | External HTTPS origin (e.g. `https://marketplace.contoso.internal`) |
| `Auth__UserJwt__SigningKey` | Random secret (>= 32 bytes) that signs portal JWTs |
| `Auth__LdapDomain`, `Auth__LdapServer` | Optional AD group lookup (SASL GSSAPI or LDAPS machine account) |
| `Auth__AdminGroup` / `Auth__AdminAccounts__0` | Marketplace administrators |
| `Storage__Provider` | `Blob` for Azure Blob Storage |
| `Storage__AccountUrl`, `Storage__Container` | HTTPS Blob endpoint and name of the private container |
| `Storage__Credential` | `WorkloadIdentity` on AKS or `ManagedIdentity` ([configuration](docs/azure-blob-storage.md#configuration)) |
| `Storage__Prefix` | Optional path prefix inside the container |
| `Server__DownloadsPath` | Folder with the signed Windows helper and its `update.json` ([how to release it](docs/release-helper.md)). Image: `/srv/downloads` |
| `Client__MinimumVersion` | Oldest helper the server still answers (default `2.0.0`). `Client__LatestVersion` defaults to the server's own version, so leave it unset |
| `Mcp__AllowedRemoteDomains__0` | Internal HTTPS domains for `internal-remote` trust tier |
| `Mcp__AutoApproveInternalRemote` | Auto-approve `internal-remote` MCP servers (default `true`) |

## Porting to work

Replacing an earlier version that people already use? Start with [`docs/work-upgrade-handoff.md`](docs/work-upgrade-handoff.md).

Every spot in the code that needs a company value is marked `PORT:`. In the order you will need them:

**To build it**

1. **`@basis/ui`** is not on a package feed yet. Pack [basis-ui](https://github.com/jacobragsdale/basis-ui) at the commit in [`website/.basis-ui-commit`](website/.basis-ui-commit) into `../basis-ui-dist/basis-ui.tgz`. Two packs of one commit can differ, and then `pnpm install` and the image build stop at a checksum mismatch: put your tarball's checksum in `website/pnpm-lock.yaml` with the commands in the "Install portal dependencies" step of [`ci.yml`](.github/workflows/ci.yml), and commit that. Don't use `pnpm install --update-checksums`, which also upgrades other packages. Once the package is on the internal feed, drop [`scripts/website-pnpmfile.cjs`](scripts/website-pnpmfile.cjs) and the tarball steps in `ci.yml`, [`server/Dockerfile`](server/Dockerfile) and [`server/compose.yaml`](server/compose.yaml).
2. **This repository's own CI** ([`ci.yml`](.github/workflows/ci.yml)) runs only on GitHub. Rewrite it for the company's CI.

**Before the first helper goes to users**

3. **Update key**: set `UPDATE_PUBLIC_KEY` in [`release.rs`](crates/agent-plugins-core/src/release.rs) ([steps](docs/release-helper.md)). A helper built without it can never update itself.
4. **Marketplace address**: set `MARKETPLACE_URL` in [`locator.rs`](crates/agent-plugins-core/src/locator.rs), or the policy `HKLM\Software\Policies\AgentPlugins\MarketplaceUrl`.

**To run the server**

5. **Settings**: fill in the table under [Deploy](#deploy) in the deployment configuration only. For archives, follow [`docs/azure-blob-storage.md`](docs/azure-blob-storage.md).
6. **Sign-in**: change the token endpoint in [`sign-in.ts`](website/src/sign-in.ts) only if a central issuer replaces `/api/v2/auth/token`.
7. **Team pipeline**: set the marketplace address and the agent pool in [`ci/azure-pipelines.yml`](ci/azure-pipelines.yml). The server hands this file to teams, so they get your values.
8. **Systems**: add the company's systems under **Admin → Taxonomy**. The list starts empty. Until it has entries, publishers can name any system.

## License

[MIT](LICENSE)
