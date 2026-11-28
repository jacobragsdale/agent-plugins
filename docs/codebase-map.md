# Codebase map

Where each responsibility lives. This describes the layout; [architecture](architecture.md) explains why the boundaries fall here, and [how to work on Agent Plugins](development.md) covers the workflows that cross them.

```text
src-tauri/     Rust: the desktop app (the gpui window, the tray, the CLI) and everything that decides or writes
server/        .NET 10 marketplace API; also serves the web portal and installers
website/       Angular web portal: browse, publish, review
schemas/       Generated JSON Schemas for the manifest contracts
scripts/       Windows installers, icons, git hooks
docs/          This documentation set, with ADRs under decisions/
```

## Rust: the pipeline

A source becomes files on disk in one direction. Each stage may use the stage above it and nothing below.

| Stage        | Modules                                                                                                 | Responsibility                                                                                                                                                                                      |
| ------------ | ------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Acquire      | `locator.rs`, `artifact.rs`, `sources.rs`, `source.rs`, `repository.rs`                                 | Resolve an HTTPS locator, download, verify, extract safely, and cache a snapshot.                                                                                                                   |
| Normalize    | `manifest.rs`, `catalog.rs`, `mcp.rs`, `digest.rs`                                                      | Parse the pinned manifest, materialize skill names, validate MCP documents, digest content.                                                                                                         |
| Plan         | `adapters.rs`, `agent_profiles.rs`, `planner.rs`, `resource.rs`, `invocation.rs`, `choices.rs`          | Detect agents, fan components across targets, coalesce identities, run structural preflight. Apply the person's skill invocation, held-update, and connector-app choices.                           |
| Execute      | `executor/`, `managed_documents.rs`, `fs_retry.rs`                                                      | Stage, journal, activate, and roll back. The only writer of planned resources.                                                                                                                      |
| Own          | `ledger.rs`, `install.rs`                                                                               | Record installations, bindings, and physical resources; derive item status.                                                                                                                         |
| Serve        | `application/`, `portal.rs`, `failure.rs`, `app_state.rs`                                               | Sequence use cases behind locks, project state for the window and the CLI, make the marketplace calls a person makes from the window, and classify errors.                                          |
| Reach out    | `marketplace.rs`, `host_identity.rs`, `preflight.rs`                                                    | Identity, marketplace requests, events, and the startup checks.                                                                                                                                     |
| Host         | `paths.rs`, `startup.rs`, `process.rs`, `parallel.rs`, `qa_paths.rs`, `tutorial.rs`, `app_locations.rs` | Filesystem roots, environment repair and saved connector settings, the log file, bounded subprocesses, QA isolation, the skill tutorial and **Create a skill**, and where each AI app's program is. |
| Entry points | `main.rs`, `lib.rs`, `cli.rs`, `desktop/`, `ui/`, `deep_link.rs`, `staging.rs`, `bin/`                  | Headless verbs, the desktop app around the window, the window itself, website links, publish staging, validator binaries.                                                                           |

### Modules worth knowing before you change anything

| Module                 | Note                                                                                                                                                                                         |
| ---------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `executor/mod.rs`      | The only filesystem writer for planned resources. `stage.rs` prepares, `journal.rs` recovers, `activate.rs` commits the ledger, `matching.rs` decides whether disk still matches the ledger. |
| `planner.rs`           | Pure apart from reading the person's choices. Fan-out, coalescing, structural preflight, and `needs_approval` — the Tier 3 gate, which passes MCP entries the ledger already owns unchanged. |
| `ledger.rs`            | Ledger v4: installations, bindings, resources. A resource dies when its last consumer binding does.                                                                                          |
| `agent_profiles.rs`    | Detection is the configuration set. Results are cached for 60 seconds; a sync, diagnostics, or window focus clears the cache. A timed-out or failed probe keeps the agent as it was.         |
| `managed_documents.rs` | Comment-preserving JSONC and TOML edits. Why installing an MCP server does not destroy a user's own config.                                                                                  |
| `preflight.rs`         | Declarative checks with stable IDs. IDs are retired, never renamed.                                                                                                                          |
| `failure.rs`           | Turns an internal error string into a `Failure` with a kind. See [Failures](#failures).                                                                                                      |
| `fs_retry.rs`          | Retries transient Windows sharing errors for up to 4 seconds, and words I/O errors (`is_locked`, disk full, access denied) for people.                                                       |
| `choices.rs`           | `package-choices.json`: packages whose updates are held, and the apps each connector is kept out of.                                                                                         |
| `locator.rs`           | The marketplace and download URLs: the `Software\Policies\AgentPlugins` values, else the build-time constants.                                                                               |
| `deep_link.rs`         | Parses `agent-plugins://install/…` and `open/…` links strictly. `startup.rs` registers the link type per user; `desktop/` hands a link to the window.                                        |
| `qa_paths.rs`          | Debug-only. `AGENT_PLUGINS_QA_ROOT` relocates every root beneath the temp directory.                                                                                                         |

### `application/`

The use-case layer. Mutations and ledger reads serialize on the operation lock. A sync holds the sync lock for its whole run, fetches under it alone, and takes the operation lock only to read the configuration and then to activate and reconcile.

| File         | Responsibility                                                                                                                                                                                              |
| ------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `mod.rs`     | `RuntimeState`, the locks, the sync schedule (15 minutes; 1, 2, then 5 after failed passes; on resume), the focus-sync rule, and the re-exports the window and the CLI call.                                |
| `sync.rs`    | Cached load, on-demand preflight, full sync, catalog auto-subscribe, background updates, `sync-health.json`, connectivity, and the not-found grace period.                                                  |
| `sources.rs` | Prepare, confirm, and cancel a source. Preparation stages a candidate; confirmation writes `sources.json`.                                                                                                  |
| `items.rs`   | Install, replace, uninstall, batch plan and run across sources (source **Install all** and bundles), source removal, app reset, re-creating missing files, and extending installs to newly detected agents. |
| `status.rs`  | Derives the item and component states the cards show.                                                                                                                                                       |
| `project.rs` | Builds `AppState`: catalog items, compatibility, approval details, marketplace metadata.                                                                                                                    |

### Failures

Internals report plain strings. `failure.rs` turns one into `{ kind, message, detail? }`: `message` is the first sentence and `detail` is the rest. It picks the kind from markers the owning modules export, in this order:

| Kind        | Chosen when                                                                                                     | The window                                                     |
| ----------- | --------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------- |
| `NeedsUser` | The message refuses to touch local changes, or names a ledger from a newer version.                             | Shows it.                                                      |
| `Bug`       | A worker thread panicked.                                                                                       | Shows `Something went wrong.` with the text under **Details**. |
| `Locked`    | `fs_retry::is_locked`: another app holds the file.                                                              | Retries once after 3 seconds, then shows it.                   |
| `Offline`   | `artifact::is_connect_failure`: the connection was refused, the name did not resolve, or the connect timed out. | Shows the offline banner instead.                              |
| `Retryable` | `artifact::is_transient` (timeout, 5xx, 429), or an interrupted change still being undone.                      | Retries once after 3 seconds, then shows it.                   |
| `NeedsUser` | Anything else.                                                                                                  | Shows it.                                                      |

The command line uses the same kinds for its exit status.

### Binaries

| Binary                       | Purpose                                                                                                                                                                                                                    |
| ---------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `agent-plugins`              | The app. A recognized first argument runs a CLI verb headless instead (`cli.rs`).                                                                                                                                          |
| `agent-plugins-console`      | Windows installs it as `agent-plugins.com`, the console twin shells wait for; it runs the app with its console and returns the exit code. Both installers (`windows/installer.nsi`, `windows/installer.wxs`) put it there. |
| `validate-source`            | Validates a source tree or archive, stages uploads, and finds a repository's packages (`discover`). The marketplace server shells out to this binary.                                                                      |
| `validate-source-repository` | Validates a catalog document.                                                                                                                                                                                              |
| `generate-schema`            | Regenerates the checked-in JSON Schemas from the Rust types.                                                                                                                                                               |

The `app` feature is on by default. The `tools` feature builds the three tools above; it is off by default so a plain release build produces only what the installers ship. `--no-default-features --features tools` builds them without the desktop app, which is how the server image avoids every windowing library.

## The desktop app

The window is [gpui](https://www.gpui.rs): Rust views drawn on the GPU, in the same process as everything else. There is no web view and no IPC; a view calls the application layer directly.

State flows one way. The application layer hands back an `AppState`; the store keeps the newest one with what is running and what there is to read; views observe the store and draw. A person's action goes the other way as a flow: ask first, run the use case off the window's thread, say how it went, then load the state again.

### `desktop/`: the app around the window

| File                 | Responsibility                                                                                                                                                 |
| -------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `mod.rs`             | Start-up: the instance lock, the backend, the store, the window, the tray, links. Closing the window hides it.                                                 |
| `backend.rs`         | The application layer's own tokio runtime. A view starts a use case on it and awaits the answer from gpui's executor, so the window never blocks.              |
| `single_instance.rs` | One app per signed-in session, over a local socket named for the person and their session. A second launch hands its link over and exits.                      |
| `tray.rs`            | The tray icon and its menu: `tray-icon` on Windows and macOS, a StatusNotifierItem (`ksni`) on Linux.                                                          |
| `autostart.rs`       | Launch at Login and its default, which the `LaunchAtLogin` policy overrides.                                                                                   |
| `notify.rs`          | Desktop notifications after a sync nobody was watching, and the app's notification identity on Windows.                                                        |
| `window.rs`          | Hiding the window to the tray and bringing it back. gpui ends the app when its last window closes on Windows and Linux, so the window is hidden, never closed. |

### `ui/`: the window

| File                                             | Responsibility                                                                                                                                                           |
| ------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `store.rs`                                       | The model: the newest `AppState`, what is busy, the notices, the sync schedule. It needs no window, so background checks and the tray go through it.                     |
| `workspace.rs`                                   | The root view: header, search and filters, notices, the catalog list, the stack of open dialogs, and where Tab and Escape go.                                            |
| `flows.rs`                                       | What each action does, start to finish: confirmation, connector approval, the use case, the one automatic retry, the notice afterwards.                                  |
| `catalog.rs`                                     | Search, **Show**, **Sort**, and the local-changes filter, turned into the rows of one virtual list.                                                                      |
| `cards.rs`                                       | How a row is drawn: a source heading, a package card with its parts and **More** menu, a bundle card.                                                                    |
| `status.rs`, `connectivity.rs`, `marketplace.rs` | Pure functions: status labels and colors, what a click does, every confirmation's wording; **Last checked** and the offline banner; spaces, bundles, links, usage hints. |
| `problem.rs`                                     | A failure as the window shows it, and whether to retry, show, or treat it as offline.                                                                                    |
| `dialogs/`                                       | One view per dialog: status, sources, teams, share, bundle, links, connector approval, app choices, the app picker, and the yes-or-no question.                          |
| `widgets/`                                       | The controls gpui does not have: buttons, badges, text input, select, menu, checkbox, radio, dialog frame, scrollbar, callout.                                           |
| `theme.rs`, `assets.rs`                          | Colors and sizes; the icons compiled into the executable.                                                                                                                |

Tests sit beside the code. The pure modules have ordinary unit tests; the store, the workspace, and the dialogs' logic have `#[gpui::test]` tests that run views without a screen.

Changing `AppState` needs no second definition anywhere: the window reads the Rust type.

## Server

| Path                            | Responsibility                                                                                                                                      |
| ------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| `src/Marketplace.Api/Endpoints` | Every HTTP endpoint, plus `PortalHosting`: the portal, `/downloads`, security headers.                                                              |
| `src/Marketplace.Api/Auth`      | Negotiate, and the Development-only `X-Dev-User` handler.                                                                                           |
| `src/Marketplace.Api/Packages`  | Publish, revoke, the public MCP gate, suggestions, bundles, validation via the Rust binary, SemVer, archive inspection, namespace archive building. |
| `src/Marketplace.Api/Teams`     | Teams, members, invite and share links, and the people-and-teams directory.                                                                         |
| `src/Marketplace.Api/Access`    | Who may see what: public, private, share lists, and the public MCP gate. Every read goes through it.                                                |
| `src/Marketplace.Api/Catalog`   | The `/api/catalog` document, one listed source per namespace.                                                                                       |
| `src/Marketplace.Api/Storage`   | Artifact Keeper client behind `IArtifactStore`.                                                                                                     |
| `src/Marketplace.Api/Events`    | Install, update, uninstall, and heartbeat ingestion.                                                                                                |
| `src/Marketplace.Api/Data`      | EF Core model and migrations, applied at startup.                                                                                                   |
| `tests/Marketplace.Api.Tests`   | Integration tests against a throwaway PostgreSQL container.                                                                                         |

## Web portal

`website/` is an Angular app (standalone components, signals, Angular Material) built into the server image. See [website/README.md](../website/README.md).

| Path                 | Responsibility                                                                  |
| -------------------- | ------------------------------------------------------------------------------- |
| `src/app/api.ts`     | Every API call; Zod schemas parse each response.                                |
| `src/app/session.ts` | Who is signed in, the development sign-in, and the admin route guard.           |
| `src/app/format.ts`  | Pure helpers: versions, IDs, SKILL.md frontmatter. Covered by `format.spec.ts`. |
| `src/app/pages/`     | One page per route, with its smaller parts in `*-parts.ts`.                     |
| `src/app/shared/`    | Components used across pages: icons, file viewer, dialogs, badges.              |

## Documentation

| Path                                                                                                                                                                                | Mode                       |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------- |
| `install-a-package.md`, `publish-to-marketplace.md`, `publish-source.md`, `publish-source-repository.md`                                                                            | Tutorials.                 |
| `troubleshoot.md`, `development.md`                                                                                                                                                 | How-to guides.             |
| `app-reference.md`, `cli-reference.md`, `manifest-reference.md`, `source-repository-reference.md`, `preflight-reference.md`, `adapter-contract.md`, `marketplace-api.md`, this page | Reference.                 |
| `architecture.md`, `native-extensions-evaluation.md`, `decisions/`                                                                                                                  | Explanation and decisions. |
