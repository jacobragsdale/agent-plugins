import type { CatalogPackage } from "#api/client.ts";

export type Kind = "all" | "skill" | "mcp";
export const categories = [
  { id: "all", label: "All plugins", to: "/" },
  { id: "skill", label: "Skills", to: "/skills" },
  { id: "mcp", label: "MCP servers", to: "/mcp" },
] as const;

export interface Search {
  readonly q?: string | undefined;
  readonly team?: string | undefined;
  readonly installed?: boolean | undefined;
  readonly restricted?: boolean | undefined;
  readonly sort?: "newest" | "name" | undefined;
}

export function catalogSearch(raw: Record<string, unknown>): Search {
  const { q, team, installed, restricted, sort } = raw;
  return {
    q: typeof q === "string" ? q : undefined,
    team: typeof team === "string" ? team : undefined,
    installed: installed === true || undefined,
    restricted: restricted === true || undefined,
    sort: sort === "name" || sort === "newest" ? sort : undefined,
  };
}

export function isMcpServer(pkg: Pick<CatalogPackage, "kind" | "mcpServers">): boolean {
  return pkg.kind === "mcp" || pkg.mcpServers.length > 0;
}

export function publisher(
  pkg: Pick<CatalogPackage, "teamName" | "publisher" | "namespace">,
): string {
  return pkg.teamName ?? pkg.publisher?.displayName ?? pkg.namespace;
}

export function matchingPackages(
  packages: readonly CatalogPackage[],
  search: Search,
  installed: ReadonlySet<string>,
): CatalogPackage[] {
  const words = (search.q ?? "").toLowerCase().split(/\s+/u).filter(Boolean);
  return packages
    .filter((pkg) => {
      if (search.team && pkg.namespace !== search.team) return false;
      if (search.installed && !installed.has(pkg.id)) return false;
      if (search.restricted && !pkg.restricted) return false;
      const text = [
        pkg.id,
        pkg.name,
        pkg.description,
        ...pkg.tags,
        publisher(pkg),
        isMcpServer(pkg) ? "MCP servers" : "skills",
      ]
        .join(" ")
        .toLowerCase();
      return words.every((word) => text.includes(word));
    })
    .sort((a, b) => {
      const byName = a.name.localeCompare(b.name);
      if (search.sort === "name") return byName;
      if (search.sort === "newest")
        return (
          (Date.parse(b.publishedAt ?? "") || 0) - (Date.parse(a.publishedAt ?? "") || 0) || byName
        );
      return b.activeUsers - a.activeUsers || b.installs - a.installs || byName;
    });
}
