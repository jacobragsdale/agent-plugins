# Roll out Agent Plugins

This guide takes a platform or IT admin from nothing to a marketplace that a Windows fleet, CI pipelines, and Linux containers use, and covers upgrading from V1, telemetry, incidents, and backups. Every setting below can be an environment variable named `Section__Key`, such as `Mcp__AllowedRemoteDomains__0`.

## What you need

- A Linux host or Kubernetes cluster that runs containers, reachable from PCs at one DNS name, for example `marketplace.contoso.internal`, behind a reverse proxy or ingress that terminates TLS.
- PostgreSQL 16.
- Artifact Keeper with a generic repository (for example `files`) and a service account that can upload, download, and delete in it.
- An Active Directory service account, and permission to register an SPN for it.
- A software distribution tool for the PCs: Intune, Configuration Manager, or Group Policy.
- Optionally, an internal PyPI simple index (for example `https://artifacts.contoso.internal/api/pypi/simple`), so `uvx`-based MCP servers install from inside the network.

## 1. Set up Kerberos

People sign in with their Windows logon (`Negotiate`, which is Kerberos on Linux). PCs must use the fully qualified name in the URL, and clocks must agree within five minutes.

1. Register the SPN on the service account:

   ```powershell
   setspn -S HTTP/marketplace.contoso.internal svc-marketplace
   ```

2. Create a keytab for it:

   ```powershell
   ktpass -out marketplace.keytab -princ HTTP/marketplace.contoso.internal@CONTOSO.INTERNAL -mapuser CONTOSO\svc-marketplace -crypto AES256-SHA1 -ptype KRB5_NT_PRINCIPAL -pass *
   ```

3. Mount `marketplace.keytab` and a `krb5.conf` for the realm into the container, readable only by it. `KRB5_KTNAME` points the server at the keytab to accept tickets. `KRB5_CLIENT_KTNAME` lets the server look up AD groups over LDAP with the same keytab; set `Auth__LdapMachineAccountName` and `Auth__LdapMachineAccountPassword` instead to bind with a password.

AD groups are optional. With `Auth:LdapDomain` set, a group can grant admin (`Auth:AdminGroup`), be bound to a team role, or appear on a share list.

## 2. Run the server

The image holds the .NET 10 API, the web portal, the `validate-source` validator, and the static Linux CLI. Build it from the repository root:

```bash
docker build -f server/Dockerfile -t registry.contoso.internal/marketplace-api:2.0.0 .
```

`server/compose.yaml` is the development stack: it runs in Development mode, which trusts an `X-Dev-User` header that lets anyone claim any account. Never deploy it. A production stack looks like this:

```yaml
name: marketplace

services:
  api:
    image: registry.contoso.internal/marketplace-api:2.0.0
    restart: unless-stopped
    environment:
      ASPNETCORE_ENVIRONMENT: Production
      ConnectionStrings__Marketplace: Host=db;Port=5432;Database=marketplace;Username=marketplace;Password=${DB_PASSWORD}
      Server__PublicBaseUrl: https://marketplace.contoso.internal
      Server__TrustedProxies__0: 10.20.0.5 # the reverse proxy
      ArtifactKeeper__BaseUrl: https://artifacts.contoso.internal
      ArtifactKeeper__Repository: files
      ArtifactKeeper__Prefix: marketplace
      ArtifactKeeper__Username: svc-marketplace-store
      ArtifactKeeper__Password: ${ARTIFACT_KEEPER_PASSWORD}
      Auth__LdapDomain: contoso.internal
      Auth__AdminGroup: Marketplace-Admins
      Auth__OfficialPublishers__0: CONTOSO\platform-bot
      Mcp__AllowedRemoteDomains__0: "*.contoso.internal"
      Metrics__BearerToken: ${METRICS_TOKEN}
      KRB5_KTNAME: /etc/krb5.keytab
      KRB5_CLIENT_KTNAME: /etc/krb5.keytab
    volumes:
      - ./marketplace.keytab:/etc/krb5.keytab:ro
      - ./krb5.conf:/etc/krb5.conf:ro
      - ./downloads:/srv/downloads:ro
    ports:
      - "127.0.0.1:8080:8080"
    depends_on:
      db:
        condition: service_healthy

  db:
    image: postgres:16-alpine
    restart: unless-stopped
    environment:
      POSTGRES_USER: marketplace
      POSTGRES_PASSWORD: ${DB_PASSWORD}
      POSTGRES_DB: marketplace
    volumes:
      - pgdata:/var/lib/postgresql/data
    healthcheck:
      test: ["CMD-SHELL", "pg_isready -U marketplace -d marketplace"]
      interval: 10s
      retries: 10

volumes:
  pgdata:
```

Then:

1. **Reverse proxy.** Forward `https://marketplace.contoso.internal` to port 8080, pass the `Authorization` header unchanged, and set `X-Forwarded-For` and `X-Forwarded-Proto`. List the proxy in `Server__TrustedProxies` (addresses or CIDR ranges); with the list empty the server trusts any sender and logs a warning. Allow request bodies of at least 51 MB.
2. **Admins.** Use `Auth__AdminGroup`, or `Auth__AdminAccounts__0`, `__1`, and so on. An entry with a domain (`CONTOSO\alex`) matches that account only; a bare `alex` matches that user name in any domain.
3. **Check it.** `curl https://marketplace.contoso.internal/api/health` shows the server version, the client versions, the sign-in schemes, `"artifactStore": "ok"`, and `"ldap": "ok"` when a domain is set. Then open the portal in Edge on a domain PC: it knows who you are without asking.

Migrations run when the server starts (`Database:MigrateOnStartup`). The image's health check calls `/api/health`.

### Configuration

| Setting                                                     | Default                                               | Meaning                                                                                                                                                                   |
| ----------------------------------------------------------- | ----------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ConnectionStrings:Marketplace`                             | a local database                                      | PostgreSQL connection string.                                                                                                                                             |
| `Server:PublicBaseUrl`                                      | `https://marketplace.contoso.internal`                | Required. The HTTPS base clients reach; every link and download URL is built from it.                                                                                     |
| `Server:TrustedProxies`                                     | empty                                                 | Reverse proxies whose `X-Forwarded-*` headers are trusted.                                                                                                                |
| `Server:DownloadsPath`                                      | `/srv/downloads` in the image                         | Folder served at `/downloads`: the installer `manifest.json` and `releases/`.                                                                                             |
| `Server:CliDownloadsPath`                                   | `/app/downloads` in the image                         | Folder baked into the image holding `linux-x64/agent-plugins`, served at `/downloads` after `DownloadsPath`, so a mounted downloads volume never hides it.                |
| `ArtifactKeeper:BaseUrl`, `Repository`, `Prefix`            | `http://artifact-keeper:8080`, `files`, `marketplace` | Where package versions are stored.                                                                                                                                        |
| `ArtifactKeeper:Username`, `Password`                       | empty                                                 | The service account.                                                                                                                                                      |
| `Auth:EnableNegotiate`                                      | `true`                                                | Kerberos sign-in. Only the integration tests turn it off.                                                                                                                 |
| `Auth:LdapDomain`                                           | unset                                                 | Enables AD group lookups.                                                                                                                                                 |
| `Auth:LdapMachineAccountName`, `LdapMachineAccountPassword` | unset                                                 | Bind LDAP with a password instead of the client keytab.                                                                                                                   |
| `Auth:AdminAccounts`, `Auth:AdminGroup`                     | empty                                                 | Who may use `/api/v2/admin` and the Admin page.                                                                                                                           |
| `Auth:OfficialPublishers`                                   | empty                                                 | Who may publish to `official`.                                                                                                                                            |
| `Auth:Machines`                                             | empty                                                 | OIDC issuers pipelines and workloads sign in with: `{ Authority, Audience, AccountClaim, Prefix }` each. See [Publish from Git](ci.md#an-oidc-identity-no-stored-secret). |
| `Auth:AllowDevHeader`                                       | `false`                                               | Trusts `X-Dev-User`. Only for a network without a domain; it logs a warning beside Negotiate.                                                                             |
| `Client:MinimumVersion`, `LatestVersion`                    | `2.0.0`, `2.0.0`                                      | Older desktop apps and CLIs get `426 Update Agent Plugins` from everything except `/api/v2/me` and `/api/v2/events`. Below `LatestVersion`, the app offers the update.    |
| `Mcp:AllowedRemoteDomains`                                  | empty                                                 | Hosts of internal remote MCP servers: `*.contoso.internal` (any subdomain) or an exact host. A remote server elsewhere is `external-remote`.                              |
| `Mcp:AutoApproveInternalRemote`                             | `true`                                                | A version whose servers are all internal remote needs no admin review.                                                                                                    |
| `Catalog:OnboardingBundle`                                  | `official/onboarding`                                 | The bundle clients offer on first launch, when it exists and the caller may see it.                                                                                       |
| `Metrics:BearerToken`                                       | unset                                                 | When set, a `/metrics` scrape must send `Authorization: Bearer <token>`; unset leaves `/metrics` open.                                                                    |
| `Notifications:WebhookUrl`                                  | unset                                                 | Receives `POST { text, link }` for each new MCP review and problem report, for example a Teams incoming webhook.                                                          |
| `RateLimits:WritesPerMinute`, `UploadsPerHour`              | `120`, `60`                                           | Per-account limits on changes and on publishes. Reads are never limited.                                                                                                  |
| `Validator:Path`, `TimeoutSeconds`                          | `/app/bin/validate-source`, `60`                      | The Rust validator the server runs once per upload.                                                                                                                       |
| `Database:MigrateOnStartup`                                 | `true`                                                | Applies EF Core migrations at startup.                                                                                                                                    |

`server/openapi.json` documents every endpoint.

## 3. Upgrade from V1

> [!WARNING]
> The V2 database migration cannot be rolled back. Dump the database before you start the V2 image, and keep the V1 image tag until the upgrade has been checked.

1. **Back up.** `pg_dump -Fc` the database (see [Back up and restore](#8-back-up-and-restore)). Artifact Keeper needs no migration: V2 reads every V1 archive at its stored path, `….alt.zip` ones included.
2. **Start the V2 image.** The `V2` migration runs at startup. It merges each person's account spellings (`CONTOSO\alex`, `alex@contoso.internal`, a bare `alex`) into one user, turns team members into owners and publishers, moves `app:` and `github:` members to OIDC publishers, moves MCP approval from packages to versions, and moves problem reports to package feedback. It drops share links, invite links, suggestions, and the generated namespace archives.
3. **Update the clients.** With `Client:MinimumVersion` at its default `2.0.0`, V1 apps and CLIs get `426 Update Agent Plugins`, which sends people to the download page. Push the V2 installer to the fleet as below. On its first launch the V2 desktop app moves the V1 ledger (`installations.json`, Ledger v4) into its SQLite database (`state.db`, Ledger v5), re-keying each installation to `ns/pkg@ver`. It does not rewrite installed skill files, and MCP approvals and saved variables carry over. Installed names stay `{ns}-{component}`.
4. **Move pipelines.** V1's `ci/publish-skills` action and template are gone. Teams copy a template from [`ci/`](../ci/) and keep their OIDC identity (now an OIDC publisher) or switch to a scoped token. See [Publish from Git](ci.md).

## 4. Roll out the Windows app

### Install it

Every release builds two installers. Both carry the desktop app (`agent-plugins-app.exe`), the CLI (`agent-plugins.exe`), and a bundled `uv` and `uvx` in `tools\`, so a PC behind a proxy or Defender rules needs no `uv` download.

| Installer                         | Installs for                                                                                               | Silent command                                                                    |
| --------------------------------- | ---------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------- |
| `Agent Plugins_<v>_x64-setup.exe` | The current user, in `%LOCALAPPDATA%\Agent Plugins`. Needs no admin rights.                                | `"Agent Plugins_2.0.0_x64-setup.exe" /S`                                          |
| `Agent Plugins_<v>_x64_en-US.msi` | Every user when run elevated; the current user with `ALLUSERS=""`. Suits Intune and Configuration Manager. | `msiexec /i "Agent Plugins_2.0.0_x64_en-US.msi" /qn` (add `ALLUSERS=""` per user) |

The app needs the Microsoft Edge WebView2 Runtime. Windows 11 includes it; on Windows 10 the installers download it, which fails without internet access, so deploy the WebView2 Evergreen Standalone Installer first. The app and CLI put their folder and `tools\` on the user `PATH`; uninstalling takes them off.

### Point it at your marketplace

Set these values under `HKLM\Software\Policies\AgentPlugins` through Group Policy Preferences or an Intune script.

| Value                | Type                            | Read from       | Meaning                                                                                                                                                                                                                                        |
| -------------------- | ------------------------------- | --------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `MarketplaceUrl`     | `REG_SZ`                        | HKLM, then HKCU | The marketplace, `https://marketplace.contoso.internal`. Must be `https`.                                                                                                                                                                      |
| `DownloadUrl`        | `REG_SZ`                        | HKLM, then HKCU | Where "Update Agent Plugins" sends people. Defaults to `<MarketplaceUrl>/#download`.                                                                                                                                                           |
| `LaunchAtLogin`      | `REG_DWORD`                     | HKLM, then HKCU | `1` always starts the app with Windows, `0` never does. Unset, it starts with Windows until the person turns that off in the tray menu.                                                                                                        |
| `PyPIIndex`          | `REG_SZ`                        | HKLM only       | The internal PyPI simple index that `uv` uses: `https://artifacts.contoso.internal/api/pypi/simple`. A machine value wins over any user variable.                                                                                              |
| `AllowedAuthDomains` | `REG_SZ` list or `REG_MULTI_SZ` | HKLM only       | Hosts `mcp-bridge` may send the user's Kerberos or Entra sign-in to: `*.contoso.internal` (subdomains, not the domain itself) or exact hosts, separated by commas, semicolons, or spaces. Unset, `mcp-bridge` sends corporate sign-in nowhere. |

```powershell
reg add HKLM\Software\Policies\AgentPlugins /v MarketplaceUrl /t REG_SZ /d https://marketplace.contoso.internal /f
reg add HKLM\Software\Policies\AgentPlugins /v LaunchAtLogin /t REG_DWORD /d 1 /f
reg add HKLM\Software\Policies\AgentPlugins /v PyPIIndex /t REG_SZ /d https://artifacts.contoso.internal/api/pypi/simple /f
reg add HKLM\Software\Policies\AgentPlugins /v AllowedAuthDomains /t REG_SZ /d *.contoso.internal /f
```

A build can also carry the index: set `AGENT_PLUGINS_PYPI_INDEX` when building, and the policy still overrides it. Keep `LaunchAtLogin` on: the app picks up updates and removes revoked packages only while it runs, and its heartbeat is how the Admin page knows who has what.

On a PC, `agent-plugins doctor` checks the result: `uv` and `uvx` run, `UV_SYSTEM_CERTS=1` makes `uv` trust the corporate root CA, `uv.toml` and `UV_DEFAULT_INDEX` name the index, and the index answers over HTTPS through the proxy. `doctor --fix` repairs the settings. See [doctor checks](cli.md#doctor-checks).

### Let the portal open the app

The portal's **Install** button opens an `agent-plugins://install/…` link, and Edge and Chrome ask once per site. Set the policy `AutoLaunchProtocolsFromOrigins`, in `HKLM\Software\Policies\Microsoft\Edge` and `HKLM\Software\Policies\Google\Chrome`, to:

```json
[{ "protocol": "agent-plugins", "allowed_origins": ["https://marketplace.contoso.internal"] }]
```

### Publish installers on the download page

The portal's download button reads `/downloads/manifest.json` from `Server:DownloadsPath` and serves `releases/<version>/` beside it; `server/releases/manifest.json` shows the shape, with each file's size and SHA-256. After copying a release, set `Client__LatestVersion` and restart. Raise `Client__MinimumVersion` only when older clients must stop.

## 5. Containers and sandbox VMs

The image serves the static Linux CLI at `https://marketplace.contoso.internal/downloads/linux-x64/agent-plugins` without sign-in, replaced with each server release. A container or VM signs in with `AGENT_PLUGINS_TOKEN`:

- **A read token.** A team owner creates an `ap_read_…` token on the team's **CI settings** page, optionally narrowed to one bundle, with an expiry. It can read and install what the team can see, and report usage.
- **Workload identity.** For AKS pods, add the cluster's Entra issuer to `Auth:Machines` and pass the pod's token. The caller's name is the entry's `Prefix` plus its `AccountClaim`.

Pin versions (`data-team/bot-kit@1.2.0`) so an image doesn't change behavior until someone rebuilds it. [Install in a container](cli.md#install-in-a-container) has a `Dockerfile`. WSL users run the same binary inside WSL. Heartbeats from these environments report `linux-container` or `wsl`, so their adoption shows separately from desktops.

## 6. Watch usage

The **Admin** page shows active users, packages and publishers, AI apps and client versions in the fleet, problem reports, and for any package every machine that has it and at which version (`GET /api/v2/admin/packages/{ns}/{pkg}/installs?format=csv`).

`/metrics` serves Prometheus text:

| Metric                           | Labels                                 | Meaning                                                                                                     |
| -------------------------------- | -------------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| `agent_plugins_mcp_calls_total`  | `server`, `tool`, `app`, `environment` | MCP tool calls reported by `mcp-bridge`.                                                                    |
| `agent_plugins_mcp_errors_total` | `server`, `error`                      | Tool-call errors by class (`auth_401`, `forbidden_403`, `timeout`, `http_5xx`, `rpc_error`, `proxy_error`). |
| `agent_plugins_mcp_latency_ms`   | `server`, `quantile` (`0.5`, `0.95`)   | Tool-call latency over the last 7 days.                                                                     |
| `agent_plugins_installs_total`   | `package`, `app`                       | Installs by AI app.                                                                                         |
| `agent_plugins_active_users`     | `environment`                          | People and tokens heard from in the last 30 days.                                                           |

```yaml
scrape_configs:
  - job_name: agent-plugins
    scheme: https
    metrics_path: /metrics
    authorization:
      credentials_file: /etc/prometheus/agent-plugins-metrics-token
    static_configs:
      - targets: ["marketplace.contoso.internal"]
```

`mcp-bridge` sends one `mcp_usage` rollup per server, tool name, AI app, and day through `POST /api/v2/events`. It carries counts, error classes, and latency, never prompts, tool arguments, or results.

## 7. Respond to an incident

When a package is malicious or leaks a secret:

1. **Remove it from every machine.** On the package page choose **Revoke**, or `PUT /api/v2/packages/{ns}/{pkg}/revoke`. Every client uninstalls it at its next sync, within 15 minutes. Team owners and admins can revoke; only an admin can undo an admin's revocation (`DELETE` on the same path).
2. **Or withdraw one version.** `PUT /api/v2/packages/{ns}/{pkg}/versions/{ver}/yank` takes a bad version out of the catalog, so the previous one is listed again; machines that installed it keep it. `DELETE` restores it. For a package that is merely superseded, **Deprecate** (`PUT …/deprecation` with `{ "replacedBy": "ns/new-package", "message": "…" }`) hides it from search and offers the replacement without uninstalling anything.
3. **See who had it.** `GET /api/v2/admin/packages/{ns}/{pkg}/installs?format=csv` lists every machine whose last heartbeat had it, with version, client version, and environment.
4. **Stop the publisher.** `PUT /api/v2/admin/blocks/CONTOSO%5Calex` with an optional `{ "reason": "…" }` blocks an account: it can still read but can't publish or change anything. For a pipeline, revoke its token (`DELETE /api/v2/tokens/{id}`) or remove its OIDC publisher from the team.
5. **Purge a leaked secret.** `DELETE /api/v2/admin/packages/{ns}/{pkg}/versions/{ver}` deletes the version and its stored archive for good. Then rotate the credential: a purge cannot recall copies already on machines.
6. **Find out what happened.** `GET /api/v2/admin/audit?format=csv` lists every publish, token, team change, revocation, review, block, and purge, with who did it and when.

When someone leaves, hand their personal namespace to a colleague with `PUT /api/v2/admin/namespaces/{ns}/owner` and `{ "account": "CONTOSO\\sam" }`. It becomes a team with the same name, so every installed skill keeps working.

## 8. Back up and restore

PostgreSQL holds users, teams, tokens, the index, approvals, feedback, and usage. Artifact Keeper holds every published version, which installs and the Cowork export read.

- Dump the database nightly: `docker exec marketplace-db-1 pg_dump -U marketplace -Fc marketplace > marketplace-$(date +%F).dump` (adjust the container name to your compose project).
- Back up the Artifact Keeper repository after the dump, so it holds every version the dump lists.
- To restore, restore Artifact Keeper first, then `pg_restore` the database.
- Before every upgrade, dump the database, then pull the new image and restart; migrations run on start.
