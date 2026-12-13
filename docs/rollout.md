# Roll out Agent Plugins

This guide takes a platform or IT admin from nothing to a marketplace that a Windows fleet, CI pipelines, and Linux containers use, and covers upgrading from V1, telemetry, incidents, and backups. Every setting below can be an environment variable named `Section__Key`, such as `Mcp__AllowedRemoteDomains__0`.

## Discovery pilot

Ship the API and CLI together and apply the `AgentDiscovery` migration. Follow [Company guidance](discovery.md) for the opt-in Claude Desktop plugin, app setup, browser sign-in checks and rollback. `Server__DiscoveryEnabled=false` pauses automatic reads and lookups. `Auth__WorkloadReaders__operations__0=app:<object-id>` maps a configured OIDC machine account to read as a member of the operations team. Use a separate identity with no publisher bindings.

## What you need

- A Linux host or Kubernetes cluster that runs containers, reachable from PCs at one DNS name, for example `marketplace.contoso.internal`, behind a reverse proxy or ingress that terminates TLS.
- PostgreSQL 16. The compose file below runs one; to use an existing server instead, drop the `db` service and `depends_on`, and point `ConnectionStrings__Marketplace` at a database whose user may create tables, because migrations run at startup.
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

   `-pass *` prompts for a password and sets it on the service account. A later password reset invalidates the keytab, so regenerate it whenever the password changes.

3. Write a `krb5.conf` for the realm:

   ```ini
   [libdefaults]
       default_realm = CONTOSO.INTERNAL
       dns_lookup_kdc = true

   [domain_realm]
       .contoso.internal = CONTOSO.INTERNAL
   ```

4. Mount `marketplace.keytab` and `krb5.conf` into the container (the compose file below does). The image runs as the `app` user (UID 1654), so the keytab must be readable by that UID and by no one else on the host. `KRB5_KTNAME` points the server at the keytab to accept tickets. `KRB5_CLIENT_KTNAME` lets the server look up AD groups over LDAP with the same keytab; set `Auth__LdapMachineAccountName` and `Auth__LdapMachineAccountPassword` for a password bind over LDAPS. Give the container a writable private `/tmp` for the MIT Kerberos replay cache and temporary files.

AD groups are optional. With `Auth:LdapDomain` set, a group can grant admin (`Auth:AdminGroup`) or be bound to a team role.

## 2. Run the server

The image holds the Rust API with in-process validation, the Basis portal and the static Linux CLI. With the packed UI in `../basis-ui-dist`, build from the repository root.

```bash
docker build -f server/Dockerfile --build-context basis-dist=../basis-ui-dist -t registry.contoso.internal/marketplace-api:2.0.0 .
```

Push it to your registry, or build it on the host that runs it.

`server/compose.yaml` is the development stack: it runs in Development mode, which trusts an `X-Dev-User` header that lets anyone claim any account. Never deploy it. A production stack looks like this. Put `DB_PASSWORD`, `ARTIFACT_KEEPER_PASSWORD`, `PORTAL_SIGNING_KEY`, and `METRICS_TOKEN` in a `.env` file beside it, readable only by the account that runs Compose; Compose reads it automatically.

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
      ArtifactKeeper__BaseUrl: https://artifacts.contoso.internal
      ArtifactKeeper__Repository: files
      ArtifactKeeper__Prefix: marketplace
      ArtifactKeeper__Username: svc-marketplace-store
      ArtifactKeeper__Password: ${ARTIFACT_KEEPER_PASSWORD}
      Auth__UserJwt__SigningKey: ${PORTAL_SIGNING_KEY}
      Auth__LdapDomain: contoso.internal
      Auth__LdapServer: dc1.contoso.internal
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
      - "8080:8080"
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

1. **Reverse proxy.** Firewall port 8080 so only the proxy reaches it. Terminate TLS there and preserve `Authorization` and `WWW-Authenticate` in both directions. The configured public URL determines external links. Forwarded headers cannot supply an identity. Allow request bodies of at least 51 MB.
2. **Admins.** Use `Auth__AdminGroup`, or `Auth__AdminAccounts__0`, `__1`, and so on. An entry with a domain (`CONTOSO\alex`) matches that account only; a bare `alex` matches that user name in any domain.
3. **Check it.** `curl https://marketplace.contoso.internal/api/health` shows the server version, the client versions, the sign-in schemes, `"artifactStore": "ok"`, and `"ldap": "ok"` when a domain is set. Then open the portal in Edge on a domain PC: it knows who you are without asking.

Migrations run when the server starts (`Database:MigrateOnStartup`). The image's health check calls `/api/health`.

### Configuration

| Setting                                                     | Default                                               | Meaning                                                                                                                                                                   |
| ----------------------------------------------------------- | ----------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ConnectionStrings:Marketplace`                             | required                                              | PostgreSQL connection string.                                                                                                                                             |
| `Server:PublicBaseUrl`                                      | always set it                                         | Required. The HTTPS base clients reach; every link and download URL is built from it.                                                                                     |
| `Server:DownloadsPath`                                      | `/srv/downloads` in the image                         | Folder served at `/downloads`: the installer `manifest.json` and `releases/`.                                                                                             |
| `Server:CliDownloadsPath`                                   | `/app/downloads` in the image                         | Folder baked into the image holding `linux-x64/agent-plugins`, served at `/downloads` after `DownloadsPath`, so a mounted downloads volume never hides it.                |
| `ArtifactKeeper:BaseUrl`, `Repository`, `Prefix`            | `http://artifact-keeper:8080`, `files`, `marketplace` | Where package versions are stored.                                                                                                                                        |
| `ArtifactKeeper:Username`, `Password`                       | empty                                                 | The service account.                                                                                                                                                      |
| `Auth:EnableNegotiate`                                      | `true`                                                | Kerberos sign-in in production. Development disables it by default.                                                                                                       |
| `Auth:LdapDomain`, `Auth:LdapServer`                        | unset                                                 | AD DNS domain and controller FQDN. Group lookup uses SASL GSSAPI by default. A failed lookup prevents Windows sign-in.                                                    |
| `Auth:LdapMachineAccountName`, `LdapMachineAccountPassword` | unset                                                 | Bind LDAP with a password instead of the client keytab.                                                                                                                   |
| `Auth:AdminAccounts`, `Auth:AdminGroup`                     | empty                                                 | Who may use `/api/v2/admin` and the Admin page.                                                                                                                           |
| `Auth:OfficialPublishers`                                   | empty                                                 | Who may publish to `official`.                                                                                                                                            |
| `Auth:Machines`                                             | empty                                                 | OIDC issuers pipelines and workloads sign in with: `{ Authority, Audience, AccountClaim, Prefix }` each. See [Publish from Git](ci.md#an-oidc-identity-no-stored-secret). |
| `Auth:UserJwt:SigningKey`                                   | unset                                                 | Required for Windows portal sign-in. Supply a random secret of at least 32 bytes shared across replicas.                                                                  |
| `Auth:UserJwt:Authority`, `Audience`, `AccountClaim`        | unset                                                 | Optional external delegated user issuer. Tokens must include a delegated scope.                                                                                           |
| `Client:MinimumVersion`, `LatestVersion`                    | `2.0.0`, `2.0.0`                                      | Older desktop apps and CLIs get `426 Update Agent Plugins` from everything except `/api/v2/me` and `/api/v2/events`. Below `LatestVersion`, the app offers the update.    |
| `Mcp:AllowedRemoteDomains`                                  | empty                                                 | Hosts of internal remote MCP servers: `*.contoso.internal` (any subdomain) or an exact host. A remote server elsewhere is `external-remote`.                              |
| `Mcp:AutoApproveInternalRemote`                             | `true`                                                | A version whose servers are all internal remote needs no admin review.                                                                                                    |
| `Catalog:OnboardingBundle`                                  | `official/onboarding`                                 | The bundle clients offer on first launch, when it exists and the caller may see it.                                                                                       |
| `Metrics:BearerToken`                                       | unset                                                 | When set, a `/metrics` scrape must send `Authorization: Bearer <token>`; unset leaves `/metrics` open.                                                                    |
| `Notifications:WebhookUrl`                                  | unset                                                 | Receives `POST { text, link }` for each new MCP review and problem report, for example a Teams incoming webhook.                                                          |
| `RateLimits:WritesPerMinute`, `UploadsPerHour`              | `120`, `60`                                           | Per-account limits on changes and on publishes. Reads are never limited.                                                                                                  |
| `Database:MigrateOnStartup`                                 | `true`                                                | Applies ordered SQL migrations using the existing EF history table.                                                                                                       |

[`server/openapi.json`](../server/openapi.json) documents the REST contract. The [discovery pilot](discovery.md) covers the MCP endpoint and review flow.

### Switch an existing V2 service to Rust

1. Save a database dump, the previous image digest and configuration, and a consistent copy of the artifact repository. Rehearse the restore and upgrade on a disposable copy. The new server reads the existing migration history. A missing or unknown history entry stops startup.
2. Supply the shared portal signing key, public origin, controller name, trusted roots and a keytab readable by UID 1654. Check the database connection string against the [supported formats](../server/README.md). Remove obsolete external validator and forwarded-proxy settings. Set a writable private temporary directory for downloads and Kerberos replay protection.
3. Pause writes and replace the API. Confirm health, Kerberos group access, the portal exchange, the CLI, an existing private download and workload sign-in through the ingress. Compare permissions and archive hashes before resuming writes.
4. On failure, keep writes paused. Return to the previous image and configuration, restoring the paired backups if the previous image cannot read the upgraded schema. If writes have resumed, preserve and reconcile them before restoring backups. See the [verification record](rust-api.md#verification-record) for checks that still require the target environment.

## 3. Upgrade from V1

> [!WARNING]
> The V2 database migration cannot be rolled back. Dump the database before you start the V2 image, and keep the V1 image tag until the upgrade has been checked.

1. **Back up.** `pg_dump -Fc` the database (see [Back up and restore](#8-back-up-and-restore)). Artifact Keeper needs no migration: V2 reads every V1 archive at its stored path, `….alt.zip` ones included.
2. **Start the V2 image.** The `V2` migration runs at startup. It merges each person's account spellings (`CONTOSO\alex`, `alex@contoso.internal`, a bare `alex`) into one user, turns team members into owners and publishers, moves `app:` and `github:` members to OIDC publishers, moves MCP approval from packages to versions, and moves problem reports to package feedback. It drops share links, invite links, suggestions, and the generated namespace archives.
3. **Update the clients.** A V1 app or CLI gets `426 Update Agent Plugins` from a V2 server whatever `Client:MinimumVersion` says, and a V2 app can't use a V1 server, so schedule the server upgrade and the fleet push together: copy the V2 installers into the downloads folder before you start the V2 image, so the `426` page has something to offer, then push them with Intune as below. On its first launch the V2 desktop app moves the V1 ledger (`installations.json`, Ledger v4) into its SQLite database (`state.db`, Ledger v5), re-keying each installation to `ns/pkg@ver`. It does not rewrite installed skill files, and MCP approvals and saved variables carry over. Installed names stay `{ns}-{component}`.
4. **If you must roll back**, stop the V2 container, restore the dump into an empty database with `pg_restore`, and start the V1 image tag. Anything published after the upgrade is lost from the index.
5. **Move pipelines.** V1's `ci/publish-skills` action and template are gone. Teams copy a template from [`ci/`](../ci/) and keep their OIDC identity (now an OIDC publisher) or switch to a scoped token. See [Publish from Git](ci.md).

## 4. Roll out the Windows app

### Install it

`pnpm tauri build` on Windows builds two installers into `target/release/bundle/` (`nsis/` and `msi/`); CI uploads them as the `windows-application-bundles` artifact of the Windows job. Both carry the desktop app (`agent-plugins-app.exe`), the CLI (`agent-plugins.exe`), and a bundled `uv` and `uvx` in `tools\`, so a PC behind a proxy or Defender rules needs no `uv` download.

| Installer                         | Installs for                                                                                                                                         | Silent command                                                                    |
| --------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------- |
| `Agent Plugins_<v>_x64-setup.exe` | The current user, in `%LOCALAPPDATA%\Agent Plugins`. Needs no admin rights.                                                                          | `"Agent Plugins_2.0.0_x64-setup.exe" /S`                                          |
| `Agent Plugins_<v>_x64_en-US.msi` | Every user when run elevated; the current user with `ALLUSERS=""`. In Intune, upload it as a line-of-business app, which detects it by product code. | `msiexec /i "Agent Plugins_2.0.0_x64_en-US.msi" /qn` (add `ALLUSERS=""` per user) |

The app needs the Microsoft Edge WebView2 Runtime. Windows 11 includes it; on Windows 10 the installers download it, which fails without internet access, so deploy the WebView2 Evergreen Standalone Installer first. The app and CLI put their folder and `tools\` on the user `PATH`; uninstalling takes them off.

### Point it at your marketplace

Set these values under `HKLM\Software\Policies\AgentPlugins` through Group Policy Preferences or an Intune platform script. An Intune script must run as SYSTEM (not with the user's credentials) and in the 64-bit PowerShell host.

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

### Let MCP servers sign in as the user

An internal MCP server that accepts Kerberos or Entra sign-in needs no API key. The AI app runs `agent-plugins mcp-bridge` as a local server ([how it works](cli.md#mcp-bridge)), and the bridge forwards each request to the remote server with the user's own sign-in. Four things must line up:

1. The MCP server accepts Negotiate, which needs its own SPN, `HTTP/<its host>`, as in [Set up Kerberos](#1-set-up-kerberos); or it accepts Entra tokens.
2. Its package declares `"auth": "negotiate"` or `"auth": "entra"` in the MCP document ([MCP documents](ci.md#mcp-documents)).
3. The server lists the host in `Mcp:AllowedRemoteDomains`, so the version is `internal-remote` and needs no admin review.
4. The PCs list the host in the `AllowedAuthDomains` policy above. The bridge sends a user's sign-in to no other host.

### Let the portal open the app

The portal's **Install** button opens an `agent-plugins://install/…` link, and Edge and Chrome ask once per site. Set the policy `AutoLaunchProtocolsFromOrigins`, in `HKLM\Software\Policies\Microsoft\Edge` and `HKLM\Software\Policies\Google\Chrome`, to this JSON as one `REG_SZ` string, or through the browsers' administrative templates:

```json
[{ "protocol": "agent-plugins", "allowed_origins": ["https://marketplace.contoso.internal"] }]
```

### Publish installers on the download page

The portal's download button reads `/downloads/manifest.json` from `Server:DownloadsPath` (the `./downloads` folder in the compose file, which can start empty). Copy the installer to `downloads/releases/<version>/`, and write `manifest.json` by hand in the shape of `server/releases/manifest.json`: for each platform, `file` is the path below `downloads/`, with its `sizeBytes` and lowercase `sha256` (`Get-FileHash -Algorithm SHA256`). After copying a release, set `Client__LatestVersion` and restart. Raise `Client__MinimumVersion` only when older clients must stop.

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

1. **Remove it from every machine.** On the package page choose **Revoke**, or `PUT /api/v2/packages/{ns}/{pkg}/revoke`. Every running desktop app uninstalls it at its next sync, within 15 minutes; a PC whose app isn't running does so within 15 minutes of its next start. A container image built with `export` keeps its copy until it is rebuilt, so rebuild those too. Team owners and admins can revoke; only an admin can undo an admin's revocation (`DELETE` on the same path).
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
