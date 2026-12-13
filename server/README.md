# Marketplace server

The Axum API, static portal and downloads run in one container. SQLx connects to PostgreSQL. Artifact Keeper holds immutable package archives. The CLI and API share validation and export through `agent-plugins-package`. See the [design and migration plan](../docs/rust-api.md) and [rollout guide](../docs/rollout.md).

## Run locally

From the repository root, with the packed Basis UI at `../basis-ui-dist/basis-ui.tgz`, run

```sh
docker compose -f server/compose.yaml up --build
curl -H 'X-Dev-User: CONTOSO\jane' http://127.0.0.1:8080/api/v2/me
```

The local stack binds to loopback, uses a persistent development volume for uploads and creates its own PostgreSQL database. For a fast edit loop, provide a local PostgreSQL database URL in `DATABASE_URL` and run the server directly.

```sh
ASPNETCORE_ENVIRONMENT=Development MARKETPLACE_LISTEN=127.0.0.1:8080 \
  ArtifactKeeper__LocalPath="$HOME/.cache/agent-plugins-dev" \
  CARGO_BUILD_JOBS=4 cargo run -p agent-plugins-server
```

Development accepts `X-Dev-User`, optional `X-Dev-Groups`, and Basis development tokens. Never expose it to other users. Production ignores these headers. Use `Server__WebRoot` to point at a built portal. `Server__DownloadsPath` takes precedence over `Server__CliDownloadsPath`.

## Identity

Linux production builds use `--features kerberos`, MIT Kerberos and LDAP. On Debian install libkrb5-dev and libclang-dev for the build. Mount a keytab and realm configuration for the HTTP service. Each request supplies its own Kerberos proof. A proxy must forward the Authorization and WWW-Authenticate headers unchanged. Configure the external origin with `Server__PublicBaseUrl`. Forwarded identity and host headers have no authority.

- Windows portal sign-in exchanges a Negotiate-authenticated request for a short-lived JWT. Set `Auth__UserJwt__SigningKey` to a random secret of at least 32 bytes shared by all replicas. Direct CLI authentication needs a domain login. NTLM is unsupported.
- For directory roles set `Auth__LdapDomain` and `Auth__LdapServer` to the realm DNS name and controller FQDN. The default bind uses SASL GSSAPI with confidentiality. Configure both LDAP machine account settings for a verified LDAPS password bind. Nested membership uses AD's transitive member matching rule and group CNs. Require unique group names. With LDAP enabled a failed bind or ambiguous user prevents sign-in.
- For delegated user tokens set `Auth__UserJwt__Authority`, `Audience`, and `AccountClaim` under the same prefix. Require a delegated scope in `scp`. Prefer a claim whose domain corresponds to the Windows NetBIOS domain. Configure app-only providers independently under `Auth__Machines__0__Authority`, `Audience`, `AccountClaim`, and `Prefix`. The issuer must match the discovery document exactly. RS256 and ES256 keys are refreshed from HTTPS JWKS. A pipeline only gets explicitly granted privileges.
- Scoped team credentials retain their original hashes, scopes and expiry. They cannot exchange credentials for a portal login.

## Contracts and persistence

Edit [openapi.json](openapi.json) with any REST change. `src/contract.rs` projects it to the Basis form. Start the API and run `cd website && vp run client-pull http://127.0.0.1:8080/openapi/portal.json`. The tests compare the entire portal input, probe all documented methods and check that unauthenticated routes stay restricted. JSON-RPC and review pages sit outside the REST document.

Set `DATABASE_URL` to a PostgreSQL URL, or supply `ConnectionStrings__Marketplace` with a URL or semicolon-delimited Host, Port, Database, Username, Password and SSL Mode fields. The latter setting takes precedence. Use a URL with encoded credentials for special characters. The server rejects unknown connection-string options.

The seven historical SQL scripts came from the EF migrations, including the V1 data conversion. They keep the same migration IDs, product versions and history table. Add each new script to `db::MIGRATIONS` with its history insertion. Never edit an applied script. Startup serializes upgrades and rejects unknown or incomplete histories. Set `Database__MigrateOnStartup=false` for a pre-migrated database. Back up the database and artifact store before upgrading.

## Test

Use a disposable PostgreSQL 16 instance. The test role needs permission to create databases. Each database test uses a random name, a temporary artifact store, and an isolated configuration. Without `TEST_DATABASE_URL` the tests requiring PostgreSQL return early.

```sh
export CARGO_BUILD_JOBS=4
export TEST_DATABASE_URL=postgres://marketplace:marketplace@127.0.0.1:5432/marketplace
cargo test -p agent-plugins-server --features kerberos -- --test-threads=4
cargo clippy -p agent-plugins-server --features kerberos --all-targets -- -D warnings
```

The portable workspace builds without the Kerberos feature. For a production smoke, run the image as UID 1654 with a read-only root and writable temporary filesystem. Verify health, Windows authentication through the ingress, group membership, workload separation, a private publish and download, and a rollback using test data.
