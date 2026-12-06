import { describe, expect, it } from "vitest";
import type { CatalogItem } from "../ipc/schemas";
import type { SpaceTier } from "./feed";
import { matchesAllWords, normalize, searchDocs, searchItems, stem } from "./search";
import { makeItem } from "./testing";

// The discovery plan's table: six packages, every space in the same tier unless a row says otherwise.
const table: Readonly<Record<string, CatalogItem>> = {
  A: makeItem("data-team/pr-review", { name: "PR Review", tags: ["review", "git"], publisher: "Data Team", description: "Reviews a pull request for style and bugs.", activeUsers: 40 }),
  B: makeItem("official/review-checklist", { name: "Review Checklist", tags: ["review"], publisher: "Official", description: "A checklist for reviewing code.", activeUsers: 90 }),
  C: makeItem("data-team/sql-style", { name: "SQL Style", tags: ["sql"], publisher: "Data Team", description: "Formats SQL and flags risky queries before review.", activeUsers: 10 }),
  D: makeItem("jane/standup-notes", { name: "Standup Notes", tags: ["meetings"], publisher: "Jane Doe", description: "Turns rough notes into a standup update.", activeUsers: 5 }),
  E: makeItem("ops/meeting-summary", { name: "Meeting Summary", tags: ["meetings", "outlook"], publisher: "Ops", description: "Summarizes meetings from a transcript.", activeUsers: 20 }),
  F: makeItem("bob/reviewer", { name: "Reviewer", tags: [], publisher: "Bob", description: "Does things.", activeUsers: 1 })
};

function keys(items: readonly CatalogItem[]): string {
  return items.map((item) => Object.entries(table).find(([, candidate]) => candidate.id === item.id)?.[0] ?? "?").join(", ");
}

function search(query: string, tierOf: (namespace: string) => SpaceTier = () => 5): Readonly<{ matches: string; close: string }> {
  const results = searchItems(searchDocs(Object.values(table), tierOf), query);
  return { matches: keys(results.matches), close: keys(results.close) };
}

describe("searchItems", () => {
  it.each([
    ["review", "B, A, F, C", ""],
    ["pr review", "A", "B, F, C"],
    ["pr-review", "A", "B, F, C"],
    ["PR_Review", "A", "B, F, C"],
    ["reviewing", "B, A, F, C", ""],
    ["meetings", "E, D", ""],
    ["sql", "C", ""],
    ["standup update", "D", ""],
    ["meeting notes", "D", "E"],
    ["data team", "A, C", ""],
    ["xyz", "", ""]
  ])("ranks %s", (query, matches, close) => {
    expect(search(query)).toEqual({ matches, close });
  });

  it("breaks equal scores toward the person's own spaces", () => {
    expect(search("review", (namespace) => (namespace === "data-team" ? 0 : 5)).matches).toBe("A, B, F, C");
  });

  it("finds nothing for an empty query", () => {
    expect(search("  ")).toEqual({ matches: "", close: "" });
  });
});

describe("normalize and stem", () => {
  it("reads punctuation, case, and accents the same", () => {
    expect(normalize("PR_Review")).toBe("pr review");
    expect(normalize("  Équipe--Données ")).toBe("equipe donnees");
  });

  it("strips one suffix only when four characters remain", () => {
    expect(stem("reviewing")).toBe("review");
    expect(stem("notes")).toBe("note");
    expect(stem("string")).toBeNull();
    expect(stem("used")).toBeNull();
  });

  it("matches every word of a bundle, in any order", () => {
    expect(matchesAllWords("Report PDF builder", "pdf report")).toBe(true);
    expect(matchesAllWords("Report PDF builder", "pdf chart")).toBe(false);
    expect(matchesAllWords("data-team/starter", "data team")).toBe(true);
    expect(matchesAllWords("anything", "  ")).toBe(true);
  });
});
