// The MCP telemetry summary on the admin page, read from the server's Prometheus metrics. Pure functions, covered by telemetry.spec.ts.

/** The Tier 1 apps, as the clients name them in telemetry; anything else counts as "Other apps". */
const tier1Apps: readonly (readonly [string, readonly string[]])[] = [
  ["Claude Desktop / Cowork", ["claude-desktop", "cowork", "claude-cowork"]],
  ["Cursor / Grok Build", ["cursor", "grok-build", "grok"]],
  ["GitHub Copilot", ["copilot", "github-copilot", "vscode-copilot"]]
];

export interface Sample {
  readonly name: string;
  readonly labels: Readonly<Record<string, string>>;
  readonly value: number;
}

const sampleLine = /^([A-Za-z_:][A-Za-z0-9_:]*)(?:\{(.*)\})?\s+(\S+)(?:\s+\d+)?$/u;
const labelPair = /([A-Za-z_][A-Za-z0-9_]*)="((?:[^"\\]|\\.)*)"/gu;

/** Prometheus' text format, sample lines only: comments, blank lines, and lines it can't read are skipped. */
export function parseMetrics(text: string): Sample[] {
  return text.split(/\r?\n/u).flatMap((line) => {
    const match = sampleLine.exec(line.trim());
    if (match === null) {
      return [];
    }

    const [, name = "", labelText = "", raw = ""] = match;
    const value = Number(raw);
    if (!Number.isFinite(value)) {
      return [];
    }

    const labels = Object.fromEntries([...labelText.matchAll(labelPair)].map((pair) => [pair[1] ?? "", (pair[2] ?? "").replace(/\\(.)/gu, (_all, char: string) => (char === "n" ? "\n" : char))]));
    return [{ name, labels, value }];
  });
}

export interface Telemetry {
  readonly calls: number;
  readonly errors: number;
  /** Between 0 and 1; null without calls. */
  readonly successRate: number | null;
  /** Call-weighted across servers, in milliseconds; null when no server reports it. */
  readonly p50Ms: number | null;
  readonly p95Ms: number | null;
  readonly environments: readonly (readonly [string, number])[];
  readonly apps: readonly (readonly [string, number])[];
  readonly servers: readonly (readonly [string, number])[];
  readonly errorKinds: readonly (readonly [string, number])[];
}

function sumBy(samples: readonly Sample[], label: string, name: (value: string) => string = (value) => value): (readonly [string, number])[] {
  const totals = new Map<string, number>();
  for (const sample of samples) {
    const key = name(sample.labels[label] ?? "unknown");
    totals.set(key, (totals.get(key) ?? 0) + sample.value);
  }

  return [...totals].sort(([, left], [, right]) => right - left);
}

/** The Tier 1 group an app's calls count toward, or "Other apps". */
function appGroup(app: string): string {
  return tier1Apps.find(([, apps]) => apps.includes(app))?.[0] ?? "Other apps";
}

function weightedQuantile(samples: readonly Sample[], quantile: string, callsByServer: ReadonlyMap<string, number>): number | null {
  const rows = samples.filter((sample) => sample.name === "agent_plugins_mcp_latency_ms" && sample.labels["quantile"] === quantile);
  const weights = rows.map((row) => Math.max(callsByServer.get(row.labels["server"] ?? "") ?? 0, 1));
  const total = weights.reduce((sum, weight) => sum + weight, 0);
  return rows.length === 0 ? null : Math.round(rows.reduce((sum, row, index) => sum + row.value * (weights[index] ?? 1), 0) / total);
}

export function summarizeTelemetry(samples: readonly Sample[]): Telemetry {
  const calls = samples.filter((sample) => sample.name === "agent_plugins_mcp_calls_total");
  const errors = samples.filter((sample) => sample.name === "agent_plugins_mcp_errors_total");
  const callCount = calls.reduce((sum, sample) => sum + sample.value, 0);
  const errorCount = errors.reduce((sum, sample) => sum + sample.value, 0);
  const servers = sumBy(calls, "server");
  const callsByServer = new Map(servers);
  return {
    calls: callCount,
    errors: errorCount,
    successRate: callCount === 0 ? null : Math.max(0, 1 - errorCount / callCount),
    p50Ms: weightedQuantile(samples, "0.5", callsByServer),
    p95Ms: weightedQuantile(samples, "0.95", callsByServer),
    environments: sumBy(calls, "environment"),
    apps: sumBy(calls, "app", appGroup),
    servers,
    errorKinds: sumBy(errors, "error")
  };
}
