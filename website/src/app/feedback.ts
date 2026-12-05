// Feedback on a package, as the inbox shows it and as Markdown for a Git issue. Pure functions, covered by feedback.spec.ts.

import type { Feedback, FeedbackContext } from "./api";

export const feedbackKindLabels = { bug: "Bug", improvement: "Improvement" } as const;

/** Apps as the CLI names them, in words. */
const appNames: Readonly<Record<string, string>> = {
  "claude-desktop": "Claude Desktop",
  cowork: "Claude Cowork",
  "claude-code": "Claude Code",
  cursor: "Cursor",
  "grok-build": "Grok Build",
  copilot: "GitHub Copilot",
  "github-copilot": "GitHub Copilot",
  opencode: "OpenCode",
  pi: "pi",
  codex: "Codex",
  chatgpt: "ChatGPT"
};

export function appName(app: string): string {
  return appNames[app] ?? app;
}

/** What the CLI attached, as label and value pairs, leaving out what it didn't say. */
export function contextFacts(context: FeedbackContext | null | undefined): { readonly label: string; readonly value: string }[] {
  if (context === null || context === undefined) {
    return [];
  }

  const test = context.mcpTest ?? null;
  const testResult =
    test === null
      ? null
      : test.ok
        ? "passed"
        : [
            "failed",
            ...(test.errorKind === null || test.errorKind === undefined ? [] : [test.errorKind]),
            ...(test.httpStatus === null || test.httpStatus === undefined ? [] : [`HTTP ${String(test.httpStatus)}`]),
            ...(test.missingRuntime === null || test.missingRuntime === undefined ? [] : [`missing ${test.missingRuntime}`])
          ].join(", ");
  const facts: readonly (readonly [string, string | null | undefined])[] = [
    ["Version", context.version],
    ["App", context.app === null || context.app === undefined ? null : appName(context.app)],
    ["OS", context.os],
    ["Agent Plugins", context.clientVersion],
    ["MCP test", testResult]
  ];
  return facts.flatMap(([label, value]) => (value === null || value === undefined || value === "" ? [] : [{ label, value }]));
}

/** Open first, then newest first. */
export function sortFeedback(items: readonly Feedback[]): Feedback[] {
  return [...items].sort((a, b) => (a.status === b.status ? b.createdAt.localeCompare(a.createdAt) : a.status === "open" ? -1 : 1));
}

export function openCount(items: readonly Feedback[]): number {
  return items.filter((item) => item.status === "open").length;
}

/** Keeps quoted text from closing the fence or turning into headings. */
function quote(text: string): string {
  return text
    .trim()
    .split(/\r?\n/u)
    .map((line) => (line === "" ? ">" : `> ${line}`))
    .join("\n");
}

/** Escapes the characters that would break a Markdown table cell. */
function cell(text: string): string {
  return text.replace(/\|/gu, "\\|").replace(/\r?\n/gu, " ");
}

/**
 * Feedback as an issue for the package's repository: the publisher pastes it into their tracker, since a
 * Git-managed package is changed there rather than in the portal.
 */
export function feedbackMarkdown(item: Feedback, packageId: string, pageUrl: string | null = null): string {
  const firstLine = item.text.trim().split(/\r?\n/u)[0] ?? "";
  const title = firstLine.length > 72 ? `${firstLine.slice(0, 71)}…` : firstLine;
  const facts = contextFacts(item.context);
  const from = item.displayName ?? item.account ?? null;
  const lines = [
    `## ${feedbackKindLabels[item.kind]}: ${title}`,
    "",
    quote(item.text),
    "",
    `- Package: \`${packageId}\``,
    `- Feedback #${String(item.id)}, ${item.createdAt.slice(0, 10)}${from === null ? "" : ` from ${from}`}`,
    ...(pageUrl === null ? [] : [`- ${pageUrl}`]),
    ...(facts.length === 0 ? [] : ["", "| | |", "| --- | --- |", ...facts.map((fact) => `| ${fact.label} | ${cell(fact.value)} |`)])
  ];
  return `${lines.join("\n")}\n`;
}
