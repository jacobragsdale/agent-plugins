# Marketplace server

The .NET 10 API that the Agent Plugins app and CLI talk to. It keeps users, teams, the package index, MCP reviews, feedback, and usage in PostgreSQL, and stores every published version immutably in Artifact Keeper. Every route is under `/api/v2`, plus `/api/health` and the Prometheus `/metrics`. [ADR 0004](../docs/decisions/0004-internal-marketplace.md) records the design; [the API reference](../docs/marketplace-api.md) documents the endpoints.

## Layout

| Path                                  | Purpose                                                                  |
| ------------------------------------- | ------------------------------------------------------------------------ |
| `src/Marketplace.Api`                 | The API: auth, data model, Artifact Keeper client, publish, events.      |
| `src/Marketplace.Api/Data/Migrations` | EF Core migrations; applied at startup (`Database:MigrateOnStartup`).    |
| `tests/Marketplace.Api.Tests`         | Integration tests against a throwaway PostgreSQL container.              |
| `Dockerfile`                          | Multi-stage image: Rust validator, .NET publish, ASP.NET runtime + krb5. |
| `compose.yaml`                        | Local Development stack with the `X-Dev-User` header enabled.            |
| `openapi.json`                        | Generated from `/openapi/v1.json`; regenerate after changing endpoints.  |
| `releases/`                           | Installers and `manifest.json` for the portal's download page.           |

## Run locally

```bash
cargo build --manifest-path ../src-tauri/Cargo.toml --no-default-features --features tools --bin validate-source
dotnet run --project src/Marketplace.Api      # Development: DevHeader enabled, PostgreSQL on localhost
curl -H 'X-Dev-User: CONTOSO\jane' http://localhost:8080/api/v2/me
```

Or `docker compose up --build` from this directory. Publishing needs a reachable Artifact Keeper (`ArtifactKeeper__*`).

The image also carries the web portal (`website/`, built in the Dockerfile's `web` stage) under `wwwroot` and the JSON Schemas under `wwwroot/schema`, and serves installers from `Server__DownloadsPath` at `/downloads` (`releases/` in the compose file). Running with `dotnet run` serves the API only unless you copy a portal build into `src/Marketplace.Api/wwwroot`; for portal work use the Angular dev server ([website/README.md](../website/README.md)).

## Authentication

Production registers only `Negotiate` (Kerberos). The container needs:

1. An AD service account with the SPN `HTTP/<server fqdn>` (`setspn -S HTTP/marketplace.corp.example svc-marketplace`).
2. A keytab for that account (`ktpass`), mounted at `/etc/krb5.keytab` with `KRB5_KTNAME` pointing at it, and a `krb5.conf` for the realm.
3. `Auth__LdapDomain=corp.example` if group-based admin or AD groups in share lists are wanted. Groups arrive as the AD group's CN. LDAP binds with the Kerberos client keytab named by `KRB5_CLIENT_KTNAME` (usually the same keytab), or with `Auth__LdapMachineAccountName` and `Auth__LdapMachineAccountPassword`; `/api/health` reports `"ldap": "ok"` once a bind works. Teams need no directory: anyone creates one in the portal, the app, or the CLI.

Negotiate on Linux is Kerberos-only: clients must use the fully qualified name in the URL, and clocks must agree within five minutes. The app's preflight checks both.

CI pipelines sign in with a bearer token from an issuer listed in `Auth__Machines__N__*` (Entra ID or GitHub Actions), and publish to the teams whose owners added their subject as an OIDC publisher. A team owner can instead issue a scoped token (`ap_pub_…` to publish, `ap_read_…` to read, optionally narrowed to one bundle); only its SHA-256 is stored. Pipelines and tokens can only read, publish, and report usage; see [Publish skills from CI](../docs/publish-from-ci.md).

`Auth__AllowDevHeader=true` trusts `X-Dev-User`; use it only where a domain is unavailable (the home lab). `ASPNETCORE_ENVIRONMENT=Development` turns it on regardless. Outside Development beside Negotiate the server logs a startup warning, because anyone who can reach it can then claim any account. `Auth__EnableNegotiate=false` exists for the test host.

## Configuration

Every setting in [the API reference](../docs/marketplace-api.md#configuration) can be supplied as `Section__Key` environment variables. [Roll out Agent Plugins in a company](../docs/rollout-guide.md) walks through a production deployment: Kerberos, a compose file without the development header, the reverse proxy, backups, pointing the desktop fleet at the server by policy, and responding to an incident.

## Tests

```bash
dotnet run --project tests/Marketplace.Api.Tests
```

The suite starts PostgreSQL through Testcontainers, replaces Artifact Keeper with an in-memory store, and needs the real Rust validator: build it as above, or set `MARKETPLACE_VALIDATOR` to its path.

## Upgrading from V1

The `V2` migration runs at startup like any other and keeps every stored archive path, `….alt.zip` ones included. It merges each person's account spellings (`CONTOSO\jane`, `jane@contoso.com`, a bare `jane`) into one user, turns team members into owners and publishers, moves `app:` and `github:` members to OIDC publishers, moves MCP approval from packages to versions, and moves feedback reports to package feedback. It drops share links, suggestions, and generated namespace archives, and it can't be rolled back: take a database backup first. V1 apps get `426 Update Agent Plugins` until they update.

## Regenerate the OpenAPI document

```bash
ASPNETCORE_ENVIRONMENT=Development Database__MigrateOnStartup=false Kestrel__Endpoints__Http__Url=http://127.0.0.1:5088 \
  dotnet run --project src/Marketplace.Api --no-launch-profile &
curl -sf --retry 30 --retry-connrefused --retry-delay 1 -o openapi.json http://127.0.0.1:5088/openapi/v1.json
kill $!
pnpm --dir .. exec prettier --write server/openapi.json
```

The document needs no database. Keep port 5088: the document records the URL it was served from, and CI regenerates it the same way and fails when the checked-in copy differs.
