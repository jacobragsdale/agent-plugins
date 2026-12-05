// How the portal talks about an MCP server's risk. Pure functions, covered by trust.spec.ts.

import type { McpFacts, TrustTier } from "./api";

export interface TrustCopy {
  readonly tier: TrustTier;
  /** A badge's few words. */
  readonly label: string;
  readonly badge: string;
  /** What it does to the PC, in one sentence: "Connects your AI apps to https://…". */
  readonly summary: string;
  /** Who checked it and what the person will be asked. */
  readonly detail: string;
}

const order: readonly TrustTier[] = ["internal-remote", "external-remote", "local"];

/**
 * The tier the server worked out, or, when it hasn't, the most cautious one the facts allow: a program on
 * the PC is local, and a URL the portal can't check against the allowlist counts as external.
 */
export function trustTierOf(tier: TrustTier | null | undefined, servers: readonly Pick<McpFacts, "transport">[]): TrustTier | null {
  if (tier !== null && tier !== undefined) {
    return tier;
  }

  if (servers.length === 0) {
    return null;
  }

  return servers.some((server) => server.transport === "stdio") ? "local" : "external-remote";
}

/** The most restrictive of several tiers: local, then external, then internal. */
export function strictestTier(tiers: readonly TrustTier[]): TrustTier | null {
  return tiers.reduce<TrustTier | null>((worst, tier) => (worst === null || order.indexOf(tier) > order.indexOf(worst) ? tier : worst), null);
}

function command(server: Pick<McpFacts, "command" | "args">): string {
  return [server.command ?? "", ...server.args].join(" ").trim();
}

/** "a", "a and b", "a and 2 more". */
function list(items: readonly string[]): string {
  const [first = "", second, ...rest] = items;
  if (second === undefined) {
    return first;
  }

  return rest.length === 0 ? `${first} and ${second}` : `${first} and ${String(rest.length + 1)} more`;
}

/** What to tell someone about the MCP servers of a package before they install it; null without servers. */
export function trustCopy(tier: TrustTier | null | undefined, servers: readonly Pick<McpFacts, "transport" | "url" | "command" | "args">[]): TrustCopy | null {
  const resolved = trustTierOf(tier, servers);
  if (resolved === null) {
    return null;
  }

  const urls = [...new Set(servers.flatMap((server) => (server.transport === "stdio" || server.url === null || server.url === undefined ? [] : [server.url])))];
  const commands = servers.filter((server) => server.transport === "stdio").map(command);
  switch (resolved) {
    case "internal-remote":
      return {
        tier: resolved,
        label: "Internal service",
        badge: "badge live",
        summary: `Connects your AI apps to ${list(urls)}.`,
        detail: "It runs nothing on your PC. The address is on IT's list of internal services, so it's ready for everyone."
      };
    case "external-remote":
      return {
        tier: resolved,
        label: "Outside service",
        badge: "badge pending",
        summary: `Connects your AI apps to ${list(urls)}, outside the company's own services.`,
        detail: "It runs nothing on your PC. An admin checks it before everyone can see it; check the address before you install."
      };
    case "local":
      return {
        tier: resolved,
        label: "Runs on your PC",
        badge: "badge rejected",
        summary: `Runs a program on your PC: ${list(commands)}.`,
        detail: "An admin checks it before everyone can see it, and the app asks you to approve the exact command before it's added."
      };
  }
}
