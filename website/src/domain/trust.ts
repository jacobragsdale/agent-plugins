/* Human-readable trust tier classification and copy for MCP servers. */

import type { McpServerFacts } from "#api/client.ts";

type TrustTier = "internal-remote" | "external-remote" | "local";

interface TrustCopy {
  readonly tier: TrustTier;
  readonly label: string;
  readonly variant: "success" | "warning" | "destructive";
  readonly summary: string;
  readonly detail: string;
}

const tierOrder: readonly TrustTier[] = ["internal-remote", "external-remote", "local"];

function normalizeTrustTier(tier: string | null | undefined): TrustTier | null {
  if (tier === "internal-remote" || tier === "internal_remote") {
    return "internal-remote";
  }
  if (tier === "external-remote" || tier === "external_remote") {
    return "external-remote";
  }
  return tier === "local" ? "local" : null;
}

function trustTierOf(
  tier: string | null | undefined,
  servers: readonly Pick<McpServerFacts, "transport">[],
): TrustTier | null {
  const normalized = normalizeTrustTier(tier);
  if (normalized !== null) {
    return normalized;
  }
  if (servers.length === 0) {
    return null;
  }
  return servers.some((server) => server.transport === "stdio") ? "local" : "external-remote";
}

function strictestTier(tiers: readonly TrustTier[]): TrustTier | null {
  let worst: TrustTier | null = null;
  for (const tier of tiers) {
    if (worst === null || tierOrder.indexOf(tier) > tierOrder.indexOf(worst)) {
      worst = tier;
    }
  }
  return worst;
}

function listPhrase(items: readonly string[]): string {
  const [first = "", second, ...rest] = items;
  if (second === undefined) {
    return first;
  }
  return rest.length === 0
    ? `${first} and ${second}`
    : `${first} and ${String(rest.length + 1)} more`;
}

function trustCopy(
  tier: string | null | undefined,
  servers: readonly Pick<McpServerFacts, "transport" | "url" | "command" | "args">[],
): TrustCopy | null {
  const resolved = trustTierOf(tier, servers);
  if (resolved === null) {
    return null;
  }
  const urls = [
    ...new Set(
      servers.flatMap((server) =>
        server.transport === "stdio" || server.url === null ? [] : [server.url],
      ),
    ),
  ];
  const commands = servers
    .filter((server) => server.transport === "stdio")
    .map((server) => [server.command ?? "", ...server.args].join(" ").trim());
  if (resolved === "internal-remote") {
    return {
      detail:
        "It runs nothing on your PC. The address is on IT's list of internal services, so it's ready for everyone.",
      label: "Internal service",
      summary: `Connects your AI apps to ${listPhrase(urls)}.`,
      tier: resolved,
      variant: "success",
    };
  }
  if (resolved === "external-remote") {
    return {
      detail:
        "It runs nothing on your PC. An admin checks it before everyone can see it; check the address before you install.",
      label: "Outside service",
      summary: `Connects your AI apps to ${listPhrase(urls)}, outside the company's own services.`,
      tier: resolved,
      variant: "warning",
    };
  }
  return {
    detail:
      "An admin checks it before everyone can see it, and the app asks you to approve the exact command before it's added.",
    label: "Runs on your PC",
    summary: `Runs a program on your PC: ${listPhrase(commands)}.`,
    tier: resolved,
    variant: "destructive",
  };
}

export { normalizeTrustTier, strictestTier, trustCopy, trustTierOf };
export type { TrustCopy, TrustTier };
