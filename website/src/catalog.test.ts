import { describe, expect, it } from "vite-plus/test";

import type { CatalogPackage } from "#api/client.ts";
import { catalogSearch, isMcpServer, matchingPackages } from "#catalog.ts";
import { downloadPath, hasApps } from "#components/setup-banner.tsx";

const skill: CatalogPackage = {
  id: "analysis/review",
  namespace: "analysis",
  packageId: "review",
  name: "Review",
  teamName: "Data team",
  description: "Check migration plans",
  tags: ["sql"],
  kind: "skill",
  version: "1",
  archiveDigest: "",
  archiveUrl: "",
  components: [],
  mcpServers: [],
  hasScripts: false,
  installs: 4,
  activeUsers: 3,
  publishedAt: "2026-10-01",
  restricted: true,
  sharedWithYou: false,
};
const tool = {
  ...skill,
  id: "official/tickets",
  namespace: "official",
  name: "Issue tracker",
  teamName: "Official",
  kind: "mcp",
  description: "Find tickets",
  tags: ["jira"],
  activeUsers: 0,
  publishedAt: "2026-11-01",
  restricted: false,
};
const packages = [tool, skill];
const installed = new Set([skill.id]);

describe("plugin discovery", () => {
  it("matches words across the task, publisher, tags and type", () => {
    expect(matchingPackages(packages, { q: "sql  DATA plan" }, installed)).toEqual([skill]);
    expect(matchingPackages(packages, { q: "MCP jira" }, installed)).toEqual([tool]);
    expect(isMcpServer(tool)).toBe(true);
    expect(isMcpServer(skill)).toBe(false);
  });
  it("combines filters without changing the catalog", () => {
    expect(
      matchingPackages(
        packages,
        { installed: true, team: "analysis", restricted: true },
        installed,
      ),
    ).toEqual([skill]);
    expect(matchingPackages(packages, { installed: true, team: "official" }, installed)).toEqual(
      [],
    );
    expect(matchingPackages(packages, {}, installed)).toEqual([skill, tool]);
    expect(matchingPackages(packages, { sort: "name" }, installed)).toEqual([tool, skill]);
    expect(matchingPackages(packages, { sort: "newest" }, installed)).toEqual([tool, skill]);
    expect(packages).toEqual([tool, skill]);
  });
  it("ignores invalid URL values", () => {
    expect(catalogSearch({ sort: "unknown", installed: "false", q: 123 })).toEqual({});
  });
});

describe("first visit", () => {
  it("needs a reported app before offering direct install", () => {
    expect(hasApps(undefined)).toBe(false);
    expect(hasApps({ app: null })).toBe(false);
    expect(hasApps({ app: { agents: [] } })).toBe(false);
    expect(hasApps({ app: { agents: ["cursor"] } })).toBe(false);
    expect(hasApps({ app: { agents: ["cursor"], version: "2.0.0" } })).toBe(false);
    expect(hasApps({ app: { agents: ["cursor"], version: "2.1.0" } })).toBe(true);
    expect(hasApps({ app: { agents: ["cursor"], version: "2.10.0" } })).toBe(true);
  });
  it("reads the server release manifest, including an unpublished platform", () => {
    const release = {
      version: "2.1.0",
      platforms: [
        { id: "windows", file: "releases/2/setup.exe" },
        { id: "linux", file: null },
      ],
    };
    expect(downloadPath(release, "windows")).toBe("/downloads/releases/2/setup.exe");
    expect(downloadPath(release, "linux")).toBeUndefined();
    expect(downloadPath({ ...release, version: "2.0.0" }, "windows")).toBeUndefined();
    expect(downloadPath(null, "windows")).toBeUndefined();
  });
});
