const FACTS = {
  "page": {
    "system": "agent-plugins",
    "version": "2.0.0",
    "commit": "27ff6cd",
    "root": "../.."
  },
  "intro": {
    "claims": [
      {
        "id": "what-it-is",
        "text": "Agent Plugins is an internal marketplace and local manager for AI skills, remote MCP servers, and bundles.",
        "src": [
          ["README.md", "Agent Plugins is an internal marketplace for the skills, MCP servers, and bundles that AI apps use."],
          ["Cargo.toml", "version = \"2.0.0\""]
        ]
      },
      {
        "id": "publish-install",
        "text": "A team publishes a package once through the portal, the CLI, or a Git pipeline, and the desktop app or CLI installs it into every detected AI app on a machine while keeping credentials out of app configuration files.",
        "src": [
          ["README.md", "A team publishes once, from the web portal, the CLI, or a Git pipeline, and everyone else installs it into Claude Desktop, Cursor, GitHub Copilot, and the other AI apps on their machine."],
          ["crates/agent-plugins-core/src/adapters.rs", "keeping remote URLs, auth, and secrets out of app"]
        ]
      },
      {
        "id": "roles",
        "text": "The page separates local client and bridge logic, the marketplace server and publishing path, AI app files and runtimes on disk, and refused or blocked actions.",
        "src": [
          ["docs/development.md", "Adapters, planner, transactional executor, ledger, marketplace client and the `mcp-bridge` engine."],
          ["README.md", "a **Rust marketplace server** that holds the index in PostgreSQL and every published version in Artifact Keeper."],
          ["crates/agent-plugins-core/src/executor/mod.rs", "The only filesystem writer for planned package resources."],
          ["crates/agent-plugins-package/src/validate.rs", "Compiled binary files (.{ext}) are not allowed in packages; remove it before publishing."]
        ]
      }
    ]
  },
  "lifecycle": {
    "lanes": [
      {
        "id": "author",
        "title": "Author and CI",
        "note": "`validate`, `publish`, `publish-repo`",
        "where": "on the author's machine or CI runner",
        "role": "registry",
        "src": [["crates/agent-plugins-cli/src/cli.rs", "PublishRepo(PublishRepoArgs),"]]
      },
      {
        "id": "server",
        "title": "Marketplace server",
        "note": "Rust API, shared validator",
        "where": "on the marketplace server",
        "role": "registry",
        "src": [["server/src/publish/archive.rs", "/// Validates a source zip for `ns/package_id` in-process using `agent_plugins_package::inspection::inspect`,"]]
      },
      {
        "id": "client",
        "title": "Local client and bridge",
        "note": "`agent-plugins-core`, CLI, desktop app",
        "where": "in the local client process",
        "role": "local",
        "src": [["src-tauri/src/lib.rs", "The Agent Plugins desktop app: a slim Tauri shell over `agent-plugins-core`"]]
      },
      {
        "id": "agent",
        "title": "AI apps on disk",
        "note": "skills folders and settings files",
        "where": "in each AI app's files on disk",
        "role": "agent",
        "src": [["crates/agent-plugins-core/src/adapters.rs", "Adapters translate components and never mutate the machine."]]
      }
    ],
    "steps": [
      {
        "id": "validate",
        "short": ["Stage and", "validate"],
        "title": "Stage and validate",
        "lane": "author",
        "col": 1,
        "what": "The CLI stages a skill folder, MCP document, or `agent-plugins.json` tree and checks the strict schema, blocked binaries, local stdio rejection, and credentials before upload.",
        "runs_in": "It runs on the author's machine or in CI via `agent-plugins validate`, with no credentials.",
        "fail": "Validation exits `8` (`validation`) and prints each offending path and reason. Nothing uploads.",
        "leaves": "The repository stays untouched, and the CLI prints a Markdown summary or JSON envelope.",
        "src": [
          ["crates/agent-plugins-package/src/validate.rs", "pub fn validate_source(input: &str) -> Result<SourceValidationReport, String>"],
          ["crates/agent-plugins-cli/src/error.rs", "Self::Validation(_) => 8,"]
        ]
      },
      {
        "id": "publish",
        "short": ["Publish", "version"],
        "title": "Publish version",
        "lane": "server",
        "col": 2,
        "what": "The server receives the archive over `/api/v2`, inspects it with the shared Rust library, computes trust tier and SHA-256 digest, stores the zip in Artifact Keeper, and writes metadata to PostgreSQL.",
        "runs_in": "The Axum upload handlers share a package inspector with the CLI.",
        "fail": "The API returns `422` for validation errors, `409` for Git or version conflicts, or `401`/`403` for auth failures.",
        "leaves": "The server stores an immutable zip in Artifact Keeper and a catalog row in PostgreSQL.",
        "src": [
          ["server/src/publish/service.rs", "pub async fn publish_package("],
          ["server/src/publish/archive.rs", "/// Validates a source zip for `ns/package_id` in-process using `agent_plugins_package::inspection::inspect`,"],
          ["server/src/storage.rs", "\"{}/api/v1/repositories/{}\","]
        ]
      },
      {
        "id": "catalog",
        "short": ["Poll", "catalog"],
        "title": "Poll catalog",
        "lane": "client",
        "col": 3,
        "what": "The client requests `GET /api/v2/catalog` every 15 minutes and on window focus with `If-None-Match` using the saved `ETag`, receiving `304 Not Modified` or visible packages, bundles, and `revoked` IDs.",
        "runs_in": "It runs in the CLI (`agent-plugins sync`) or the desktop scheduler (`application::sync`).",
        "fail": "The client keeps `catalog.json`, marks status `Offline` or `Degraded`, and backs off to 1, 2, then 5 minutes.",
        "leaves": "The poll updates `catalog.json` and `catalog.etag` under `<cache>/agent-plugins/`.",
        "src": [
          ["crates/agent-plugins-core/src/delivery.rs", "let url = format!(\"{}/api/v2/catalog\", base.trim_end_matches('/'));"],
          ["crates/agent-plugins-core/src/application/mod.rs", "pub fn scheduled_sync_delay(failed_passes: u32) -> u64"]
        ]
      },
      {
        "id": "fetch",
        "short": ["Fetch", "archive"],
        "title": "Fetch and verify archive",
        "lane": "client",
        "col": 4,
        "what": "The client downloads a package zip only when installing, updating, or replacing a missing cached copy, verifies its bytes against the catalog SHA-256 `archiveDigest`, and checks zip safety and size limits.",
        "runs_in": "It runs in `delivery.rs` and `artifact.rs` under `sync_lock` without holding `operation_lock`.",
        "fail": "The verifier refuses bad digests, archives over 50 MB or 2,000 files, or path traversal entries.",
        "leaves": "The extracted tree rests under `<cache>/agent-plugins/packages/<ns>/<pkg>/<version>/`.",
        "src": [
          ["crates/agent-plugins-core/src/delivery.rs", "against the catalog's SHA-256 `archiveDigest`"],
          ["crates/agent-plugins-package/src/sources.rs", "pub const MAX_SOURCE_BYTES: u64 = 50 * 1024 * 1024;"],
          ["crates/agent-plugins-package/src/sources.rs", "pub const MAX_SOURCE_FILES: usize = 2_000;"]
        ]
      },
      {
        "id": "lock-plan",
        "short": ["Lock, recover,", "and plan"],
        "title": "Lock, recover, and plan",
        "lane": "client",
        "col": 5,
        "what": "The executor acquires `transaction.lock`, runs `journal::recover`, then invokes `planner::plan` and pure adapters across every detected AI app to coalesce shared resources and check conflicts and MCP approval.",
        "runs_in": "Lock and recovery run in `executor/`; `planner::plan` and `adapters.rs` never write to disk.",
        "fail": "Install or update exits `3` (`approval_required`) without `--approve-mcp`, or reports conflicts.",
        "leaves": "The planner returns an in-memory `OperationPlan` of bindings and desired resources.",
        "src": [
          ["crates/agent-plugins-core/src/executor/mod.rs", "let lock = TransactionLock::acquire(paths)?;"],
          ["crates/agent-plugins-core/src/planner.rs", "pub fn plan("],
          ["crates/agent-plugins-core/src/adapters.rs", "Adapters translate components and never mutate the machine."]
        ]
      },
      {
        "id": "activate",
        "short": ["Stage and", "activate"],
        "title": "Stage and activate AI app files",
        "lane": "client",
        "col": 6,
        "what": "The executor stages skill folders and syntax-tree-edited JSON, JSONC, and TOML settings next to their targets, writes `resource-transaction.json`, and activates all file swaps into AI app directories before committing the ledger.",
        "runs_in": "It runs in `executor/` inside the client process, the only module that writes AI app files.",
        "fail": "A locked app file is skipped and retried next sync. Any activation error restores backups.",
        "leaves": "Managed skill folders and MCP entries sit on disk while unmanaged entries and comments stay intact.",
        "src": [
          ["crates/agent-plugins-core/src/executor/activate.rs", "if let Err(error) = activate(journal) {"],
          ["crates/agent-plugins-core/src/executor/journal.rs", "pub(super) const JOURNAL_FILE: &str = \"resource-transaction.json\";"],
          ["crates/agent-plugins-core/src/managed_documents.rs", "the user's key order, formatting, and any comments an app tolerates."]
        ]
      },
      {
        "id": "commit",
        "short": ["Commit", "state.db"],
        "title": "Commit state.db",
        "lane": "client",
        "col": 7,
        "what": "After activation succeeds on disk, the executor writes the new `installations`, `bindings`, and `resources` rows to `state.db`, increments `meta.revision`, and removes `resource-transaction.json` and transient staging files.",
        "runs_in": "It runs in `executor/activate.rs` (`ledger::write`) and `state.rs` under `transaction.lock`.",
        "fail": "If `ledger::write` fails, `undo` rolls back activated app files from backups before returning an error.",
        "leaves": "SQLite `state.db` holds the committed ownership ledger, and the journal file is removed.",
        "src": [
          ["crates/agent-plugins-core/src/executor/activate.rs", "if let Err(error) = ledger::write(paths, ledger_state) {"],
          ["crates/agent-plugins-core/src/state.rs", "fn bump_revision(connection: &Connection) -> Result<(), String>"],
          ["crates/agent-plugins-core/src/executor/journal.rs", "pub(super) fn finish_committed(paths: &SystemPaths, journal: &TransactionJournal)"]
        ]
      },
      {
        "id": "bridge",
        "short": ["Run", "mcp-bridge"],
        "title": "Forward remote MCP calls",
        "lane": "client",
        "col": 8,
        "what": "The AI app launches `agent-plugins mcp-bridge` over stdio. The bridge reads the approved ledger record from `state.db` and loads the cached package definition from `<cache>/agent-plugins/packages/`, checks `AllowedAuthDomains` when `auth != none`, expands declared variables, and streams JSON-RPC over HTTPS.",
        "runs_in": "It runs as a signed `agent-plugins` process spawned by the AI app.",
        "fail": "The bridge returns JSON-RPC errors (`-32001` auth/policy, `-32002` expired session, `-32005` missing env).",
        "leaves": "The bridge writes tool call counts, error classes, and latency samples to `state.db` (`mcp_usage`).",
        "src": [
          ["crates/agent-plugins-core/src/mcp_bridge/installed.rs", "pub fn run_installed(server: &str, app: &str) -> i32"],
          ["crates/agent-plugins-core/src/application/items.rs", "let package = installed_package(paths, record).ok_or_else(|| {"],
          ["crates/agent-plugins-core/src/mcp_bridge/remote.rs", "if auth != McpAuth::None && !auth_allowed(context, &endpoint) {"]
        ]
      }
    ],
    "things": [
      {
        "id": "store",
        "label": ["PostgreSQL +", "Artifact Keeper"],
        "lane": "server",
        "col": 3,
        "role": "registry",
        "src": [
          ["README.md", "holds the index in PostgreSQL and every published version in Artifact Keeper"],
          ["server/src/storage.rs", "pub enum Store {"]
        ]
      },
      {
        "id": "appfiles",
        "label": ["AI app files", "skills + configs"],
        "lane": "agent",
        "col": 6,
        "role": "agent",
        "src": [
          ["crates/agent-plugins-core/src/adapters.rs", "fn bridge_server_spec(self, bridge_server: &str) -> Result<McpServer, String>"],
          ["crates/agent-plugins-core/src/adapters.rs", "SkillProjection::SharedAgents => \"~/.agents/skills\","]
        ]
      }
    ],
    "chain": false,
    "edges": [
      ["validate", "publish", { "role": "registry" }],
      ["publish", "store", { "role": "registry", "dash": true, "label": "write" }],
      ["store", "catalog", { "role": "registry", "dash": true, "label": "index" }],
      ["catalog", "fetch", { "role": "local" }],
      ["fetch", "lock-plan", { "role": "local" }],
      ["lock-plan", "activate", { "role": "local" }],
      ["activate", "appfiles", { "role": "local", "dash": true, "label": "write" }],
      ["activate", "commit", { "role": "local" }],
      ["commit", "bridge", { "role": "local", "dash": true, "label": "state.db" }],
      ["appfiles", "bridge", { "role": "agent", "label": "spawns" }]
    ]
  },
  "policy": {
    "summary": [
      {
        "id": "skill-md",
        "item": "Skill (`SKILL.md` + templates)",
        "disposition": "Allowed",
        "role": "",
        "rule": "Requires YAML frontmatter `name` (1 to 64 lowercase letters, digits, or single hyphens) and `description` (up to 1,024 chars), within 2,000 files and 50 MB.",
        "src": [
          ["crates/agent-plugins-package/src/staging.rs", "fn skill_frontmatter(path: &Path) -> Result<(String, String), String>"],
          ["docs/ci.md", "1–64 lowercase ASCII letters, digits, or single hyphens."]
        ]
      },
      {
        "id": "scripted-skill",
        "item": "Skill with runnable scripts",
        "disposition": "Allowed (flagged)",
        "role": "",
        "rule": "Text scripts (`.py`, `.ps1`, `.sh`, `.bash`, `.zsh`, `.bat`, `.cmd`, `.js`, `.mjs`, `.cjs`, `.ts`, `.rb`, `.pl`) pass validation. `validate-source` emits `hasScripts: true` and the server OpenAPI catalog carries it; portal and desktop UI display is not built yet.",
        "src": [
          ["crates/agent-plugins-package/src/staging.rs", "const SCRIPT_EXTENSIONS: [&str; 13] = ["],
          ["crates/agent-plugins-package/src/inspection.rs", "\"hasScripts\": scripts.unwrap_or(true),"],
          ["server/src/facts.rs", "pub has_scripts: bool,"]
        ]
      },
      {
        "id": "remote-mcp",
        "item": "Remote `streamable-http` MCP server",
        "disposition": "Allowed (bridged)",
        "role": "",
        "rule": "Must use HTTPS (or loopback `http`), have no embedded URL credentials, and reference sensitive headers via `${NAME}`. Hosts matching `Mcp:AllowedRemoteDomains` are `internal-remote`; others are `external-remote` and wait for admin review.",
        "src": [
          ["crates/agent-plugins-package/src/mcp.rs", "pub const MCP_SCHEMA_V1: &str = \"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json\";"],
          ["server/src/publish/model.rs", "pub const TRUST_INTERNAL_REMOTE: &str = \"internal-remote\";"],
          ["server/src/publish/model.rs", "pub const TRUST_EXTERNAL_REMOTE: &str = \"external-remote\";"]
        ]
      },
      {
        "id": "remote-sse",
        "item": "Remote legacy `sse` MCP server",
        "disposition": "Allowed (unbridged)",
        "role": "",
        "rule": "Follows the same HTTPS and header rules as `streamable-http`, but `mcp-bridge` refuses `sse`. Adapters write `url` and `headers` directly for Claude Code, Cursor, and GitHub Copilot, and report unsupported for Codex, ChatGPT, Grok Build, OpenCode, and Claude Desktop.",
        "src": [
          ["docs/ci.md", "`streamable-http` (preferred) or `sse`."],
          ["crates/agent-plugins-core/src/mcp_bridge/mod.rs", "mcp-bridge speaks the streamable-http transport; this server uses the older sse transport."],
          ["crates/agent-plugins-core/src/adapters.rs", "fn sse_unsupported(self) -> bool {"]
        ]
      },
      {
        "id": "local-stdio",
        "item": "Local `stdio` MCP server",
        "disposition": "Refused on publish",
        "role": "bad",
        "rule": "`validate_source` and `mcp-bridge` both reject `type: \"stdio\"` MCP servers so endpoints never pull arbitrary local MCP commands. Local workflows belong in skills.",
        "src": [
          ["crates/agent-plugins-package/src/validate.rs", "fn reject_stdio_mcp_servers(catalog: &ManifestCatalog, report: &mut SourceValidationReport)"],
          ["crates/agent-plugins-core/src/mcp_bridge/mod.rs", "Local stdio MCP servers are not supported. Use a Skill for local workflows, or publish a remote streamable-http MCP server."]
        ]
      },
      {
        "id": "compiled-bin",
        "item": "Compiled executables and libraries",
        "disposition": "Refused on publish",
        "role": "bad",
        "rule": "Ten native binary extensions (`.exe`, `.dll`, `.msi`, `.so`, `.dylib`, `.com`, `.scr`, `.cpl`, `.ocx`, `.sys`) fail `validate_source` anywhere in the staged tree.",
        "src": [
          ["crates/agent-plugins-package/src/validate.rs", "const BLOCKED_BINARY_EXTENSIONS: [&str; 10] = ["],
          ["crates/agent-plugins-package/src/validate.rs", "\"exe\", \"dll\", \"msi\", \"so\", \"dylib\", \"com\", \"scr\", \"cpl\", \"ocx\", \"sys\","]
        ]
      },
      {
        "id": "secrets-links",
        "item": "Credentials, keys, and symlinks",
        "disposition": "Refused on publish",
        "role": "bad",
        "rule": "Blocks `.env`, SSH keys, keystores, `.npmrc` auth lines, 13 markers (11 token prefixes and 2 private-key headers), Bearer JWTs, Azure SAS tokens, connection-string passwords, literal MCP secrets, and all symbolic links.",
        "src": [
          ["crates/agent-plugins-package/src/staging.rs", "pub fn scan_for_secrets(root: &Path) -> Result<Vec<SecretFinding>, String>"],
          ["crates/agent-plugins-package/src/staging.rs", "const SECRET_MARKERS: [(&str, usize, &str); 13] = ["],
          ["crates/agent-plugins-package/src/staging.rs", "is a symbolic link; packages cannot contain links."]
        ]
      }
    ],
    "cases": [
      {
        "id": "stdio-mcp",
        "label": "Local stdio MCP",
        "role": "bad",
        "file": "mcp/warehouse.json",
        "snippet": "{\n  \"$schema\": \"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json\",\n  \"mcpServers\": {\n    \"warehouse\": {\n      \"type\": \"stdio\",\n      \"command\": \"uvx\",\n      \"args\": [\"warehouse-mcp\"]\n    }\n  }\n}",
        "mark": "\"type\": \"stdio\"",
        "message": "mcp/warehouse.json: Local stdio MCP servers are not supported. Use a Skill for local workflows, or publish a remote streamable-http MCP server.",
        "why": "`validate.rs` refuses `McpServer::Stdio` during `validate_source` so both `agent-plugins validate` and the server `validate-source inspect` check enforce the same rule.",
        "src": [
          ["crates/agent-plugins-package/src/validate.rs", "Local stdio MCP servers are not supported. Use a Skill for local workflows, or publish a remote streamable-http MCP server."]
        ],
        "ran": "target/debug/validate-source --secrets on a scratch v2 package with mcp/warehouse.json using type stdio",
        "made_up": "Example package `data-team/warehouse`, host `mcp.contoso.internal`, and scratch fixture files in the validation gallery"
      },
      {
        "id": "compiled-binary",
        "label": "Compiled binary",
        "role": "bad",
        "file": "skills/review/helper.exe",
        "snippet": "skills/review/\n  SKILL.md\n  helper.exe",
        "mark": "helper.exe",
        "message": "skills/review/helper.exe: Compiled binary files (.exe) are not allowed in packages; remove it before publishing.",
        "why": "The validator checks every file extension case-insensitively against the 10-item `BLOCKED_BINARY_EXTENSIONS` list (`exe`, `dll`, `msi`, `so`, `dylib`, `com`, `scr`, `cpl`, `ocx`, `sys`).",
        "src": [
          ["crates/agent-plugins-package/src/validate.rs", "Compiled binary files (.{ext}) are not allowed in packages; remove it before publishing."]
        ],
        "ran": "target/debug/validate-source --secrets on a scratch v2 package containing skills/review/helper.exe",
        "made_up": "Example package `data-team/warehouse`, host `mcp.contoso.internal`, and scratch fixture files in the validation gallery"
      },
      {
        "id": "cred-file",
        "label": "Credential file",
        "role": "bad",
        "file": "skills/review/.env.prod",
        "snippet": "skills/review/\n  SKILL.md\n  .env.prod",
        "mark": ".env.prod",
        "message": "skills/review/.env.prod: Looks like a credential (credential file name); remove it before publishing.",
        "why": "The scanner refuses `.env`, `.env.*` outside the four template names (`.env.example`, `.env.sample`, `.env.template`, `.env.dist`), SSH private keys, `.netrc`, and `.key`, `.p12`, `.pfx`, `.keytab`, `.jks` files.",
        "src": [
          ["crates/agent-plugins-package/src/staging.rs", "const SECRET_FILE_NAMES: [&str; 5] = [\".env\", \"id_rsa\", \"id_ed25519\", \"id_ecdsa\", \".netrc\"];"],
          ["crates/agent-plugins-package/src/staging.rs", "const ENV_TEMPLATES: [&str; 4] = [\".env.example\", \".env.sample\", \".env.template\", \".env.dist\"];"],
          ["crates/agent-plugins-package/src/inspection.rs", "\"message\": format!(\"Looks like a credential ({}); remove it before publishing.\", finding.reason),"]
        ],
        "ran": "target/debug/validate-source --secrets on a scratch v2 package containing skills/review/.env.prod",
        "made_up": "Example package `data-team/warehouse`, host `mcp.contoso.internal`, and scratch fixture files in the validation gallery"
      },
      {
        "id": "token-in-file",
        "label": "Token in content",
        "role": "bad",
        "file": "skills/review/notes.md",
        "snippet": "# Example API call\n# Set header before testing:\nTOKEN=ghp_0123456789abcdefghijklmnopqrstuvwxyz",
        "mark": "ghp_0123456789abcdefghijklmnopqrstuvwxyz",
        "message": "skills/review/notes.md: Looks like a credential (line 3 looks like a GitHub token); remove it before publishing.",
        "why": "The scanner reads files up to 2 MB (`SECRET_SCAN_LIMIT`) for 13 markers (11 token prefixes and 2 private-key headers) plus Bearer JWTs, Azure SAS tokens, and connection-string passwords.",
        "src": [
          ["crates/agent-plugins-package/src/staging.rs", "const SECRET_SCAN_LIMIT: u64 = 2 * 1024 * 1024;"],
          ["crates/agent-plugins-package/src/staging.rs", "(\"ghp_\", 36, \"a GitHub token\"),"],
          ["crates/agent-plugins-package/src/staging.rs", "line {line} looks like {what}"]
        ],
        "ran": "target/debug/validate-source --secrets on a scratch v2 package containing skills/review/notes.md with a 36-char ghp_ string",
        "made_up": "Example package `data-team/warehouse`, host `mcp.contoso.internal`, and scratch fixture files in the validation gallery"
      },
      {
        "id": "literal-header",
        "label": "Literal MCP secret",
        "role": "bad",
        "file": "mcp/warehouse.json",
        "snippet": "\"warehouse\": {\n  \"type\": \"streamable-http\",\n  \"url\": \"https://mcp.contoso.internal/warehouse\",\n  \"headers\": {\n    \"Authorization\": \"Bearer hard-coded-pat-token\"\n  }\n}",
        "mark": "\"Authorization\": \"Bearer hard-coded-pat-token\"",
        "message": "The manifest does not contain any valid packages. agent-plugins.json: MCP server \"warehouse\" sensitive header \"Authorization\" must reference an environment variable instead of persisting a secret.\nsecret in mcp/warehouse.json: MCP server warehouse sets Authorization to a fixed value; write \"${AUTHORIZATION}\" instead so each person uses their own",
        "why": "`validate-source --secrets` returns the first line from `mcp.rs`, and `agent-plugins validate` adds the second line from `staging.rs` (`literal_mcp_secret`). Both require `${NAME}` or `Bearer ${NAME}` so each user supplies their own value locally.",
        "src": [
          ["crates/agent-plugins-package/src/mcp.rs", "must reference an environment variable instead of persisting a secret."],
          ["crates/agent-plugins-package/src/staging.rs", "fn literal_mcp_secret(text: &str) -> Option<String>"]
        ],
        "ran": "target/debug/validate-source --secrets and target/debug/agent-plugins validate on a scratch v2 package with a literal Authorization header",
        "made_up": "Example package `data-team/warehouse`, host `mcp.contoso.internal`, and scratch fixture files in the validation gallery"
      },
      {
        "id": "plain-http",
        "label": "Plain HTTP URL",
        "role": "bad",
        "file": "mcp/warehouse.json",
        "snippet": "\"warehouse\": {\n  \"type\": \"streamable-http\",\n  \"url\": \"http://mcp.contoso.internal/warehouse\"\n}",
        "mark": "http://mcp.contoso.internal/warehouse",
        "message": "The manifest does not contain any valid packages. agent-plugins.json: MCP server \"warehouse\" remote URL must use HTTPS or localhost: \"http://mcp.contoso.internal/warehouse\"",
        "why": "`mcp.rs` rejects any non-HTTPS URL except an exact loopback host (`localhost`, `127.0.0.1`, `[::1]`), and refuses embedded `user:pass@` URL credentials.",
        "src": [
          ["crates/agent-plugins-package/src/mcp.rs", "remote URL must use HTTPS or localhost:"]
        ],
        "ran": "target/debug/validate-source --secrets (and validate-source inspect --json) on a scratch v2 package with an http:// URL",
        "made_up": "Example package `data-team/warehouse`, host `mcp.contoso.internal`, and scratch fixture files in the validation gallery"
      },
      {
        "id": "scripted-flag",
        "label": "Scripted skill (flagged)",
        "role": "",
        "file": "skills/triage/check_logs.py",
        "snippet": "skills/triage/\n  SKILL.md\n  check_logs.py",
        "mark": "check_logs.py",
        "message": "data-team: 1 valid install(s), 0 catalog error(s)\n{\"description\":\"Triage logs\",\"hasScripts\":true,\"name\":\"triage\",\"path\":\"skills/triage\",\"tags\":[]}",
        "why": "Text scripts pass validation because Agent Plugins does not run package code. `validate-source inspect --json` emits `hasScripts: true` and the server catalog carries it, while portal and desktop UI rendering of the flag is not built yet.",
        "src": [
          ["crates/agent-plugins-package/src/staging.rs", "pub fn contains_scripts(root: &Path) -> Result<bool, String>"],
          ["server/src/facts.rs", "pub has_scripts: bool,"]
        ],
        "ran": "target/debug/validate-source --secrets and target/debug/validate-source inspect --json on a scratch v2 package containing skills/triage/check_logs.py",
        "made_up": "Example package `data-team/warehouse`, host `mcp.contoso.internal`, and scratch fixture files in the validation gallery"
      }
    ]
  },
  "adapters": {
    "targets": [
      {
        "id": "claude-desktop",
        "name": "Claude Desktop",
        "tier": "Tier 1",
        "dialect": "claude-desktop-2026-12",
        "skillPath": "None on disk; Cowork `.zip` uploads under claude.ai > Customize > Plugins",
        "skillCap": "Unsupported on disk",
        "mcpPath": "`claude_desktop_config.json` (MSIX `LocalCache/Roaming/Claude/` or config `Claude/`)",
        "mcpFormat": "JSON",
        "mcpKey": "`mcpServers`",
        "envSyntax": "None on direct entries (bridge handles `${NAME}`)",
        "reload": "Quit and reopen the app after configuration changes.",
        "snippet": "{\n  \"mcpServers\": {\n    \"data-team-warehouse\": {\n      \"command\": \"/opt/agent-plugins/agent-plugins\",\n      \"args\": [\"mcp-bridge\", \"--server\", \"data-team/warehouse\", \"--app\", \"claude-desktop\"]\n    }\n  }\n}",
        "src": [
          ["crates/agent-plugins-core/src/adapters.rs", "target_id: TargetId::ClaudeDesktop,"],
          ["docs/cli.md", "to upload under **Customize > Plugins**"],
          ["crates/agent-plugins-core/src/agent_profiles.rs", "pub const CLAUDE_DESKTOP_MSIX: &str = \"Claude_pzs8sxrjxfjjc\";"]
        ],
        "made_up": "Illustrative CLI path `/opt/agent-plugins/agent-plugins` and example package `data-team/warehouse` in generated MCP entries"
      },
      {
        "id": "cursor",
        "name": "Cursor",
        "tier": "Tier 1",
        "dialect": "cursor-2026-12",
        "skillPath": "`~/.agents/skills/<ns>-<skill>`",
        "skillCap": "Lossless shared",
        "mcpPath": "`~/.cursor/mcp.json`",
        "mcpFormat": "JSON",
        "mcpKey": "`mcpServers`",
        "envSyntax": "`${env:NAME}`",
        "reload": "Reload the Cursor window after configuration changes.",
        "snippet": "{\n  \"mcpServers\": {\n    \"data-team-warehouse\": {\n      \"type\": \"stdio\",\n      \"command\": \"/opt/agent-plugins/agent-plugins\",\n      \"args\": [\"mcp-bridge\", \"--server\", \"data-team/warehouse\", \"--app\", \"cursor\"]\n    }\n  }\n}",
        "src": [
          ["crates/agent-plugins-core/src/adapters.rs", "home.join(\".cursor\").join(\"mcp.json\"),"],
          ["crates/agent-plugins-core/src/adapters.rs", "EnvSyntax::DollarEnv,"]
        ],
        "made_up": "Illustrative CLI path `/opt/agent-plugins/agent-plugins` and example package `data-team/warehouse` in generated MCP entries"
      },
      {
        "id": "grok-build",
        "name": "Grok Build",
        "tier": "Tier 1",
        "dialect": "grok-build-2026-12",
        "skillPath": "`~/.agents/skills/<ns>-<skill>`",
        "skillCap": "Lossless shared",
        "mcpPath": "`~/.grok/config.toml`",
        "mcpFormat": "TOML",
        "mcpKey": "`mcp_servers`",
        "envSyntax": "`env_vars`, `env_http_headers`, `bearer_token_env_var`",
        "reload": "Start a fresh client session after configuration changes.",
        "snippet": "[mcp_servers.data-team-warehouse]\ncommand = \"/opt/agent-plugins/agent-plugins\"\nargs = [\"mcp-bridge\", \"--server\", \"data-team/warehouse\", \"--app\", \"grok-build\"]",
        "src": [
          ["crates/agent-plugins-core/src/adapters.rs", "target_id: TargetId::GrokBuild,"],
          ["crates/agent-plugins-core/src/adapters.rs", "relative: \".grok/config.toml\","]
        ],
        "made_up": "Illustrative CLI path `/opt/agent-plugins/agent-plugins` and example package `data-team/warehouse` in generated MCP entries"
      },
      {
        "id": "github-copilot",
        "name": "GitHub Copilot",
        "tier": "Tier 1",
        "dialect": "github-copilot-2026-12",
        "skillPath": "`~/.agents/skills/<ns>-<skill>`",
        "skillCap": "Lossless shared",
        "mcpPath": "`~/.copilot/mcp-config.json` and each VS Code edition's user `mcp.json`",
        "mcpFormat": "JSON + JSONC",
        "mcpKey": "`mcpServers` (CLI) / `servers` (VS Code)",
        "envSyntax": "`${NAME}` (CLI) / `${env:NAME}` (VS Code)",
        "reload": "Reload the IDE window or start a fresh Copilot session after configuration changes.",
        "snippet": "{\n  \"mcpServers\": {\n    \"data-team-warehouse\": {\n      \"type\": \"local\",\n      \"command\": \"/opt/agent-plugins/agent-plugins\",\n      \"args\": [\"mcp-bridge\", \"--server\", \"data-team/warehouse\", \"--app\", \"github-copilot\"],\n      \"tools\": [\"*\"]\n    }\n  }\n}",
        "src": [
          ["crates/agent-plugins-core/src/adapters.rs", "home.join(\".copilot\").join(\"mcp-config.json\"),"],
          ["crates/agent-plugins-core/src/adapters.rs", "object.insert(\"tools\".to_string(), json!([\"*\"]));"],
          ["crates/agent-plugins-core/src/adapters.rs", "StructuredFormat::Jsonc,"]
        ],
        "made_up": "Illustrative CLI path `/opt/agent-plugins/agent-plugins` and example package `data-team/warehouse` in generated MCP entries"
      },
      {
        "id": "claude-code",
        "name": "Claude Code",
        "tier": "Long tail",
        "dialect": "claude-code-2026-12",
        "skillPath": "`~/.claude/skills/<ns>-<skill>`",
        "skillCap": "Native",
        "mcpPath": "`~/.claude.json`",
        "mcpFormat": "JSON",
        "mcpKey": "`mcpServers`",
        "envSyntax": "`${NAME}`",
        "reload": "Start a fresh client session after configuration changes.",
        "snippet": "{\n  \"mcpServers\": {\n    \"data-team-warehouse\": {\n      \"type\": \"stdio\",\n      \"command\": \"/opt/agent-plugins/agent-plugins\",\n      \"args\": [\"mcp-bridge\", \"--server\", \"data-team/warehouse\", \"--app\", \"claude-code\"]\n    }\n  }\n}",
        "src": [
          ["crates/agent-plugins-core/src/adapters.rs", "home.join(\".claude.json\"),"],
          ["crates/agent-plugins-core/src/adapters.rs", "SkillProjection::NativeClaude => ("]
        ],
        "made_up": "Illustrative CLI path `/opt/agent-plugins/agent-plugins` and example package `data-team/warehouse` in generated MCP entries"
      },
      {
        "id": "opencode",
        "name": "OpenCode",
        "tier": "Long tail",
        "dialect": "opencode-2026-12",
        "skillPath": "`~/.agents/skills/<ns>-<skill>`",
        "skillCap": "Lossless shared",
        "mcpPath": "`~/.config/opencode/opencode.jsonc`",
        "mcpFormat": "JSONC",
        "mcpKey": "`mcp`",
        "envSyntax": "`{env:NAME}`",
        "reload": "Start a fresh client session after configuration changes.",
        "snippet": "{\n  \"mcp\": {\n    \"data-team-warehouse\": {\n      \"type\": \"local\",\n      \"command\": [\"/opt/agent-plugins/agent-plugins\", \"mcp-bridge\", \"--server\", \"data-team/warehouse\", \"--app\", \"opencode\"],\n      \"enabled\": true\n    }\n  }\n}",
        "src": [
          ["crates/agent-plugins-core/src/adapters.rs", "home.join(\".config\").join(\"opencode\").join(\"opencode.jsonc\"),"],
          ["crates/agent-plugins-core/src/adapters.rs", "fn opencode_mcp_value(server: &McpServer) -> Value"]
        ],
        "made_up": "Illustrative CLI path `/opt/agent-plugins/agent-plugins` and example package `data-team/warehouse` in generated MCP entries"
      },
      {
        "id": "pi",
        "name": "pi",
        "tier": "Long tail",
        "dialect": "pi-2026-09",
        "skillPath": "`~/.agents/skills/<ns>-<skill>`",
        "skillCap": "Lossless shared",
        "mcpPath": "None (`pi` does not use MCP servers)",
        "mcpFormat": "Unsupported",
        "mcpKey": "None",
        "envSyntax": "None",
        "reload": "Start a new pi session, or run /reload in the current one.",
        "snippet": "",
        "unsupportedNote": "pi doesn't use MCP servers; it works with skills and command-line tools.",
        "src": [
          ["crates/agent-plugins-core/src/adapters.rs", "pi doesn't use MCP servers; it works with skills and command-line tools."],
          ["crates/agent-plugins-core/src/agent_profiles.rs", "Self::Pi => \"2026-09\","]
        ]
      },
      {
        "id": "codex",
        "name": "Codex",
        "tier": "Long tail",
        "dialect": "codex-2026-12",
        "skillPath": "`~/.agents/skills/<ns>-<skill>`",
        "skillCap": "Lossless shared",
        "mcpPath": "`~/.codex/config.toml`",
        "mcpFormat": "TOML",
        "mcpKey": "`mcp_servers`",
        "envSyntax": "`env_vars`, `env_http_headers`, `bearer_token_env_var`",
        "reload": "Start a fresh client session after configuration changes.",
        "snippet": "[mcp_servers.data-team-warehouse]\ncommand = \"/opt/agent-plugins/agent-plugins\"\nargs = [\"mcp-bridge\", \"--server\", \"data-team/warehouse\", \"--app\", \"codex\"]",
        "src": [
          ["crates/agent-plugins-core/src/adapters.rs", "relative: \".codex/config.toml\","],
          ["crates/agent-plugins-core/src/adapters.rs", "fn codex_server(server: &McpServer, app: &str) -> Result<Value, String>"]
        ],
        "made_up": "Illustrative CLI path `/opt/agent-plugins/agent-plugins` and example package `data-team/warehouse` in generated MCP entries"
      },
      {
        "id": "chatgpt",
        "name": "ChatGPT (Codex)",
        "tier": "Long tail",
        "dialect": "chatgpt-2026-12",
        "skillPath": "`~/.agents/skills/<ns>-<skill>`",
        "skillCap": "Lossless shared",
        "mcpPath": "`~/.codex/config.toml` (coalesced with Codex; writes `--app codex`)",
        "mcpFormat": "TOML",
        "mcpKey": "`mcp_servers`",
        "envSyntax": "`env_vars`, `env_http_headers`, `bearer_token_env_var`",
        "reload": "Quit and reopen the app after configuration changes.",
        "snippet": "[mcp_servers.data-team-warehouse]\ncommand = \"/opt/agent-plugins/agent-plugins\"\nargs = [\"mcp-bridge\", \"--server\", \"data-team/warehouse\", \"--app\", \"codex\"]",
        "src": [
          ["crates/agent-plugins-core/src/adapters.rs", "TargetId::Chatgpt => TargetId::Codex.as_str(),"],
          ["crates/agent-plugins-core/src/agent_profiles.rs", "Self::Chatgpt => \"ChatGPT (Codex)\","]
        ],
        "made_up": "Illustrative CLI path `/opt/agent-plugins/agent-plugins` and example package `data-team/warehouse` in generated MCP entries"
      }
    ]
  },
  "sync": {
    "phases": [
      {
        "id": "lock",
        "title": "1. Acquire lock",
        "note": "`transaction.lock`",
        "role": "local",
        "src": [["crates/agent-plugins-core/src/executor/journal.rs", "pub fn acquire(paths: &SystemPaths) -> Result<Self, String>"]]
      },
      {
        "id": "recover",
        "title": "2. Recover journal",
        "note": "`resource-transaction.json`",
        "role": "local",
        "src": [["crates/agent-plugins-core/src/executor/journal.rs", "pub fn recover(paths: &SystemPaths) -> Result<(), String>"]]
      },
      {
        "id": "plan-phase",
        "title": "3. Plan and diff",
        "note": "pure adapters + ledger",
        "role": "local",
        "src": [["crates/agent-plugins-core/src/planner.rs", "pub fn preflight_installed_conflicts("]]
      },
      {
        "id": "stage",
        "title": "4. Stage mutations",
        "note": "next to targets + CST edit",
        "role": "agent",
        "src": [["crates/agent-plugins-core/src/executor/stage.rs", "pub(super) fn stage_changes("]]
      },
      {
        "id": "activate",
        "title": "5. Write journal and activate",
        "note": "digest check before swap",
        "role": "agent",
        "src": [["crates/agent-plugins-core/src/executor/activate.rs", "if let Err(error) = activate(journal) {"]]
      },
      {
        "id": "commit",
        "title": "6. Commit `state.db`",
        "note": "bump `meta.revision`",
        "role": "local",
        "src": [
          ["crates/agent-plugins-core/src/state.rs", "fn bump_revision(connection: &Connection) -> Result<(), String>"],
          ["crates/agent-plugins-core/src/executor/journal.rs", "pub(super) fn finish_committed(paths: &SystemPaths, journal: &TransactionJournal)"]
        ]
      },
      {
        "id": "rollback",
        "title": "Rollback path",
        "note": "restore backups on failure",
        "role": "bad",
        "src": [["crates/agent-plugins-core/src/executor/activate.rs", "fn undo(paths: &SystemPaths, journal: &TransactionJournal, error: String) -> String"]]
      }
    ],
    "edges": [
      ["lock", "recover", { "role": "local" }],
      ["recover", "plan-phase", { "role": "local" }],
      ["plan-phase", "stage", { "role": "local" }],
      ["stage", "activate", { "role": "agent" }],
      ["activate", "commit", { "role": "local" }],
      ["activate", "rollback", { "role": "bad", "dash": true, "label": "on error" }],
      ["commit", "rollback", { "role": "bad", "dash": true, "label": "undo" }]
    ],
    "scenarios": [
      {
        "id": "clean-install",
        "label": "Clean install",
        "state": "Match",
        "role": "",
        "active": ["lock", "recover", "plan-phase", "stage", "activate", "commit"],
        "what": "The executor plans each component across detected AI apps, coalesces shared `~/.agents/skills/<ns>-<skill>`, stages files next to their targets, edits JSONC and TOML through the syntax tree, activates them, and commits `state.db`.",
        "effect": "Unmanaged user entries in `mcp.json`, `opencode.jsonc`, and `config.toml` keep their key order, whitespace, and comments.",
        "backup": "No persistent backup is written because no pre-existing file is overwritten.",
        "src": [
          ["crates/agent-plugins-core/src/managed_documents.rs", "let root = CstRootNode::parse(text, &ParseOptions::default())"],
          ["crates/agent-plugins-core/src/managed_documents.rs", "use toml_edit::{DocumentMut, Item};"]
        ]
      },
      {
        "id": "unmanaged-conflict",
        "label": "Unmanaged file in way",
        "state": "Conflict (exit 6)",
        "role": "bad",
        "active": ["lock", "recover", "plan-phase"],
        "what": "When a skill folder or MCP key already exists on disk without a `state.db` ownership record, `preflight_new_resources` stops before staging so user-created files are not silently overwritten.",
        "effect": "Passing `--replace` allows staging and moves the unmanaged copy to a persistent backup before activating.",
        "backup": "Replaced unmanaged copies go to `~/.agents/.agent-plugins-backups` and prune after 30 days (`BACKUP_KEEP`).",
        "src": [
          ["crates/agent-plugins-core/src/executor/mod.rs", "preflight_new_resources(&next, &plan, &replaced_identities, replace_unmanaged)?;"],
          ["crates/agent-plugins-core/src/executor/stage.rs", "None => replace_unmanaged,"],
          ["crates/agent-plugins-core/src/executor/mod.rs", "const BACKUP_KEEP: std::time::Duration = std::time::Duration::from_secs(30 * 86_400);"]
        ]
      },
      {
        "id": "user-edited",
        "label": "User edited managed skill",
        "state": "Modified",
        "role": "",
        "active": ["lock", "recover", "plan-phase", "stage", "activate", "commit"],
        "what": "`matching.rs` compares on-disk digests with `installed_digest`. Under Always in Sync, the next `sync` restores the published version; `uninstall` refuses with exit `6` (`contains local changes`) unless `--force` is given.",
        "effect": "All other managed files and unmanaged settings keys stay untouched during the restore.",
        "backup": "Before restoring or force-uninstalling, the executor moves the edited folder to `~/.agents/.agent-plugins-backups`.",
        "src": [
          ["crates/agent-plugins-core/src/executor/matching.rs", "pub enum ContentState {"],
          ["crates/agent-plugins-core/src/executor/mod.rs", "pub const LOCAL_CHANGES: &str = \"contains local changes\";"]
        ]
      },
      {
        "id": "upgrade-same-mcp",
        "label": "Update (unchanged MCP)",
        "state": "Match",
        "role": "",
        "active": ["lock", "recover", "plan-phase", "stage", "activate", "commit"],
        "what": "`reconcile::update_unpinned` checks `planner::needs_approval` against the ledger. When every planned MCP entry already matches an owned entry's digest, the update applies automatically without re-prompting.",
        "effect": "Packages whose files overlap are grouped by `overlapping_update_groups` and updated together in one transaction.",
        "backup": "Transient staging and `.resource-previous-*` backups are removed once `state.db` commits.",
        "src": [
          ["crates/agent-plugins-core/src/planner.rs", "pub fn mcp_entries_owned("],
          ["crates/agent-plugins-core/src/application/reconcile.rs", "for group in overlapping_update_groups(candidates) {"]
        ]
      },
      {
        "id": "upgrade-new-mcp",
        "label": "Update (new/changed MCP)",
        "state": "Skipped by sync; exit 3 on update",
        "role": "bad",
        "active": ["plan-phase"],
        "what": "When a newer version adds or changes an MCP server entry, `sync` skips it silently (`continue`) during planning before locking or staging. Running `install` or `update` without `--approve-mcp` exits `3`.",
        "effect": "The previously approved version stays installed and working until the user approves the new entry.",
        "backup": "Nothing is staged or written to disk while MCP approval is pending.",
        "src": [
          ["crates/agent-plugins-core/src/application/reconcile.rs", "Ok(plan) if planner::needs_approval(&package.item, &plan, &ledger) => continue,"],
          ["crates/agent-plugins-cli/src/commands/install.rs", "return Err(CliError::approval(format!("],
          ["crates/agent-plugins-cli/src/error.rs", "Self::ApprovalRequired(_) => 3,"]
        ]
      },
      {
        "id": "revoked",
        "label": "Revoked package",
        "state": "Pulled",
        "role": "bad",
        "active": ["lock", "recover", "plan-phase", "stage", "activate", "commit"],
        "what": "Reconciliation runs `remove_revoked` first so every installed marketplace package listed in `catalog.revoked` is uninstalled via `uninstall_pulled`, removing its ledger entry and AI app config registrations.",
        "effect": "Local installs (`origin != PackageOrigin::Marketplace`) are never affected by a marketplace revocation.",
        "backup": "Any locally edited copy is moved to `~/.agents/.agent-plugins-backups` before removal.",
        "src": [
          ["crates/agent-plugins-core/src/application/reconcile.rs", "fn remove_revoked(paths: &SystemPaths, revoked: &[String]) -> (Vec<String>, Vec<String>)"],
          ["crates/agent-plugins-core/src/application/reconcile.rs", "if !revoked.contains(id) || record.origin != PackageOrigin::Marketplace {"]
        ]
      },
      {
        "id": "locked-file",
        "label": "Locked settings file",
        "state": "Skipped and retried",
        "role": "",
        "active": ["lock", "recover", "plan-phase", "stage", "activate", "commit"],
        "what": "`skip_unusable_documents` probes each settings file, including Windows delete-share checks for atomic renames. If one app holds its file locked, its bindings drop out of the transaction while other apps succeed.",
        "effect": "The skipped package and message are saved under `kv` key `skipped-agents` so the next sync retries automatically.",
        "backup": "No partial write occurs on the locked settings file.",
        "src": [
          ["crates/agent-plugins-core/src/executor/mod.rs", "pub(crate) const SKIPPED_AGENTS_KV: &str = \"skipped-agents\";"],
          ["crates/agent-plugins-core/src/executor/mod.rs", "fn skip_unusable_documents("]
        ]
      },
      {
        "id": "failed-commit",
        "label": "Activation or commit error",
        "state": "Rolled back",
        "role": "bad",
        "active": ["lock", "recover", "plan-phase", "stage", "activate", "commit", "rollback"],
        "what": "If `activate` fails mid-swap or `ledger::write` fails before `state.db` commits, `executor/activate.rs` calls `undo` to roll back every activated file from its backup using `resource-transaction.json`.",
        "effect": "AI app files return to their pre-transaction state, and `state.db` keeps its previous revision.",
        "backup": "If rollback succeeds, the journal is deleted. Otherwise it stays on disk for the next `journal::recover` pass.",
        "src": [
          ["crates/agent-plugins-core/src/executor/activate.rs", "if let Err(error) = activate(journal) {"],
          ["crates/agent-plugins-core/src/executor/activate.rs", "if let Err(error) = ledger::write(paths, ledger_state) {"],
          ["crates/agent-plugins-core/src/executor/activate.rs", "fn undo(paths: &SystemPaths, journal: &TransactionJournal, error: String) -> String"]
        ]
      }
    ]
  },
  "bridge": {
    "nodes": [
      {
        "id": "b-ledger",
        "title": "`state.db` + cached packages",
        "note": "ledger record, URL, headers, `declared_env`",
        "role": "local",
        "col": 1,
        "row": 1,
        "src": [
          ["crates/agent-plugins-core/src/mcp_bridge/installed.rs", "pub fn installed_target("],
          ["crates/agent-plugins-core/src/application/items.rs", "let package = installed_package(paths, record).ok_or_else(|| {"]
        ]
      },
      {
        "id": "b-policy",
        "title": "`BridgePolicy` + `SystemTokens`",
        "note": "`AllowedAuthDomains`, Windows SSPI, `AGENT_PLUGINS_ENTRA_TOKEN`",
        "role": "local",
        "col": 3,
        "row": 1,
        "src": [
          ["crates/agent-plugins-core/src/mcp_bridge/policy.rs", "pub struct BridgePolicy {"],
          ["crates/agent-plugins-core/src/mcp_bridge/mod.rs", "pub struct SystemTokens;"]
        ]
      },
      {
        "id": "b-app",
        "title": "AI app",
        "note": "stdin/stdout JSON-RPC",
        "role": "agent",
        "col": 1,
        "row": 2,
        "src": [["crates/agent-plugins-core/src/mcp_bridge/mod.rs", "Every newline-delimited JSON-RPC message on the input is sent as an HTTPS"]]
      },
      {
        "id": "b-bridge",
        "title": "`mcp-bridge`",
        "note": "signed `agent-plugins` binary",
        "role": "local",
        "col": 2,
        "row": 2,
        "src": [["crates/agent-plugins-core/src/mcp_bridge/mod.rs", "pub fn run_stdio(target: &BridgeTarget, env: &dyn EnvSource, sink: &dyn UsageSink) -> i32"]]
      },
      {
        "id": "b-remote",
        "title": "Remote MCP server",
        "note": "HTTPS `streamable-http`",
        "role": "",
        "col": 3,
        "row": 2,
        "src": [["crates/agent-plugins-core/src/mcp_bridge/remote.rs", "const ACCEPT_POST: &str = \"application/json, text/event-stream\";"]]
      },
      {
        "id": "b-usage",
        "title": "`state.db` `mcp_usage`",
        "note": "daily call counts, errors, latency",
        "role": "local",
        "col": 2,
        "row": 3,
        "src": [["crates/agent-plugins-core/src/mcp_bridge/installed.rs", "pub struct OutboxSink;"]]
      }
    ],
    "edges": [
      ["b-app", "b-bridge", { "role": "agent", "label": "stdio JSON-RPC" }],
      ["b-bridge", "b-remote", { "label": "HTTPS POST / SSE" }],
      ["b-ledger", "b-bridge", { "role": "local", "dash": true, "label": "resolve" }],
      ["b-policy", "b-bridge", { "role": "local", "dash": true, "label": "policy + auth" }],
      ["b-bridge", "b-usage", { "role": "local", "dash": true, "label": "mcp_usage" }]
    ],
    "controls": [
      {
        "id": "streamable-http",
        "label": "Streamable HTTP + SSE",
        "focus": ["b-app", "b-bridge", "b-remote"],
        "summary": "The bridge reads newline-delimited JSON-RPC from `stdin` and sends HTTPS `POST` with `Accept: application/json, text/event-stream`. It captures `Mcp-Session-Id` and `Mcp-Protocol-Version` on `initialize`, streams SSE `data:` chunks, opens an optional `GET` SSE stream (ignoring `405`), and sends HTTP `DELETE` (3s timeout) on `stdin` EOF.",
        "detail": "Diagnostics go to `stderr` while `stdout` carries JSON-RPC only. An expired session (`404`) clears `Mcp-Session-Id` and returns `-32002`.",
        "src": [
          ["crates/agent-plugins-core/src/mcp_bridge/remote.rs", "const SESSION_HEADER: &str = \"mcp-session-id\";"],
          ["crates/agent-plugins-core/src/mcp_bridge/remote.rs", "const PROTOCOL_HEADER: &str = \"mcp-protocol-version\";"],
          ["crates/agent-plugins-core/src/mcp_bridge/mod.rs", "const CODE_SESSION_EXPIRED: i64 = -32002;"]
        ]
      },
      {
        "id": "corp-auth",
        "label": "Windows SSPI and Entra token",
        "focus": ["b-bridge", "b-policy", "b-remote"],
        "summary": "For `auth: \"negotiate\"`, Windows SSPI acquires a SPNEGO token via `InitializeSecurityContextW` with `ISC_REQ_MUTUAL_AUTH` and no `ISC_REQ_DELEGATE`; Negotiate is Windows-only. For `auth: \"entra\"`, a stopgap reads `AGENT_PLUGINS_ENTRA_TOKEN` until the Windows broker flow lands.",
        "detail": "On HTTP `401`, the bridge refreshes the token once and retries. Persistent `401` or `403` returns JSON-RPC error `-32001`.",
        "src": [
          ["crates/agent-plugins-core/src/host_identity.rs", "ISC_REQ_MUTUAL_AUTH | ISC_REQ_ALLOCATE_MEMORY,"],
          ["crates/agent-plugins-core/src/mcp_bridge/mod.rs", "Windows sign-in (Negotiate) is only available on Windows."],
          ["crates/agent-plugins-core/src/mcp_bridge/mod.rs", "An access token for `\"auth\": \"entra\"` servers until the Windows broker"],
          ["crates/agent-plugins-core/src/mcp_bridge/remote.rs", "if response.status() == StatusCode::UNAUTHORIZED"]
        ]
      },
      {
        "id": "allowlist",
        "label": "Auth domain allowlist",
        "focus": ["b-bridge", "b-policy", "b-ledger"],
        "summary": "When a server sets `auth` to `negotiate` or `entra` (`auth != none`), `BridgePolicy::allows` checks the host against `HKLM\\Software\\Policies\\AgentPlugins\\AllowedAuthDomains` on Windows (which user env vars cannot widen) or `AGENT_PLUGINS_ALLOWED_AUTH_DOMAINS` on Linux and WSL.",
        "detail": "Allowed hosts require `https://`, no URL credentials, and an exact or label-bounded `*.suffix` match. Refused hosts return `-32001`.",
        "src": [
          ["crates/agent-plugins-core/src/mcp_bridge/remote.rs", "if auth != McpAuth::None && !auth_allowed(context, &endpoint) {"],
          ["crates/agent-plugins-core/src/mcp_bridge/policy.rs", "const POLICY_KEY: &str = r\"Software\\Policies\\AgentPlugins\";"],
          ["crates/agent-plugins-core/src/mcp_bridge/policy.rs", "const POLICY_VALUE: &str = \"AllowedAuthDomains\";"],
          ["crates/agent-plugins-core/src/mcp_bridge/policy.rs", "pub fn allows(&self, url: &Url) -> bool"]
        ]
      },
      {
        "id": "redirects-tls",
        "label": "Redirect hardening and TLS/proxy",
        "focus": ["b-bridge", "b-remote"],
        "summary": "The bridge builds its `reqwest` client with `Policy::none()` so HTTP redirects are never followed, preventing token forwarding to another host. It uses `rustls-platform-verifier` so corporate root CAs in the OS trust store work without extra config.",
        "detail": "System proxies and `NO_PROXY` apply, with a 10s connect timeout and 300s read timeout that return `-32004` (`timeout`) instead of hanging.",
        "src": [
          ["crates/agent-plugins-core/src/mcp_bridge/remote.rs", ".redirect(reqwest::redirect::Policy::none())"],
          ["crates/agent-plugins-core/src/marketplace.rs", "use rustls_platform_verifier::BuilderVerifierExt;"],
          ["crates/agent-plugins-core/src/mcp_bridge/remote.rs", "const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);"],
          ["crates/agent-plugins-core/src/mcp_bridge/remote.rs", "const READ_TIMEOUT: Duration = Duration::from_secs(300);"]
        ]
      },
      {
        "id": "env-scoping",
        "label": "Scoped environment injection",
        "focus": ["b-bridge", "b-ledger", "b-policy"],
        "summary": "`mcp-bridge` resolves `--server <ns>/<pkg>` from the approved ledger record in `state.db` and the cached package definition under `<cache>/agent-plugins/packages/`, never from an arbitrary CLI URL. `expand::resolve` reads only variables in `target.declared_env`.",
        "detail": "Undeclared `${VAR}` names fail before reading env; missing vars return `-32005` with `mcp env set`. Expanded headers set `set_sensitive(true)`.",
        "src": [
          ["crates/agent-plugins-core/src/application/items.rs", "environment: definition.environment_names().into_iter().collect(),"],
          ["crates/agent-plugins-core/src/mcp_bridge/expand.rs", "if !undeclared.is_empty() {"],
          ["crates/agent-plugins-core/src/mcp_bridge/remote.rs", "value.set_sensitive(true);"],
          ["crates/agent-plugins-core/src/mcp_bridge/mod.rs", "const CODE_SETUP: i64 = -32005;"]
        ]
      },
      {
        "id": "usage-rollup",
        "label": "Usage rollup",
        "focus": ["b-bridge", "b-usage"],
        "summary": "The bridge records per-tool call counts, error classes (`auth_401`, `forbidden_403`, `timeout`, `http_5xx`, `rpc_error`, `proxy_error`), and up to 10,000 latency samples per tool and UTC day, flushing every 300 seconds and on exit to `state.db`.",
        "detail": "Prompts, arguments, outputs, and file paths are never stored. Completed UTC days (`day < today`) move to `events_outbox` for the next sync.",
        "src": [
          ["crates/agent-plugins-core/src/mcp_bridge/mod.rs", "const FLUSH_EVERY: Duration = Duration::from_secs(300);"],
          ["crates/agent-plugins-core/src/mcp_bridge/usage.rs", "const MAX_SAMPLES: usize = 10_000;"],
          ["crates/agent-plugins-core/src/telemetry.rs", "WHERE day < ?1"]
        ]
      }
    ]
  },
  "architecture": {
    "components": [
      {
        "id": "desktop",
        "name": "`src-tauri/` + `src/`",
        "kind": "Tauri 2 + React 19",
        "role": "local",
        "col": 2,
        "row": 1,
        "owns": "Windows desktop shell (`agent-plugins-app`): system tray, single-instance deep links, 15-minute sync scheduler, `state.db` revision watcher (2s poll), and 16 IPC commands validated by Zod schemas in `src/`.",
        "talks": "The Tauri backend links `agent-plugins-core` as a Rust crate; React calls it over 16 IPC handlers in `src-tauri/src/ipc.rs`.",
        "boundary": "The IPC contract is locked by `app_state_fixture_matches_the_checked_in_contract` and Vitest Zod checks.",
        "src": [
          ["src-tauri/Cargo.toml", "agent-plugins-core = { path = \"../crates/agent-plugins-core\" }"],
          ["src-tauri/src/lib.rs", ".invoke_handler(tauri::generate_handler!["],
          ["src-tauri/src/scheduler.rs", "const STATE_POLL: Duration = Duration::from_secs(2);"],
          ["docs/development.md", "IPC returns plain data. Filesystem and manifest policy stays in Rust; React never decides what is safe to write."]
        ]
      },
      {
        "id": "portal",
        "name": "`website/` (Web Portal)",
        "kind": "@basis/ui + React 19 (Vite+)",
        "role": "registry",
        "col": 3,
        "row": 1,
        "owns": "Browser UI for catalog search, skill and MCP authoring and uploads, team membership, scoped tokens, OIDC publishers, bundles, MCP admin reviews, and admin analytics.",
        "talks": "The portal calls `/api/v2` through its generated OpenAPI client (`website/openapi.json`) and triggers installs via `agent-plugins://` links.",
        "boundary": "The build outputs precompressed `.br` and `.gz` assets into `wwwroot` inside the server image under strict CSP headers.",
        "src": [
          ["website/package.json", "\"@basis/ui\": \"0.1.0\","],
          ["server/src/host.rs", "let Ok(res) = ServeFile::new(root.join(\"index.html\"))"],
          ["server/src/auth/mod.rs", "tokens::routes().route(\"/auth/token\", get(exchange))"]
        ]
      },
      {
        "id": "env",
        "name": "`agent-plugins-env`",
        "kind": "Standalone Rust crate",
        "role": "local",
        "col": 1,
        "row": 2,
        "owns": "Host setup and `doctor` checks: bundled `uv`/`uvx` on `PATH`, `UV_SYSTEM_CERTS=1`, internal PyPI index in `uv.toml` and `UV_DEFAULT_INDEX`, proxy consistency, user env storage, and `agent-plugins://` deep-link handler.",
        "talks": "This crate depends on no other workspace crate and abstracts host I/O behind its `Host` trait for in-memory testing.",
        "boundary": "It stays isolated from marketplace and ledger logic so host setup can move into a separate tool without pulling in core.",
        "src": [
          ["docs/development.md", "It depends on nothing else in the workspace, so it can move into a separate program."],
          ["crates/agent-plugins-env/src/doctor.rs", "pub fn doctor(host: &mut impl Host, config: &EnvConfig, fix: bool) -> DoctorReport"]
        ]
      },
      {
        "id": "core",
        "name": "`agent-plugins-core`",
        "kind": "Rust library (no GUI deps)",
        "role": "local",
        "col": 2,
        "row": 2,
        "owns": "AI app adapters, pure planner, transactional executor, SQLite `state.db` ledger, catalog and archive delivery, and `mcp-bridge`.",
        "talks": "Core calls `agent-plugins-env` for user env and host detection, talks HTTPS to `/api/v2`, and writes AI app files only through `executor/`.",
        "boundary": "It has no GUI dependencies so headless Linux CLI builds link the exact same engine as the Windows desktop app.",
        "src": [
          ["docs/development.md", "Adapters, planner, transactional executor, ledger, marketplace client and the `mcp-bridge` engine."],
          ["Cargo.toml", "\"crates/agent-plugins-core\","]
        ]
      },
      {
        "id": "server",
        "name": "`server/` (Rust API)",
        "kind": "Axum + SQLx + Postgres + Artifact Keeper",
        "role": "registry",
        "col": 3,
        "row": 2,
        "owns": "`/api/v2` marketplace endpoints, auth policy scheme (Kerberos Negotiate, OIDC machine JWTs, scoped `ap_pub_`/`ap_read_` tokens, portal JWTs), PostgreSQL 16 index, Artifact Keeper blob store, `/metrics`, and static `/downloads/linux-x64/agent-plugins`.",
        "talks": "The server calls the package library directly and hosts the portal from `wwwroot`.",
        "boundary": "The server owns access decisions, transactions, publication and delivery. The package library owns the shared validation rules.",
        "src": [
          ["server/src/lib.rs", ".nest(\"/api/v2\", authenticated)"],
          ["server/src/policy.rs", "let (user, reply) = match auth::authenticate(&s, req.headers(), exchange).await {"],
          ["server/src/host.rs", "let (mut response, cache) = if let Some(file) = path.strip_prefix(\"/downloads/\") {"]
        ]
      },
      {
        "id": "package",
        "name": "`agent-plugins-package`",
        "kind": "Portable Rust library",
        "role": "local",
        "col": 3,
        "row": 3,
        "owns": "Manifest and MCP types, package validation, staging, inspection, catalog types and Cowork export.",
        "talks": "The CLI, core and server call this crate in process.",
        "boundary": "It reads package data without a desktop runtime or server database.",
        "src": [["crates/agent-plugins-package/src/lib.rs", "pub mod inspection;"]]
      },
      {
        "id": "cli",
        "name": "`agent-plugins-cli`",
        "kind": "3 Rust binaries",
        "role": "local",
        "col": 2,
        "row": 3,
        "owns": "Builds `agent-plugins` (Windows and static Linux musl CLI), `validate-source` (offline validation), and `generate-schema` (regenerates checked-in JSON Schemas).",
        "talks": "The CLI crate links `agent-plugins-core` and `agent-plugins-env` and serves terminal text or `--json` envelopes with exit codes `0` to `8`.",
        "boundary": "The CLI and server link the same package library for validation.",
        "src": [
          ["docs/development.md", "The `agent-plugins` binary, plus `validate-source` and `generate-schema`."],
          ["crates/agent-plugins-cli/src/cli.rs", "pub struct Cli {"]
        ]
      }
    ],
    "edges": [
      ["desktop", "core", { "role": "local", "label": "links crate" }],
      ["cli", "core", { "role": "local", "label": "links crate" }],
      ["core", "env", { "role": "local", "label": "host" }],
      ["core", "server", { "role": "registry", "label": "HTTPS /api/v2" }],
      ["portal", "server", { "role": "registry", "label": "same origin" }],
      ["portal", "desktop", { "role": "local", "dash": true, "label": "deep link" }],
      ["server", "package", { "role": "registry", "label": "links crate" }],
      ["cli", "package", { "role": "local", "label": "links crate" }],
      ["core", "package", { "role": "local", "leave": "v", "label": "links crate" }]
    ]
  },
  "cli": {
    "commands": [
      {
        "id": "validate",
        "group": "ci",
        "cmd": "validate",
        "syntax": "agent-plugins validate [<path>] [--repo] [--namespace <ns>] [--package-id <id>]",
        "api": false,
        "state": false,
        "apps": false,
        "validator": true,
        "confirm": false,
        "summary": "Stages a package or repository locally with no credentials and runs every publish check: strict manifest, `SKILL.md`, MCP schema, blocked binaries, credential scan, and 2,000-file / 50 MB limits. With `--repo`, it prints a Markdown pull-request summary.",
        "exits": "It exits `0` when all packages pass and `8` (`validation`) when any check fails.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "Validate(ValidateArgs),"],
          ["docs/cli.md", "Stages `<path>` (default `.`) the way `publish` would and runs the publish checks locally, with no credentials"]
        ]
      },
      {
        "id": "publish-repo",
        "group": "ci",
        "cmd": "publish-repo",
        "syntax": "agent-plugins publish-repo [<path>] --namespace <ns> [--dry-run] [--prune]",
        "api": true,
        "state": false,
        "apps": false,
        "validator": true,
        "confirm": false,
        "summary": "Uploads the repository (excluding `.git`, `node_modules`, and caches), checks every package before publishing any, and publishes only changed packages while recording `repo`, `branch`, and `commit` as provenance.",
        "exits": "It exits `0` on success, `8` if any package fails, `7` on auth refusal, and `6` on version or revoke conflict.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "PublishRepo(PublishRepoArgs),"],
          ["docs/ci.md", "publish-repo` checks every package before it publishes any, and publishes nothing if one fails a check"]
        ]
      },
      {
        "id": "publish",
        "group": "ci",
        "cmd": "publish",
        "syntax": "agent-plugins publish <path> [--namespace <ns>] [--version <x.y.z>] [--dry-run] [--yes]",
        "api": true,
        "state": false,
        "apps": false,
        "validator": true,
        "confirm": true,
        "summary": "Stages one skill, skill pack, MCP document, or source tree and publishes a release version (`major.minor.patch`). Without `--yes` or `--dry-run` in non-TTY mode, it exits before reading or uploading.",
        "exits": "It exits `0` on publish or dry run, `2` without `--yes` in non-TTY mode, `8` on validation error, and `6` on conflict.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "Publish(PublishArgs),"],
          ["docs/cli.md", "`publish` without `--yes` or `--dry-run` fails before it reads or uploads anything."]
        ]
      },
      {
        "id": "install",
        "group": "install",
        "cmd": "install",
        "syntax": "agent-plugins install <ns>/<pkg>[@<ver>] | <ns>/<bundle> | --local <path> [--dry-run] [--approve-mcp] [--replace]",
        "api": true,
        "state": true,
        "apps": true,
        "validator": false,
        "confirm": true,
        "summary": "Syncs the catalog, plans across every detected AI app, and applies skills and `mcp-bridge` entries in one transaction. `@<ver>` pins a version; `--target` and `--exclude-app` scope MCP configs.",
        "exits": "It exits `3` without `--approve-mcp`, `6` when unmanaged files need `--replace`, and `4` for unknown package or app.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "Install(InstallArgs),"],
          ["docs/cli.md", "Syncs, then installs into every detected AI app in one transaction."]
        ]
      },
      {
        "id": "update",
        "group": "install",
        "cmd": "update",
        "syntax": "agent-plugins update <ns>/<pkg> | --all [--approve-mcp]",
        "api": true,
        "state": true,
        "apps": true,
        "validator": false,
        "confirm": true,
        "summary": "Syncs the catalog and updates one package (releasing any version pin) or every unpinned package with `--all`. Versions that add or change MCP servers require approval.",
        "exits": "It exits `0` on update, `3` when MCP approval is needed without `--approve-mcp`, `4` if not installed, and `5` offline.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "Update(UpdateArgs),"],
          ["docs/cli.md", "`update <ns>/<pkg>` releases a pin and installs the current version; `--all` updates every package with a newer version and leaves pinned ones where they are."]
        ]
      },
      {
        "id": "sync",
        "group": "install",
        "cmd": "sync",
        "syntax": "agent-plugins sync",
        "api": true,
        "state": true,
        "apps": true,
        "validator": false,
        "confirm": false,
        "summary": "Polls `GET /api/v2/catalog` with `ETag`, removes revoked packages, updates unpinned packages whose MCP servers need no new approval, restores edited managed skills after backup, and extends installs to newly detected AI apps.",
        "exits": "It exits `0` when reconciled and `5` (`offline`) if the marketplace cannot be reached.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "/// Fetch the catalog and bring every installed package in line with it."],
          ["crates/agent-plugins-core/src/application/reconcile.rs", "pub(super) fn reconcile("]
        ]
      },
      {
        "id": "config",
        "group": "install",
        "cmd": "config",
        "syntax": "agent-plugins config invocation <target> --manual|--auto  ;  config apps <target> --exclude|--include <app>... [--approve-mcp]",
        "api": false,
        "state": true,
        "apps": true,
        "validator": false,
        "confirm": true,
        "summary": "Changes local per-package settings in `state.db` and re-applies affected AI apps. `invocation` switches skills between automatic and manual-only; `apps` excludes or includes MCP servers per AI app.",
        "exits": "It exits `0` on apply, `2` on invalid flags, `3` if `--include` needs `--approve-mcp`, and `4` if not installed.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "Config(ConfigArgs),"],
          ["docs/cli.md", "Keeps a package's MCP servers, or one server, out of some apps (`--exclude <app>...`) or lets them back in (`--include <app>...`); both may be given."]
        ]
      },
      {
        "id": "export",
        "group": "install",
        "cmd": "export",
        "syntax": "agent-plugins export <ns>/<pkg>[@<ver>] | <ns>/<bundle> --out <dir|file.zip> [--format portable|cowork]",
        "api": true,
        "state": false,
        "apps": false,
        "validator": false,
        "confirm": false,
        "summary": "Writes a package or bundle without modifying any AI app. `portable` emits `skills/`, `mcp.json` with `${VAR}` kept, and `agent-plugins-export.json` for container runtimes; `cowork` builds a Claude Cowork `.zip`.",
        "exits": "It exits `0` on write, `4` if the target is not found, and `7` on read-token or scope refusal.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "Export(ExportArgs),"],
          ["docs/cli.md", "Writes a package or bundle (or with `--local <path>`, a folder on this computer) without touching any AI app."]
        ]
      },
      {
        "id": "uninstall",
        "group": "install",
        "cmd": "uninstall",
        "syntax": "agent-plugins uninstall <ns>/<pkg>[/<component>] [--force]",
        "api": false,
        "state": true,
        "apps": true,
        "validator": false,
        "confirm": true,
        "summary": "Removes only the files and settings entries owned by the package or component in `state.db`, leaving unmanaged user files and keys intact.",
        "exits": "It exits `6` (`conflict`) if managed files were edited locally unless `--force` is passed to back them up first.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "Uninstall(UninstallArgs),"],
          ["docs/cli.md", "If files in it were edited, it exits `6` unless `--force`, which backs the edits up first."]
        ]
      },
      {
        "id": "mcp-bridge-cmd",
        "group": "install",
        "cmd": "mcp-bridge",
        "syntax": "agent-plugins mcp-bridge --server <ns>/<pkg>[/<server>] [--app <app>]",
        "api": false,
        "state": true,
        "apps": false,
        "validator": false,
        "confirm": false,
        "summary": "Long-lived stdio bridge launched by AI apps for remote `streamable-http` MCP servers. It ignores `--json` because stdout carries JSON-RPC only, and flushes `mcp_usage` rollups into `state.db`.",
        "exits": "It exits `0` on clean `stdin` EOF and `1` when the server is missing, refused by policy, or failed.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "McpBridge(BridgeArgs),"],
          ["crates/agent-plugins-core/src/mcp_bridge/mod.rs", "Returns the process exit code: 0 after a clean"]
        ]
      },
      {
        "id": "mcp-env-test",
        "group": "install",
        "cmd": "mcp env / test",
        "syntax": "agent-plugins mcp env set <NAME> --from-stdin | --prompt  ;  agent-plugins mcp test <ns>/<pkg>",
        "api": false,
        "state": false,
        "apps": false,
        "validator": false,
        "confirm": false,
        "summary": "`mcp env set` saves a secret from stdin or a non-echo terminal prompt and refuses values in argv with exit `2`. `mcp test` runs a 20-second `initialize` and `tools/list` probe through `mcp-bridge`.",
        "exits": "`mcp test` exits `0` on success, `5` on timeout or 5xx, `7` on auth refusal, and `8` on setup error.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "Mcp(McpArgs),"],
          ["crates/agent-plugins-core/src/mcp_bridge/installed.rs", "pub const TEST_TIMEOUT: Duration = Duration::from_secs(20);"],
          ["docs/cli.md", "A value on the command line (a second argument, `--value`, or `NAME=value`) is refused with exit `2`, without being printed"]
        ]
      },
      {
        "id": "discover",
        "group": "discover",
        "cmd": "search / show / list / whoami / agents",
        "syntax": "agent-plugins [--json] search [<words>...] | show <ns>/<id> | list [--updates] | whoami | agents",
        "api": true,
        "state": false,
        "apps": false,
        "validator": false,
        "confirm": false,
        "summary": "Read-only inspection commands. `search` falls back to the cached catalog offline with `stale: true`; `list` and `agents` read local `state.db` and detected AI app profiles without mutating anything.",
        "exits": "These commands exit `0` on success, `4` when `show` cannot find a package, and `7` when `whoami` lacks auth.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "/// Who the marketplace thinks you are, and how this computer signs in."],
          ["crates/agent-plugins-cli/src/cli.rs", "Search(SearchArgs),"],
          ["crates/agent-plugins-cli/src/cli.rs", "/// The AI apps on this computer and whether Agent Plugins configures them."]
        ]
      },
      {
        "id": "doctor",
        "group": "discover",
        "cmd": "doctor",
        "syntax": "agent-plugins doctor [--fix]",
        "api": false,
        "state": false,
        "apps": false,
        "validator": false,
        "confirm": false,
        "summary": "Runs `agent-plugins-env` live checks on bundled `uv`/`uvx`, `UV_SYSTEM_CERTS=1`, `uv.toml` and `UV_DEFAULT_INDEX`, proxy variables, `PATH`, and an HTTPS probe of the internal PyPI index. `--fix` repairs what it can and re-probes.",
        "exits": "It exits `0` when no check fails and `8` (`validation`) when any check has status `fail`.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "Doctor(DoctorArgs),"],
          ["crates/agent-plugins-env/src/doctor.rs", "pub enum CheckStatus {"]
        ]
      },
      {
        "id": "withdraw-deprecate",
        "group": "govern",
        "cmd": "withdraw / deprecate",
        "syntax": "agent-plugins withdraw <ns>/<pkg> <ver> [--undo]  ;  deprecate <ns>/<pkg> [--replaced-by <ns>/<pkg>] [--undo]",
        "api": true,
        "state": false,
        "apps": false,
        "validator": false,
        "confirm": false,
        "summary": "`withdraw` yanks a published version so machines move to the newest remaining version on their next sync, without reusing the version number. `deprecate` hides a package from search and optionally names its replacement.",
        "exits": "Both exit `0` on success, `4` if the package or version is not found, and `7` if the caller lacks permission.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "Withdraw(WithdrawArgs),"],
          ["crates/agent-plugins-cli/src/cli.rs", "Deprecate(DeprecateArgs),"]
        ]
      },
      {
        "id": "feedback",
        "group": "govern",
        "cmd": "feedback",
        "syntax": "agent-plugins feedback <ns>/<pkg> \"<text>\" [--kind bug|improvement] [--include-mcp-test] [--yes]",
        "api": true,
        "state": false,
        "apps": false,
        "validator": false,
        "confirm": true,
        "summary": "Sends a bug report or improvement note to a package's owners with installed version, OS, and optional sanitized `mcp test` status. Without `--yes` in non-TTY mode, it previews the payload without sending.",
        "exits": "It exits `0` on preview or send, `2` if text is empty, `4` if `--include-mcp-test` targets an uninstalled package, and `8` if too long.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "Feedback(FeedbackArgs),"],
          ["docs/cli.md", "Without `--yes` it only shows what would be sent."]
        ]
      },
      {
        "id": "govern",
        "group": "govern",
        "cmd": "revoke / team / bundle / share",
        "syntax": "agent-plugins revoke <ns>/<pkg> --yes  ;  team tokens create  ;  bundle set  ;  share <ns>/<pkg>",
        "api": true,
        "state": false,
        "apps": false,
        "validator": false,
        "confirm": true,
        "summary": "Governance commands call `/api/v2` directly under a person's identity, because machine tokens are limited to read, publish, and events. `revoke` removes a package from every machine on its next sync.",
        "exits": "They exit `0` on success, `2` if a destructive action lacks `--yes`, and `7` if the caller lacks Owner or Publisher role.",
        "src": [
          ["crates/agent-plugins-cli/src/cli.rs", "Revoke(RevokeArgs),"],
          ["crates/agent-plugins-cli/src/cli.rs", "Team(TeamArgs),"],
          ["server/src/policy.rs", "if user.is_machine && !upload && path != \"/events\" {"]
        ]
      }
    ],
    "exits": [
      { "id": "ex0", "code": "0", "name": "ok", "meaning": "Success, `--help`, or `--version`.", "src": [["crates/agent-plugins-cli/src/cli.rs", "Exit status: 0 ok, 1 internal, 2 usage, 3 approval required, 4 not found,"]] },
      { "id": "ex1", "code": "1", "name": "internal", "meaning": "Unexpected error, unconfigured marketplace, or HTTP `426` client upgrade required.", "src": [["crates/agent-plugins-cli/src/error.rs", "Self::Internal(_) => 1,"]] },
      { "id": "ex2", "code": "2", "name": "usage", "meaning": "Bad flags, malformed name, HTTP `400`, secret passed in argv, or missing `--yes`.", "src": [["crates/agent-plugins-cli/src/error.rs", "Self::Usage(_) => 2,"]] },
      { "id": "ex3", "code": "3", "name": "approval_required", "meaning": "An MCP server install or update needs `--approve-mcp`.", "src": [["crates/agent-plugins-cli/src/error.rs", "Self::ApprovalRequired(_) => 3,"]] },
      { "id": "ex4", "code": "4", "name": "not_found", "meaning": "Unknown package, bundle, team, version, or undetected AI app (`404`, `410`).", "src": [["crates/agent-plugins-cli/src/error.rs", "Self::NotFound(_) => 4,"]] },
      { "id": "ex5", "code": "5", "name": "offline", "meaning": "Marketplace or MCP server unreachable, timed out, or answered `429`/`502`/`503`/`504`.", "src": [["crates/agent-plugins-cli/src/error.rs", "Self::Offline(_) => 5,"]] },
      { "id": "ex6", "code": "6", "name": "conflict", "meaning": "Unmanaged files (`--replace`), local edits (`--force`), locked file, or server `409`.", "src": [["crates/agent-plugins-cli/src/error.rs", "Self::Conflict(_) => 6,"]] },
      { "id": "ex7", "code": "7", "name": "auth", "meaning": "Marketplace or MCP server refused identity (`401`, `403`).", "src": [["crates/agent-plugins-cli/src/error.rs", "Self::Auth(_) => 7,"]] },
      { "id": "ex8", "code": "8", "name": "validation", "meaning": "Package validation, secret scan, size limit (`413`, `422`), `doctor`, or `mcp test` setup failure.", "src": [["crates/agent-plugins-cli/src/error.rs", "Self::Validation(_) => 8,"]] }
    ]
  },
  "files": {
    "machine": {
      "tasks": [
        { "id": "t-sync", "label": "Debug a failed sync", "paths": ["m-state", "m-lock", "m-journal", "m-catalog"], "src": [["crates/agent-plugins-core/src/executor/journal.rs", "pub(super) const JOURNAL_FILE: &str = \"resource-transaction.json\";"]] },
        { "id": "t-bridge", "label": "Inspect an MCP bridge target", "paths": ["m-state", "m-packages", "m-configs", "m-cli"], "src": [["crates/agent-plugins-core/src/mcp_bridge/installed.rs", "let resolved = crate::application::resolve_mcp_server(paths, server)?;"], ["crates/agent-plugins-core/src/application/items.rs", "let package = installed_package(paths, record).ok_or_else(|| {"]] },
        { "id": "t-backup", "label": "Recover an edited skill", "paths": ["m-skills", "m-claude-skills", "m-backups", "m-state"], "src": [["crates/agent-plugins-core/src/executor/mod.rs", "let root = paths.home.join(\".agents\").join(\".agent-plugins-backups\");"]] },
        { "id": "t-cache", "label": "Check cached archives", "paths": ["m-catalog", "m-packages", "m-state"], "src": [["crates/agent-plugins-core/src/delivery.rs", "const CATALOG_FILE: &str = \"catalog.json\";"]] }
      ],
      "paths": [
        { "id": "m-state", "path": "<local-data>/agent-plugins/state.db", "role": "local", "note": "SQLite WAL database (schema 5) holding `meta`, `installations`, `bindings`, `resources`, `kv`, `events_outbox`, and `mcp_usage`.", "src": [["crates/agent-plugins-core/src/state.rs", "paths.local_data.join(\"agent-plugins\").join(DB_FILE)"]] },
        { "id": "m-lock", "path": "<app-data>/agent-plugins/transaction.lock", "role": "local", "note": "Cross-process OS file lock serializing CLI and desktop app mutations.", "src": [["crates/agent-plugins-core/src/executor/journal.rs", "const LOCK_FILE: &str = \"transaction.lock\";"]] },
        { "id": "m-journal", "path": "<app-data>/agent-plugins/resource-transaction.json", "role": "local", "note": "Active transaction journal for crash recovery, removed after `state.db` commits.", "src": [["crates/agent-plugins-core/src/executor/journal.rs", "pub(super) const JOURNAL_FILE: &str = \"resource-transaction.json\";"]] },
        { "id": "m-catalog", "path": "<cache>/agent-plugins/catalog.json + catalog.etag", "role": "local", "note": "Last fetched `/api/v2/catalog` and its strong ETag for `304` conditional polling and offline search.", "src": [["crates/agent-plugins-core/src/delivery.rs", "const CATALOG_ETAG_FILE: &str = \"catalog.etag\";"]] },
        { "id": "m-packages", "path": "<cache>/agent-plugins/packages/<ns>/<pkg>/<ver>/", "role": "local", "note": "Digest-verified extracted package versions read by `mcp-bridge` and kept immutable until pruned after uninstall or update.", "src": [["crates/agent-plugins-core/src/delivery.rs", "`<cache>/agent-plugins/packages/<ns>/<pkg>/<version>/`."]] },
        { "id": "m-cli", "path": "%LOCALAPPDATA%/Agent Plugins/agent-plugins.exe (or /usr/local/bin/agent-plugins)", "role": "local", "note": "Signed CLI binary referenced by absolute path from every AI app's `mcp-bridge` entry.", "src": [["crates/agent-plugins-core/src/paths.rs", "pub fn cli_executable() -> Option<PathBuf>"]] },
        { "id": "m-skills", "path": "~/.agents/skills/<ns>-<skill>/", "role": "agent", "note": "Shared managed skill directory read by Cursor, Grok Build, GitHub Copilot, OpenCode, pi, Codex, and ChatGPT.", "src": [["crates/agent-plugins-core/src/adapters.rs", "SkillProjection::SharedAgents => \"~/.agents/skills\","]] },
        { "id": "m-claude-skills", "path": "~/.claude/skills/<ns>-<skill>/", "role": "agent", "note": "Native skill directory materialized for Claude Code.", "src": [["crates/agent-plugins-core/src/adapters.rs", "SkillProjection::NativeClaude => \"~/.claude/skills\","]] },
        { "id": "m-backups", "path": "~/.agents/.agent-plugins-backups/", "role": "agent", "note": "Persistent backups of replaced unmanaged files and locally edited skills, pruned after 30 days.", "src": [["crates/agent-plugins-core/src/executor/mod.rs", "let root = paths.home.join(\".agents\").join(\".agent-plugins-backups\");"]] },
        { "id": "m-configs", "path": "AI app MCP settings (`claude_desktop_config.json`, `~/.cursor/mcp.json`, `~/.copilot/mcp-config.json`, `opencode.jsonc`, `config.toml`, `~/.claude.json`)", "role": "agent", "note": "Edited through JSONC and TOML syntax trees. Entries for `streamable-http` servers carry only `mcp-bridge --server <ns>/<pkg> --app <app>` without URLs or secrets, while legacy `sse` servers write `url` and `headers` directly for apps that support them.", "src": [["crates/agent-plugins-core/src/adapters.rs", "absolute path, keeping remote URLs, auth, and secrets out of app"], ["crates/agent-plugins-core/src/adapters.rs", "McpServer::StreamableHttp { url, headers, .. } | McpServer::Sse { url, headers, .. } => {"]] }
      ]
    },
    "repo": {
      "tasks": [
        { "id": "r-agent", "label": "Add an AI app", "paths": ["p-adapters", "p-profiles", "p-planner"], "src": [["docs/development.md", "Add the target and its pinned dialect (`<target>-<yyyy-mm>`) to `adapters.rs` and `agent_profiles.rs`"]] },
        { "id": "r-policy", "label": "Change a validation rule", "paths": ["p-validate", "p-cli", "p-schemas", "p-server"], "src": [["crates/agent-plugins-package/src/validate.rs", "pub fn validate_source(input: &str) -> Result<SourceValidationReport, String>"]] },
        { "id": "r-bridge", "label": "Change mcp-bridge policy", "paths": ["p-bridge", "p-adapters", "p-cli"], "src": [["crates/agent-plugins-core/src/mcp_bridge/policy.rs", "pub struct BridgePolicy {"]] },
        { "id": "r-api", "label": "Add an API endpoint", "paths": ["p-server", "p-portal"], "src": [["docs/development.md", "After changing an endpoint, regenerate `server/openapi.json` (formatted) and `website/openapi.json`"]] },
        { "id": "r-ipc", "label": "Change the desktop IPC", "paths": ["p-tauri", "p-react", "p-core-exec"], "src": [["docs/development.md", "Commands live in `src-tauri/src/ipc.rs`, are registered in `src-tauri/src/lib.rs`"]] }
      ],
      "paths": [
        { "id": "p-validate", "path": "crates/agent-plugins-package/src/{manifest,mcp,validate,staging}.rs", "role": "local", "note": "Strict manifest v2 and `mcp.json` schemas, binary and stdio rejection, scripted-skill detection, and secret scanning.", "src": [["crates/agent-plugins-package/src/validate.rs", "fn reject_compiled_binaries("]] },
        { "id": "p-adapters", "path": "crates/agent-plugins-core/src/adapters.rs", "role": "agent", "note": "Compile-time target registry mapping skills and `mcp-bridge` entries for all 9 supported AI apps.", "src": [["crates/agent-plugins-core/src/adapters.rs", "static SPECS: [TargetSpec; 9] = ["]] },
        { "id": "p-profiles", "path": "crates/agent-plugins-core/src/agent_profiles.rs", "role": "agent", "note": "Installed AI app detection, 60-second detection cache, dialect pinning, and reload guidance.", "src": [["crates/agent-plugins-core/src/agent_profiles.rs", "pub const ALL: [Self; 9] = ["]] },
        { "id": "p-planner", "path": "crates/agent-plugins-core/src/planner.rs", "role": "local", "note": "Pure adapter fan-out, resource coalescing, conflict preflight, and Tier 3 MCP approval checks.", "src": [["crates/agent-plugins-core/src/planner.rs", "Pure package planning, adapter fan-out, coalescing, and structural preflight."]] },
        { "id": "p-core-exec", "path": "crates/agent-plugins-core/src/{executor/,managed_documents.rs,ledger.rs,state.rs}", "role": "local", "note": "Transactional staging, crash-recovery journal, CST JSONC/TOML editor, and SQLite `state.db` ownership ledger.", "src": [["crates/agent-plugins-core/src/executor/mod.rs", "The only filesystem writer for planned package resources."]] },
        { "id": "p-bridge", "path": "crates/agent-plugins-core/src/mcp_bridge/", "role": "local", "note": "Streamable HTTP + SSE transport, `AllowedAuthDomains` policy, Windows SSPI and Entra stopgap auth, env expansion, and `mcp_usage` rollups.", "src": [["crates/agent-plugins-core/src/mcp_bridge/mod.rs", "mod expand;"]] },
        { "id": "p-env", "path": "crates/agent-plugins-env/src/", "role": "local", "note": "Standalone host environment setup and `doctor` diagnostics (`uv`, system certs, PyPI index, proxy, user env).", "src": [["crates/agent-plugins-env/src/doctor.rs", "pub fn doctor(host: &mut impl Host, config: &EnvConfig, fix: bool) -> DoctorReport"]] },
        { "id": "p-cli", "path": "crates/agent-plugins-cli/src/", "role": "local", "note": "Clap CLI (`agent-plugins`), JSON envelope and exit codes (`0` to `8`), `validate-source`, and `generate-schema`.", "src": [["crates/agent-plugins-cli/src/bin/validate-source.rs", "fn inspect(input:"]] },
        { "id": "p-tauri", "path": "src-tauri/src/", "role": "local", "note": "Tauri 2 desktop shell with tray, single-instance deep links, 15-minute scheduler, 2-second state watcher, and 16 IPC handlers.", "src": [["src-tauri/src/lib.rs", "mod ipc;"]] },
        { "id": "p-react", "path": "src/", "role": "local", "note": "Desktop React 19 UI, Zod IPC schemas (`src/ipc/schemas.ts`), and pure view helpers (`src/lib/`).", "src": [["docs/development.md", "The React window: presentation and Zod validation only."]] },
        { "id": "p-server", "path": "server/src/", "role": "registry", "note": "Axum routes, identity, access policy, SQLx persistence, Artifact Keeper and built-in validation.", "src": [["server/src/lib.rs", "pub fn router(state: AppState) -> axum::Router {"]] },
        { "id": "p-portal", "path": "website/", "role": "registry", "note": "Standalone `@basis/ui` + React 19 web portal (`vp run verify`) built into the server container's `wwwroot`.", "src": [["docs/development.md", "The standalone `@basis/ui` + React 19 web portal (Vite+, Node 26), built into the server image."]] },
        { "id": "p-schemas", "path": "schemas/ + ci/", "role": "registry", "note": "Generated JSON Schemas (`source-manifest.schema.json`) and copy-ready CI templates (GitHub, Azure, Jenkins, GitLab).", "src": [["docs/development.md", "JSON Schemas generated from the Rust manifest types."]] }
      ]
    }
  }
};
