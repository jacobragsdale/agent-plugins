# Agent Guide

## Layout

| Path | Role |
| --- | --- |
| `crates/agent-plugins-package` | Shared manifests, MCP definitions, listing metadata, validation, staging, ranked search, and wire types. Linked by both CLI and server. |
| `crates/agent-plugins-core` | Target adapters, planner, transactional executor, SQLite ledger, marketplace client, and proxy/env helpers. |
| `crates/agent-plugins-cli` | `agent-plugins` binary (CLI, setup wizard, `agent-plugins://` link handler), plus the maintainer tools `generate-schema` and `sign-release`. |
| `server/` | Axum V2 API, Kerberos/LDAP/OIDC/token auth, PostgreSQL migrations (`server/migrations/`), Azure Blob Storage for package archives (`src/storage/blob.rs`), the `copy-archives` migration tool, and integration tests. |
| `website/` | `@basis/ui` + React 19 + TanStack Router/Query web portal (Node 26, pnpm 12, Vite+), embedded into `/app/wwwroot` by `server/Dockerfile`. |
| `schemas/v2/` | JSON Schemas generated from Rust types (`source-manifest.schema.json`, `discovery.schema.json`). |
| `marketplace/skills/` | Bundled `official` skills (`agent-plugins`, `publish`) embedded into the CLI. |
| `ci/azure-pipelines.yml` | The pipeline a **team** copies to publish its plugins, served at `/ci/azure-pipelines.yml`. This repository's own CI is `.github/workflows/ci.yml`. |
| `evals/` | End-to-end contract tests that run a real server, database, and helper ([README](evals/README.md)). |
| `docs/` | The [overview deck](docs/agent-plugins-overview.pdf), helper releases, Azure Blob Storage, and the move of an existing deployment to 3.0. |
| `examples/hello/` | Sample package used by CLI help and tests. |
| `scripts/website-pnpmfile.cjs` | Points the portal's install at the packed `@basis/ui` tarball. |
| `scripts/generate_overview_pdf.py` | Source for the overview deck. Run `uv run scripts/generate_overview_pdf.py` to rebuild the PDF. |

## Verification

The Cargo workspace sets `[workspace.lints.rust] warnings = "deny"`. Keep `cargo fmt`, `cargo clippy`, and tests completely clean, and cap parallelism to avoid exhausting shared hosts:

```sh
# Rust workspace
cargo fmt --all --check
CARGO_BUILD_JOBS=4 cargo clippy --locked --workspace --all-targets -- -D warnings
CARGO_BUILD_JOBS=4 cargo test --locked --workspace -- --test-threads=4
CARGO_BUILD_JOBS=4 cargo build --locked --release -p agent-plugins-cli

# Server with Linux Kerberos + PostgreSQL integration tests (requires libkrb5-dev, libclang-dev)
TEST_DATABASE_URL=postgres://marketplace:marketplace@127.0.0.1:5432/marketplace \
  CARGO_BUILD_JOBS=4 cargo clippy --locked -p agent-plugins-server --features kerberos --all-targets -- -D warnings
TEST_DATABASE_URL=postgres://marketplace:marketplace@127.0.0.1:5432/marketplace \
  CARGO_BUILD_JOBS=4 cargo test --locked -p agent-plugins-server --features kerberos -- --test-threads=4

# Web portal (needs the packed @basis/ui: README, "Porting to work", step 1)
cd website
pnpm install --frozen-lockfile --config.pnpmfile=../scripts/website-pnpmfile.cjs
node_modules/.bin/tsc --noEmit
node_modules/.bin/vp build
BASIS_TEST_DOM=node node_modules/.bin/vp test run --maxWorkers=2 # leaves out *.browser.test.tsx

# End-to-end contracts, and every page and control of the built portal (Docker, Chromium: evals/README.md)
python3 -m unittest discover -s evals/tests
python3 -m evals smoke --build
python3 -m evals portal
```

Without `TEST_DATABASE_URL`, PostgreSQL integration tests return early. Set `TEST_STORAGE__*` (for example the Azurite settings in [`docs/azure-blob-storage.md`](docs/azure-blob-storage.md)) to run the store contract and integration tests against Azure Blob Storage instead of disk. A tracked pre-commit hook lives in `.githooks/pre-commit` (`git config --local core.hooksPath .githooks`).

## Safe local testing

Debug builds honor `AGENT_PLUGINS_QA_ROOT` (must be an absolute path under the system temp dir) to relocate all home, config, data, and cache paths:

```sh
AGENT_PLUGINS_QA_ROOT="$(mktemp -d)" CARGO_BUILD_JOBS=4 cargo run -p agent-plugins-cli --bin agent-plugins -- doctor --json
```

Use `AGENT_PLUGINS_MARKETPLACE_URL` and `AGENT_PLUGINS_DEV_USER` (plus optional `AGENT_PLUGINS_DEV_GROUPS`) to exercise a local Development server without touching real agent configs.

## Key invariants

- **Schemas and validation**: Rust types in `crates/agent-plugins-package/src/{manifest.rs,listing.rs}` are authoritative. After changing them, run `cargo run -p agent-plugins-cli --bin generate-schema` — golden tests enforce schema parity. Fetched manifests parse tolerantly; publishing and validation are strict.
- **Transactional writes**: Only `crates/agent-plugins-core/src/executor/` writes managed skills and agent settings (stage -> journal -> activate, rollback on failure; AST edits via `managed_documents.rs`). Adapters in `adapters.rs` are pure planners.
- **Windows link launcher**: `crates/agent-plugins-cli/build.rs` compiles and embeds `windows_link.rs` (windowless `agent-plugins://` dispatcher).
- **Self-update**: Read ["Rules for changing the update code"](docs/release-helper.md#rules-for-changing-the-update-code) before touching `self_update.rs`, `release.rs`, or the local database. A mistake there strands every installed helper.
- **Database migrations**: Never edit applied scripts in `server/migrations/`. Add new migrations sequentially and register them in `server/src/db.rs::MIGRATIONS`.
- **API parity**: Keep `website/src/api/client.ts` aligned with server routes in `server/src/`.
- **One server replica**: Device reviews (`POST /api/v2/device-review`) and rate limits live in process memory, so a second replica breaks installs from the portal.

## Rules

- Keep public-repo hygiene: use `contoso` / `example.com` placeholders only; never commit real hostnames, team names, personal data, or secrets. Mark work-only changes with `PORT:`.
- Never run `docker system prune` or remove containers/images by pattern; name only exact resources you created.
