# Proposal: `agent-plugins mcp-bridge`

**Audience:** Staff Engineers, Platform & Security Engineering  
**Status:** Proposal (Agent Plugins V2)  
**Scope:** Local `stdio` <-> Remote `streamable-http` MCP transport and enterprise authentication bridge inside the existing `agent-plugins` binary

---

## Executive Summary

Internal AI adoption is splitting into two groups: business users standardizing on **Claude Desktop / Claude Cowork**, and developers using **Cursor / Grok Build** and **GitHub Copilot**. Meanwhile, the cleanest, most secure way for engineering teams to expose internal systems (ticketing, databases, data warehouses, internal APIs) to AI agents is as **centrally hosted Remote HTTP MCP servers** on AKS—not local scripts distributed to Windows VDIs.

Today, there is a major client-side gap blocking that architecture:

1. **Claude Desktop / Cowork's local config (`claude_desktop_config.json`) only supports local `stdio` commands**—it cannot directly point to remote `streamable-http` URLs and does not expand `${ENV_VAR}` placeholders.
2. **Cursor, Grok Build, and Copilot** support remote HTTP MCP servers, but **do not speak Windows Kerberos (`Negotiate`)** and routinely break on corporate TLS inspection, HTTP/1.1 proxies, and manual API-key rotation.
3. The common community workaround (`npx mcp-remote`) requires Node.js on every business user's VDI, pulls an unvetted npm dependency tree, lacks Windows Kerberos support, and triggers corporate proxy and Defender ASR friction.

**Proposal:** Add a small (~250–350 line) `mcp-bridge` subcommand directly inside the existing, Authenticode-signed `agent-plugins` Rust binary. It translates local `stdio` JSON-RPC into MCP `streamable-http` over HTTPS using our existing corporate TLS/proxy and Windows SSPI Kerberos stack—**zero new third-party dependencies, zero new infrastructure, and zero static API keys for business users.**

---

## Why Remote HTTP MCPs + `mcp-bridge` Beats Local `stdio` Distribution

| Approach                                         | VDI / Security Posture                                                                 | Business-User UX (Claude Cowork)                         | Developer UX (Cursor / Copilot)                    | Ops & Governance                                    |
| ------------------------------------------------ | -------------------------------------------------------------------------------------- | -------------------------------------------------------- | -------------------------------------------------- | --------------------------------------------------- |
| **Local `stdio` scripts/zips on VDI**            | High friction: Defender ASR blocks downloaded scripts; requires local Python/`uv`/Node | Breaks easily; requires runtime setup                    | Works, but inconsistent runtimes                   | Hard to patch; runs code on endpoint                |
| **`npx mcp-remote` bridge**                      | Poor: requires Node.js + external npm tree on every PC                                 | Fails on corporate proxy/TLS; no Kerberos                | Still needs static PATs                            | Unmanaged third-party package                       |
| **Remote HTTP MCP + `agent-plugins mcp-bridge`** | **Strong:** signed binary, no untrusted local code, no secrets in config files         | **One-click install; zero API keys with Kerberos/Entra** | **Works natively OR via bridge for Kerberos auth** | **Patch once in AKS; per-user AD/Entra audit logs** |

---

## Architecture

When a user installs a remote MCP server (or an env-var `stdio` server for Claude Desktop), Agent Plugins writes a `stdio` entry pointing to its own signed executable by absolute path (avoiding GUI `PATH` inheritance issues):

```json
{ "mcpServers": { "data-team-warehouse": { "command": "C:\\Users\\<user>\\AppData\\Local\\Agent Plugins\\agent-plugins.exe", "args": ["mcp-bridge", "--server", "data-team/warehouse"] } } }
```

```mermaid
flowchart LR
  subgraph vdi["Employee Windows VDI"]
    app["AI Client<br/>Claude Desktop / Cowork,<br/>Cursor, Copilot"]
    bridge["agent-plugins.exe mcp-bridge<br/>(signed binary, no secrets in config)"]
    sspi["Windows SSPI (Kerberos) /<br/>Entra Broker / User Env"]
    ledger[("Local Approved Ledger<br/>server URL + allowlist check")]
  end

  subgraph corp["Internal Network / AKS"]
    mcp["Internal MCP Server<br/>https://mcp.contoso.internal/warehouse<br/>(Streamable HTTP + AD/Entra RBAC)"]
  end

  app <-->|"stdin / stdout<br/>newline JSON-RPC"| bridge
  bridge --- ledger
  bridge --- sspi
  bridge <-->|"HTTPS (HTTP/1.1 + system TLS/proxy)<br/>POST + SSE + Negotiate / Bearer"| mcp
```

### Two Operating Modes

1. **Remote `streamable-http` Bridge (Primary):**
   Reads newline-delimited JSON-RPC from `stdin`, forwards via HTTPS `POST` (handling both `application/json` and `text/event-stream` SSE responses per the MCP Streamable HTTP spec), and writes JSON-RPC lines to `stdout`.
2. **Local `stdio` Env-Var Wrapper (Claude Desktop fallback):**
   For local `stdio` servers that need `${ENV_VAR}` references in Claude Desktop (which does not expand `${...}`), `mcp-bridge` resolves declared env vars from the user's Windows environment at launch and spawns the approved `stdio` command—so **no secret is ever written into `claude_desktop_config.json`**.

---

## Pairing with a Remote MCP Gateway

`mcp-bridge` and a centrally hosted **Remote MCP Gateway** (in AKS) are complementary halves of the same architecture—**control plane in AKS** + **distribution and client plane on endpoints and containers**:

```mermaid
flowchart LR
  subgraph endpoint["Employee Windows VDI / Sandbox Container"]
    app["AI Client<br/>Claude Cowork, Cursor, Copilot"]
    ap["Agent Plugins<br/>(discover, bundle, install)"]
    bridge["agent-plugins mcp-bridge<br/>• stdio <-> streamable-http<br/>• Kerberos / Entra + corporate TLS/proxy<br/>• zero secrets in app configs"]
    localmcp["Local stdio MCP (exception path)<br/>e.g. uvx from internal PyPI<br/>(local FS / IDE / localhost only)"]
  end

  subgraph aks["AKS / Corporate Network"]
    gw["Remote MCP Gateway<br/>https://mcp-gw.contoso.internal/<srv><br/>• Hard runtime AuthZ (AD/Entra RBAC)<br/>• Downstream credential brokering<br/>• Rate limits, DLP & security audit logs"]
    be["Internal Backend MCP Servers<br/>(Jira, Warehouse, SQL, Internal APIs)"]
  end

  app <--> bridge
  ap -.->|"configures"| app
  bridge <-->|"HTTPS + Negotiate / Entra<br/>(single allowed host)"| gw
  gw <--> be
  app <-->|"native stdio (Cursor/Copilot)<br/>or via mcp-bridge for env vars (Claude Desktop)"| localmcp
```

### Why They Reinforce Each Other

1. **Solves the gateway's "last mile" on Windows VDIs:** Even with a central Remote MCP Gateway, Claude Desktop / Cowork still cannot point `claude_desktop_config.json` directly at an HTTPS URL, Cursor and Copilot do not speak Windows Kerberos (`Negotiate`), and users should not hand-edit JSON/TOML across apps. Agent Plugins + `mcp-bridge` gives every client a 1-click, zero-key path into the gateway.
2. **Tightens `mcp-bridge` security to a single hostname:** Instead of allowlisting `*.contoso.internal`, IT sets GPO `AllowedAuthDomains = mcp-gw.contoso.internal`—one exact origin.
3. **Clear ownership of access control:** The **Remote MCP Gateway** is the source of truth for _hard runtime authorization_ (AD/Entra RBAC per server/tool), while **Agent Plugins** owns _catalog discovery, Skills + MCP bundling (Team Starter Kits), and client installation_. Sharing the same AD/Entra groups keeps discovery and runtime access aligned with zero double-maintenance.
4. **Complementary telemetry:** The **Remote MCP Gateway** owns authoritative _security audit logs and backend SLOs_; **`mcp-bridge`** supplies the _last-mile client context_ the gateway cannot observe (which AI app called it—Cowork vs. Cursor vs. Copilot, Windows VDI vs. WSL vs. Linux container, plus client-side TLS/proxy/DNS failures that never reach AKS).
5. **Auto-publishing onboarding flow:** Onboarding a new MCP server to the gateway can run `agent-plugins publish-repo` in CI so it immediately appears in Agent Plugins as a 1-click installable MCP Server.

---

## How Local (`stdio`) MCP Servers Fit In

Remote HTTP MCP servers behind the Remote MCP Gateway should be the **default** for every network-backed integration (ticketing, databases, warehouses, internal APIs). **Local (`stdio`) MCP servers** remain supported as an **explicit exception path** for tools that genuinely need access to the employee's local machine (local filesystem, git working tree, IDE state, `localhost` dev services, or Windows desktop automation):

1. **Bypass the Remote MCP Gateway:** Local `stdio` servers run on the VDI (or inside a sandbox container) via an approved runtime—primarily `uvx` backed by internal PyPI (configured and validated automatically by `agent-plugins-env` with bundled `uv` + `UV_SYSTEM_CERTS=1`) or internal npm via `npx`. Marketplace zips never ship raw local executable code (avoiding Defender ASR blocks).
2. **How each AI client launches them:**
   - **Cursor, Grok Build, GitHub Copilot, Claude Code:** Agent Plugins writes the native `stdio` config directly (`command: "uvx"`, native `${ENV_VAR}` syntax)—no bridge needed.
   - **Claude Desktop / Cowork:** If the server reads no `${ENV_VAR}` references, Agent Plugins writes the native `stdio` command directly. If it _does_ reference `${ENV_VAR}`, Agent Plugins routes it through `agent-plugins.exe mcp-bridge --server <ns>/<pkg>` in **Stdio mode**, which expands only the declared env vars from the user's Windows environment at launch without writing secrets to `claude_desktop_config.json`.
3. **Stricter governance than gateway-backed HTTP servers:** Because local `stdio` executes on the endpoint outside the Remote MCP Gateway, org-wide local MCP servers always require **admin review**, **per-user command approval** on install (and again if command/args change), and remain covered by the **marketplace kill switch** (revoking removes the config entry on next sync).
4. **Telemetry boundary:** Local `stdio` servers running through `mcp-bridge` emit tool-call rollups automatically; those launched natively by Cursor/Copilot report installs, versions, and `mcp test` health (not per-tool calls, unless optionally routed through `mcp-bridge`).

---

## Security Model & Guardrails

This is designed specifically to pass enterprise security review without relaxing any V1 guarantees:

1. **Zero Untrusted Code Execution:**
   `mcp-bridge` is Agent Plugins' own Authenticode-signed binary acting strictly as a transport and authentication forwarder. It never downloads or executes untrusted server code.
2. **Zero Credentials in AI App Config Files:**
   `claude_desktop_config.json`, `~/.cursor/mcp.json`, and VS Code `mcp.json` hold only the server identifier (`--server data-team/warehouse`), never tokens, passwords, or cookies.
3. **Strict Domain Allowlist for Automatic Corporate Auth (`Negotiate` / `Entra`):**
   - `mcp-bridge` will **only** attach Windows Kerberos (`Authorization: Negotiate`) or Entra OAuth tokens to HTTPS URLs whose host matches an IT-controlled policy allowlist (e.g., `HKLM\Software\Policies\AgentPlugins\AllowedAuthDomains = *.contoso.internal`).
   - Kerberos uses standard Windows SSPI (`InitializeSecurityContextW` for `HTTP/<host>`) with **no delegation flags (`ISC_REQ_DELEGATE` is never requested)**.
   - An untrusted or external MCP server cannot trick `mcp-bridge` into leaking corporate credentials to an arbitrary endpoint.
4. **Approved-Ledger Binding & Kill Switch:**
   - `mcp-bridge` refuses to connect to arbitrary CLI URLs; `--server <ns>/<id>` resolves exclusively from the locally approved, digest-verified ledger entry.
   - If an owner or admin revokes an MCP server in the marketplace, the next sync removes its ledger entry and config registration, and `mcp-bridge` immediately refuses to start for it.
5. **Least-Privilege Env-Var Scoping:**
   - When using `${ENV_VAR}` headers (for legacy systems that still require a personal token), `mcp-bridge` reads _only_ the specific variable names declared in the approved server manifest—never forwarding arbitrary user environment variables.
6. **True End-User Identity & Auditability on the Server:**
   - Because internal AKS MCP servers receive the user's real Kerberos/Entra identity, backend systems enforce the employee's actual RBAC permissions and record per-user audit trails—eliminating shared service accounts and static API keys.

---

## Protocol & Implementation Details

`mcp-bridge` requires **no new third-party MCP crates** and **no Node.js runtime**. It reuses libraries already compiled into `agent-plugins` (`tokio`, `serde_json`, `reqwest`, `rustls-platform-verifier`, and `host_identity.rs` / `windows-sys` SSPI), adding only `reqwest`'s `stream` feature and `tokio`'s `io-std` feature (~250–350 lines of Rust).

### MCP Streamable HTTP Handling

- **Request framing:** Every newline-delimited JSON-RPC message on `stdin` is sent as an HTTP `POST` with `Content-Type: application/json` and `Accept: application/json, text/event-stream`.
- **Session tracking:** Captures `Mcp-Session-Id` from the `initialize` response, attaches it to all subsequent requests, and sends an HTTP `DELETE` on clean shutdown (`stdin` EOF) to release server-side session state.
- **Response handling:**
  - `202 Accepted` (notifications): no stdout frame.
  - `application/json`: forwards response as one JSON line to `stdout`.
  - `text/event-stream`: parses SSE `data:` frames incrementally and writes each complete JSON-RPC message to `stdout` without buffering the whole response.
- **Server-initiated notifications:** Optionally opens the Streamable HTTP `GET` SSE channel when a session is established; degrades silently on `405 Method Not Allowed`.
- **Auth & retry behavior:**
  - Attaches fresh SPNEGO `Negotiate` token (or cached Entra access token) per request/challenge.
  - On `401 Unauthorized`, refreshes auth once; on persistent `401`/`403`, emits a structured JSON-RPC error explaining the auth failure instead of hanging.
  - On `404` for an expired `Mcp-Session-Id`, surfaces a clear reconnectable error to the client.
- **Corporate Proxy & HTTP/1.1 Safety:**
  - Uses `rustls-platform-verifier` (Windows root CA store) and `reqwest` system proxy resolution—matching the exact behavior already proven on VDI.
  - Explicitly supports HTTP/1.1 chunked streaming (no HTTP/2 requirement).
  - Honors `NO_PROXY` / Windows proxy bypass rules so internal AKS MCP endpoints connect directly without proxy buffering where configured.
- **Process Lifecycle & Diagnostics:**
  - Exits cleanly when the parent AI app closes `stdin` (preventing orphaned processes on VDI).
  - Never writes logs to `stdout` (strictly JSON-RPC on `stdout`; diagnostics go to `stderr` and the rotating log file).
  - Reused directly by `agent-plugins mcp test <ns>/<id>` to run a 1-second `initialize` + `tools/list` health check for users, helpdesk, and agents.
- **Privacy-Safe Usage, Reliability & Org Telemetry (Included):** Because `mcp-bridge` handles tool calls locally, it batches lightweight, non-blocking rollups into the marketplace event pipeline (and server `/metrics` / OTLP export):
  - **Active usage vs. installs & per-tool adoption:** server ID, tool _name_, calling AI app, and environment (`Windows VDI`, `WSL`, or `Linux container/sandbox`) plus Team/AD group breakdown—**never prompts, arguments, or outputs**.
  - **Reliability & SLOs:** success rate, latency percentiles (`p50`/`p95`), and error classes (`auth_401`, `forbidden_403`, `timeout`, `http_5xx`, `rpc_error`, `proxy_error`).

---

## Proposed 1-Week Proof of Concept

Before committing to full V2 rollout, validate the end-to-end path with one internal MCP server:

1. Build `agent-plugins mcp-bridge` (~250 lines) supporting `streamable-http` (`POST` + SSE + `Mcp-Session-Id`) + Windows SSPI `Negotiate` + `${ENV_VAR}` header expansion.
2. Stand up (or point at) one internal AKS `streamable-http` MCP server behind existing corporate ingress.
3. Verify on a real corporate Windows VDI across all three Tier-1 clients:
   - **Claude Desktop / Cowork** (confirming `claude_desktop_config.json` `stdio` bridge works inside Cowork sessions)
   - **Cursor / Grok Build**
   - **GitHub Copilot (VS Code + CLI)**
4. Verify clean shutdown (zero lingering processes), corporate proxy/TLS behavior, SSE non-buffering, and `401`/token expiry error UX.

---

## Questions for Staff Engineering Review

1. **Standard Internal MCP Auth:** Should internal AKS MCP servers standardize on **Entra ID OAuth (Bearer JWT)**, **Windows Kerberos (`Negotiate`)**, or support both via `mcp-bridge`? (Supporting both is trivial in `mcp-bridge`; aligning on one preferred pattern helps teams building MCP servers.)
2. **Ingress / Proxy Buffering for SSE:** Does our AKS ingress / internal reverse proxy stream `text/event-stream` over HTTP/1.1 without buffering (or require `X-Accel-Buffering: no` / response streaming annotation)?
3. **Auth Domain Allowlist Policy:** What exact hostname or DNS suffix should populate `AllowedAuthDomains` via GPO (`HKLM\Software\Policies\AgentPlugins`)—for example, locking it to the single Remote MCP Gateway host (`mcp-gw.contoso.internal`)?
4. **Gateway & Marketplace Alignment:** Should the Remote MCP Gateway's onboarding pipeline auto-publish server `mcp.json` entries to Agent Plugins via `agent-plugins publish-repo`, and which AD/Entra groups should serve as the shared access vocabulary?
5. **Claude Cowork Enterprise Policy:** Does our Claude Enterprise/Team tenant allow local `stdio` MCP servers in Cowork on VDIs, and are there any enterprise restrictions we should align with early?
