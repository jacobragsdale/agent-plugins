/* Feedback presentation helpers and Markdown issue formatter. */

import type { FeedbackView } from "#api/client.ts";

const feedbackKindLabels: Readonly<Record<string, string>> = {
  bug: "Bug",
  improvement: "Improvement",
  suggestion: "Suggestion",
};

const appNames: Readonly<Record<string, string>> = {
  chatgpt: "ChatGPT",
  "claude-code": "Claude Code",
  "claude-desktop": "Claude Desktop",
  codex: "Codex",
  copilot: "GitHub Copilot",
  cowork: "Claude Cowork",
  cursor: "Cursor",
  "github-copilot": "GitHub Copilot",
  "grok-build": "Grok Build",
  opencode: "OpenCode",
  pi: "pi",
};

const maxTitleLength = 72;
const isoDateLength = 10;

function appName(app: string): string {
  return appNames[app] ?? app;
}

function readStringField(obj: Readonly<Record<string, unknown>>, key: string): string | null {
  const value = obj[key];
  return typeof value === "string" && value !== "" ? value : null;
}

function contextFacts(
  context: Readonly<Record<string, unknown>>,
): { readonly label: string; readonly value: string }[] {
  const app = readStringField(context, "app");
  const pairs: readonly (readonly [string, string | null])[] = [
    ["Version", readStringField(context, "version")],
    ["App", app === null ? null : appName(app)],
    ["OS", readStringField(context, "os")],
    ["Agent Plugins", readStringField(context, "clientVersion")],
  ];
  return pairs.flatMap(([label, value]) => (value === null ? [] : [{ label, value }]));
}

function sortFeedback(items: readonly FeedbackView[]): FeedbackView[] {
  return items.toSorted((left, right) => {
    if (left.status === right.status) {
      return right.createdAt.localeCompare(left.createdAt);
    }
    return left.status === "open" ? -1 : 1;
  });
}

function openCount(items: readonly FeedbackView[]): number {
  return items.filter((item) => item.status === "open").length;
}

function quoteBlock(text: string): string {
  return text
    .trim()
    .split(/\r?\n/u)
    .map((line) => (line === "" ? ">" : `> ${line}`))
    .join("\n");
}

function escapeCell(text: string): string {
  return text.replaceAll("|", String.raw`\|`).replaceAll(/\r?\n/gu, " ");
}

function feedbackMarkdown(
  item: FeedbackView,
  packageId: string,
  pageUrl: string | null = null,
): string {
  const firstLine = item.text.trim().split(/\r?\n/u)[0] ?? "";
  const title =
    firstLine.length > maxTitleLength ? `${firstLine.slice(0, maxTitleLength - 1)}…` : firstLine;
  const facts = contextFacts(item.context);
  const from = item.submittedByName === "" ? item.submittedBy : item.submittedByName;
  const kindLabel = feedbackKindLabels[item.kind] ?? item.kind;
  const lines = [
    `## ${kindLabel}: ${title}`,
    "",
    quoteBlock(item.text),
    "",
    `- Package: \`${packageId}\``,
    `- Feedback #${String(item.id)}, ${item.createdAt.slice(0, isoDateLength)} from ${from}`,
    ...(pageUrl === null ? [] : [`- ${pageUrl}`]),
    ...(facts.length === 0
      ? []
      : [
          "",
          "| Field | Value |",
          "| --- | --- |",
          ...facts.map((fact) => `| ${fact.label} | ${escapeCell(fact.value)} |`),
        ]),
  ];
  return `${lines.join("\n")}\n`;
}

export { appName, contextFacts, feedbackKindLabels, feedbackMarkdown, openCount, sortFeedback };
