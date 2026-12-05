import type { CatalogBundle, CatalogPackage } from "./api";
import { catalogSchema } from "./api";
import {
  byline,
  catalogParams,
  compositionText,
  countComposition,
  kindLabel,
  laneOf,
  parseCatalogQuery,
  recommended,
  replacementFor,
  repoFolderUrl,
  searchBundles,
  searchPackages,
  tagFacets,
  teamFacets,
  transportsOf
} from "./catalog";

/** A catalog response as the contract pins it, parsed like the portal parses it. */
const fixture = catalogSchema.parse({
  generatedAt: "2026-12-05T00:00:00Z",
  packages: [
    {
      id: "data-team/warehouse",
      namespace: "data-team",
      packageId: "warehouse",
      kind: "mixed",
      name: "Warehouse",
      description: "Query the sales warehouse.",
      version: "1.2.0",
      archiveDigest: "a".repeat(64),
      archiveUrl: "/api/v2/packages/data-team/warehouse/versions/1.2.0/archive",
      tags: ["data", "sql"],
      publisher: { account: "CORP\\ada", displayName: "Ada Lovelace" },
      teamName: "Data Team",
      components: [
        { kind: "skill", name: "query", description: "Write queries.", transport: null },
        { kind: "mcp", name: "warehouse", description: null, transport: "streamable-http" }
      ],
      mcpServers: [
        { name: "warehouse", transport: "streamable-http", url: "https://mcp.contoso.internal/warehouse", command: null, args: [], auth: "negotiate", runtime: null, headerNames: [], env: [] }
      ],
      trustTier: "internal-remote",
      provenance: { sourceRepoUrl: "https://git.contoso.internal/data/skills", sourceBranch: "main", sourcePath: "warehouse", sourceCommit: "abc", managedByGit: true },
      deprecated: null,
      installs: 40,
      activeUsers: 12,
      publishedAt: "2026-12-01T10:00:00Z",
      restricted: false,
      sharedWithYou: false,
      aFieldFromANewerServer: true
    },
    {
      id: "data-team/old-warehouse",
      namespace: "data-team",
      packageId: "old-warehouse",
      kind: "mcp",
      name: "Old warehouse",
      description: "The previous warehouse server.",
      version: "3.0.0",
      archiveDigest: "b".repeat(64),
      archiveUrl: "/api/v2/packages/data-team/old-warehouse/versions/3.0.0/archive",
      tags: ["data"],
      publisher: { account: "CORP\\ada", displayName: "Ada Lovelace" },
      teamName: "Data Team",
      components: [{ kind: "mcp", name: "old", description: null, transport: "stdio" }],
      mcpServers: [{ name: "old", transport: "stdio", url: null, command: "uvx", args: ["old-warehouse"], auth: null, runtime: "uv", headerNames: [], env: [] }],
      trustTier: "local",
      provenance: null,
      deprecated: { replacedBy: "data-team/warehouse", message: "Use the hosted server." },
      installs: 90,
      activeUsers: 50,
      publishedAt: "2026-01-01T10:00:00Z",
      restricted: false,
      sharedWithYou: false
    },
    {
      id: "jane/standup",
      namespace: "jane",
      packageId: "standup",
      kind: "skill",
      name: "Standup notes",
      description: "Turns rough notes into a standup update.",
      version: "1.0.0",
      archiveDigest: "c".repeat(64),
      archiveUrl: "/api/v2/packages/jane/standup/versions/1.0.0/archive",
      tags: ["writing"],
      publisher: { account: "CORP\\jane", displayName: "Jane Doe" },
      teamName: null,
      components: [{ kind: "skill", name: "standup", description: null, transport: null }],
      mcpServers: [],
      trustTier: null,
      provenance: null,
      deprecated: null,
      installs: 5,
      activeUsers: 3,
      publishedAt: "2026-12-04T10:00:00Z",
      restricted: true,
      sharedWithYou: true
    },
    {
      id: "official/tickets",
      namespace: "official",
      packageId: "tickets",
      kind: "mcp",
      name: "Tickets",
      description: "Open and search tickets.",
      version: "2.0.0",
      archiveDigest: "d".repeat(64),
      archiveUrl: "/api/v2/packages/official/tickets/versions/2.0.0/archive",
      tags: ["support"],
      publisher: { account: "CORP\\it", displayName: "IT" },
      teamName: null,
      components: [{ kind: "mcp", name: "tickets", description: null, transport: "sse" }],
      mcpServers: [{ name: "tickets", transport: "sse", url: "https://tickets.example.com/sse", command: null, args: [], auth: "none", runtime: null, headerNames: ["X-API-Key"], env: [] }],
      trustTier: "external-remote",
      provenance: null,
      deprecated: null,
      installs: 20,
      activeUsers: 8,
      publishedAt: "2026-11-01T10:00:00Z",
      restricted: false,
      sharedWithYou: false
    }
  ],
  bundles: [
    {
      id: "data-team/starter",
      namespace: "data-team",
      bundleId: "starter",
      name: "Data starter kit",
      description: "Everything a new analyst needs.",
      members: ["data-team/warehouse", "official/tickets"],
      composition: { skills: 1, mcpServers: 2 },
      restricted: false,
      sharedWithYou: false,
      updatedAt: "2026-12-02T00:00:00Z"
    }
  ],
  starterKits: [{ namespace: "data-team", teamName: "Data Team", bundle: "data-team/starter" }],
  onboardingBundle: "official/onboarding",
  revoked: []
});

const packages: readonly CatalogPackage[] = fixture.packages;
const bundles: readonly CatalogBundle[] = fixture.bundles;
const ids = (found: readonly CatalogPackage[]): string[] => found.map((item) => item.id);

describe("catalogSchema", () => {
  it("parses the contract's shape and ignores fields a newer server adds", () => {
    expect(fixture.packages).toHaveLength(4);
    expect(fixture.starterKits[0]?.bundle).toBe("data-team/starter");
  });
});

describe("parseCatalogQuery", () => {
  it("falls back to the defaults", () => {
    expect(parseCatalogQuery({ transport: "carrier-pigeon", sort: "random", tag: "" })).toEqual({
      q: "",
      transport: null,
      tag: null,
      team: null,
      sort: "popular",
      installed: false,
      deprecated: false
    });
  });

  it("round-trips through the query string", () => {
    const query = parseCatalogQuery({ q: "sales", transport: "stdio", tag: "data", team: "data-team", sort: "updated", installed: "true", deprecated: "true" });
    const params = Object.fromEntries(Object.entries(catalogParams(query)).filter((entry): entry is [string, string] => entry[1] !== null));
    expect(parseCatalogQuery(params)).toEqual(query);
    expect(catalogParams(parseCatalogQuery({}))).toEqual({ q: null, transport: null, tag: null, team: null, sort: null, installed: null, deprecated: null });
  });
});

describe("searchPackages", () => {
  const query = parseCatalogQuery({});

  it("puts mixed packages in both sections, by kind", () => {
    expect(ids(searchPackages(packages, "skill", query))).toEqual(["data-team/warehouse", "jane/standup"]);
    expect(ids(searchPackages(packages, "mcp", query))).toEqual(["data-team/warehouse", "official/tickets"]);
  });

  it("hides deprecated packages unless asked", () => {
    expect(ids(searchPackages(packages, "mcp", query))).not.toContain("data-team/old-warehouse");
    expect(ids(searchPackages(packages, "mcp", { ...query, deprecated: true }))).toContain("data-team/old-warehouse");
  });

  it("filters by transport, tag, and team", () => {
    expect(ids(searchPackages(packages, "mcp", { ...query, transport: "sse" }))).toEqual(["official/tickets"]);
    expect(ids(searchPackages(packages, "mcp", { ...query, transport: "stdio", deprecated: true }))).toEqual(["data-team/old-warehouse"]);
    expect(ids(searchPackages(packages, "skill", { ...query, tag: "writing" }))).toEqual(["jane/standup"]);
    expect(ids(searchPackages(packages, "skill", { ...query, team: "data-team" }))).toEqual(["data-team/warehouse"]);
  });

  it("searches names, tags, team names, publishers, components, and transports", () => {
    expect(ids(searchPackages(packages, "skill", { ...query, q: "data team" }))).toEqual(["data-team/warehouse"]);
    expect(ids(searchPackages(packages, "skill", { ...query, q: "jane" }))).toEqual(["jane/standup"]);
    expect(ids(searchPackages(packages, "mcp", { ...query, q: "STREAMABLE-HTTP" }))).toEqual(["data-team/warehouse"]);
    expect(ids(searchPackages(packages, "mcp", { ...query, q: "support" }))).toEqual(["official/tickets"]);
    expect(ids(searchPackages(packages, "skill", { ...query, q: "query" }))).toEqual(["data-team/warehouse"]);
  });

  it("keeps only what the app reports installed", () => {
    expect(ids(searchPackages(packages, "skill", { ...query, installed: true }, ["jane/standup"]))).toEqual(["jane/standup"]);
    expect(searchPackages(packages, "skill", { ...query, installed: true }, null)).toEqual([]);
  });

  it("sorts by active users, then name; or by date; or by name", () => {
    expect(ids(searchPackages(packages, "mcp", query))).toEqual(["data-team/warehouse", "official/tickets"]);
    expect(ids(searchPackages(packages, "mcp", { ...query, sort: "updated" }))).toEqual(["data-team/warehouse", "official/tickets"]);
    expect(ids(searchPackages(packages, "mcp", { ...query, sort: "name" }))).toEqual(["official/tickets", "data-team/warehouse"]);
  });
});

describe("searchBundles", () => {
  it("matches names, teams, and members", () => {
    expect(searchBundles(bundles, "starter")).toHaveLength(1);
    expect(searchBundles(bundles, "official/tickets")).toHaveLength(1);
    expect(searchBundles(bundles, "nothing like it")).toHaveLength(0);
  });
});

describe("facets", () => {
  it("counts teams and tags in a section", () => {
    expect(teamFacets(packages, "mcp")).toEqual([
      { value: "data-team", label: "Data Team", count: 2 },
      { value: "official", label: "IT", count: 1 }
    ]);
    expect(tagFacets(packages, "skill").map((facet) => facet.value)).toEqual(["data", "sql", "writing"]);
  });
});

describe("compositionText", () => {
  it("says what a bundle holds without listing it", () => {
    expect(compositionText({ skills: 3, mcpServers: 2 })).toBe("3 skills · 2 MCP servers");
    expect(compositionText({ skills: 1, mcpServers: 0 })).toBe("1 skill");
    expect(compositionText({ skills: 0, mcpServers: 1 })).toBe("1 MCP server");
    expect(compositionText({ skills: 0, mcpServers: 0 })).toBe("Empty");
  });

  it("counts members' components when the server hasn't yet", () => {
    expect(countComposition(["data-team/warehouse", "official/tickets", "gone/missing"], packages)).toEqual({ skills: 1, mcpServers: 2 });
  });
});

describe("describing a package", () => {
  it("names kinds, lanes, bylines, transports, and replacements", () => {
    const [warehouse, old, standup, tickets] = packages;
    if (warehouse === undefined || old === undefined || standup === undefined || tickets === undefined) {
      throw new Error("fixture");
    }

    expect(kindLabel(warehouse)).toBe("Skill + MCP server");
    expect(kindLabel(standup)).toBe("Skill");
    expect(laneOf(warehouse)).toBe("team");
    expect(laneOf(standup)).toBe("personal");
    expect(laneOf(tickets)).toBe("official");
    expect(byline(warehouse)).toBe("Data Team");
    expect(byline(standup)).toBe("Jane Doe");
    expect(transportsOf(warehouse)).toEqual(["streamable-http"]);
    expect(replacementFor(old, packages)?.id).toBe("data-team/warehouse");
    expect(replacementFor(warehouse, packages)).toBeNull();
  });
});

describe("recommended", () => {
  it("puts the caller's starter kits first, then the onboarding bundle, each once", () => {
    const [starter] = fixture.bundles;
    if (starter === undefined) {
      throw new Error("fixture");
    }

    const onboarding: CatalogBundle = { ...starter, id: "official/onboarding", namespace: "official", bundleId: "onboarding", name: "Getting started" };
    const catalog = { ...fixture, bundles: [...fixture.bundles, onboarding], starterKits: [...fixture.starterKits, ...fixture.starterKits] };
    expect(recommended(catalog).map((kit) => [kit.bundle.id, kit.heading])).toEqual([
      ["data-team/starter", "Recommended for Data Team"],
      ["official/onboarding", "New here? Start with this"]
    ]);
  });

  it("skips bundles the caller can't see", () => {
    expect(recommended({ bundles: [], starterKits: fixture.starterKits, onboardingBundle: "official/onboarding" })).toEqual([]);
  });
});

describe("repoFolderUrl", () => {
  it("links to the folder on GitHub-style hosts", () => {
    expect(repoFolderUrl({ sourceRepoUrl: "https://git.contoso.internal/data/skills.git", sourceBranch: "main", sourcePath: "skills/warehouse/" })).toBe(
      "https://git.contoso.internal/data/skills/tree/main/skills/warehouse"
    );
  });

  it("uses GitLab's and Azure DevOps' own forms", () => {
    expect(repoFolderUrl({ sourceRepoUrl: "https://gitlab.contoso.internal/data/skills", sourceBranch: "main", sourcePath: "mcp" })).toBe(
      "https://gitlab.contoso.internal/data/skills/-/tree/main/mcp"
    );
    expect(repoFolderUrl({ sourceRepoUrl: "https://dev.contoso.internal/org/proj/_git/skills", sourceBranch: "main", sourcePath: "skills/x" })).toBe(
      "https://dev.contoso.internal/org/proj/_git/skills?path=/skills/x&version=GBmain"
    );
  });

  it("falls back to the repository", () => {
    expect(repoFolderUrl({ sourceRepoUrl: "https://git.contoso.internal/data/skills/", sourceBranch: null, sourcePath: null })).toBe("https://git.contoso.internal/data/skills");
    expect(repoFolderUrl({ sourceRepoUrl: null, sourceBranch: "main", sourcePath: "skills/x" })).toBeNull();
  });
});
