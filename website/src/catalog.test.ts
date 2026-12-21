import { afterEach, describe, expect, it, vi } from "vite-plus/test";

import { canManageNamespace, fetchPackageFile, loadSearchPages } from "#api/client.ts";
import type { CatalogPackage } from "#api/client.ts";
import {
  catalogResults,
  catalogSearch,
  formatComposition,
  hasSkill,
  isMcpServer,
  isMixedPackage,
  qualityTierOf,
} from "#catalog.ts";
import type { Search } from "#catalog.ts";
import { shouldShowPublisher } from "#components/package-card.tsx";
import {
  allInstalledIds,
  downloadPath,
  hasApps,
  installedOnPrimaryDevice,
  primaryDevice,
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
const browse = (from: readonly CatalogPackage[], search: Search) =>
  catalogResults({ packages: from, search, kind: "all", installed }).results;

describe("plugin discovery", () => {
  it("keeps hidden plugins out of cached results and their counts", () => {
    const result = catalogResults({
      installed,
      kind: "all",
      packages,
      hidden: new Set([tool.id]),
      search: { q: "jira" },
      found: {
        query: "jira",
        mode: "explicit",
        total: 1,
        countsByKind: { all: 1, mcp: 1, skill: 0 },
        results: [{ package: tool, reason: "name", score: 1 }],
      },
    });
    expect(result.results).toEqual([]);
    expect(result.tabCounts).toEqual({ all: 0, mcp: 0, skill: 0 });
  });
  it("filters by quality tier and resolves tier fallbacks", () => {
    const allThree = [communitySkill, skill, tool];
    expect(browse(allThree, { tier: "official" })).toEqual([tool]);
    expect(browse(allThree, { tier: "team" })).toEqual([skill]);
    expect(browse(allThree, { tier: "community" })).toEqual([communitySkill]);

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
    expect(browse(packages, { installed: true, team: "analysis", restricted: true })).toEqual([
      skill,
    ]);
    expect(browse(packages, { installed: true, team: "official" })).toEqual([]);
    expect(browse(packages, {})).toEqual([skill, tool]);
    expect(browse(packages, { sort: "name" })).toEqual([tool, skill]);
    expect(browse(packages, { sort: "newest" })).toEqual([tool, skill]);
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
    const { results, tabCounts } = catalogResults({
      packages,
      search: { q: "warehouse", installed: true },
      kind: "skill",
      installed,
      found: serverData,
    });
    expect(results).toEqual([skill]);
    expect(tabCounts).toEqual({ all: 1, skill: 1, mcp: 0 });
  });

  it("shows a search exactly as the marketplace ranked it", () => {
    const search = { q: "warehouse" };
    const pending = catalogResults({ packages, search, kind: "all", installed });
    expect(pending.results).toEqual([]);
    const found = {
      query: "warehouse",
      mode: "explicit",
      total: 2,
      results: [tool, skill].map((pkg) => ({ package: pkg, score: 1, reason: "Match" })),
    };
    const all = catalogResults({ packages, search, kind: "all", installed, found });
    expect(all.results).toEqual([tool, skill]);
    expect(all.tabCounts).toEqual({ all: 2, skill: 1, mcp: 1 });
    const skills = catalogResults({ packages, search, kind: "skill", installed, found });
    expect(skills.results).toEqual([skill]);
    expect(skills.tabCounts).toEqual(all.tabCounts);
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
  it("needs a reported agent before offering direct install", () => {
    expect(hasApps(undefined)).toBe(false);
    expect(hasApps({ devices: [] })).toBe(false);
    const reported = (version: string, agents: string[]) =>
      hasApps({
        devices: [{ device: "contoso-vdi", environment: "windows-vdi", agents, version }],
      });
    expect(reported("3.0.0", [])).toBe(false);
    expect(reported("2.0.0", ["cursor"])).toBe(false);
    expect(reported("2.3.7", ["cursor"])).toBe(false);
    expect(reported("3.0.0", ["cursor"])).toBe(true);
    expect(reported("10.1.0", ["cursor"])).toBe(true);
  });

  it("resolves primary device installs", () => {
    const multiDeviceMe = {
      devices: [
        {
          device: "CONTOSO-PC:wsl",
          environment: "wsl",
          version: "3.0.0",
          agents: ["claude-code"],
          installed: ["contoso-user/notes"],
        },
        {
          device: "CONTOSO-PC:windows",
          environment: "windows-vdi",
          version: "3.0.0",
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
      version: "3.0.0",
      platforms: [
        { id: "windows", file: "releases/2/setup.exe" },
        { id: "linux", file: null },
      ],
    };
    expect(downloadPath(release, "windows")).toBe("/downloads/releases/2/setup.exe");
    expect(downloadPath(release, "linux")).toBeUndefined();
    expect(downloadPath({ ...release, version: "2.3.7" }, "windows")).toBeUndefined();
    expect(downloadPath(null, "windows")).toBeUndefined();
  });

  it("prefers helper devices with connected agents over empty-agent devices", () => {
    const me = {
      devices: [
        {
          device: "PC:windows",
          environment: "windows",
          version: "3.0.0",
          agents: [],
          setup: { detected: [], repair: [], packages: {} },
          installed: [],
        },
        {
          device: "PC:wsl:ubuntu",
          environment: "wsl",
          version: "3.0.0",
          agents: ["claude-code"],
          installed: ["official/tickets"],
        },
      ],
    };
    expect(primaryDevice(me, "windows")?.device).toBe("PC:wsl:ubuntu");
    expect([...installedOnPrimaryDevice(me, "windows")]).toEqual(["official/tickets"]);
  });
});

describe("regression coverage", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("excludes deprecated packages while browsing and in search results", () => {
    const oldPkg: CatalogPackage = {
      ...skill,
      id: "analysis/old",
      packageId: "old",
      name: "Old SQL",
      deprecated: { message: "Use analysis/review instead", replacedBy: "analysis/review" },
    };
    const local = catalogResults({
      packages: [skill, oldPkg],
      search: {},
      kind: "all",
      installed,
    });
    expect(local.results).toEqual([skill]);
    expect(local.tabCounts).toEqual({ all: 1, skill: 1, mcp: 0 });
  });

  it("includes mixed skill+MCP packages in both Skills and MCP tabs", () => {
    const mixed: CatalogPackage = {
      ...skill,
      id: "analysis/hybrid",
      packageId: "hybrid",
      name: "Hybrid SQL",
      kind: "mixed",
      components: [{ kind: "skill", name: "sql-review" }],
      mcpServers: [
        {
          name: "warehouse",
          transport: "streamable-http",
          env: [],
        },
      ],
    };
    expect(hasSkill(mixed)).toBe(true);
    expect(isMcpServer(mixed)).toBe(true);
    expect(isMixedPackage(mixed)).toBe(true);
    const skillTab = catalogResults({
      packages: [mixed],
      search: {},
      kind: "skill",
      installed,
    });
    const mcpTab = catalogResults({
      packages: [mixed],
      search: {},
      kind: "mcp",
      installed,
    });
    expect(skillTab.results).toEqual([mixed]);
    expect(mcpTab.results).toEqual([mixed]);
    expect(skillTab.tabCounts).toEqual({ all: 1, skill: 1, mcp: 1 });
  });

  it("distinguishes team owners from non-owner team publishers in canManageNamespace", () => {
    const publisherMe = {
      admin: false,
      namespace: "alice",
      teams: [
        { namespace: "data-team", displayName: "Data", role: "publisher", owner: false },
        { namespace: "ops-team", displayName: "Ops", role: "owner", owner: true },
      ],
    };
    expect(canManageNamespace(publisherMe, "alice")).toBe(true);
    expect(canManageNamespace(publisherMe, "ops-team")).toBe(true);
    expect(canManageNamespace(publisherMe, "data-team")).toBe(false);
    expect(canManageNamespace({ ...publisherMe, admin: true }, "data-team")).toBe(true);
  });

  it("fetches text, JSON, image, and binary attachments safely through fetchPackageFile", async () => {
    vi.stubGlobal(
      "fetch",
      vi
        .fn()
        .mockResolvedValueOnce(
          new Response('{"a":1}', { headers: { "content-type": "application/json" } }),
        )
        .mockResolvedValueOnce(
          new Response(new Uint8Array([137, 80, 78, 71]), {
            headers: { "content-type": "image/png" },
          }),
        )
        .mockResolvedValueOnce(
          new Response(new Uint8Array([0, 97, 115, 109]), {
            headers: {
              "content-type": "application/octet-stream",
              "content-disposition": 'attachment; filename="app.wasm"',
            },
          }),
        ),
    );
    const jsonText = await fetchPackageFile("/v2/test/json");
    expect(typeof jsonText).toBe("string");
    expect(jsonText).toContain('"a": 1');

    const img = await fetchPackageFile("/v2/test/img");
    expect(typeof img === "object" && img.kind).toBe("image");

    const bin = await fetchPackageFile("/v2/test/wasm");
    expect(typeof bin === "object" && bin.kind).toBe("binary");
  });
});
