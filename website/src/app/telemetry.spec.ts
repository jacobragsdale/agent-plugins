import { parseMetrics, summarizeTelemetry } from "./telemetry";

const metrics = `# HELP agent_plugins_mcp_calls_total MCP tool calls.
# TYPE agent_plugins_mcp_calls_total counter
agent_plugins_mcp_calls_total{server="data-team/warehouse",tool="query",app="claude-desktop",environment="windows-vdi"} 60
agent_plugins_mcp_calls_total{server="data-team/warehouse",tool="query",app="cursor",environment="wsl"} 20
agent_plugins_mcp_calls_total{server="official/tickets",tool="open",app="codex",environment="linux-container"} 20
agent_plugins_mcp_errors_total{server="data-team/warehouse",error="auth_401"} 4
agent_plugins_mcp_errors_total{server="official/tickets",error="timeout"} 1
agent_plugins_mcp_latency_ms{server="data-team/warehouse",quantile="0.5"} 100
agent_plugins_mcp_latency_ms{server="official/tickets",quantile="0.5"} 300
agent_plugins_mcp_latency_ms{server="data-team/warehouse",quantile="0.95"} 800
agent_plugins_installs_total{package="data-team/warehouse",app="cursor"} 12
agent_plugins_active_users{environment="wsl"} 3 1733400000000
not a sample
weird_metric{label="a \\"quoted\\" value"} NaN
`;

describe("parseMetrics", () => {
  it("reads samples with labels and skips comments and junk", () => {
    const samples = parseMetrics(metrics);
    expect(samples).toHaveLength(10);
    expect(samples[0]).toEqual({ name: "agent_plugins_mcp_calls_total", labels: { server: "data-team/warehouse", tool: "query", app: "claude-desktop", environment: "windows-vdi" }, value: 60 });
    expect(samples.at(-1)).toEqual({ name: "agent_plugins_active_users", labels: { environment: "wsl" }, value: 3 });
  });

  it("unescapes quoted label values", () => {
    expect(parseMetrics('m{a="say \\"hi\\""} 1')[0]?.labels).toEqual({ a: 'say "hi"' });
  });
});

describe("summarizeTelemetry", () => {
  const summary = summarizeTelemetry(parseMetrics(metrics));

  it("totals calls and the success rate", () => {
    expect(summary.calls).toBe(100);
    expect(summary.errors).toBe(5);
    expect(summary.successRate).toBeCloseTo(0.95);
  });

  it("weights latency by each server's calls", () => {
    expect(summary.p50Ms).toBe(Math.round((100 * 80 + 300 * 20) / 100));
    expect(summary.p95Ms).toBe(800);
  });

  it("mixes environments, Tier 1 apps, servers, and errors", () => {
    expect(summary.environments).toEqual([
      ["windows-vdi", 60],
      ["wsl", 20],
      ["linux-container", 20]
    ]);
    expect(summary.apps).toEqual([
      ["Claude Desktop / Cowork", 60],
      ["Cursor / Grok Build", 20],
      ["Other apps", 20]
    ]);
    expect(summary.servers[0]).toEqual(["data-team/warehouse", 80]);
    expect(summary.errorKinds[0]).toEqual(["auth_401", 4]);
  });

  it("says nothing it doesn't know", () => {
    const empty = summarizeTelemetry([]);
    expect(empty.successRate).toBeNull();
    expect(empty.p50Ms).toBeNull();
  });
});
