import { describe, expect, it } from "vitest";
import { asTab, inTab, needsAttention, tabBadges, tabFor } from "./tabs";
import { fixtureState, makeConnector, makeItem } from "./testing";

const skill = makeItem("official/style", { name: "Style" });
const server = makeItem("data-team/query", { name: "Query", kind: "mcp" });
const mixed = makeItem("data-team/warehouse", { name: "Warehouse", kind: "mixed" });
const deprecated = makeItem("official/legacy", { name: "Legacy", deprecated: { replacedBy: "official/style", message: null } });

describe("inTab", () => {
  it("lists skills under Skills and MCP servers under MCP Servers, and a mixed package under both", () => {
    expect([skill, server, mixed].filter((item) => inTab(item, "skills")).map((item) => item.name)).toEqual(["Style", "Warehouse"]);
    expect([skill, server, mixed].filter((item) => inTab(item, "mcp")).map((item) => item.name)).toEqual(["Query", "Warehouse"]);
    expect([skill, server, mixed].some((item) => inTab(item, "bundles"))).toBe(false);
  });

  it("lists only what is on this computer under Installed", () => {
    expect(inTab(skill, "installed")).toBe(false);
    expect(inTab({ ...skill, status: "missing" }, "installed")).toBe(true);
    expect(inTab({ ...skill, status: "conflict" }, "installed")).toBe(false);
  });

  it("hides a deprecated package from browsing unless it is installed", () => {
    expect(inTab(deprecated, "skills")).toBe(false);
    expect(inTab({ ...deprecated, status: "installed" }, "skills")).toBe(true);
    expect(inTab({ ...deprecated, status: "installed" }, "installed")).toBe(true);
  });
});

describe("needsAttention", () => {
  it("flags updates, missing files, withdrawn and deprecated installs", () => {
    expect(needsAttention({ ...skill, status: "installed" })).toBe(false);
    expect(needsAttention({ ...skill, status: "updateAvailable" })).toBe(true);
    expect(needsAttention({ ...skill, status: "missing" })).toBe(true);
    expect(needsAttention({ ...skill, status: "removed" })).toBe(true);
    expect(needsAttention({ ...deprecated, status: "installed" })).toBe(true);
    expect(needsAttention(skill)).toBe(false);
  });

  it("flags an installed MCP server that still needs a required setting", () => {
    const unset = makeConnector({ installedApps: ["Cursor"] });
    expect(needsAttention({ ...server, status: "installed", connectors: [unset] })).toBe(true);
    const set = makeConnector({ installedApps: ["Cursor"], environment: unset.environment.map((variable) => ({ ...variable, isSet: true })) });
    expect(needsAttention({ ...server, status: "installed", connectors: [set] })).toBe(false);
  });

  it("badges Installed with what needs attention and the other tabs with their size", () => {
    expect(tabBadges(fixtureState.items, fixtureState.bundles)).toEqual({ installed: 4, skills: 8, mcp: 1, bundles: 1 });
  });
});

describe("tab choice", () => {
  it("opens the tab that shows a package", () => {
    expect(tabFor(skill)).toBe("skills");
    expect(tabFor(server)).toBe("mcp");
    expect(tabFor({ ...server, status: "installed" })).toBe("installed");
  });

  it("reads an unknown tab as Skills", () => {
    expect(asTab("mcp")).toBe("mcp");
    expect(asTab("teams")).toBe("skills");
  });
});
