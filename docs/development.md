# Work on Agent Plugins

Practical routes through this repository: getting it running, the verification loop, and the recurring changes: a target adapter, the manifest contract, the executor, a preflight check, the IPC surface, and the server.

## Layout

| Path                           | What it is                                                                                                                                                                                                                                                                                           |
| ------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `Cargo.toml`                   | The Cargo workspace. Shared version (`2.0.0`), lints (`[workspace.lints.rust] warnings = "deny"`), and the release profile.                                                                                                                                                                          |
| `crates/agent-plugins-package` | Shared manifests, archive extraction, validation, inspection, catalog types and Cowork export.                                                                                                                                                                                                       |
| `crates/agent-plugins-core`    | Adapters, planner, transactional executor, ledger, marketplace client and the `mcp-bridge` engine.                                                                                                                                                                                                   |
| `crates/agent-plugins-env`     | Host environment setup and `doctor`: bundled `uv` on `PATH`, `UV_SYSTEM_CERTS`, the internal PyPI index in `uv.toml` and `UV_DEFAULT_INDEX`, proxy variables, the user environment, and deep-link registration. It depends on nothing else in the workspace, so it can move into a separate program. |
| `crates/agent-plugins-cli`     | The `agent-plugins` binary, plus `validate-source` and `generate-schema`.                                                                                                                                                                                                                            |
| `src-tauri`                    | The Tauri 2 desktop shell, package `agent-plugins-app`: window, tray, scheduler, notifications, and the IPC commands.                                                                                                                                                                                |
| `src/`                         | The React window: presentation and Zod validation only.                                                                                                                                                                                                                                              |
| `website/`                     | The standalone `@basis/ui` + React 19 web portal (Vite+, Node 26), built into the server image. See [website/README.md](../website/README.md).                                                                                                                                                       |
| `server/`                      | The Rust marketplace API and its integration tests. See [server/README.md](../server/README.md).                                                                                                                                                                                                     |
| `schemas/`                     | JSON Schemas generated from the Rust manifest types.                                                                                                                                                                                                                                                 |
| `ci/`                          | Pipeline templates teams copy. See [Publish from Git](ci.md).                                                                                                                                                                                                                                        |
| `marketplace/skills/`          | The `official` skills: `agent-plugins` (teaches agents the CLI), `feedback`, and `publish`.                                                                                                                                                                                                          |

## Set up and run

Install Rust, Node.js 22, pnpm 11.9.0, and the [Tauri platform prerequisites](https://v2.tauri.app/start/prerequisites/). Server work also needs PostgreSQL or Docker. The Linux Kerberos build uses libkrb5-dev and libclang-dev.

```bash
pnpm install
pnpm tauri dev
```

`pnpm install` also configures the tracked pre-commit hook, which runs `pnpm format:check` and `cargo fmt --all --check`.

Run the CLI without a window with `cargo run -p agent-plugins-cli -- <command>`.

### Keep builds small on shared hosts

A full workspace build runs many `rustc` processes at once and can exhaust a shared machine's memory. Cap it, as CI does:

```bash
export CARGO_BUILD_JOBS=4
cargo test --workspace -- --test-threads=4
```

## Verify a change

Run what the change touched, and everything before you push. CI (`.github/workflows/ci.yml`) runs the same commands on Ubuntu and Windows.

```bash
# Rust workspace
cargo fmt --all --check
CARGO_BUILD_JOBS=4 cargo clippy --workspace --all-targets -- -D warnings
CARGO_BUILD_JOBS=4 cargo test --workspace -- --test-threads=4
CARGO_BUILD_JOBS=4 cargo build --release -p agent-plugins-cli      # the headless CLI, no GUI dependencies
CARGO_BUILD_JOBS=4 cargo build --release -p agent-plugins-env      # the env crate on its own

# Desktop window (src/)
pnpm typecheck
pnpm lint                      # eslint, zero warnings
pnpm test                      # vitest
pnpm format:check              # prettier, whole repository
pnpm build

# Web portal (website/ — standalone Vite+ / Node 26 app, detached from root pnpm-workspace.yaml)
cd website && vp run verify
```

Lints are denied workspace-wide, so `cargo check`, `cargo test`, and rust-analyzer fail on a warning locally, not only in CI. Don't land dead code or unused fields.

`pnpm test` runs Vitest over `src/`: the pure logic in `src/lib/` and `src/ipc/client.ts`, and the IPC contract, which parses the Rust-generated `src/ipc/fixtures/app-state.json` with the Zod schemas. Components have no tests: the behavior that decides what is written lives in Rust, so a change that matters there belongs in a Rust test.

Rust tests build real trees in `tempfile` directories and drive the actual planner, executor, and ledger. Copy the shape from `crates/agent-plugins-core/src/application/project.rs`: build a `SystemPaths` under a temp root, write a source tree, `read_manifest_catalog`, then assert on what the code produced. The env crate goes through its `Host` trait, so its tests run against an in-memory host and a mock PyPI server instead of the real machine.

## Run against throwaway state

A debug build honours `AGENT_PLUGINS_QA_ROOT`, which relocates the home, config, data, and cache roots. It must be an absolute path strictly beneath the system temp directory; anything else is refused, so a mistake cannot point the app at a real home. Release builds ignore it.

```bash
AGENT_PLUGINS_QA_ROOT="$TMPDIR/agent-plugins-qa" pnpm tauri dev
```

Use it whenever a change writes files: it is the only safe way to exercise install, restore, rollback, and reset without touching your own AI apps. To talk to a local server, a debug build takes `AGENT_PLUGINS_MARKETPLACE_URL`, and `AGENT_PLUGINS_DEV_USER` (with optional `AGENT_PLUGINS_DEV_GROUPS`) signs in with the development header that only a Development server trusts.

## Add or change a target adapter

An adapter is a pure planner. It may inspect a validated component and the detected profile; it may not write files, start processes, change the ledger, download anything, or swallow an error.

1. Add the target and its pinned dialect (`<target>-<yyyy-mm>`) to `adapters.rs` and `agent_profiles.rs` in `agent-plugins-core`, and its detection to `agent_profiles.rs`. Detection is the configuration set: an installed app is configured, a removed one is dropped, and a probe that times out keeps the app as it was. Make detection conservative: leftover editor config from an uninstalled IDE is not an install. The one exception a person makes, keeping a package out of an app, lives in `choices.rs` and is applied before your adapter runs.
2. Return a capability result for every component kind: `native`, `losslessTranslation`, `lossyTranslation`, `unsupported`, or `blocked`. A lossy result lists each lost semantic; `unsupported` and `blocked` carry an actionable reason and are never collapsed into success. An unknown dialect may use only the shared `~/.agents/skills` folder.
3. Emit desired resources and let the planner coalesce them. Every target except Claude Code shares one namespaced skill in `~/.agents/skills`. An MCP entry uses the app's own key, `type` values, and `${NAME}` spelling (`EnvSyntax` in `adapters.rs`); return `unsupported` with the plain reason for anything the app cannot express.
4. Add fixtures for the desired resources and for coalescing, plus transaction and drift coverage for every resource type you emit.
5. Verify on the real client in a disposable home. Record the app version, the OS, the reload boundary, and whether the evidence is file-only or observed runtime discovery. A file on disk is not proof the app loaded it.

Current MCP spellings:

| Target                             | Key           | `type` for stdio / streamable HTTP / SSE | `${NAME}` becomes                                                           |
| ---------------------------------- | ------------- | ---------------------------------------- | --------------------------------------------------------------------------- |
| Claude Code                        | `mcpServers`  | `stdio` / `http` / `sse`                 | `${NAME}`                                                                   |
| Cursor                             | `mcpServers`  | `stdio` / `streamable-http` / `sse`      | `${env:NAME}`                                                               |
| GitHub Copilot, `mcp-config.json`  | `mcpServers`  | `local` / `http` / `sse`                 | `${NAME}`                                                                   |
| GitHub Copilot, VS Code `mcp.json` | `servers`     | `stdio` / `http` / `sse`                 | `${env:NAME}`                                                               |
| OpenCode                           | `mcp`         | `local` / `remote` / unsupported         | `{env:NAME}`                                                                |
| Codex, ChatGPT, Grok Build (TOML)  | `mcp_servers` | no `type` / no `type` / unsupported      | forwarded through `env_vars`, `env_http_headers`, or `bearer_token_env_var` |
| Claude Desktop                     | `mcpServers`  | `stdio` only                             | unsupported                                                                 |

Settings files are edited through their syntax tree (`managed_documents.rs`): the entry is added, replaced, or removed, and other keys keep their order, formatting, and comments.

## Change the manifest contract

The Rust types are authoritative and the JSON Schemas are generated from them.

1. Change the types in `crates/agent-plugins-package/src/manifest.rs` (or `mcp.rs` for the MCP document).
2. Regenerate the checked-in schemas, then format them:

   ```bash
   cargo run -p agent-plugins-cli --bin generate-schema
   pnpm exec prettier --write schemas
   ```

3. Update [Publish from Git](ci.md#agent-pluginsjson) in the same commit. Publishing refuses unknown fields, so an undocumented field is unusable.
4. Keep the upload checks and offline `validate-source` command aligned. Both call `agent-plugins-package` directly. Cover any V2 metadata changes in the inspection tests and the shared manifest tests.

Fetched manifests are parsed tolerantly (unknown fields ignored, a bad package dropped alone) so an older client keeps working with a newer publisher; publishing and the validators are strict.

## Touch the executor

`executor/` is the only code that writes planned resources. Two rules hold everything else together:

- **Stage, then activate.** Every path and every fully rewritten document is staged and the journal written before anything is activated. Activation re-checks the original digest before it replaces anything.
- **All or nothing.** An activation or ledger error rolls the whole operation back. Bulk install and uninstall share that boundary per package.

A change here needs a test that fails in the middle and asserts the machine came back unchanged. Recovery runs through `executor/journal.rs` before every ledger read and change: a journal whose transaction ID is absent from the ledger is rolled back, and one already committed is cleaned up. A failed rollback keeps the journal, so test that path too. Backups of replaced or edited content go to `~/.agents/.agent-plugins-backups`, one folder per change.

If a change would let anything else write to a planned path, it is the wrong change.

## Add a preflight or doctor check

The desktop app's preflight lives in `crates/agent-plugins-core/src/preflight.rs`; the host checks `doctor` runs live in `crates/agent-plugins-env/src/doctor.rs`. Either way, give the check a stable ID and never rename it: retire it and add a new one, because reports are read centrally. A preflight check marked `blocking` must make every install and update fail on its own. A new preflight `action` remediation needs a handler in `App.tsx` and a label in `SystemStatusDialog.tsx`. Document a new `doctor` check in [the CLI reference](cli.md#doctor-checks).

## Change the IPC surface

Commands live in `src-tauri/src/ipc.rs`, are registered in `src-tauri/src/lib.rs`, are named in the `IpcCommand` type in `src/ipc/client.ts`, and are validated by a Zod schema in `src/ipc/schemas.ts`. All four change together. A name missing from `IpcCommand` fails the typecheck, but nothing checks it against `lib.rs`, and a command registered but unparsed fails at run time.

IPC returns plain data. Filesystem and manifest policy stays in Rust; React never decides what is safe to write. Commands convert internal error strings with `IpcError::from` (`crates/agent-plugins-core/src/ipc_error.rs`), which picks a kind (`offline`, `locked`, `retryable`, `needsUser`, or `bug`) from markers the owning modules export. A new failure the window should retry or treat as offline needs one of those markers in its message.

`src/ipc/fixtures/app-state.json` is generated from `AppState` by the test `app_state_fixture_matches_the_checked_in_contract`, which fails when the checked-in copy is stale. After changing `AppState` or anything in it:

```bash
UPDATE_FIXTURES=1 cargo test -p agent-plugins-core app_state_fixture
pnpm exec prettier --write src/ipc/fixtures/app-state.json
```

Then update `src/ipc/schemas.ts` until `pnpm test` passes. The comparison is by value, so Prettier's layout does not matter.

## Work on the marketplace server

See [server setup and verification](../server/README.md) and the [design and upgrade plan](rust-api.md). Use a dedicated disposable PostgreSQL database with permission to create databases. CI runs the portable workspace and the Linux Kerberos build.

```bash
export CARGO_BUILD_JOBS=4
export TEST_DATABASE_URL=postgres://marketplace:marketplace@127.0.0.1:5432/marketplace
cargo clippy -p agent-plugins-server --features kerberos --all-targets -- -D warnings
cargo test -p agent-plugins-server --features kerberos -- --test-threads=4
docker compose -f server/compose.yaml up --build
```

For a REST change, edit `server/openapi.json` and [refresh the portal client](../website/README.md#regenerating-the-api-client). Add a new SQL migration for a database change. Keep all applied scripts and the existing migration history intact.

## Where documentation goes

| Change                                             | Also update                                   |
| -------------------------------------------------- | --------------------------------------------- |
| A CLI command, flag, error code, or `doctor` check | [docs/cli.md](cli.md)                         |
| A manifest, `SKILL.md`, or MCP document field      | [docs/ci.md](ci.md), and the generated schema |
| A CI template or `publish-repo` behavior           | [docs/ci.md](ci.md)                           |
| A server setting, policy value, or upgrade step    | [docs/rollout.md](rollout.md)                 |
| A server endpoint                                  | `server/openapi.json`                         |
| A supported app, tier, or guardrail                | [README.md](../README.md)                     |
