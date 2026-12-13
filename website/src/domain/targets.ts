/* AI-app compatibility matrix for skills and MCP server transports. */

import type { Transport } from "./catalog.ts";

type Support =
  | { readonly works: true; readonly note?: string }
  | { readonly works: false; readonly note: string };

interface Target {
  readonly app: string;
  readonly tier: 1 | 2;
  readonly skills: Support;
  readonly mcp: Readonly<Record<Transport, Support>>;
}

interface Compatibility {
  readonly app: string;
  readonly tier: 1 | 2;
  readonly works: "yes" | "some" | "no";
  readonly note: string | null;
}

const yes: Support = { works: true };
const noSse: Support = {
  note: "It can't use legacy SSE servers; ask the publisher for a streamable-http endpoint.",
  works: false,
};
const allTransports = { sse: yes, stdio: yes, "streamable-http": yes } as const;
const noMcp: Support = { note: "It doesn't use MCP servers.", works: false };

const targets: readonly Target[] = [
  {
    app: "Claude Desktop / Cowork",
    mcp: {
      sse: {
        note: "The bridge doesn't carry legacy SSE servers; ask the publisher for a streamable-http endpoint.",
        works: false,
      },
      stdio: yes,
      "streamable-http": {
        note: "Connected through Agent Plugins' bridge, which signs in for you and keeps keys out of its settings.",
        works: true,
      },
    },
    skills: {
      note: "Skills reach Cowork through Export for Claude Cowork (.zip), added under Customize > Skills.",
      works: true,
    },
    tier: 1,
  },
  { app: "Cursor", mcp: allTransports, skills: yes, tier: 1 },
  {
    app: "Grok Build",
    mcp: { sse: noSse, stdio: yes, "streamable-http": yes },
    skills: yes,
    tier: 1,
  },
  { app: "GitHub Copilot", mcp: allTransports, skills: yes, tier: 1 },
  { app: "Claude Code", mcp: allTransports, skills: yes, tier: 2 },
  {
    app: "OpenCode",
    mcp: { sse: noSse, stdio: yes, "streamable-http": yes },
    skills: yes,
    tier: 2,
  },
  { app: "pi", mcp: { sse: noMcp, stdio: noMcp, "streamable-http": noMcp }, skills: yes, tier: 2 },
  { app: "Codex", mcp: { sse: noSse, stdio: yes, "streamable-http": yes }, skills: yes, tier: 2 },
  { app: "ChatGPT", mcp: { sse: noSse, stdio: yes, "streamable-http": yes }, skills: yes, tier: 2 },
];

function supportStatus(total: number, working: number): "yes" | "some" | "no" {
  if (total === 0 || working === total) {
    return "yes";
  }
  return working === 0 ? "no" : "some";
}

function compatibility(hasSkills: boolean, transports: readonly Transport[]): Compatibility[] {
  const uniqueTransports = [...new Set(transports)];
  return targets.map((target) => {
    const parts = [
      ...(hasSkills ? [target.skills] : []),
      ...uniqueTransports.map((transport) => target.mcp[transport]),
    ];
    const working = parts.filter((part) => part.works).length;
    const notes = [
      ...new Set(parts.flatMap((part) => (part.note === undefined ? [] : [part.note]))),
    ];
    return {
      app: target.app,
      note: notes.length === 0 ? null : notes.join(" "),
      tier: target.tier,
      works: supportStatus(parts.length, working),
    };
  });
}

function compatibilityNote(hasSkills: boolean, transports: readonly Transport[]): string | null {
  const missing = compatibility(hasSkills, transports)
    .filter((row) => row.tier === 1 && row.works === "no")
    .map((row) => row.app);
  return missing.length === 0 ? null : `Not in ${missing.join(" or ")}`;
}

export { compatibility, compatibilityNote };
export type { Compatibility };
