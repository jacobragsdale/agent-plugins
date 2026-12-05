// Which AI apps get what from a package. Pure functions, covered by targets.spec.ts.

import type { Transport } from "./api";

type Support = { readonly works: true; readonly note?: string } | { readonly works: false; readonly note: string };

interface Target {
  readonly app: string;
  /** Tier 1 apps lead every list; the long tail sits under "More apps". */
  readonly tier: 1 | 2;
  readonly skills: Support;
  readonly mcp: Readonly<Record<Transport, Support>>;
}

const yes: Support = { works: true };
const noSse: Support = { works: false, note: "It can't use legacy SSE servers; ask the publisher for a streamable-http endpoint." };
const allTransports = { stdio: yes, "streamable-http": yes, sse: yes } as const;
const noMcp: Support = { works: false, note: "It doesn't use MCP servers." };

/** Tier 1 first, in priority order, then the long tail. */
const targets: readonly Target[] = [
  {
    app: "Claude Desktop / Cowork",
    tier: 1,
    skills: { works: true, note: "Skills reach Cowork through Export for Claude Cowork (.zip), added under Customize > Skills." },
    mcp: {
      stdio: yes,
      "streamable-http": { works: true, note: "Connected through Agent Plugins' bridge, which signs in for you and keeps keys out of its settings." },
      sse: { works: false, note: "The bridge doesn't carry legacy SSE servers; ask the publisher for a streamable-http endpoint." }
    }
  },
  { app: "Cursor", tier: 1, skills: yes, mcp: allTransports },
  { app: "Grok Build", tier: 1, skills: yes, mcp: { stdio: yes, "streamable-http": yes, sse: noSse } },
  { app: "GitHub Copilot", tier: 1, skills: yes, mcp: allTransports },
  { app: "Claude Code", tier: 2, skills: yes, mcp: allTransports },
  { app: "OpenCode", tier: 2, skills: yes, mcp: { stdio: yes, "streamable-http": yes, sse: noSse } },
  { app: "pi", tier: 2, skills: yes, mcp: { stdio: noMcp, "streamable-http": noMcp, sse: noMcp } },
  { app: "Codex", tier: 2, skills: yes, mcp: { stdio: yes, "streamable-http": yes, sse: noSse } },
  { app: "ChatGPT", tier: 2, skills: yes, mcp: { stdio: yes, "streamable-http": yes, sse: noSse } }
];

export interface Compatibility {
  readonly app: string;
  readonly tier: 1 | 2;
  readonly works: "yes" | "some" | "no";
  /** What the app does differently, or why it gets less than the whole package. */
  readonly note: string | null;
}

/** Which apps get what from a package with skills (or not) and MCP servers on these transports, Tier 1 first. */
export function compatibility(hasSkills: boolean, transports: readonly Transport[]): Compatibility[] {
  return targets.map((target) => {
    const parts = [...(hasSkills ? [target.skills] : []), ...[...new Set(transports)].map((transport) => target.mcp[transport])];
    const working = parts.filter((part) => part.works).length;
    const notes = [...new Set(parts.flatMap((part) => (part.note === undefined ? [] : [part.note])))];
    return { app: target.app, tier: target.tier, works: parts.length === 0 || working === parts.length ? "yes" : working === 0 ? "no" : "some", note: notes.length === 0 ? null : notes.join(" ") };
  });
}

/** A card's short warning when a Tier 1 app gets nothing from the package, such as "Not in Grok Build". */
export function compatibilityNote(hasSkills: boolean, transports: readonly Transport[]): string | null {
  const missing = compatibility(hasSkills, transports)
    .filter((row) => row.tier === 1 && row.works === "no")
    .map((row) => row.app);
  return missing.length === 0 ? null : `Not in ${missing.join(" or ")}`;
}
