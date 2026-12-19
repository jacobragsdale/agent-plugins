# Agent Plugins — Brutal Simplification Plan

> **Goal:** Cut ~55–65% of the codebase (~119k LOC → ~42–50k LOC) while keeping the core 80% of functionality, clarifying the product around **one web UI + one tiny local client**, and making onboarding effortless for non-technical employees.

---

## 1. North Star: What This Product Is

Agent Plugins has **three parts** — not four, and not two competing UIs:

1. **Web Portal (`website/`) — the single human interface.**
   Browse skills, MCP servers, and bundles; see what is installed on your PC and which AI agents are connected; click **Install**; publish skills/MCPs; manage team ownership and role-based access.
2. **Local Client (`agent-plugins.exe` / static Linux `agent-plugins`) — one small signed Rust binary (~5–8 MB, no WebView2).**
   - Guided **First-Run Setup Wizard** (downloaded from the web portal) that explains what it does, detects AI agents, and lets the user choose which agents to connect.
   - Tiny **3-tool local MCP server** (`search_marketplace`, `read_skill`, `install_skill`) so agents can find skills, read/install them, and link users straight to the portal.
   - **`mcp-bridge`** for remote HTTPS MCP servers with corporate Windows/Entra auth.
   - **`agent-plugins://` link handler** + **tiny headless tray / scheduled sync** (~3 MB RAM, keeps skills synced and removes revoked packages).
   - **CLI** (~15 commands) for developers, containers, and CI (`publish`, `publish-repo`, `install`, `sync`, `doctor`, etc.).
3. **Marketplace Server (`server/`) — lean Rust API + PostgreSQL + Artifact Keeper (~8 DB tables, ~25 HTTP endpoints).**
   Serves the catalog, versioned `.zip` archives, role-based access enforcement, publish/yank/revoke, publish-time MCP domain allowlist, and basic install/health telemetry.

---

## 2. Non-Technical Onboarding & The First-Run Setup Wizard

Most users are non-technical and have never heard of an "MCP server" or a "skill." Silent magic installs create confusion and distrust. Onboarding must be transparent, visual, and take under 2 minutes.

### Step-by-Step User Journey

1. **Entry point — Web Portal (`/setup` or top banner when PC isn't connected yet):**
   - User visits `https://marketplace.contoso.internal` in Edge/Chrome (Windows SSO logs them in with zero password prompt).
   - The portal checks `GET /api/v2/me` — if no recent client heartbeat exists for this user, a clear card appears: **"Connect your AI agents (2 min)"** with a plain-English explainer and a single **Download Setup** button.
   - Even before installing, users can browse every skill and MCP server they have access to.

2. **First-Run Setup Wizard (launched automatically when the installer finishes, or anytime via `agent-plugins://setup`):**
   Built as a **~400–500 LOC embedded HTML/CSS wizard served on a one-shot ephemeral `127.0.0.1:<port>?token=<nonce>` URL** that opens in Edge/Chrome and shuts itself down immediately upon completion (zero WebView2, zero Tauri, zero permanent listening port, matches the portal's visual design; with a simple native/CLI fallback if loopback is restricted).

   **Four short screens:**
   - **Screen 1 — What this does (plain English, zero jargon):**
     - _"Agent Plugins connects your AI assistants (like Claude, Copilot, or Cursor) to the company marketplace."_
     - Explains the two concrete changes it makes on their PC:
       1. Adds one company helper (**an MCP server**) to the AI agents you choose, so your assistant can search for and pull company skills when you ask.
       2. Keeps your installed skills up to date in the background.
     - Explicit reassurance: _"It never reads your chats or files, and it only changes the agents you pick on the next screen."_
   - **Screen 2 — Choose your AI agents:**
     - Live list of **detected AI agents** on this machine (e.g., `Claude Desktop`, `GitHub Copilot (VS Code)`, `Cursor`, `Grok Build`) with checkboxes pre-checked for detected agents, plus greyed-out undetected agents with a short note (_"Not found on this PC — you can connect it later"_).
     - Clear preview line under each checked agent (e.g., _"Will add the Company Marketplace helper and sync skills"_).
     - User clicks **Connect agents**.
   - **Screen 3 — Connecting & verifying:**
     - Registers `agent-plugins://`, enables background sync (tray/scheduled task), writes the marketplace MCP server into the selected agents, verifies Windows SSO to the marketplace server, and sends an initial heartbeat so the web portal immediately knows this PC is connected.
     - Reminds user to restart any currently open AI agent (e.g., _"Restart Claude Desktop to activate"_).
   - **Screen 4 — "Try it right now" (teaching the new mental model):**
     - Shows two ways to work going forward:
       1. **Ask your assistant directly** — 2–3 one-click copyable example prompts:
          - _"What company skills are available for my team?"_
          - _"Search the company marketplace for a skill that helps with..."_
          - _"Find a skill for X and show me its marketplace page."_
       2. **Browse in your browser** — primary button **"Open the Marketplace"** (takes them straight back to the portal, which now shows **"Connected: Claude Desktop, Copilot"**).

### Ongoing Experience (Web Portal as the Only UI)

Because the Tauri desktop app is removed, the web portal must cover the few local-management tasks users actually need:

| User Task                                      | How It Works with Web Portal + Local Helper                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| ---------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **See what's installed on my PC**              | Portal **`/installed`** (or **"My Setup"**) tab powered by client heartbeats + immediate post-action sync to `GET /api/v2/me`. Shows connected AI agents, installed skills/MCPs, and last-synced timestamp.                                                                                                                                                                                                                                                                   |
| **Install a skill**                            | Click **Install** on any card → triggers `agent-plugins://install/ns/pkg` → installs in <1s → Windows toast notification (_"Installed sql-review into Claude & Copilot"_) → portal button updates to **Installed ✓**.                                                                                                                                                                                                                                                       |
| **Install a remote MCP server**                | Portal shows the server's endpoint & trust badge before clicking Install. Clicking **Install** opens `agent-plugins://install/ns/pkg`: if it uses corporate Windows/Entra SSO (the default), installs with a quick native confirm box; if it requires a personal API key (`${MY_KEY}`), opens the same one-shot local form (`127.0.0.1` with nonce) to enter and save the secret directly to Windows user env (`HKCU\Environment`) — secrets never touch the portal server. |
| **Uninstall / update / change connected agents** | Click **Uninstall** (`agent-plugins://uninstall/ns/pkg`) or **"Manage Connected Agents"** (`agent-plugins://setup`, re-opens Screen 2 of the wizard). Right-clicking the tiny system tray icon also offers **Open Marketplace**, **Check for Updates**, **Manage Connected Agents**, and **Quit**.                                                                                                                                                                              |
| **Claude Cowork export**                       | Keep a single client/CLI download or portal `.zip` button only if Cowork users actively need manual `.zip` upload; otherwise agents use `read_skill` over MCP.                                                                                                                                                                                                                                                                                                              |

---

## 3. The 3-Tool Agent MCP Server (Replacing 5,800 LOC of "Agent Discovery")

Replace the 5,177L `server/src/discovery/` + 450L CLI `guidance.rs` governance stack with a **~350–400 LOC local stdio MCP server** inside `agent-plugins` (`agent-plugins mcp-marketplace`), speaking directly to the normal V2 REST API using the user's existing Windows/Entra auth.

### Three Tools Total

1. **`search_marketplace(query, kind?)`**
   - Calls `GET /api/v2/catalog` (filtered by the user's RBAC roles on the server) and returns top matches with: name, short description, kind (`skill` | `mcp`), team/owner, whether it is already installed locally, and its **direct clickable portal URL** (`https://marketplace.contoso.internal/p/{ns}/{pkg}`).
   - Tool description instructs the model: _"Always include the marketplace URL as a clickable link when mentioning a skill or MCP server so the user can view details or browse more."_
2. **`read_skill(id)`**
   - Downloads/reads the verified skill zip and returns `SKILL.md` (plus a list of any sibling reference file names, with optional `file` param) + the portal URL.
   - Lets an assistant use a skill immediately in-conversation without modifying disk (also works when local skill install isn't desired).
3. **`install_skill(id)`**
   - Installs a **skill** package locally via the standard sync/install path so it persists across future chats, and returns confirmation + portal URL.
   - **Guardrail:** If `id` is an **MCP server** (not a pure skill), `install_skill` refuses auto-install and returns the direct portal link (_"MCP servers require your approval — open `<portal_url>` and click Install"_).

### What This Deletes (~5,400 LOC net)

- `server/src/discovery/` (`mod.rs`, `tools.rs`, `catalog.rs`, `actions.rs`, `guidance.rs`, `tests.rs`)
- 3 DB tables (`DiscoveryProfiles`, `DiscoveryReviews`, `Endorsements`)
- Server-rendered HTML review approval pages, custom CSRF cookies, 10-min review drafts, background sweep task
- Hand-rolled `.NET System.Text.Json` serializer & UTF-16 chunked pagination
- `publish/service.rs` `preview_skill`/`publish_skill`/`Intent::SkillEdit`
- 10 CLI subcommands (`onboard`, `preferences`, `discover`, `explain`, `use`, `endorse`, `inbox`, `resolve`, `setup-discovery`, `discovery-bridge`) — replaced by `agent-plugins setup` and `agent-plugins mcp-marketplace`.

---

## 4. Clean Role-Based Access Control (RBAC)

Role-based access to skills and MCP servers is a **hard requirement**. The current `access/` module is 5,888 LOC not because RBAC is inherently large, but because it stacks **five overlapping permission models** (namespace ACLs, per-item ACLs with tri-state inheritance, team roles + AD group bindings, bundle `grantTeamItems` privilege elevation, and bundle-scoped token overrides — plus dual insider/outsider MCP review version resolution).

### Simplified RBAC Design (~800–1,000 LOC total)

Keep **real enterprise RBAC** with **one predictable rule**:

1. **Identity & Roles:**
   - Every authenticated user has: `account`, `ad_groups[]` (from Kerberos/LDAP or Entra ID token claims), and `team_roles` (`Owner` | `Publisher` | `Member` per namespace, assignable directly or via AD/Entra group binding).
   - API tokens (`ap_pub_*` / `ap_read_*`) are scoped to a team namespace (and optional read-only flag).
2. **Package Visibility (for both Skills and MCP servers):**
   - `public` — every authenticated employee can discover, view, and install.
   - `restricted` — visible and installable **only** if the caller matches at least one allowed **role (AD/Entra group)** or **team** on the package (defaults to the owning team when marked restricted).
3. **One Enforcement Function:**
   - A single `can_read(identity, package)` check gates **every** read surface: `GET /api/v2/catalog`, `GET /api/v2/packages/{ns}/{id}`, archive download, and therefore automatically the 3-tool MCP server too.
   - If a user loses an AD group or team role, the package disappears from their next catalog poll (and if revoked, is removed on sync).
4. **What We Cut From `access/` (~3,200+ LOC saved while keeping full RBAC):**
   - Delete `Bundles.GrantTeamItems` privilege elevation (bundles are curated playlists; users see only the items their roles permit).
   - Delete `GET /bundles/{ns}/{id}/access-check`.
   - Delete per-bundle token member overrides.
   - Delete per-item tri-state inheritance (`Inherit`/`Public`/`Private` across separate `AccessRules` + `AccessRuleUsers` tables) — store `visibility` + `allowed_roles[]`/`allowed_teams[]` cleanly on the package/namespace.
   - Delete team starter-kit pointers (`StarterKitNamespace`/`StarterKitBundleId`) if onboarding uses one official bundle.
   - Delete dual insider/outsider MCP admin-review branching — enforce remote MCP HTTPS domain allowlist at publish time.

---

## 5. Web Portal Redesign (As the Only Interface)

Since `website/` is now the single UI for non-technical users, tighten its navigation and cut enterprise-portal sprawl:

### Keep & Sharpen (6 routes total instead of 18)

1. **`/` (Home / Discover):** Search bar, connection status banner ("Set up your PC" or "Connected to Claude & Copilot"), featured starter bundle, top skills & MCP servers.
2. **`/skills` & `/mcp` (Catalog):** Fast search + filter by team, tag, and "Installed on my PC."
3. **`/installed` (My Setup — replaces the desktop app):** Connected AI agents (with **"Manage agents"** button → `agent-plugins://setup`), installed skills & MCPs with one-click **Uninstall** / **Test MCP** / **Sync Now**, and last-sync status.
4. **`/p/$ns/$pkg` (Package Detail):** Rich skill folder & markdown preview powered by `@basis/ui`'s upcoming **Monaco editor** (or remote MCP endpoint/trust badge), one-click **Install / Installed ✓**, version list, who has access (role badges), and owner actions (upload new version, yank/revoke, edit allowed roles).
5. **`/publish` (Simple Publish):** Drag-and-drop skill `.zip`/folder upload OR a clean **remote-MCP form** (HTTPS URL + optional `${VAR}` names + visibility/roles — **no dead `stdio` option**).
6. **`/teams` & `/teams/$ns` (Teams & Access):** Team members, AD/Entra group bindings, allowed roles, and CI/API tokens.

### Cut from `website/` (~5,000+ hand-written LOC + ~15,000–22,000 generated LOC)

- **Upgrade, don't delete, skill viewing:** Replace the custom hand-rolled `file-viewer*` (676L) with `@basis/ui`'s upcoming Monaco editor (folder tree + markdown preview).
- **Cut pages/components:** 7-tab `/admin` analytics/telemetry/CSV/blocks dashboard (replace with minimal admin endpoints or CLI/SQL), `/notifications` bell, `feedback-inbox` + `report-list` + package community tabs, `bundle-edit` CRUD wizard (357L — manage curated bundles via Git/CLI), `mcp-publish` 1,144L legacy stdio wizard, `/library`, hardcoded `/help` + `mermaid` (1,060 KB JS budget for 1 diagram!), `domain/pipelines.ts` (duplicating `ci/`).
- **Orval / OpenAPI codegen (choose Path A or Path B during Cut 3):**
  - **Path A (Stay on stock `@basis/ui` preset):** Shrinking the server from 82 → ~25 endpoints automatically cuts `openapi.json` and generated code by ~65–70%. Later, make MSW/Zod generation opt-in in `~/dev/basis-ui`.
  - **Path B (Recommended for maximum simplicity — -22k LOC & simpler CI):** Keep `@basis/ui` components if desired, drop `website/src/api/generated/`, `website/openapi.json`, `website/fixtures/`, `server/openapi.json`, and `server/src/contract.rs`, and replace with one **~350L hand-written typed `api.ts`** using `fetch`. Also eliminates the dual Node 22/26 toolchain and the fragile `basis-ui` WASM-pack + Python patch CI job.

---

## 6. Removing Bundled `uv` / Dissolving `agent-plugins-env`

Python runtime provisioning is a separate problem from a skill/MCP marketplace:

- **Delete `crates/agent-plugins-env`** (~3,064 LOC) as a separate crate.
- **Delete `uv` / PyPI / proxy bootstrapping** (~2,100 LOC: `uv_config.rs`, `probe.rs`, `proxy.rs`, `doctor.rs` `uv`/PyPI checks, `prepare.rs` `uv` setup, `host.rs`, `testing.rs`/`tests.rs`, plus `uv 0.8.0` bundling in Windows MSI/NSIS CI builds). Drops `reqwest`, `rustls`, `rustls-platform-verifier`, and `toml_edit` from `env` and shrinks Windows installers by ~35 MB.
- **Fold the ~550L of real Windows helpers into `agent-plugins-core`:** `user_env.rs` (for `${VAR}` remote MCP secrets), `user_path.rs`, `link_handler.rs` (`agent-plugins://`), `launch_at_login.rs`, `kind.rs`, trimmed `windows.rs` + `path_list.rs`.
- **Graceful check (~20L):** When installing a skill containing `.py` scripts, check if `uv` is on `PATH`; if missing, display a clear one-line note pointing to IT / a separate workstation setup tool (e.g., Software Center or a tiny standalone `dev-setup` script).

---

## 7. Phased Execution Plan & Honest LOC Scorecard

Each cut leaves the repo compiling, formatted, clippy-clean, and passing tests.

### Cut 1 — Zero-Regret Dead Code, Duplication & Repo Cleanup (**~-10,000 LOC + 39 GB disk**, 0% feature loss)

- Remove 8 abandoned `.claude/worktrees/agent-*` worktrees (`git worktree remove` — reclaims **39 GB**), untracked `.angular/`, `website/.shots/`, `tsconfig.node.tsbuildinfo`.
- Delete superseded plans ([`WORK_PORT_PLAN.md`](WORK_PORT_PLAN.md), [`V2_PLAN.md`](V2_PLAN.md), [`AGENT_DISCOVERY_PLAN.md`](AGENT_DISCOVERY_PLAN.md)), [`docs/mcp-bridge-proposal.md`](docs/mcp-bridge-proposal.md), [`docs/rust-cleanup.md`](docs/rust-cleanup.md), and stale [`docs/visual/`](docs/visual/).
- Delete orphaned [`crates/agent-plugins-cli/src/bin/validate-source.rs`](crates/agent-plugins-cli/src/bin/validate-source.rs) (290L).
- Delete dead `TextBlock` engine, `OwnedPathKind::File`, `Copy`, `LossyTranslation`, `InstallScope::Project`, unread `document_digest`, unused `last_modified`, and dead `tar`/`tar.gz` extraction (+ drop `tar`/`flate2` deps).
- Squash 7 EF Core migrations + `v1.sql` → one `0001_init.sql`; delete `schemas/v1/` and V1 `state_import.rs` + `settle_imported` + `adopt_version`.
- Deduplicate: `core/src/process.rs` vs `env/src/process.rs`, `locator.rs` hand-rolled URL parser → `url::Url`, `artifact.rs` merged into `delivery.rs`/`marketplace.rs`, `inspection.rs` derived from `ManifestCatalog`, 4 tree walkers & 3 frontmatter parsers in `package`, 3× duplicated `PackageRow`/`VersionRow`/SQL loaders/SemVer/`trust_tier` in `server/`, duplicate CLI `inbox` command, `mcp_documents` moved to `package`.
- Fix live MCP latency telemetry bug (`mcp_bridge/usage.rs` vs `telemetry.rs` dropping `p50Ms`/`p95Ms`) and delete duplicate `mcp_usage` SQLite rollup table.
- Drop `mermaid` from `website/package.json` and duplicate `website/src/domain/pipelines.ts`.

### Cut 2 — Purge Dead `stdio` MCP & Bundled `uv`/PyPI Stack (**~-5,000 LOC**)

- Dissolve `crates/agent-plugins-env` (fold ~550L Windows helpers into `agent-plugins-core`; drop `uv_config`, `probe`, `proxy`, `prepare`, `doctor` `uv`/PyPI checks, `uv 0.8.0` CI download).
- Remove `McpServer::Stdio`, unreachable non-bridge dialect branches in `adapters.rs`, `dialect_id` ceremony, and `missing_runtime`/`missing_program` across `package` + `core`.
- Replace `website/`'s stale 1,144L MCP publish wizard (which still offers banned `stdio`) with a ~80L remote-MCP HTTPS form; strip dead `stdio` copy from `trust.ts`/`targets.ts`/`catalog.ts`.

### Cut 3 — Trim Server, CLI & Portal to Core 80% + Clean RBAC (**~-26,000 to -34,000 LOC**)

- Replace `server/src/discovery/` (5,177L) + CLI `guidance.rs` (450L) with the **~350L 3-tool local MCP server** (`search_marketplace`, `read_skill`, `install_skill` with clickable portal URLs).
- Delete `server/src/inbox/`, `notifications.rs`, `events/metrics.rs`, `admin.rs`, `publish/service/review.rs`, server-side Cowork repackaging, and redundant lifecycle endpoints (collapse 7 removal states → `yank` + `revoke`).
- Simplify `server/src/access/` to the single RBAC model (`public` vs `restricted(ad_groups, teams)` + team `Owner`/`Publisher` roles); trim 6 auth modes → 2 (Windows/OIDC + API tokens).
- Trim CLI from 57 leaf commands → ~15 core commands (drop `govern.rs` portal mirrors, `withdraw`/`deprecate`/`revoke`/`feedback`, `show --include-files` scratch dry-run).
- Trim `website/` to the 6 core routes (adding `/installed` / "My Setup" as first-class) and simplify OpenAPI/Orval codegen (Path A or Path B).

### Cut 4 — Replace Tauri Desktop App & WAL Executor (**~-14,000 LOC**)

- Delete `src/` (8,874L), `src-tauri/` (1,632L), `preflight.rs` (1,635L), `ipc_error.rs` (168L), and the root Node/Vite/ESLint/Vitest/Tauri stack.
- Ship the **~500L First-Run Setup Wizard** (embedded one-shot local setup page opened in Edge/Chrome: plain-English explainer → detected AI agent checkboxes → connect & verify → "Try asking your agent" prompts + Open Marketplace) + **~350L pure-Rust headless tray / scheduled sync / `agent-plugins://` handler**.
- Replace `executor/` WAL journal + parked cleanup + `install_batch` + 3-table refcounted `Installation → Binding → Resource` ledger with **idempotent desired-state sync** (one `installations` table + atomic temp-rename skill swap + `managed_documents` + `fs_retry::replace_file`). Drop `set_manual_invocation`, per-component `set_excluded_apps`, and the JetBrains Copilot scanner.

---

### Updated Scorecard

| Metric                                 |                      Before |                                After Cuts 1–4 (Path B) |              After Cuts 1–4 (Path A) |
| -------------------------------------- | --------------------------: | -----------------------------------------------------: | -----------------------------------: |
| **Total repo LOC** _(excl. lockfiles)_ |                    ~119,000 |                                     **~42,000** (-65%) |                   **~50,000** (-58%) |
| **Hand-written prod LOC**              |                     ~62,000 |                                     **~28,000** (-55%) |                   **~28,000** (-55%) |
| **Rust workspace crates**              |                           6 |             **4** (`package`, `core`, `cli`, `server`) |                                **4** |
| **JS/Node toolchains**                 |                           2 |                                                  **1** |                                **1** |
| **Server DB tables / HTTP ops**        | 22 tables / 82 ops (+9 MCP) |                                **~8 tables / ~25 ops** |              **~8 tables / ~25 ops** |
| **CLI leaf commands**                  |                          57 |                                                **~15** |                              **~15** |
| **Windows client idle RAM**            |          ~120 MB (WebView2) |                              **~3 MB** (headless tray) |                            **~3 MB** |
| **Windows installer size**             |     WebView2 + Tauri + `uv` |                              **Single ~6–8 MB binary** |            **Single ~6–8 MB binary** |
| **RBAC for Skills & MCPs**             |    5 overlapping ACL layers |                   **1 clean AD-group/team RBAC model** | **1 clean AD-group/team RBAC model** |
| **Non-technical onboarding**           |   2 competing apps + jargon | **Web portal → 4-step guided wizard → chat or browse** |                             **Same** |
