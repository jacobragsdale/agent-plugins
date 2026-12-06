import type { CatalogItem, Connector, McpTestReport, TrustTier } from "../ipc/schemas";

/** How a trust tier reads: a short badge, its colour, and what it means for the person deciding. */
export type TrustCopy = Readonly<{ label: string; color: "green" | "amber" | "red"; explanation: string }>;

/**
 * The plan's tiered risk copy: an internal remote server runs nothing here, an
 * external one sends requests outside the company, and a local one starts a
 * program on this PC.
 */
export function trustCopy(tier: TrustTier): TrustCopy {
  switch (tier) {
    case "internal-remote":
      return { label: "Company service", color: "green", explanation: "Connects your AI apps to a service inside the company network. Nothing runs on this computer." };
    case "external-remote":
      return {
        label: "Outside service",
        color: "amber",
        explanation: "Connects your AI apps to a service outside the company network. What your AI apps send it leaves the company. Check the address before you allow it."
      };
    case "local":
      return { label: "Runs on this PC", color: "red", explanation: "Starts a program on this computer whenever your AI apps use it. Allow it only if you trust who published it." };
  }
}

const TIER_ORDER: readonly TrustTier[] = ["internal-remote", "external-remote", "local"];

/** The most careful tier among several servers, as the marketplace rates a package: local, then external, then internal. */
export function strictestTier(tiers: readonly TrustTier[]): TrustTier | null {
  return tiers.reduce<TrustTier | null>((worst, tier) => (worst === null || TIER_ORDER.indexOf(tier) > TIER_ORDER.indexOf(worst) ? tier : worst), null);
}

/** What the server does, in one line: the address it connects to or the program it starts. */
export function whatRuns(connector: Connector): string {
  if (connector.url !== null) {
    const signIn = connector.auth === null ? "" : " and signs in as you";
    return `Connects to ${connector.url}${signIn}.`;
  }
  if (connector.command !== null) {
    return `Starts ${connector.command} on this computer.`;
  }
  return connector.summary;
}

/** Required variables that aren't set yet, by name. */
export function missingRequired(connector: Connector): readonly string[] {
  return connector.environment.filter((variable) => variable.required && !variable.isSet).map((variable) => variable.name);
}

/** The name `test_mcp_connection` takes: `ns/pkg/<component>`, which also names one server of several. */
export function serverRef(item: Pick<CatalogItem, "id">, connector: Pick<Connector, "componentId">): string {
  return `${item.id}/${connector.componentId}`;
}

/** Installed servers a person can test: those in at least one app. */
export function testableConnectors(item: CatalogItem): readonly Connector[] {
  return item.connectors.filter((connector) => connector.installedApps.length > 0);
}

function plural(count: number, word: string): string {
  return `${String(count)} ${word}${count === 1 ? "" : "s"}`;
}

const ERROR_ADVICE: Readonly<Record<string, string>> = {
  auth_401: "It didn't accept your sign-in. Check the token or key in its settings.",
  forbidden_403: "It refused access. Ask its publisher for permission.",
  timeout: "It didn't answer in time. Check your connection or VPN, then test again.",
  http_5xx: "The service had an error. Try again later, or tell its publisher.",
  rpc_error: "It answered, but not as an MCP server should. Tell its publisher.",
  proxy_error: "The company proxy refused the connection. Ask IT."
};

/** What **Test connection** found, in a sentence a person can act on; `ok` colours the notice. */
export function testSummary(name: string, report: McpTestReport): Readonly<{ text: string; ok: boolean }> {
  if (report.ok) {
    const tools = report.toolCount === null ? "" : ` and offers ${plural(report.toolCount, "tool")}`;
    return { text: `${name} is working: it answered${tools}.`, ok: true };
  }
  const reasons: string[] = [];
  if (report.missingEnv.length > 0) {
    reasons.push(`Set ${report.missingEnv.join(", ")} in its settings first.`);
  }
  if (report.missingRuntime !== null) {
    reasons.push(`It needs ${report.missingRuntime}, which isn't on this computer. Install it, or ask IT to.`);
  }
  const advice = report.errorKind === null ? undefined : ERROR_ADVICE[report.errorKind];
  if (advice !== undefined) {
    reasons.push(advice);
  }
  const status = report.httpStatus === null ? "" : ` (HTTP ${String(report.httpStatus)})`;
  const detail = report.message.length === 0 ? "" : ` ${report.message}`;
  return { text: `${name} didn't connect${status}.${detail}${reasons.length === 0 ? "" : ` ${reasons.join(" ")}`}`, ok: false };
}
