# Agent Plugins V2 Plan

> The [Rust API plan](docs/rust-api.md), [server instructions](server/README.md) and [rollout guide](docs/rollout.md) supersede the .NET, NuGet, EF tooling and separate validator steps in this historical plan. The current portal uses Basis and React.

Architectural and product plan for Agent Plugins V2. Incorporates lessons from operating V1 with ~100 internal users and sets the direction for first-class MCP servers, agent-driven CLI workflows, deployed Linux containers/sandbox VMs, universal multi-SCM CI/CD, cleaner team/bundle access control, and Tier-1 support for Claude Desktop / Cowork.

> **Public-repo hygiene:** All hosts, organizations, and examples in this document use `contoso` placeholders per porting conventions.

---

## Locked-In V2 Decisions

| Area                          | Decision                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| ----------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Package delivery**          | Retire `NamespaceArchives` (`{ns}-latest.zip`) in favor of a lightweight metadata catalog + direct per-package version downloads backed by existing Artifact Keeper paths.                                                                                                                                                                                                                                                                    |
| **Desktop shell**             | **Keep Tauri + React** (retire the GPUI experiment). Slim the desktop app down to browsing, installing, local MCP/skill settings, and background sync; move Team/Share/Bundle/Authoring management exclusively to Web + CLI.                                                                                                                                                                                                                  |
| **First-class items**         | Promote **Skills**, **MCP Servers**, and **Bundles** to equal top-level sections everywhere. Unify naming on **MCP Server** (drop `"connector"`).                                                                                                                                                                                                                                                                                             |
| **Primary targets**           | **Tier 1:** Claude Desktop / Cowork (#1 business users), Cursor / Grok Build (#2), GitHub Copilot (#3). **Long tail (best-effort):** Claude Code, OpenCode, pi, Codex, ChatGPT.                                                                                                                                                                                                                                                               |
| **CLI & containers**          | Split into a Rust workspace with a standalone headless `agent-plugins` CLI compiled for **Windows and static Linux** (first-class support for deployed Docker containers / sandbox VMs, plus WSL).                                                                                                                                                                                                                                            |
| **CI/CD**                     | Universal push-based CI via the standalone CLI (`validate --repo` on PRs, `publish-repo` on `main`), supporting **both** Scoped Team Publish Tokens (for any CI: Jenkins, ADO, GitLab, GitHub, Bitbucket) and OIDC/Entra WIF. No central server-side Git PAT poller.                                                                                                                                                                          |
| **Access & sharing**          | **Drop share links** (and team invite links). Add real Team roles (`Owner`, `Publisher`, `Member`), AD/Entra group-backed team membership, canonical `Users` with PostgreSQL FKs, and same-team bundle access grants.                                                                                                                                                                                                                         |
| **MCP trust tiers**           | Separate risk/approval tiers for allowlisted internal remote `streamable-http` MCPs vs. local `stdio` MCPs, with per-version approval so an unapproved v2 never hides an approved v1. Prefer remote HTTP + internal registries (`uvx`/`npx`) over bundled local-code MCP zips (avoids Windows Defender ASR friction).                                                                                                                         |
| **Managed skill sync**        | **Always in sync (auto-reconcile):** if a user modifies files inside a managed skill folder, the next sync automatically restores it to the marketplace's desired state (quietly saving a backup copy under `~/.agents/.agent-plugins-backups` first).                                                                                                                                                                                        |
| **Lifecycle & feedback**      | Add **`deprecated`** (with optional `replacedBy: ns/new-pkg`). **Delete Portal `Suggestions`** (changes belong in Git or direct team edits); replace with structured, **agent-driven Feedback & Bug Reporting**.                                                                                                                                                                                                                              |
| **Aggressive simplification** | Delete external source repositories, `tutorial.rs`/`app_locations.rs`, macOS dead code, V1/V3 legacy migrations, `.com` console twin, and ADRs/bloated docs. Collapse 9 local JSON state files into one SQLite (WAL) DB and collapse server validation into one batched call. Extract Windows env / bundled `uv` / internal PyPI setup into its own standalone crate (`crates/agent-plugins-env`) so it can move to a separate program later. |
| **Telemetry**                 | Keep it focused on high-signal metrics: `mcp-bridge` tool-call counts/latency/error rates (never arguments/prompts) + environment/org breakdown (Windows VDI vs. WSL vs. Linux containers, Tier-1 AI apps, Teams/AD groups).                                                                                                                                                                                                                  |
| **Project-scoped installs**   | **Not in V2.0**, but keep `scope: Global                                                                                                                                                                                                                                                                                                                                                                                                      | Project(PathBuf)` in the core planner/ledger design so it can be added cleanly later. |
| **Artifact Keeper**           | **100% backwards-compatible** with all existing published skill archives in Artifact Keeper; zero artifact migration required.                                                                                                                                                                                                                                                                                                                |

---

## 1. Core Architectural Shift: Direct Per-Package Delivery

### Why V1's `NamespaceArchives` goes away

In V1, the marketplace server emulates static source repositories by bundling every live package in a namespace into one `NamespaceArchives` zip stored as `bytea` in PostgreSQL. That forces:

- re-fetching every package from Artifact Keeper on every publish (requiring a 256 MB per-pod in-memory cache that blocks multi-replica AKS);
- a 50 MB / 2,000-file **namespace-wide** limit;
- per-request re-zipping when private packages exist in a namespace;
- every desktop PC downloading full archives for every visible namespace on sync even when the user only installs a few items;
- single-version-per-package snapshots, which cause an unapproved MCP v2 to hide an already-approved v1 from public users.

### V2 delivery contract

1. **`GET /api/v2/catalog`** (ETag-cached, SQL-aggregated usage counts): returns lightweight metadata for every visible **Skill**, **MCP Server**, and **Bundle** (ID, kind, live approved version, display name, description, tags, component summary, MCP transport/facts, provenance, install/team usage counts, and `revoked[]`).
2. **`GET /api/v2/packages/{ns}/{pkg}/versions/{ver}/archive`**: streams the immutable per-version zip directly from Artifact Keeper via `PackageVersions.StoragePath` with strong `ETag` (`ArchiveDigest`) and immutable cache headers.
3. **Lazy client downloads:** Desktop and CLI sync only metadata on the 15-minute poll, and fetch individual package version zips only when installing or updating an installed package.

---

## 2. First-Class Skills, MCP Servers, and Bundles

### Information Architecture & Terminology

- **Unify naming:** Use **Skill**, **MCP Server**, and **Bundle** consistently across Web, Desktop, CLI, and docs. Drop `"connector"`, `"space"`, and `"source"` from primary user-facing UI.
- **Web Portal top nav:** `Skills` | `MCP Servers` | `Bundles` | `Teams` | `My Library` | `Admin`, plus a **`Publish`** CTA (Skill, MCP Server, or Bundle).
- **Desktop App tabs:** `Installed` | `Skills` | `MCP Servers` | `Bundles` (with an `Updates / Needs attention` badge).
- **Search indexing:** Index `kind` (`skill`, `mcp`, `bundle`), `transport` (`stdio`, `streamable-http`, `sse`), `tags`, team name, and publisher across Web, Desktop, and CLI.

### First-Class MCP Server UX

1. **Web Portal MCP Creator & Editor:** Guided authoring form alongside the Skill editor:
   - **Remote (`streamable-http` / `sse`):** URL, auth header templates (`Bearer ${TOKEN}`, `X-API-Key: ${KEY}`), custom headers.
   - **Local (`stdio`):** command, args, env vars, optional `cwd`.
   - **Optional Env Var Metadata** (additive manifest extension): `description`, `required`, `secret`, and `helpUrl` (e.g., link to an internal token-creation page).
   - Live target compatibility preview and live `mcp.json` preview.
2. **Structured MCP Detail Page:** Render `McpServerFacts` (currently only wired into Admin review) directly on the package page—showing transport, endpoint/command, required env vars with setup hints, runtime prerequisites (`uv`, `node`, `docker`), compatibility matrix, and exact CLI install command. Enable per-component install for MCP servers in mixed packages.
3. **Trust Tiers & Per-Version Approval:**
   - **Per-version approval:** Approval attaches to `(PackageId, Version)` (or `LaunchSpec` digest). While v2 awaits admin approval, v1 remains live and installable.
   - **Tiered risk copy & approval:**
     - **Internal Remote HTTP (`streamable-http` matching IT-configured allowlisted domains, e.g., `*.contoso.internal`):** Executes no local code. Copy reads _"Connects your AI apps to `https://...`"_ instead of _"runs a program on your PC"_. Optionally auto-approved for org-wide visibility with streamlined user consent (prompting only for required env vars).
     - **External Remote HTTP:** Admin review for org-wide visibility; clear endpoint confirmation for users.
     - **Local `stdio` (and bundled-code MCPs):** Full admin review for org-wide visibility + explicit user command approval.
4. **Pre-Install Checks & `Test Connection`:** Surface missing runtimes (`uv`, `node`, `docker`) and missing env vars _before_ install, and provide a `Test connection` / `agent-plugins mcp test` check (verifying runtime presence, env vars, and HTTP reachability or `stdio` MCP `initialize` handshake).
5. **Prefer Remote HTTP + Internal Registries Over Bundled Local-Code Zips:** Avoid shipping raw runnable code/scripts inside marketplace MCP zips (`./bin/server`, `${PLUGIN_ROOT}`), which triggers Windows Defender ASR blocks on corporate VDIs and turns the marketplace into an arbitrary executable host. Guide internal teams toward **Remote `streamable-http` MCPs** (hosted on AKS, usable everywhere including Claude Desktop/Cowork via `mcp-bridge`) and **internal Artifactory PyPI/npm packages** (`uvx`/`npx`).
6. **Gentle Deprecation State (`deprecated` + `replacedBy`):** Alongside **Withdraw** (roll back a version) and **Revoke** (kill-switch uninstall), add a non-destructive **`deprecated`** state with an optional `replacedBy: ns/new-pkg` pointer—hiding it from default search, surfacing a one-click _"Switch to replacement"_ action in Desktop/Web, and returning a structured deprecation warning to agents/CLI without breaking active setups.

---

## 3. Target Priorities & Making Claude Desktop / Cowork Tier 1

### Target Tiers

- **Tier 1 (Primary in UI, compatibility matrices, and verification):**
  1. **Claude Desktop / Claude Cowork** (primary business-user agent)
  2. **Cursor** & **Grok Build**
  3. **GitHub Copilot** (VS Code + Copilot CLI)
- **Best-effort / Long tail (keep working via `~/.agents/skills` + existing adapters, collapsed under "More apps" in UI):** Claude Code, OpenCode, pi, Codex, ChatGPT.

### Fixing the Claude Desktop / Cowork Gap

In V1, `claude-desktop-2026-09` marks all skills, all remote HTTP MCP servers, and all `stdio` MCP servers referencing `${ENV_VAR}` as unsupported. V2 addresses this on two fronts:

1. **Built-in `agent-plugins mcp-bridge` for Claude Desktop / Cowork MCP Servers:** _(See [docs/mcp-bridge-proposal.md](docs/mcp-bridge-proposal.md) for the full design & security pitch.)_
   `claude_desktop_config.json` only launches local `stdio` commands and does not expand `${ENV_VAR}` placeholders. Instead of rejecting remote HTTP or env-var servers—or taking on a third-party crate or Node.js/`npx mcp-remote` dependency—implement `mcp-bridge` directly inside `agent-plugins` (~200–300 lines of Rust reusing existing `tokio`, `reqwest`, `rustls-platform-verifier`, and `host_identity.rs` SSPI). The Claude Desktop adapter writes an entry invoking Agent Plugins' own signed binary by absolute path:

   ```json
   "data-team-warehouse": {
     "command": "C:\\Users\\<user>\\AppData\\Local\\Agent Plugins\\agent-plugins.exe",
     "args": ["mcp-bridge", "--server", "data-team/warehouse"]
   }
   ```
   - Translates `stdio` <-> `streamable-http` (and env-expanded `stdio`) with zero Node.js/`npx mcp-remote` dependency.
   - Resolves `${ENV_VAR}` from the user's Windows environment at launch—**never writing secrets into `claude_desktop_config.json`**.
   - **Zero-key enterprise MCP auth (works across ALL Windows AI apps, not just Claude Desktop):** Internal `streamable-http` MCP servers can declare `"auth": "negotiate"` (Windows Kerberos via SSPI) or `"auth": "entra"` (cached OAuth PKCE via Windows broker). `mcp-bridge` attaches the user's corporate token automatically on every request—so business users click **Install** and it works immediately with zero API keys to paste or rotate!
   - Reuses Agent Plugins' corporate TLS/proxy stack and uses the absolute binary path to avoid Claude Desktop's GUI `PATH` inheritance issues.
   - Preserves the guardrail that Agent Plugins never executes untrusted package code (`mcp-bridge` is Agent Plugins' own signed binary forwarding MCP JSON-RPC).

2. **Claude Cowork Skills & Bundles:**
   Claude Cowork loads skills/plugins via `Customize > Skills / Plugins` (`.zip` containing `.claude-plugin/plugin.json` + `skills/` + `.mcp.json`) or a `.claude-plugin/marketplace.json` catalog rather than `~/.agents/skills`.
   - **Ship immediately:** One-click **"Export for Claude Cowork (.zip)"** on every Skill and Bundle in both Web and Desktop, emitting a compliant `.claude-plugin/plugin.json` + `skills/` archive.
   - **Verify on work Claude tenant:** Expose a `.claude-plugin/marketplace.json` catalog endpoint from the marketplace server (per team / org-wide) and test whether Cowork / Claude Enterprise can subscribe directly to internal HTTPS marketplaces behind the corporate proxy. Do **not** overwrite Cowork's undocumented internal `local-agent-mode-sessions` directory unless Anthropic documents a stable local contract.

---

## 4. Agent-First CLI & Linux Containers / Sandbox VMs

### Rust Workspace Split

Break `src-tauri/` into a 4-crate Cargo workspace so the CLI has zero GUI/WebView dependencies and host environment setup is cleanly separable:

- `crates/agent-plugins-core` — manifest, validator, secret scanner, adapters, planner (`scope: Global | Project(PathBuf)` ready), transactional executor, SQLite ledger, API client.
- `crates/agent-plugins-env` — **standalone host-environment setup & diagnostics crate** (zero dependency on marketplace/catalog/ledger/Tauri, ready to move into a separate bootstrapper program later): manages bundled `uv`/`uvx` on `PATH`, `UV_SYSTEM_CERTS=1`, internal PyPI configuration (`uv.toml` / `UV_DEFAULT_INDEX`), corporate proxy checks, user MCP env vars, and `doctor` / `doctor --fix` live validation.
- `crates/agent-plugins-cli` — standalone headless CLI (`clap`), built for **Windows (`x86_64`)** and **static Linux (`x86_64`)**. Eliminates the `agent-plugins.com` console-twin workaround on Windows (ship `agent-plugins.exe` for CLI + `agent-plugins-app.exe` for Tauri GUI).
- `crates/agent-plugins-desktop` — slim Tauri 2 + React desktop app linking `agent-plugins-core` and `agent-plugins-env`.

### Machine Contract for Programmatic Agents

- **Global `--json`** on every command, returning a consistent JSON envelope on stdout.
- **Structured JSON errors** (`{ ok: false, error: { code, message, hint, details } }`) whenever `--json` is passed.
- **Typed exit codes** mapped from a `CliError` enum (never substring matching):
  `0` OK · `1` Internal · `2` Usage · `3` Approval required · `4` Not found · `5` Offline/network · `6` Conflict/local drift · `7` Auth/forbidden · `8` Validation/secret scan failed.
- **Non-TTY fail-fast:** When `!stdin.is_terminal()`, never block waiting on `[y/N]`; immediately exit with a structured error naming the required flag (`--yes`, `--approve-mcp`, `--replace`, `--force`).
- **Safe secret handling:** `mcp env` reports only `isSet: true|false` (never prints secret values into agent context); `mcp env set <NAME>` reads via `--from-stdin` or interactive `--prompt` (never `--value` in argv).
- **Local state & live GUI sync:** Replace the 9 separate local JSON state files (`installations.json`, `sources.json`, `agent-profiles.json`, `sync-health.json`, `package-choices.json`, `invocation-overrides.json`, `skipped-agents.json`, `events-outbox.json`, `session-environment.json`) and their ad-hoc `.previous`/`.corrupt` recovery boilerplate with **one SQLite (WAL) database** (`%LOCALAPPDATA%\agent-plugins\state.db`) shared atomically across CLI and Tauri, plus a lightweight local IPC ping after CLI mutations so any running Tauri window refreshes immediately.
- **CLI + Skill (no local MCP server):** Keep a small `official/agent-plugins` skill teaching agents the CLI rather than adding an always-on local MCP server.

### V2 CLI Command Surface

```text
# Discovery & inspection (read-only)
agent-plugins whoami [--json]
agent-plugins search [query] [--kind skill|mcp|bundle] [--team <ns>] [--tag <t>] [--limit N] [--json]
agent-plugins show <ns>/<id>[@<ver>] [--include-files] [--json]   # components, SKILL.md, MCP spec, env status, compat
agent-plugins list [--kind skill|mcp] [--updates] [--json]
agent-plugins agents [--json]
agent-plugins doctor [--fix] [--json]                              # validates uv, internal PyPI connectivity, TLS/proxy, PATH, agents

# Install, containers & local settings
agent-plugins install <target>[@<ver>] [--dry-run] [--no-sync] [--approve-mcp] [--replace]
                                       [--target <app>...] [--exclude-app <app>...] [--json]
agent-plugins export <target>[@<ver>] --out <dir> [--format portable|cowork] [--json]
agent-plugins update [<target> | --all] [--approve-mcp] [--json]
agent-plugins uninstall <target> [--force] [--json]
agent-plugins sync [--json]
agent-plugins config invocation <ns>/<pkg>[/<skill>] --manual|--auto [--json]
agent-plugins config apps <ns>/<pkg> --exclude <app> | --include <app> [--json]
agent-plugins mcp env <ns>/<pkg> [--json]
agent-plugins mcp env set <NAME> --from-stdin | --prompt
agent-plugins mcp test <ns>/<pkg> [--json]
agent-plugins mcp-bridge --server <ns>/<pkg>

# Authoring, CI & governance
agent-plugins validate <path> [--repo] [--json]
agent-plugins publish <path> [--namespace <ns>] [--version <v>] [--visibility ...] [--tags ...] [--dry-run] [--yes] [--json]
agent-plugins publish-repo <path> --namespace <ns> [--dry-run] [--prune] [--json]
agent-plugins feedback <ns>/<pkg> "<text>" [--kind bug|improvement] [--include-mcp-test] [--yes] [--json]
agent-plugins team ... [--json]
agent-plugins bundle ... [--json]
agent-plugins share ... [--json]                                   # no --link
```

### Deployed Docker Containers & Sandbox VMs (First-Class Use Case)

- **Self-hosted static Linux binary:** Served at `https://marketplace.contoso.internal/downloads/linux-x64/agent-plugins` so any `Dockerfile` or sandbox VM boot script installs it with a single `curl`.
- **Non-Kerberos Auth:** Support **Entra Workload Identity (OIDC)** for AKS pods and **scoped read-only Container Tokens (`ap_read_...`)** bound to a team or specific bundle (`AGENT_PLUGINS_TOKEN` env var).
- **Deterministic builds:** Support pinned versions (`data-team/bot-kit@1.2.0` or lockfile) so container images stay reproducible and don't silently change behavior mid-run unless explicitly synced.
- **Arbitrary runtime export:** `agent-plugins export <bundle> --out /opt/agent/plugins` writes skills + rendered MCP definitions for custom sandboxed agent runtimes, alongside `install --target <app>` for standard agents inside containers.
- **WSL users:** Can run the same Linux binary inside WSL, using either a scoped token or a thin Windows interop auth helper (`agent-plugins.exe auth-header`) while installing into WSL `~/.agents/skills`.

---

## 5. Universal CI/CD & Git vs. Portal Ownership

### Two Explicit Ownership Modes

Every package declares an explicit **Source of Truth**—ending V1's silent clobber where CI overwrites portal edits:

1. **Portal-Managed (Non-Technical / Citizen Developers):**
   - Created and edited in the Web Portal (guided Skill editor, guided MCP editor, or folder upload) or via `agent-plugins publish`.
   - Team `Publisher`s edit directly; non-owners submit structured **Feedback / Bug Reports** (no separate Portal `Suggestions` zip-diff workflow).
   - Server owns versioning (auto-patch default; optional minor/major bump).

2. **Git-Managed (Developer Repos Across Any SCM & Pipeline System):**
   - Works identically across **Azure DevOps, Jenkins, GitHub Enterprise, GitLab, Bitbucket**, or any other CI runner using the standalone CLI:
     - **On Pull Request (zero credentials needed):**
       ```bash
       agent-plugins validate --repo .
       ```
       Checks manifests, `SKILL.md`, MCP schemas, secret scanning, size limits, and target compatibility locally; outputs a clean Markdown/JSON summary. Because PRs need zero publish credentials, teams can safely restrict publish credentials to `main`.
     - **On merge to `main`:**
       ```bash
       agent-plugins publish-repo . --namespace my-team
       ```
   - **Two auth methods built into `publish-repo`:**
     1. **Scoped Team Publish Tokens (`ap_pub_...`):** Created by a Team Owner in the Web Portal, scoped strictly to `publish` on that one team (with expiry, audit trail, and one-click revoke). Works in **any** CI tool in under 2 minutes with no IT/Entra ticket.
     2. **OIDC / Entra WIF:** Optional zero-secret path for teams on ADO / GitHub Actions that prefer federated identities.
   - **Copy-paste pipeline snippets** (ADO, Jenkins, GitHub Actions, GitLab CI) shown directly on each Team's CI settings page in the Web Portal.
   - **Provenance & Read-Only Lock:** `PackageVersion` stores `SourceRepoUrl`, `SourceBranch`, `SourcePath`, `SourceCommit`, and `ManagedByGit`. Portal badges Git-managed packages with a link to the exact repo folder and refuses direct portal edits (`409`, with an explicit "Detach from Git" owner action if a team retires the repo).
   - **Richer Repo Discovery:** Auto-discover `SKILL.md` folders **and** `mcp/*.json` / `*.mcp.json` (plus `agent-plugins.json` for mixed packs, custom visibility, or declared versions). Extract **tags** from `SKILL.md` frontmatter (`metadata.tags` / `tags`) and `agent-plugins.json` so CI-published packages rank properly in search.
   - **Safe Pruning (`--prune`):** When a package previously published from the same repo leaves `main`, report `Removed from repo` in CI and with `--prune` archive/withdraw it (delist without force-uninstalling from PCs unless an owner explicitly revokes).
   - **Minimal Agent-Driven Feedback & Bug Reporting (Replacing Portal Suggestions):**
     Delete the `Suggestions` workflow (`SuggestionService.cs`, `Suggestions` table, `suggestions/{id}.zip` in Artifact Keeper, `review` / `suggest` CLI). Keep feedback deliberately minimal—no webhooks, chat pings, or complex triage workflows:
     - Lets a user (or their agent) send: _"this skill/MCP didn't work or could be better, here's the context from my session."_
     - **Automatic privacy-safe context attached by the CLI** (never user code or file paths): `packageId`, installed `version`, calling AI app, OS, `clientVersion`, and (for MCP bugs) an optional sanitized `mcp test` summary (HTTP status / error kind / missing runtime, zero secrets).
     - **Owner review:** Lands in a simple Feedback list on the package/team page (`Open` / `Resolved`), with a one-click copy-as-Markdown button for Git-managed packages.
     - **Anti-nag rule:** The `official/feedback` skill only runs when the user explicitly asks to report an issue or send feedback, and shows the payload before sending.

---

## 6. Teams, Bundles, Auth & Access Control

### Retire Share Links (and Team Invite Links)

Delete `Links` (share/invite codes), `/l/:code`, Desktop `OpenLinkDialog` / `LinkInstallDialog`, CLI `share --link`, and the `HasLink` ACL hack.

- Eliminates the permanent MCP-review lock-in bug (where a share link on a private MCP could never be deleted) and the `MaxEntries` ACL bypass.
- Keep normal ACL-enforced web URLs (showing _"Request access from `<Team>`"_ when unauthorized) and `agent-plugins://install/...` Web-to-Desktop handoff links.

### Unified Namespaces & Canonical Identity

- **One Namespace model:** `Official` (`official`), `Team` (`<team-slug>`), or `Personal` (`<user-slug>`, auto-provisioned cleanly on first login—no lazy-creation `409` traps).
- **Canonical `Users` table:** Normalize Kerberos UPN, Windows `DOMAIN\user`, and OIDC JWT claims into one canonical key + stable `UserId` at the authentication boundary. Replace all three ad-hoc account matchers (`IsClaimant`, `EntryMatches`, `AccountMatches`) and add real PostgreSQL foreign keys across all tables.

### Real Team Roles & Separate Machine Identities

- **Team Roles:**
  - `Owner`: team settings, members/roles, AD/Entra group bindings, visibility, CI tokens/publishers, revoke/delete.
  - `Publisher`: publish skills/MCPs, manage bundles, resolve feedback, withdraw versions.
  - `Member` (Consumer/Viewer): see and install all private skills, MCPs, and bundles owned by the team without publish or destructive rights.
- **AD / Entra Group Bindings:** Allow binding AD/Entra groups directly to Team roles (e.g., all of `Data-Engineering-AD` as Team `Member`) as well as item/bundle share lists.
- **Separate `MachineIdentities` / `ApiTokens` tables:** Remove `app:<oid>` and `github:org/repo` from `TeamMembers`. Store OIDC machine identities and hashed scoped tokens (`ap_pub_...`, `ap_read_...`) explicitly with scope (`publish` | `read`), target namespace/bundle, expiry, creator, and revocation timestamp.

### Bundles Done Right

- **Clear boundary:** Packages are atomic versioned artifacts (typically 1 Skill or 1 MCP Server, or tightly-coupled Skill + MCP); **Bundles** are curated starter kits combining Skills and MCP Servers across namespaces.
- **Fix the Bundle Permission Trap:**
  - For items owned by the **same team**, provide an explicit **"Grant access to included team items"** option when sharing a bundle so recipients can actually install everything in it.
  - For **cross-team private items**, display a live visibility warning in the bundle editor/share dialog before saving.
- **Fix Bundle UI:** Dedicated `Bundles` tab in Web & Desktop (never hidden under filters), showing clear composition (`3 skills · 2 MCP servers`) without duplicating full item cards inside expanded panels.
- **Day-1 Team Starter Kits & Org Onboarding:** Let each Team pin **one Bundle** as its **Starter Kit**—automatically surfaced at the top of Desktop & Web for members of that team or bound AD/Entra group (_"Recommended for your team — Install all"_). Support one small **`official` onboarding bundle** (e.g., the `agent-plugins` CLI skill + `feedback` skill) prompted on first launch so new users never start from an empty screen.

---

## 7. Slimming Down the Codebase, Desktop App, Server & Docs

### Aggressive Code & Infra Cuts (~10k–14k Lines Removed)

1. **Delete external source repositories & arbitrary HTTPS zip sources:** Remove `repository.rs`, `application/sources.rs`, `ManageSourcesDialog.tsx`, `validate-source-repository`, `sources.json`, `sourceKey` URL hashing, and the 3-day 404 grace period. The app talks to **one marketplace** + `--local <path>` for local dev testing.
2. **Delete `tutorial.rs` + `app_locations.rs` + `PromptAppDialog.tsx`:** Replace brittle 9-app executable hunting and window prompt injection with a link to the Web creator or an `official/create-skill` skill.
3. **Delete macOS dead code & `plist` crate:** Windows (Desktop + CLI) and Linux (Headless CLI) only.
4. **Delete V1/V3 legacy migrations & retired-target baggage:** Drop V1 file-tree retirement, V3->V4 migration, M365 Copilot cleanup, and legacy `UV_NATIVE_TLS` / legacy-proxy migration code. Keep only a clean V4 -> V5 migration on first V2 launch.
5. **Delete `agent-plugins-console` (`.com` twin):** Standalone `agent-plugins.exe` (CLI) + `agent-plugins-app.exe` (Tauri GUI) removes the Win32 Job Object console proxy and separate `.com` signing step.
6. **Delete Portal `Suggestions`:** Drop `SuggestionService.cs`, `suggestion.ts`, `Suggestions` table, AK `suggestions/{id}.zip` blobs, and `review`/`suggest` CLI commands in favor of structured Feedback & Bug Reporting.
7. **One SQLite (WAL) local state DB:** Replaces 9 separate JSON files and ad-hoc `.previous`/`.corrupt` recovery code.
8. **Standalone `crates/agent-plugins-env` crate + bundled `uv` + internal PyPI validation:**
   Replace the monolithic 3,500-line `startup.rs` (dropping macOS and legacy `UV_NATIVE_TLS`/proxy-migration branches) with a clean, self-contained `crates/agent-plugins-env` crate that has **zero dependency on the marketplace/ledger/Tauri** so it can be moved into a separate bootstrapper program later:
   - **Bundle `uv.exe` / `uvx.exe` directly in the Windows installer** instead of downloading `uv` from the internet at startup (eliminates runtime download failures behind corporate proxies and Defender).
   - **Configure internal PyPI & TLS automatically:** set `UV_SYSTEM_CERTS=1` and write/enforce the corporate PyPI simple-index URL (from GPO/build config, e.g., `https://artifacts.contoso.internal/api/pypi/simple`) in user `uv.toml` / `UV_DEFAULT_INDEX`, plus register CLI `PATH` and `agent-plugins://` deep links.
   - **`agent-plugins doctor [--fix]` live validation:** verifies `uv`/`uvx` execute cleanly, `UV_SYSTEM_CERTS=1` is active, **actually probes the configured internal PyPI index** over HTTPS (verifying corporate root CA + proxy + reachability), and checks detected Tier-1 AI apps.
9. **Prune docs & retire GPUI:** Delete `docs/decisions/` (ADRs), superseded root plan files (`MULTI_AGENT_ARCHITECTURE_PLAN.md`, `SELF_SERVICE_MARKETPLACE_PLAN.md`, `AUTHORING_PLAN.md`, `DISCOVERABILITY_PLAN.md`), and external source-repo docs (`publish-source.md`, `publish-source-repository.md`, `source-repository-reference.md`). Keep a tight, practical doc set (`README.md`, `docs/cli.md`, `docs/ci.md`, `docs/rollout.md`, `docs/development.md`, `docs/mcp-bridge-proposal.md`) plus generated `openapi.json` and CLI `--help`. Retire the `agent-plugins-gpui` worktree and test containers.

### Desktop App (Tauri + React)

- **Keep:** Catalog (`Installed`, `Skills`, `MCP Servers`, `Bundles`), fast search/ranking with collapse & paging, one-click install/update/uninstall, MCP approval & env-var setup, `Test connection`, Claude Cowork `.zip` export, per-app exclusions, skill invocation toggle, background sync, tray, preflight/doctor.
- **Always-in-Sync Managed Skills (Auto-Reconcile):** Managed skills are strictly desired-state. If a user edits a file inside an installed managed skill folder, the next sync automatically overwrites it back to the marketplace's exact version (quietly writing a timestamped backup copy into `~/.agents/.agent-plugins-backups/` first so accidental edits aren't permanently lost). Removes the V1 `modified` blocked-update state, Drift filter, `Restore original` / `Keep my version` flows, and `--force` uninstall friction for managed skills. (Pre-existing _unmanaged_ folders still prompt/require `--replace` + backup on initial install.)
- **Delete:** `TeamsDialog`, `ShareDialog`, `BundleDialog`, `OpenLinkDialog`, `LinkInstallDialog` (replace with deep links to the Web Portal).
- **Zero upstream/work-fork drift:** Keep the Tauri Desktop App 100% identical between upstream and work (only GPO/build config differs). For the Web Portal, push all remaining logic (`SKILL.md` frontmatter parsing, upload classification, Cowork `.zip` packaging, MCP fact formatting) onto the server / Rust core behind the V2 OpenAPI contract so any internal UI fork stays a thin presentation layer.
- **Clean upgrade for ~100 users:** Automatic **Ledger v4 -> v5 migration** on first V2 launch (importing into SQLite and re-keying `sourceKey` entries to canonical `ns/pkg@ver` without rewriting untouched skill files or wiping MCP approvals/env vars) + an in-app update prompt / MSI rollout path.

### Server Improvements

- **Keep .NET 10 for V2** (retains battle-tested Kerberos SPNEGO + LDAP AD group lookup and multi-issuer Entra OIDC out of the box; revisit Rust only if auth ever moves completely off in-process Kerberos/LDAP).
- Real PostgreSQL foreign keys & normalized schema (eliminating manual 6-table delete cleanup and `Events` wiping workarounds).
- Collapse `PackageValidator.cs` + `ArchiveInspector.cs` into **one** batched `validate-source inspect --json` invocation per upload.
- SQL-aggregated + cached `/api/v2/catalog` usage counts (eliminating the ~145 ms/request in-memory recompute).
- Multi-replica AKS readiness (unlocked once `NamespaceArchives` and the 256 MB per-pod AK cache are gone).

---

## 8. Telemetry & Adoption Measurement

Keep V2 telemetry focused on the two highest-signal adoption & reliability views—while maintaining a strict privacy line (**never capture prompts, code, file paths, tool arguments, or tool outputs**):

1. **Real MCP Invocation & Reliability Telemetry via `mcp-bridge`:**
   Because `mcp-bridge` sits on the local transport path, it batches anonymized, non-blocking rollups into the existing event outbox (`POST /api/v2/events`):
   - **Active usage vs. installs:** daily/weekly active users per MCP server, per calling AI app, and **per tool name** (e.g., _"Installed by 85 users, actively called by 62 this week (73%)"_ + which tools are actually used vs. unused).
   - **Reliability & SLOs:** call success rate, error breakdown (`auth_401`, `forbidden_403`, `timeout`, `http_5xx`, `rpc_error`, `proxy_error`), and latency percentiles (`p50`, `p95`).
2. **Environment & Organization Breakdown:**
   - **Environment mix:** separate **Windows VDI**, **WSL**, and **Deployed Linux Containers / Sandbox VMs** so platform teams can track autonomous bot adoption alongside human desktop adoption.
   - **App & org mix:** active users and installs broken down by Tier-1 AI app (`Claude Desktop / Cowork`, `Cursor / Grok Build`, `GitHub Copilot`) and by Team / AD group.
   - **Standard metrics export:** expose these metrics on the server (Admin dashboard + Prometheus `/metrics` / optional OTLP) so staff engineers can inspect them in their existing observability stack.

---

## 9. Artifact Keeper Compatibility & Phased Rollout

### Zero-Migration Guarantee for Existing Artifact Keeper Skills

V2 keeps every existing artifact in Artifact Keeper working untouched by preserving four invariants:

1. **Always download via `PackageVersions.StoragePath`** (honoring both `{ns}/{pkg}/{ver}.zip` and `{ns}/{pkg}/{ver}.{sha256[..12]}.alt.zip`).
2. **Read Manifest v2 ZIPs indefinitely:** `.zip` format, optional single-folder `RootPrefix` unwrapping, `agent-plugins.json` (`version: 2`, single `packages[0]`), `SKILL.md` frontmatter, and `mcp.json` 1.0.0 schema. All new V2 manifest fields (tags, MCP env metadata, provenance) are additive and optional.
3. **Preserve SHA-256 verification and Artifact Keeper 409/rate-limit handling** (keep `.alt.zip` collision fallback and token reuse).
4. **Preserve installed naming (`{ns}-{component}`):** Installed paths in `~/.agents/skills/{ns}-{skill}` and MCP server keys `{ns}-{server}` stay identical across the V1 -> V2 app update.

### Phased Rollout

1. **Phase 1 — Server V2 Schema, Auth & Direct Delivery (Additive):**
   Canonical `Users`, real FKs, Team roles (`Owner`/`Publisher`/`Member`), `ApiTokens` / `MachineIdentities`, provenance columns, per-version MCP approval + trust tiers, `/api/v2/catalog`, and direct `/api/v2/packages/{ns}/{pkg}/versions/{ver}/archive`. Keep V1 `/api/catalog` + `/api/sources/{ns}/archive` as a temporary shim during client rollout.
2. **Phase 2 — Rust Workspace, Standalone `agent-plugins-env`, Headless CLI (Windows + Static Linux) & Container/CI Verbs:**
   Ship `agent-plugins-core`, `agent-plugins-env` (bundled `uv`, internal PyPI setup & live `doctor [--fix]` validation), and `agent-plugins-cli` (SQLite WAL local state, no external source repos, no macOS dead code, no `.com` twin) with global `--json`, typed errors/exit codes, `show`, `doctor`, `mcp env`, `mcp test`, `mcp-bridge` (with privacy-safe call/error/latency telemetry), `export`, version pinning, `validate --repo`, `publish-repo`, and minimal `feedback`. Host Linux binary at `/downloads/linux-x64/agent-plugins`.
3. **Phase 3 — Slimmed Tauri Desktop App & V2 Web Portal:**
   Ship V2 Tauri app (Skills/MCP/Bundles/Installed tabs, Tier-1 Claude Cowork/Cursor/Copilot, `mcp-bridge` adapter, Cowork `.zip` export, Always-in-Sync auto-reconcile, Ledger v4 -> v5 SQLite auto-migration, drop duplicated modals & `tutorial.rs`/`app_locations.rs`, live IPC refresh from CLI) and V2 Web Portal (Skills/MCP/Bundles IA, MCP creator/editor, `McpServerFacts`, structured Feedback inbox, Team roles + AD group sync, CI/Container token UI, Bundle access check/grant + Starter Kits, drop Share Links & Suggestions).
4. **Phase 4 — Retire V1 Shims & Prune Docs:**
   Bump `Client:MinimumVersion` once the ~100 users have updated, then remove `NamespaceArchives`, `NamespaceArchiveBuilder`, V1 catalog endpoints, legacy share-link/suggestion tables, ADRs/superseded plan docs, and the `agent-plugins-gpui` worktree.

---

## 10. Concrete Implementation Specifications & Verification Gates

This section pins down the exact technical boundaries for implementing V2 cleanly on `main`.

### Workspace & Build Layout

- Create a root Cargo workspace (`Cargo.toml`) with four members:
  - `crates/agent-plugins-core`: pure library (zero Tauri/GTK/WebKit deps). Owns manifest parsing/validation (preserving Manifest v2 + optional V2 additive fields), secret scanning, adapters (Tier-1: `claude-desktop`, `cursor`, `grok-build`, `github-copilot`; long tail: `claude-code`, `opencode`, `pi`, `codex`, `chatgpt`), planner (`scope: Global | Project(PathBuf)` defaulting to `Global`), transactional executor (with Always-in-Sync auto-reconcile + backup under `~/.agents/.agent-plugins-backups/`), SQLite WAL local state (`rusqlite` with `bundled` feature + one-time Ledger v4 `installations.json` -> v5 `state.db` migration), V2 API client, Cowork `.zip` exporter, and `mcp-bridge` engine.
  - `crates/agent-plugins-env`: **standalone crate with zero dependency on `agent-plugins-core`, marketplace, ledger, or Tauri**. Owns Windows/host environment setup (bundled `uv`/`uvx` on user `PATH`, `UV_SYSTEM_CERTS=1`, corporate internal PyPI config in `uv.toml` / `UV_DEFAULT_INDEX`, deep-link registration, user MCP env vars, proxy helpers) and `doctor [--fix]` including live HTTPS validation of the configured PyPI simple index.
  - `crates/agent-plugins-cli`: standalone headless binary (`agent-plugins`, built with `clap`), linking `agent-plugins-core` and `agent-plugins-env`, plus the `validate-source` binary (or subcommand) used by the server image. Compiles cleanly on Linux and Windows with zero GUI deps.
  - `src-tauri`: slim Tauri 2 + React desktop app (`agent-plugins-app` / desktop shell) keeping `src-tauri/tauri.conf.json` compatible with `pnpm tauri build`. Remove `agent-plugins-console.rs`, `tutorial.rs`, `app_locations.rs`, `repository.rs`, `application/sources.rs`, all macOS dead code (`plist`, `launchctl`, `scutil`, `/Applications`), and V1/V3/M365 legacy migrations.
- **Version:** Bump to `2.0.0` across workspace `Cargo.toml`, `package.json`, `src-tauri/tauri.conf.json`, and `server/src/Marketplace.Api/Marketplace.Api.csproj`.
- **CI & Dockerfile:** Update `.github/workflows/ci.yml` and `server/Dockerfile` to build from the root Cargo workspace, build the standalone headless Linux `agent-plugins` CLI (served at `/downloads/linux-x64/agent-plugins`), and remove `validate-source-repository`. Update `ci/` templates to invoke `agent-plugins validate --repo` and `agent-plugins publish-repo`.

### Server & Database Specification (.NET 10 + PostgreSQL 16)

- **Migrations & Compatibility:** Author EF Core migration(s) that cleanly migrate existing V1 PostgreSQL rows (`Publishers`, `People`, `Packages`, `PackageVersions` preserving exact `StoragePath` including `.alt.zip`, `TeamMembers`, `Bundles`, `AccessRules`, `Events`, `Heartbeats`, `Reports`, `AuditEvents`, `Blocks`) into the V2 schema with real PostgreSQL foreign keys and canonical `Users`. Drop `NamespaceArchives`, `Links`, and `Suggestions` in the V2 schema (since V2 ships as a clean client app update via `Client:MinimumVersion`).
- **Auth & Tokens:**
  - Normalize Kerberos, Windows, and OIDC accounts into one canonical `Users` key at the auth boundary.
  - Add `ApiTokens` (SHA-256 hashed tokens with prefix `ap_pub_` or `ap_read_`, scope `publish` | `read`, target namespace/bundle, optional expiry, `CreatedBy`, `RevokedAt`) and `NamespacePublishers` (OIDC machine identities) separated from human `TeamMembers`.
  - Add `TeamMembers.Role` (`Owner`, `Publisher`, `Member`) and `TeamGroupBindings` (AD/Entra group CN -> Team role).
- **V2 Endpoints:**
  - `GET /api/v2/catalog` (SQL-aggregated cached counts, ETag, returns Skills, MCP Servers, Bundles, Starter Kits, Deprecations, `revoked[]`).
  - `GET /api/v2/packages/{ns}/{pkg}` (full detail: `McpServerFacts`, provenance, deprecation, feedback, versions, approval state).
  - `GET /api/v2/packages/{ns}/{pkg}/versions/{ver}/archive` (streams immutable zip from Artifact Keeper via `PackageVersions.StoragePath` with `ETag: ArchiveDigest`).
  - `GET /api/v2/packages/{ns}/{pkg}/export/cowork` and `GET /api/v2/bundles/{ns}/{id}/export/cowork` (generates compliant `.claude-plugin/plugin.json` + `skills/` `.zip`).
  - `POST /api/v2/packages/{ns}/{pkg}/feedback` + `GET`/`PATCH` owner resolution (`Open` | `Resolved`).
  - `POST /api/v2/namespaces/{ns}/publish-repo` (supports `dryRun`, `prune`, provenance headers/fields, auto-discovery of skills, MCPs, and tags).
  - `POST /api/v2/tokens` / `GET` / `DELETE` (Team Owner token management for `ap_pub_...` and `ap_read_...`).
  - `POST /api/v2/events` (accepts `mcp_usage` rollups + `environment: windows-vdi|wsl|linux-container` + AI app + team) and `GET /metrics` (Prometheus text format).
- **Validator:** Collapse `PackageValidator.cs` + `ArchiveInspector.cs` to one batched `validate-source inspect --json` call per upload.
- **OpenAPI:** Regenerate and Prettier-format `server/openapi.json` to match the V2 API.

### Documentation & Repo Hygiene

- Delete `docs/decisions/` (all ADRs), superseded root plans (`MULTI_AGENT_ARCHITECTURE_PLAN.md`, `SELF_SERVICE_MARKETPLACE_PLAN.md`, `AUTHORING_PLAN.md`, `DISCOVERABILITY_PLAN.md`), and obsolete external source-repo docs (`docs/publish-source.md`, `docs/publish-source-repository.md`, `docs/source-repository-reference.md`).
- Keep and update concise practical docs: `README.md`, `V2_PLAN.md`, `docs/mcp-bridge-proposal.md`, `docs/cli.md`, `docs/ci.md`, `docs/rollout.md`, `docs/development.md`.
- Public-repo hygiene: use `contoso` placeholders only; never commit real internal hostnames, team names, or secrets.
- Leave any external worktrees (`~/dev/agent-plugins-gpui`) and unrelated Docker containers untouched.

### Required Verification Gates (All Must Pass Before Pushing to `main`)

1. **Rust workspace (cap build jobs to protect host RAM):**
   - `cargo fmt --all --check`
   - `CARGO_BUILD_JOBS=4 cargo clippy --workspace --all-targets -- -D warnings`
   - `CARGO_BUILD_JOBS=4 cargo test --workspace` (must include tests for `mcp-bridge` JSON + SSE + `Mcp-Session-Id` + `AllowedAuthDomains` + EOF shutdown + telemetry rollup, Ledger v4 -> v5 SQLite migration, Always-in-Sync auto-reconcile with backup, `agent-plugins-env` `doctor --fix` against a mock PyPI HTTP server, Cowork `.zip` export, and CLI non-TTY JSON errors & typed exit codes)
   - `CARGO_BUILD_JOBS=4 cargo build --release -p agent-plugins-cli` (verifying headless Linux CLI builds cleanly with zero GUI deps)
   - `CARGO_BUILD_JOBS=4 cargo build --release -p agent-plugins-env` (verifying standalone env crate compiles independently)
2. **Tauri Desktop Frontend (`src/`):**
   - `pnpm typecheck`
   - `pnpm lint`
   - `pnpm test`
   - `pnpm format:check`
   - `pnpm build`
3. **Web Portal (`website/`):**
   - `pnpm --filter website lint`
   - `pnpm --filter website test`
   - `pnpm --filter website build`
4. **Marketplace Server (.NET 10 + PostgreSQL Integration Tests):**
   - `dotnet build server/Marketplace.slnx -warnaserror`
   - Regenerate `server/openapi.json`, format with `pnpm exec prettier --write server/openapi.json`, verify clean diff
   - Run `MARKETPLACE_VALIDATOR=<path-to-validate-source> dotnet run --project server/tests/Marketplace.Api.Tests --no-build` covering V1->V2 migration, Artifact Keeper `StoragePath` & `.alt.zip` downloads, per-version MCP approval + trust tiers, Team RBAC + AD group bindings, bundle access grants, scoped tokens + `publish-repo` provenance/tags/prune, Cowork `.zip` export, minimal feedback, and `mcp_usage`/org telemetry + `/metrics`
   - `docker build -f server/Dockerfile -t marketplace-api:v2-verify .` (then remove only the exact `marketplace-api:v2-verify` image if cleaning up; never run `docker prune`)
5. **Git & Push:**
   - Clean working tree, logical commits on `main`, pushed to `origin main`.
