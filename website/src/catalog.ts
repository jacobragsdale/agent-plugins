import type {
  CatalogPackage,
  QualityTier,
  SearchCountsByKind,
  SearchResponse,
} from "#api/client.ts";

export type { QualityTier };

export type Kind = "all" | "skill" | "mcp";
export const categories = [
  { id: "all", label: "All plugins", to: "/explore" },
  { id: "skill", label: "Skills", to: "/skills" },
  { id: "mcp", label: "MCP servers", to: "/mcp" },
] as const;

export const QUALITY_TIERS: readonly { readonly id: QualityTier; readonly label: string }[] = [
  { id: "official", label: "Official" },
  { id: "team", label: "Team" },
  { id: "community", label: "Community" },
];

export interface Search {
  readonly q?: string | undefined;
  readonly team?: string | undefined;
  readonly tier?: QualityTier | undefined;
  readonly installed?: boolean | undefined;
  readonly restricted?: boolean | undefined;
  readonly sort?: "newest" | "name" | undefined;
}

export function catalogSearch(raw: Record<string, unknown>): Search {
  const { q, team, tier, installed, restricted, sort } = raw;
  return {
    q: typeof q === "string" ? q : undefined,
    team: typeof team === "string" ? team : undefined,
    tier: tier === "official" || tier === "team" || tier === "community" ? tier : undefined,
    installed: installed === true || undefined,
    restricted: restricted === true || undefined,
    sort: sort === "name" || sort === "newest" ? sort : undefined,
  };
}

export function isMcpServer(pkg: Pick<CatalogPackage, "kind" | "mcpServers">): boolean {
  return pkg.kind === "mcp" || pkg.kind === "mixed" || pkg.mcpServers.length > 0;
}

export function hasSkill(pkg: Pick<CatalogPackage, "kind" | "components" | "mcpServers">): boolean {
  return (
    pkg.kind === "skill" ||
    pkg.kind === "mixed" ||
    pkg.components.some((c) => c.kind === "skill") ||
    !isMcpServer(pkg)
  );
}

export function isMixedPackage(
  pkg: Pick<CatalogPackage, "kind" | "components" | "mcpServers">,
): boolean {
  return isMcpServer(pkg) && hasSkill(pkg);
}

export function publisher(
  pkg: Pick<CatalogPackage, "teamName" | "publisher" | "namespace">,
): string {
  return pkg.teamName ?? pkg.publisher?.displayName ?? pkg.namespace;
}

export function qualityTierOf(
  pkg: Pick<
    CatalogPackage,
    "qualityTier" | "officialOverride" | "namespace" | "teamName" | "teamVerified"
  >,
): QualityTier {
  if (
    pkg.qualityTier === "official" ||
    pkg.qualityTier === "team" ||
    pkg.qualityTier === "community"
  ) {
    return pkg.qualityTier;
  }
  if (pkg.officialOverride || pkg.namespace === "official") return "official";
  if (pkg.teamVerified || Boolean(pkg.teamName)) return "team";
  return "community";
}

export function formatComposition(skills: number, mcpServers: number): string {
  const parts: string[] = [];
  if (skills > 0) parts.push(`${String(skills)} ${skills === 1 ? "skill" : "skills"}`);
  if (mcpServers > 0) {
    parts.push(`${String(mcpServers)} ${mcpServers === 1 ? "MCP server" : "MCP servers"}`);
  }
  return parts.length > 0 ? parts.join(" · ") : "Empty bundle";
}

function publishedTimestamp(pkg: CatalogPackage): number {
  const parsed = Date.parse(pkg.publishedAt ?? "");
  return Number.isNaN(parsed) ? 0 : parsed;
}

function compareByNewest(a: CatalogPackage, b: CatalogPackage): number {
  const diff = publishedTimestamp(b) - publishedTimestamp(a);
  return diff !== 0 ? diff : a.name.localeCompare(b.name);
}

/**
 * The plugins one tab shows, and how many each tab would. The marketplace
 * ranks a search; browsing without one filters the catalog here.
 */
export function catalogResults({
  packages,
  search,
  kind,
  installed,
  found,
  hidden,
}: {
  readonly packages: readonly CatalogPackage[];
  readonly search: Search;
  readonly kind: Kind;
  readonly installed: ReadonlySet<string>;
  /** The marketplace's answer to `search.q`, once it is here. */
  readonly found?: SearchResponse | undefined;
  readonly hidden?: ReadonlySet<string> | undefined;
}): { readonly results: readonly CatalogPackage[]; readonly tabCounts: SearchCountsByKind } {
  const query = (search.q ?? "").trim();
  const candidates = query ? (found?.results ?? []).map((hit) => hit.package) : packages;
  const matches = candidates.filter(
    (pkg) =>
      !pkg.deprecated &&
      !hidden?.has(pkg.id) &&
      (!search.team || pkg.namespace === search.team) &&
      (!search.tier || qualityTierOf(pkg) === search.tier) &&
      (!search.installed || installed.has(pkg.id)) &&
      (!search.restricted || pkg.restricted),
  );
  const byName = (a: CatalogPackage, b: CatalogPackage) => a.name.localeCompare(b.name);
  if (search.sort === "name") matches.sort(byName);
  else if (search.sort === "newest") matches.sort(compareByNewest);
  else if (!query)
    matches.sort(
      (a, b) => b.activeUsers - a.activeUsers || b.installs - a.installs || byName(a, b),
    );
  const groups = {
    all: matches,
    skill: matches.filter(hasSkill),
    mcp: matches.filter(isMcpServer),
  };
  return {
    results: groups[kind],
    tabCounts: {
      all: groups.all.length,
      skill: groups.skill.length,
      mcp: groups.mcp.length,
    },
  };
}
