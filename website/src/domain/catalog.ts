/* Searching, filtering, faceting, and describing packages and bundles in the V2 catalog. */

import type { CatalogBundle, CatalogPackage, Composition } from "#api/client.ts";

type Section = "skill" | "mcp";
type CatalogSort = "popular" | "updated" | "name";
type Transport = "stdio" | "streamable-http" | "sse";
type Lane = "official" | "team" | "personal";

interface CatalogQuery {
  readonly q: string;
  readonly transport: Transport | null;
  readonly tag: string | null;
  readonly team: string | null;
  readonly sort: CatalogSort;
  readonly installed: boolean;
  readonly deprecated: boolean;
}

interface Facet {
  readonly value: string;
  readonly label: string;
  readonly count: number;
}

const allTransports: readonly Transport[] = ["stdio", "streamable-http", "sse"];
const defaultTagFacetLimit = 12;

function isTransport(value: string | null | undefined): value is Transport {
  return allTransports.some((transport) => transport === value);
}

function inSection(item: CatalogPackage, section: Section): boolean {
  return item.kind === "mixed" || item.kind === section;
}

function transportsOf(item: CatalogPackage): Transport[] {
  const found = new Set<string>([
    ...item.mcpServers.map((server) => server.transport),
    ...item.components.flatMap((component) =>
      component.transport === null ? [] : [component.transport],
    ),
  ]);
  return allTransports.filter((transport) => found.has(transport));
}

function laneOf(item: {
  readonly namespace: string;
  readonly teamName?: string | null | undefined;
}): Lane {
  if (item.namespace === "official") {
    return "official";
  }
  return item.teamName === null || item.teamName === undefined ? "personal" : "team";
}

function byline(item: {
  readonly teamName?: string | null | undefined;
  readonly publisher?: { readonly displayName: string } | undefined;
  readonly namespace: string;
}): string {
  return item.teamName ?? item.publisher?.displayName ?? item.namespace;
}

function words(query: string): string[] {
  return query
    .toLowerCase()
    .split(/\s+/u)
    .filter((word) => word.length > 0);
}

function haystack(item: CatalogPackage): string {
  return [
    item.name,
    item.description,
    item.id,
    item.kind === "mixed" ? "skill mcp" : item.kind,
    ...item.tags,
    item.teamName ?? "",
    item.publisher.displayName,
    item.publisher.account,
    ...item.components.map((component) => component.name),
    ...transportsOf(item),
  ]
    .join(" ")
    .toLowerCase();
}

function comparePackages(left: CatalogPackage, right: CatalogPackage, sort: CatalogSort): number {
  if (sort === "name") {
    return left.name.localeCompare(right.name);
  }
  const diff =
    sort === "updated"
      ? Temporal.Instant.from(right.publishedAt).epochMilliseconds -
        Temporal.Instant.from(left.publishedAt).epochMilliseconds
      : right.activeUsers - left.activeUsers;
  return diff === 0 ? left.name.localeCompare(right.name) : diff;
}

function matchesFacetFilters(
  item: CatalogPackage,
  query: CatalogQuery,
  installed: readonly string[] | null,
): boolean {
  const transportOk = query.transport === null || transportsOf(item).includes(query.transport);
  const tagOk = query.tag === null || item.tags.includes(query.tag);
  const teamOk = query.team === null || item.namespace === query.team;
  const installedOk = !query.installed || (installed ?? []).includes(item.id);
  return transportOk && tagOk && teamOk && installedOk;
}

function searchPackages(options: {
  readonly packages: readonly CatalogPackage[];
  readonly section: Section;
  readonly query: CatalogQuery;
  readonly installed?: readonly string[] | null;
}): CatalogPackage[] {
  const { installed = null, packages, query, section } = options;
  const terms = words(query.q);
  return packages
    .filter(
      (item) =>
        inSection(item, section) &&
        (query.deprecated || item.deprecated === null) &&
        matchesFacetFilters(item, query, installed) &&
        terms.every((term) => haystack(item).includes(term)),
    )
    .toSorted((left, right) => comparePackages(left, right, query.sort));
}

function searchBundles(bundles: readonly CatalogBundle[], query: string): CatalogBundle[] {
  const terms = words(query);
  return bundles.filter((bundle) => {
    const text = [bundle.name, bundle.description, bundle.id, ...bundle.members]
      .join(" ")
      .toLowerCase();
    return terms.every((term) => text.includes(term));
  });
}

function compareFacets(left: Facet, right: Facet): number {
  return right.count === left.count
    ? left.label.localeCompare(right.label)
    : right.count - left.count;
}

function teamFacets(packages: readonly CatalogPackage[], section: Section): Facet[] {
  const counts = new Map<string, Facet>();
  for (const item of packages) {
    if (inSection(item, section)) {
      const prev = counts.get(item.namespace);
      counts.set(item.namespace, {
        count: (prev?.count ?? 0) + 1,
        label: byline(item),
        value: item.namespace,
      });
    }
  }
  return [...counts.values()].toSorted(compareFacets);
}

function tagFacets(
  packages: readonly CatalogPackage[],
  section: Section,
  limit = defaultTagFacetLimit,
): Facet[] {
  const counts = new Map<string, number>();
  for (const item of packages) {
    if (inSection(item, section)) {
      for (const tag of item.tags) {
        counts.set(tag, (counts.get(tag) ?? 0) + 1);
      }
    }
  }
  return [...counts]
    .map(([tag, count]) => ({ count, label: tag, value: tag }))
    .toSorted(compareFacets)
    .slice(0, limit);
}

function plural(count: number, one: string, many: string): string {
  return `${String(count)} ${count === 1 ? one : many}`;
}

function compositionText(composition: Composition): string {
  const parts = [
    composition.skills > 0 ? plural(composition.skills, "skill", "skills") : null,
    composition.mcpServers > 0 ? plural(composition.mcpServers, "MCP server", "MCP servers") : null,
  ].filter((part): part is string => part !== null);
  return parts.length === 0 ? "Empty" : parts.join(" · ");
}

function countComposition(
  members: readonly string[],
  packages: readonly CatalogPackage[],
): Composition {
  let skills = 0;
  let mcpServers = 0;
  for (const id of members) {
    const item = packages.find((candidate) => candidate.id === id);
    skills += item?.components.filter((component) => component.kind === "skill").length ?? 0;
    mcpServers += item?.components.filter((component) => component.kind === "mcp").length ?? 0;
  }
  return { mcpServers, skills };
}

function kindLabel(item: Pick<CatalogPackage, "kind">): string {
  if (item.kind === "skill") {
    return "Skill";
  }
  return item.kind === "mcp" ? "MCP server" : "Skill + MCP server";
}

function describeOneKind(kind: string): string {
  if (kind === "mcpServer" || kind === "mcp") {
    return "MCP server";
  }
  return kind === "skill" ? "Skill" : kind;
}

function describeKinds(kinds: readonly string[]): string {
  const mapped = [...new Set(kinds.map((kind) => describeOneKind(kind)))];
  return mapped.length === 0 ? "Package" : mapped.join(" + ");
}

export { recommended, replacementFor, repoFolderUrl } from "./catalog-meta.ts";
export type { Recommended } from "./catalog-meta.ts";
export {
  byline,
  compositionText,
  countComposition,
  describeKinds,
  inSection,
  isTransport,
  kindLabel,
  laneOf,
  searchBundles,
  searchPackages,
  tagFacets,
  teamFacets,
  transportsOf,
  words,
};
export type { CatalogQuery, CatalogSort, Facet, Lane, Section, Transport };
