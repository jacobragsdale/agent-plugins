import type {
  CatalogPackage,
  MatchedTerm,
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

export function hasSkill(
  pkg: Pick<CatalogPackage, "kind" | "components" | "mcpServers">,
): boolean {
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

const STOP_WORDS = new Set([
  "a",
  "an",
  "and",
  "are",
  "do",
  "for",
  "how",
  "i",
  "in",
  "is",
  "my",
  "of",
  "on",
  "or",
  "our",
  "the",
  "to",
  "with",
]);

const TIER_WEIGHT: Readonly<Record<QualityTier, number>> = {
  official: 3,
  team: 2,
  community: 1,
};

function stemToken(word: string): string {
  if (word.length > 5 && word.endsWith("ing")) return word.slice(0, -3);
  if (word.length > 4 && word.endsWith("ies")) return `${word.slice(0, -3)}y`;
  if (word.length > 4 && word.endsWith("es")) return word.slice(0, -2);
  if (word.length > 4 && word.endsWith("ed")) return word.slice(0, -2);
  if (word.length > 3 && word.endsWith("s") && !word.endsWith("ss")) return word.slice(0, -1);
  return word;
}

function queryTokens(query: string): string[] {
  const raw = query
    .toLowerCase()
    .split(/[\s/._-]+/u)
    .filter(Boolean);
  const meaningful = raw.filter((word) => !STOP_WORDS.has(word));
  return meaningful.length > 0 ? meaningful : raw;
}

function scorePackage(pkg: CatalogPackage, tokens: readonly string[]): number {
  if (tokens.length === 0) return 0;
  const primary = [
    pkg.id,
    pkg.name,
    ...pkg.tags,
    ...(pkg.aliases ?? []),
    ...(pkg.capabilities ?? []),
    ...(pkg.systems ?? []),
  ]
    .join(" ")
    .toLowerCase();
  const secondary = [
    pkg.summary ?? "",
    pkg.description,
    publisher(pkg),
    pkg.namespace,
    ...(pkg.roles ?? []),
    ...pkg.components.map((c) => `${c.name} ${c.summary ?? ""} ${c.description ?? ""}`),
    ...pkg.mcpServers.map((s) => s.name),
    ...(isMcpServer(pkg) ? ["mcp servers"] : []),
    ...(hasSkill(pkg) ? ["skills"] : []),
  ]
    .join(" ")
    .toLowerCase();

  let score = 0;
  let matched = 0;
  for (const token of tokens) {
    const stem = stemToken(token);
    if (primary.includes(token)) {
      score += 10;
      matched += 1;
    } else if (stem !== token && primary.includes(stem)) {
      score += 7;
      matched += 1;
    } else if (secondary.includes(token)) {
      score += 5;
      matched += 1;
    } else if (stem !== token && secondary.includes(stem)) {
      score += 3;
      matched += 1;
    }
  }
  if (matched === 0) return 0;
  score += matched * 8;
  if (matched === tokens.length) score += 12;
  score += TIER_WEIGHT[qualityTierOf(pkg)] * 2;
  return score;
}

export function matchingPackages(
  packages: readonly CatalogPackage[],
  search: Search,
  installed: ReadonlySet<string>,
): CatalogPackage[] {
  const tokens = queryTokens(search.q ?? "");
  const scored: { readonly pkg: CatalogPackage; readonly score: number }[] = [];

  for (const pkg of packages) {
    if (pkg.deprecated) continue;
    if (search.team && pkg.namespace !== search.team) continue;
    if (search.tier && qualityTierOf(pkg) !== search.tier) continue;
    if (search.installed && !installed.has(pkg.id)) continue;
    if (search.restricted && !pkg.restricted) continue;
    if (tokens.length > 0) {
      const score = scorePackage(pkg, tokens);
      if (score <= 0) continue;
      scored.push({ pkg, score });
    } else {
      scored.push({ pkg, score: 0 });
    }
  }

  return scored
    .sort((a, b) => {
      const byName = a.pkg.name.localeCompare(b.pkg.name);
      if (search.sort === "name") return byName;
      if (search.sort === "newest") {
        return (
          (Date.parse(b.pkg.publishedAt ?? "") || 0) - (Date.parse(a.pkg.publishedAt ?? "") || 0) ||
          byName
        );
      }
      if (tokens.length > 0 && b.score !== a.score) return b.score - a.score;
      return b.pkg.activeUsers - a.pkg.activeUsers || b.pkg.installs - a.pkg.installs || byName;
    })
    .map((entry) => entry.pkg);
}

function publishedTimestamp(pkg: CatalogPackage): number {
  const parsed = Date.parse(pkg.publishedAt ?? "");
  return Number.isNaN(parsed) ? 0 : parsed;
}

function compareByNewest(a: CatalogPackage, b: CatalogPackage): number {
  const diff = publishedTimestamp(b) - publishedTimestamp(a);
  return diff !== 0 ? diff : a.name.localeCompare(b.name);
}

export interface ResolvedCatalogResults {
  readonly results: readonly CatalogPackage[];
  readonly tabCounts: SearchCountsByKind;
  readonly reasonById: ReadonlyMap<string, string>;
  readonly matchedTermsById: ReadonlyMap<string, readonly MatchedTerm[]>;
  readonly source: "server" | "local";
}

export function resolveCatalogResults({
  packages,
  search,
  kind,
  installed,
  serverData,
  hidden,
}: {
  readonly hidden?: ReadonlySet<string>;
  readonly packages: readonly CatalogPackage[];
  readonly search: Search;
  readonly kind: Kind;
  readonly installed: ReadonlySet<string>;
  readonly serverData?: SearchResponse | undefined;
}): ResolvedCatalogResults {
  const trimmedQuery = (search.q ?? "").trim();
  const useServer =
    trimmedQuery.length > 0 &&
    Boolean(serverData) &&
    serverData?.query.trim().toLowerCase() === trimmedQuery.toLowerCase();

  if (useServer && serverData) {
    const reasonById = new Map<string, string>();
    const matchedTermsById = new Map<string, readonly MatchedTerm[]>();
    const filtered = serverData.results
      .filter(({ package: pkg }) => {
        if (pkg.deprecated) return false;
        if (hidden?.has(pkg.id)) return false;
        if (search.installed && !installed.has(pkg.id)) return false;
        if (search.restricted && !pkg.restricted) return false;
        return true;
      })
      .map(({ package: pkg, reason, matchedTerms }) => {
        if (reason) reasonById.set(pkg.id, reason);
        if (matchedTerms && matchedTerms.length > 0) matchedTermsById.set(pkg.id, matchedTerms);
        return pkg;
      });

    const serverGroups = {
      all: filtered,
      skill: filtered.filter(hasSkill),
      mcp: filtered.filter(isMcpServer),
    };

    const active = serverGroups[kind];
    const results =
      search.sort === "name"
        ? [...active].sort((a, b) => a.name.localeCompare(b.name))
        : search.sort === "newest"
          ? [...active].sort(compareByNewest)
          : active;

    const hasClientToggle = Boolean(search.installed || search.restricted || hidden?.size);
    const tabCounts: SearchCountsByKind =
      !hasClientToggle && serverData.countsByKind
        ? serverData.countsByKind
        : {
            all: serverGroups.all.length,
            skill: serverGroups.skill.length,
            mcp: serverGroups.mcp.length,
          };

    return {
      results,
      tabCounts,
      reasonById,
      matchedTermsById,
      source: "server",
    };
  }

  const localAll = matchingPackages(packages, search, installed).filter(
    (pkg) => !hidden?.has(pkg.id),
  );
  const localGroups = {
    all: localAll,
    skill: localAll.filter(hasSkill),
    mcp: localAll.filter(isMcpServer),
  };

  return {
    results: localGroups[kind],
    tabCounts: {
      all: localGroups.all.length,
      skill: localGroups.skill.length,
      mcp: localGroups.mcp.length,
    },
    reasonById: new Map(),
    matchedTermsById: new Map(),
    source: "local",
  };
}
