# How to work on Agent Plugins

Practical routes through this repository: getting it running, the verification loop, and the recurring changes — adding a target adapter, changing the manifest contract, touching the executor, and working on the server. For what each module is, see [the codebase map](codebase-map.md); for why the design is what it is, see [architecture](architecture.md).

## Set up and run

Install Rust. On Windows, that means the MSVC toolchain with the Visual Studio C++ build tools and a Windows SDK, which a release build also uses to compile gpui's shaders. On Linux, install what gpui links against (the list is the `Install gpui system dependencies` step in `.github/workflows/ci.yml`), and a Vulkan driver to open a window. On macOS without full Xcode, add `--features runtime-shaders`, which compiles gpui's shaders when the app starts instead of at build time.

```bash
cargo run --manifest-path src-tauri/Cargo.toml
```

The desktop app is the default `agent-plugins` binary. Passing a CLI verb as the first argument runs headless instead, so `cargo run --manifest-path src-tauri/Cargo.toml -- search` exercises the CLI without a window.

Node.js and pnpm are needed only for the web portal and for Prettier, which formats every Markdown, YAML, and JSON file here. `pnpm install` also configures the tracked pre-commit hook, which runs `prettier --check` and `cargo fmt --check` before every commit.

Work on the server needs the .NET 10 SDK and Docker; see [`server/README.md`](../server/README.md).

## Verify a change

Run what the change touched, and everything before you push:

```bash
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets
cargo clippy --manifest-path src-tauri/Cargo.toml --no-default-features --features tools --bins -- -D warnings  # the validators, built without the desktop app
cargo test --manifest-path src-tauri/Cargo.toml --all-targets
pnpm format:check
pnpm --filter website lint                                        # the web portal
pnpm --filter website test
pnpm --filter website build
```

Rust tests build real trees in `tempfile` directories and drive the actual planner, executor, and ledger. Copy the shape from `src-tauri/src/application/project.rs`: build a `SystemPaths` under a temp root, write a source tree, `read_manifest_catalog`, then assert on what the code produced.

The window's logic is tested the same way, in Rust. What a label says, which rows a search leaves, and what a failure turns into are pure functions with unit tests beside them (`ui/status.rs`, `ui/catalog.rs`, `ui/problem.rs`). The store and the workspace have `#[gpui::test]` tests, which run real views on gpui's test platform: no screen, a clock you advance by hand, and simulated keys. `app_state::sample::state()` is one state with every status in it; use it rather than building another.

## Run the app against throwaway state

A debug build honours `AGENT_PLUGINS_QA_ROOT`, which relocates the home, config, data, and cache roots. It must be an absolute path strictly beneath the system temp directory — anything else is refused, so a mistake cannot point the app at a real home.

```bash
AGENT_PLUGINS_QA_ROOT="$TMPDIR/agent-plugins-qa" cargo run --manifest-path src-tauri/Cargo.toml
```

Release builds ignore it. Use it whenever a change writes files: it is the only way to exercise install, drift, rollback, and reset without touching your own agents.

To see every card state at once without a marketplace, start a debug build with `AGENT_PLUGINS_SAMPLE=1`. It shows `app_state::sample::state()` and runs no use case, so nothing is read or written; buttons that would change something do nothing.

A debug build draws slowly unless its dependencies are optimized, which `[profile.dev.package."*"]` in `Cargo.toml` does. The first build takes several minutes for that reason.

## Add or change a target adapter

An adapter is a pure planner. It may inspect a validated component and profile; it may not write files, start processes, change the ledger, download anything, or swallow an error.

1. Read [the adapter contract](adapter-contract.md). The conformance checklist there is the acceptance bar, not a suggestion.
2. Add the target and its pinned dialect to `adapters.rs` and the detection to `agent_profiles.rs`. Detection is the configuration set — an installed agent is configured, a removed one is dropped — so detection has to be conservative. Leftover editor config from an uninstalled IDE is not an install. The only exception is a person keeping a connector out of an app, which `choices.rs` records and the planner applies before your adapter runs.
3. Return a capability result for every canonical component kind: `native`, `losslessTranslation`, `lossyTranslation`, `unsupported`, or `blocked`. A lossy result lists each lost semantic; unsupported and blocked carry an actionable reason.
4. Emit desired resources, and let the planner coalesce. Skills for every target except Claude Code share one `~/.agents/skills` directory; if your target needs its own copy, that is a deliberate decision to record, not a default. An MCP entry uses the app's own `type` values and reference spelling (`EnvSyntax` in `adapters.rs`); return the plain reason as `unsupported` for anything the app cannot express, and add a row to [MCP spelling](adapter-contract.md#mcp-spelling).
5. Add fixtures for the desired resources and for coalescing, plus transaction and drift coverage for every resource type you emit.
6. Update the pinned matrix in [the adapter contract](adapter-contract.md) and the destinations table in [the app reference](app-reference.md).
7. Verify on the real client in a disposable home. Record the target version, the OS, the reload boundary, and whether your evidence is file-only or observed runtime discovery. A file on disk is not proof the agent loaded it.

## Change the source manifest contract

The Rust types are authoritative; the JSON Schemas are generated from them.

1. Change the types in `manifest.rs` (or `repository.rs` for the catalog document).
2. Regenerate the checked-in schemas:

   ```bash
   cargo run --manifest-path src-tauri/Cargo.toml --no-default-features --features tools --bin generate-schema
   ```

3. Update [the source manifest reference](manifest-reference.md) or [the source repository reference](source-repository-reference.md) in the same commit. Unknown fields are rejected, so anything undocumented is unusable by definition.
4. Check the server still agrees: `server/src/Marketplace.Api/Packages/PackageValidator.cs` shells out to `validate-source`, so a contract change reaches publish-time validation through that binary, not through a second implementation.

## Touch the executor

`executor/` is the only thing in the codebase that writes planned resources. Two rules hold everything else together:

- **Stage, then activate.** Every path and every fully rewritten document is staged, the journal is written, and only then is anything activated. Activation re-checks the original digest before it replaces anything.
- **All or nothing.** An activation or ledger error rolls the whole operation back. Bulk install, uninstall, and source removal share that boundary.

So a change here needs a test that fails in the middle and asserts the machine came back unchanged. Recovery is exercised through `executor/journal.rs`, which runs before every ledger read and change: a journal whose transaction ID is absent from the ledger is rolled back, and one already committed is cleaned up. A failed rollback keeps the journal, so test that path too.

If a change would let anything else write to a planned path, it is the wrong change.

## Add a preflight check

Checks are declarative and live in `preflight.rs`. Give the check a stable dotted ID in an existing group, a status rule, a remediation (`autoFixed`, an `action` the UI knows, or `manual` text), and a `blocking` flag.

Only make a check blocking when its failure makes every install and update fail on its own — today only `host.homeDirs` and `agents.ledger` qualify. Nothing enforces the flag; it tells the person why everything fails. An ID is never renamed: retire it and add a new one, because the report is sent with the heartbeat and read centrally.

A new `action` remediation needs a matching arm in `handle_status_action` (`ui/flows.rs`) and a label in `action_label` (`ui/dialogs/status.rs`), or the button shows its raw action name and does nothing. Update [the preflight reference](preflight-reference.md) with the new row.

## Change what the window shows or does

The window reads `AppState` and the other types in `app_state.rs` directly, so a new field is available to a view as soon as the application layer fills it in. There is no second schema to keep in step.

- **Something new to show.** Add the field where `application/project.rs` builds the state, add it to `app_state::sample::state()` so the tests and `AGENT_PLUGINS_SAMPLE=1` have it, and draw it in `ui/cards.rs` or the dialog it belongs to. Put the wording in the pure module (`ui/status.rs`, `ui/connectivity.rs`, `ui/marketplace.rs`) with a test.
- **Something new to do.** Add the use case to `application/`, then a flow in `ui/flows.rs` that asks first when something is lost, runs the use case through the backend, and reports the outcome. A flow never blocks the window's thread: it awaits the backend's answer.
- **A new failure the window should retry or treat as offline.** The kind comes from markers such as `fs_retry::is_locked` and `artifact::is_connect_failure`, so the message has to carry one of those markers, or `failure.rs` needs a new case. The kinds are listed in [the codebase map](codebase-map.md#failures).
- **A new control.** gpui has no buttons or text fields of its own; the window's are in `ui/widgets/`. Add to them rather than styling a `div` in place, so every dialog gets the same keyboard behavior.

Filesystem and manifest policy stays in the application layer. A view must not decide what is safe to write.

The target desktops are Citrix virtual machines that may draw without a graphics card, where every frame costs processor time and network. Nothing in the window redraws on its own while idle: the spinner turns in steps, the text caret does not blink, and there are no transitions. Keep it that way.

## Build the installers

`scripts/package-windows.ps1` builds the release executables and both Windows installers into `src-tauri/target/release/bundle/`: the per-user NSIS installer (`windows/installer.nsi`) and the machine-wide MSI (`windows/installer.wxs`). It needs NSIS and the WiX Toolset 3 beside the Rust toolchain. CI runs it on every push and keeps the installers as the `windows-application-bundles` artifact.

Both installers keep the install folder, registry keys, and upgrade code of the 0.2 releases, so they upgrade those installs in place. Change one of those only with a plan for the copies already on people's PCs.

`scripts/package-macos.sh` builds `Agent Plugins.app` into `src-tauri/target/release/bundle/macos/`, signed ad hoc. There is no Linux package; run the binary from `target/release`.

## Work on the marketplace server

```bash
cargo build --manifest-path src-tauri/Cargo.toml --no-default-features --features tools --bin validate-source
dotnet build server/Marketplace.slnx
dotnet run --project server/tests/Marketplace.Api.Tests
```

`--no-default-features --features tools` swaps the `app` feature for the validators, so they build without gpui or any windowing library — that is what the server image does. The test suite starts PostgreSQL in a container and uses the real validator when `src-tauri/target/debug/validate-source` exists.

`docker compose -f server/compose.yaml up --build` runs the API in Development mode on `http://localhost:8080`, where `X-Dev-User` stands in for Windows authentication:

```bash
curl -H 'X-Dev-User: CORP\jacob' http://localhost:8080/api/me
```

After changing endpoints, regenerate `server/openapi.json` with the command in [`server/README.md`](../server/README.md) and update [the API reference](marketplace-api.md). CI regenerates the document and fails when the checked-in copy is stale.

## Where documentation goes

| Change                                  | Also update                                                                                                                            |
| --------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| Target, dialect, or destination         | [adapter contract](adapter-contract.md), [app reference](app-reference.md)                                                             |
| Manifest or catalog field               | [manifest reference](manifest-reference.md) or [source repository reference](source-repository-reference.md), and the generated schema |
| Preflight check                         | [preflight reference](preflight-reference.md)                                                                                          |
| CLI command or flag                     | [CLI reference](cli-reference.md)                                                                                                      |
| Server endpoint                         | [marketplace API](marketplace-api.md) and `server/openapi.json`                                                                        |
| A user-visible state, button, or prompt | [app reference](app-reference.md), and [troubleshooting](troubleshoot.md) if it can fail                                               |
| A decision, not just a mechanism        | a new ADR under [`decisions/`](decisions/)                                                                                             |
