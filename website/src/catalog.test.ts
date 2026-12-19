import { describe, expect, it } from "vite-plus/test";

import { loadSearchPages } from "#api/client.ts";
import type { CatalogPackage } from "#api/client.ts";
import {
  catalogSearch,
  formatComposition,
  isMcpServer,
  matchingPackages,
  qualityTierOf,
  resolveCatalogResults,
} from "#catalog.ts";
import { shouldShowPublisher } from "#components/package-card.tsx";
import {
  allInstalledIds,
  downloadPath,
  hasApps,
  installedOnPrimaryDevice,
  primaryDevice,
  setupDeepLink,
} from "#components/setup-banner.tsx";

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
  qualityTier: "team",
  teamVerified: true,
};
const tool: CatalogPackage = {
  ...skill,
  id: "official/tickets",
  namespace: "official",
  packageId: "tickets",
  name: "Issue tracker",
  teamName: "Official",
  kind: "mcp",
  description: "Find tickets",
  tags: ["jira"],
  activeUsers: 0,
  publishedAt: "2026-11-01",
  restricted: false,
  qualityTier: "official",
  teamVerified: false,
};
const communitySkill: CatalogPackage = {
  ...skill,
  id: "contoso-user/notes",
  namespace: "contoso-user",
  packageId: "notes",
  name: "Meeting notes",
  teamName: null,
  description: "Summarize standup notes and tickets",
  tags: ["notes"],
  activeUsers: 1,
  publishedAt: "2026-09-01",
  restricted: false,
  qualityTier: "community",
  teamVerified: false,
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

  it("supports stemmed and natural-language ranked matching", () => {
    expect(matchingPackages(packages, { q: "how to check migrations for sql" }, installed)).toEqual(
      [skill],
    );
    expect(
      matchingPackages([communitySkill, tool], { q: "tickets" }, installed).map((p) => p.id),
    ).toEqual([tool.id, communitySkill.id]);
  });

  it("filters by quality tier and resolves tier fallbacks", () => {
    const allThree = [communitySkill, skill, tool];
    expect(matchingPackages(allThree, { tier: "official" }, installed)).toEqual([tool]);
    expect(matchingPackages(allThree, { tier: "team" }, installed)).toEqual([skill]);
    expect(matchingPackages(allThree, { tier: "community" }, installed)).toEqual([communitySkill]);

    expect(qualityTierOf({ namespace: "official", officialOverride: false, teamName: null })).toBe(
      "official",
    );
    expect(
      qualityTierOf({ namespace: "data-team", officialOverride: true, teamName: "Data" }),
    ).toBe("official");
    expect(qualityTierOf({ namespace: "data-team", teamVerified: true, teamName: "Data" })).toBe(
      "team",
    );
    expect(qualityTierOf({ namespace: "contoso-user", teamName: null })).toBe("community");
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

  it("parses valid URL values and ignores invalid ones", () => {
    expect(catalogSearch({ sort: "unknown", installed: "false", q: 123, tier: "gold" })).toEqual(
      {},
    );
    expect(catalogSearch({ tier: "official", q: "jira" })).toEqual({
      tier: "official",
      q: "jira",
    });
  });

  it("formats bundle composition cleanly", () => {
    expect(formatComposition(2, 1)).toBe("2 skills · 1 MCP server");
    expect(formatComposition(1, 0)).toBe("1 skill");
    expect(formatComposition(0, 2)).toBe("2 MCP servers");
    expect(formatComposition(0, 0)).toBe("Empty bundle");
  });

  it("includes later search pages when filtering by kind and installation", async () => {
    const hits = [tool, skill].map((pkg) => ({ package: pkg, score: 1, reason: "Match" }));
    const serverData = await loadSearchPages(
      async (offset) => ({
        query: "warehouse",
        mode: "explicit",
        total: 2,
        countsByKind: { all: 2, skill: 1, mcp: 1 },
        results: hits.slice(offset, offset + 1),
        nextOffset: offset === 0 ? 1 : null,
      }),
      new AbortController().signal,
    );
    const { results, tabCounts } = resolveCatalogResults({
      packages,
      search: { q: "warehouse", installed: true },
      kind: "skill",
      installed,
      serverData,
    });
    expect(results).toEqual([skill]);
    expect(tabCounts).toEqual({ all: 1, skill: 1, mcp: 0 });
  });

  it("keeps search tab counts aligned with server results even when local literal matching disagrees", () => {
    const warehouseMcp: CatalogPackage = {
      ...tool,
      id: "data-team/warehouse-mcp",
      namespace: "data-team",
      packageId: "warehouse-mcp",
      name: "Analytics Warehouse MCP",
      description: "Run warehouse queries",
      tags: ["warehouse"],
      kind: "mcp",
      restricted: true,
    };
    const allCatalog = [skill, tool, warehouseMcp];

    // Server matches `skill` (stemmed/semantic) + `warehouseMcp` for "warehouse",
    // whereas local literal matching would miss `skill`.
    const serverData = {
      query: "warehouse",
      mode: "explicit",
      total: 2,
      countsByKind: { all: 2, skill: 1, mcp: 1 },
      results: [
        { package: warehouseMcp, score: 10, reason: "Verified for your team" },
        { package: skill, score: 6, reason: "Matches your search" },
      ],
    };

    const allTab = resolveCatalogResults({
      packages: allCatalog,
      search: { q: "warehouse" },
      kind: "all",
      installed,
      serverData,
    });
    expect(allTab.source).toBe("server");
    expect(allTab.results.map((p) => p.id)).toEqual([warehouseMcp.id, skill.id]);
    expect(allTab.tabCounts).toEqual({ all: 2, skill: 1, mcp: 1 });

    const skillTab = resolveCatalogResults({
      packages: allCatalog,
      search: { q: "warehouse" },
      kind: "skill",
      installed,
      serverData,
    });
    expect(skillTab.results.map((p) => p.id)).toEqual([skill.id]);
    expect(skillTab.tabCounts).toEqual({ all: 2, skill: 1, mcp: 1 });

    // Client-side `installed` filter recomputes all tab counts from the filtered server set.
    const installedFiltered = resolveCatalogResults({
      packages: allCatalog,
      search: { q: "warehouse", installed: true },
      kind: "all",
      installed,
      serverData,
    });
    expect(installedFiltered.results.map((p) => p.id)).toEqual([skill.id]);
    expect(installedFiltered.tabCounts).toEqual({ all: 1, skill: 1, mcp: 0 });

    // During offline/loading fallback (no serverData), every tab uses local matching consistently.
    const fallback = resolveCatalogResults({
      packages: allCatalog,
      search: { q: "warehouse" },
      kind: "skill",
      installed,
      serverData: undefined,
    });
    expect(fallback.source).toBe("local");
    expect(fallback.results).toEqual([]);
    expect(fallback.tabCounts).toEqual({ all: 1, skill: 0, mcp: 1 });
  });

  it("suppresses duplicate Official publisher labels while preserving team publishers", () => {
    expect(shouldShowPublisher(tool, "official")).toBe(false);
    expect(
      shouldShowPublisher(
        { namespace: "official", teamName: null, publisher: { account: "official" } },
        "official",
      ),
    ).toBe(false);
    // Admin-promoted team package keeps its team publisher name.
    expect(shouldShowPublisher(skill, "official")).toBe(true);
    expect(shouldShowPublisher(skill, "team")).toBe(true);
    expect(shouldShowPublisher(communitySkill, "community")).toBe(true);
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
    expect(
      hasApps({
        app: null,
        devices: [
          {
            device: "contoso-vdi",
            environment: "windows-vdi",
            agents: ["cursor"],
            version: "2.2.0",
          },
        ],
      }),
    ).toBe(true);
  });

  it("preserves install intent with target kind in setup deep links and resolves primary device installs", () => {
    expect(setupDeepLink()).toBe("agent-plugins://setup");
    expect(setupDeepLink("official/tickets")).toBe(
      "agent-plugins://setup?install=official%2Ftickets&kind=package",
    );
    expect(setupDeepLink("official/onboarding", "bundle")).toBe(
      "agent-plugins://setup?install=official%2Fonboarding&kind=bundle",
    );
    const multiDeviceMe = {
      app: { installed: ["official/tickets"] },
      devices: [
        {
          device: "CONTOSO-PC:wsl",
          environment: "wsl",
          version: "2.1.0",
          agents: ["claude-code"],
          installed: ["contoso-user/notes"],
        },
        {
          device: "CONTOSO-PC:windows",
          environment: "windows-vdi",
          version: "2.1.0",
          agents: ["cursor"],
          installed: ["official/tickets", "analysis/review"],
        },
      ],
    };
    const ids = allInstalledIds(multiDeviceMe);
    expect([...ids].toSorted()).toEqual([
      "analysis/review",
      "contoso-user/notes",
      "official/tickets",
    ]);
    expect(primaryDevice(multiDeviceMe, "windows")?.device).toBe("CONTOSO-PC:windows");
    expect([...installedOnPrimaryDevice(multiDeviceMe, "windows")].toSorted()).toEqual([
      "analysis/review",
      "official/tickets",
    ]);
    expect(primaryDevice(multiDeviceMe, "linux")?.device).toBe("CONTOSO-PC:wsl");
    expect([...installedOnPrimaryDevice(multiDeviceMe, "linux")]).toEqual(["contoso-user/notes"]);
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
