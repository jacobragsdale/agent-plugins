import type { Feedback } from "./api";
import { feedbackPageSchema, feedbackSchema } from "./api";
import { contextFacts, feedbackMarkdown, openCount, sortFeedback } from "./feedback";

const bug: Feedback = feedbackSchema.parse({
  id: 7,
  packageId: "data-team/warehouse",
  kind: "bug",
  text: "Fails to connect | after the update\n\nIt says 401.",
  status: "open",
  context: { version: "1.2.0", app: "claude-desktop", os: "windows", clientVersion: "2.0.0", mcpTest: { ok: false, errorKind: "auth_401", httpStatus: 401, missingRuntime: null } },
  submittedBy: "CONTOSO\\jdoe",
  submittedByName: "Jane Doe",
  createdAt: "2026-12-01T09:30:00Z",
  resolvedAt: null,
  resolvedBy: null,
  unknownField: true
});

const idea: Feedback = feedbackSchema.parse({
  id: 8,
  packageId: "data-team/warehouse",
  kind: "improvement",
  text: "Add a tool for views.",
  context: {},
  status: "resolved",
  submittedBy: "CONTOSO\\asmith",
  submittedByName: "",
  createdAt: "2026-12-03T09:30:00Z",
  resolvedAt: "2026-12-04T09:30:00Z",
  resolvedBy: "CONTOSO\\jdoe"
});
const newer: Feedback = { ...bug, id: 9, createdAt: "2026-12-04T09:30:00Z" };

describe("feedbackMarkdown", () => {
  it("writes an issue with the text quoted, the package, and what the CLI attached", () => {
    expect(feedbackMarkdown(bug, "data-team/warehouse", "https://marketplace.contoso.internal/p/data-team/warehouse")).toBe(
      [
        "## Bug: Fails to connect | after the update",
        "",
        "> Fails to connect | after the update",
        ">",
        "> It says 401.",
        "",
        "- Package: `data-team/warehouse`",
        "- Feedback #7, 2026-12-01 from Jane Doe",
        "- https://marketplace.contoso.internal/p/data-team/warehouse",
        "",
        "| | |",
        "| --- | --- |",
        "| Version | 1.2.0 |",
        "| App | Claude Desktop |",
        "| OS | windows |",
        "| Agent Plugins | 2.0.0 |",
        "| MCP test | failed, auth_401, HTTP 401 |",
        ""
      ].join("\n")
    );
  });

  it("leaves out what it doesn't know, names an account without a display name, and shortens long titles", () => {
    const long = { ...idea, text: "x".repeat(100) };
    const text = feedbackMarkdown(long, "data-team/warehouse");
    expect(text.split("\n")[0]).toBe(`## Improvement: ${"x".repeat(71)}…`);
    expect(text).not.toContain("| --- |");
    expect(text).toContain(" from CONTOSO\\asmith");
  });
});

describe("the inbox", () => {
  it("lists open feedback first, newest first", () => {
    expect(sortFeedback([idea, bug, newer]).map((item) => item.id)).toEqual([9, 7, 8]);
    expect(openCount([idea, bug, newer])).toBe(2);
  });

  it("describes a passing test and an empty context", () => {
    expect(contextFacts({ mcpTest: { ok: true } })).toEqual([{ label: "MCP test", value: "passed" }]);
    expect(contextFacts({})).toEqual([]);
  });
});

describe("a team's feedback page", () => {
  it("reads the items and the cursor for the next page, null on the last", () => {
    const page = feedbackPageSchema.parse({ items: [bug, idea], nextBefore: 7 });
    expect(page.items.map((item) => item.id)).toEqual([7, 8]);
    expect(page.nextBefore).toBe(7);
    expect(feedbackPageSchema.parse({ items: [], nextBefore: null }).nextBefore).toBeNull();
  });
});
