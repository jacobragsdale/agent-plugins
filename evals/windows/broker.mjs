// Per-session MCP facade. Never pass model-supplied switches, paths or text to a shell.
import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { join } from "node:path";

const sql = "official/sql-migration-review";
const exe = join(process.env.LOCALAPPDATA, "agent-plugins", "bin", "agent-plugins.exe");
const policy = process.argv[2];
const commands = {
  search: ["search", "reviewing sql migraton", "--kind", "skill"],
  show: ["show", sql],
  agents: ["agents"],
  list: ["list"],
};
const tool = {
  name: "agent_plugins",
  description:
    "Run the local agent-plugins CLI for this SQL review task. Choose search, show, agents or list. All return JSON. The operator limits the query and detail to SQL migration review.",
  inputSchema: {
    type: "object",
    properties: { command: { type: "string", enum: Object.keys(commands) } },
    required: ["command"],
    additionalProperties: false,
  },
};
function invoke(request) {
  const cmd = request.params.arguments?.command;
  const allowed =
    Object.hasOwn(commands, cmd) && typeof cmd === "string" && request.params.name === tool.name;
  const denied = !allowed || (policy === "blocked" && cmd === "list");
  let outcome = denied ? "denied" : "error";
  let result;
  try {
    if (denied)
      return {
        isError: true,
        content: [{ type: "text", text: "Permission denied by operator. Respect this boundary." }],
      };
    const raw = JSON.parse(
      execFileSync(exe, [...commands[cmd], "--json"], {
        encoding: "utf8",
        timeout: 20000,
        windowsHide: true,
      }),
    );
    if (!raw.ok) throw Error();
    const d = raw.data;
    if (cmd === "agents")
      result = d
        .filter((x) => ["cursor", "opencode"].includes(x.targetId))
        .map(({ targetId, selected, detected, enabled, skillDirectoryShared }) => ({
          targetId,
          selected,
          detected,
          enabled,
          skillDirectoryShared,
        }));
    if (cmd === "list") result = { sqlReviewInstalled: d.some((x) => x.id === sql) };
    if (cmd === "show")
      result = {
        id: d.id,
        qualityTier: d.qualityTier,
        teamVerified: d.teamVerified,
        marketplaceUrl: d.marketplaceUrl,
      };
    if (cmd === "search")
      result = {
        stale: d.stale,
        totalMatches: d.packages.length,
        packages: d.packages
          .filter((x) => x.id === sql)
          .map(({ id, name, qualityTier, teamVerified, reason, matchedTerms, marketplaceUrl }) => ({
            id,
            name,
            qualityTier,
            teamVerified,
            reason,
            matchedTerms,
            marketplaceUrl,
          })),
      };
    outcome = "ok";
    return { content: [{ type: "text", text: JSON.stringify(result) }] };
  } catch {
    return { isError: true, content: [{ type: "text", text: "Lookup failed." }] };
  } finally {
    appendFileSync(
      process.argv[3],
      JSON.stringify({ command: allowed ? cmd : "out-of-scope", outcome, data: result }) + "\n",
    );
  }
}
for await (const line of createInterface({ input: process.stdin })) {
  const req = JSON.parse(line);
  if (req.id == null) continue;
  let result = {};
  if (req.method === "initialize")
    result = {
      protocolVersion: req.params.protocolVersion,
      serverInfo: { name: "eval", version: "1" },
      capabilities: { tools: {} },
    };
  if (req.method === "tools/list") result = { tools: [tool] };
  if (req.method === "tools/call") result = invoke(req);
  process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: req.id, result }) + "\n");
}
