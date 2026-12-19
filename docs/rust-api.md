# Marketplace API in Rust

## System overview

The marketplace runs as one Rust service. It serves the Basis web portal, the V2 API and the Linux CLI download. The Windows desktop agent and CLI run on the employee’s machine. Both use the same client engine to install, update and remove packages.

```mermaid
flowchart TB
  desktop["Tauri desktop"] --> core["agent-plugins-core"]
  cli["CLI"] --> core
  core --> local["SQLite ledger and AI agent files"]
  core -->|HTTPS| api["Axum API"]
  portal["Basis portal"] -->|HTTPS| api
  core -->|links| package["agent-plugins-package"]
  api -->|links| package
  api --> auth["Kerberos, AD groups and OIDC"]
  api --> db[("PostgreSQL")]
  api --> artifacts["Artifact Keeper"]
```

The two arrows marked **links** are compile-time dependencies. The API and client each validate packages in their own process using `agent-plugins-package`.

| When changing                        | Start here                                                                                                                                                                                    |
| ------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| What a valid package contains        | [Package library](../crates/agent-plugins-package/src/lib.rs) for manifests, MCP definitions, inspection, archives, digests, catalog types and Cowork export                                  |
| Who may see, publish or approve it   | [Authentication](../server/src/auth/), [request policy](../server/src/policy.rs) and [access rules](../server/src/access/)                                                                    |
| What happens during publication      | [Publishing](../server/src/publish/) for validation and metadata, [storage](../server/src/storage.rs) for immutable archives and [delivery](../server/src/delivery.rs) for verified downloads |
| What an assistant can discover       | [Discovery](../server/src/discovery/) for MCP tools and review pages, [package facts](../server/src/facts.rs) for the data shared with publishing                                             |
| How a package reaches a local AI agent | [Client core](../crates/agent-plugins-core/src/) for adapters, planning, installation and rollback                                                                                            |
| What users see                       | [Desktop](../src/), [CLI](../crates/agent-plugins-cli/src/) or [web portal](../website/). The portal client derives from the [REST contract](../server/openapi.json).                         |

A publish request passes through identity and access checks, then through package inspection. The service stores the immutable archive in Artifact Keeper and records the version and digest in PostgreSQL. A client polls its permission-filtered catalog and downloads an archive only when needed. The client verifies the digest, plans the local changes and records the installation in SQLite.
