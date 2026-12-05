// Searching and describing the V2 catalog. Pure functions, covered by catalog.spec.ts.

import type { CatalogBundle, CatalogPackage, Composition, Lane, Provenance, Transport } from "./api";

/** The two package sections of the portal; a package with both a skill and an MCP server shows in both. */
export type Section = "skill" | "mcp";

export type CatalogSort = "popular" | "updated" | "name";

export interface CatalogQuery {
  readonly q: string;
  readonly transport: Transport | null;
  readonly tag: string | null;
  /** A namespace: one team, or one person. */
  readonly team: string | null;
  readonly sort: CatalogSort;
  readonly installed: boolean;
  /** Deprecated packages stay out of search unless asked for. */
  readonly deprecated: boolean;
}

const transports: readonly Transport[] = ["stdio", "streamable-http", "sse"];

export function isTransport(value: string | undefined): value is Transport {
  return transports.some((transport) => transport === value);
}

/** A catalog page's filters from its query string; anything unrecognised falls back to the default. */
export function parseCatalogQuery(params: {
  readonly q?: string | undefined;
  readonly transport?: string | undefined;
  readonly tag?: string | undefined;
  readonly team?: string | undefined;
  readonly sort?: string | undefined;
  readonly installed?: string | undefined;
  readonly deprecated?: string | undefined;
}): CatalogQuery {
  const sort = params.sort;
  return {
    q: params.q ?? "",
    transport: isTransport(params.transport) ? params.transport : null,
    tag: params.tag !== undefined && params.tag.length > 0 ? params.tag : null,
    team: params.team !== undefined && params.team.length > 0 ? params.team : null,
    sort: sort === "updated" || sort === "name" ? sort : "popular",
    installed: params.installed === "true",
    deprecated: params.deprecated === "true"
  };
}

/** The query string for a catalog query, leaving defaults out so links stay short. */
export function catalogParams(query: CatalogQuery): Record<string, string | null> {
  return {
    q: query.q.length > 0 ? query.q : null,
    transport: query.transport,
    tag: query.tag,
    team: query.team,
    sort: query.sort === "popular" ? null : query.sort,
    installed: query.installed ? "true" : null,
    deprecated: query.deprecated ? "true" : null
  };
}

export function inSection(item: CatalogPackage, section: Section): boolean {
  return item.kind === "mixed" || item.kind === section;
}

/** Every MCP transport a package uses, from its servers and its components. */
export function transportsOf(item: CatalogPackage): Transport[] {
  const found = new Set<Transport>([...item.mcpServers.map((server) => server.transport), ...item.components.flatMap((component) => component.transport ?? [])]);
  return transports.filter((transport) => found.has(transport));
}

/** Official, a team, or one person, from who owns the namespace. */
export function laneOf(item: { readonly namespace: string; readonly teamName?: string | null | undefined }): Lane {
  if (item.namespace === "official") {
    return "official";
  }

  return item.teamName === null || item.teamName === undefined ? "personal" : "team";
}

/** Who to name as the publisher: the team, or the person. */
export function byline(item: { readonly teamName?: string | null | undefined; readonly publisher?: { readonly displayName: string } | undefined; readonly namespace: string }): string {
  return item.teamName ?? item.publisher?.displayName ?? item.namespace;
}

/** Everything search matches against: name, description, ID, tags, team, publisher, component names, kind, and transports. */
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
    ...transportsOf(item)
  ]
    .join(" ")
    .toLowerCase();
}

export function words(query: string): string[] {
  return query
    .toLowerCase()
    .split(/\s+/u)
    .filter((word) => word.length > 0);
}

/** Ties go alphabetically. */
function by(key: (item: CatalogPackage) => number): (left: CatalogPackage, right: CatalogPackage) => number {
  return (left, right) => {
    const difference = key(right) - key(left);
    return difference !== 0 ? difference : left.name.localeCompare(right.name);
  };
}

const order: Readonly<Record<CatalogSort, (left: CatalogPackage, right: CatalogPackage) => number>> = {
  popular: by((item) => item.activeUsers),
  updated: by((item) => Date.parse(item.publishedAt)),
  name: (left, right) => left.name.localeCompare(right.name)
};

/**
 * The packages of one section that match the query, sorted. `installed` lists what the caller's desktop
 * app reported installed, or null when there is no app to ask.
 */
export function searchPackages(packages: readonly CatalogPackage[], section: Section, query: CatalogQuery, installed: readonly string[] | null = null): CatalogPackage[] {
  const terms = words(query.q);
  return packages
    .filter(
      (item) =>
        inSection(item, section) &&
        (query.deprecated || item.deprecated === null) &&
        (query.transport === null || transportsOf(item).includes(query.transport)) &&
        (query.tag === null || item.tags.includes(query.tag)) &&
        (query.team === null || item.namespace === query.team) &&
        (!query.installed || (installed ?? []).includes(item.id)) &&
        terms.every((term) => haystack(item).includes(term))
    )
    .sort(order[query.sort]);
}

/** Bundles whose name, description, ID, team, or members match every word. */
export function searchBundles(bundles: readonly CatalogBundle[], query: string): CatalogBundle[] {
  const terms = words(query);
  return bundles.filter((bundle) => {
    const text = [bundle.name, bundle.description, bundle.id, bundle.teamName ?? "", ...bundle.members].join(" ").toLowerCase();
    return terms.every((term) => text.includes(term));
  });
}

export interface Facet {
  readonly value: string;
  readonly label: string;
  readonly count: number;
}

/** Most first, then by name. */
function byCount(left: Facet, right: Facet): number {
  return right.count !== left.count ? right.count - left.count : left.label.localeCompare(right.label);
}

/** The teams (and people) with packages in a section, for the filter, most packages first. */
export function teamFacets(packages: readonly CatalogPackage[], section: Section): Facet[] {
  const counts = new Map<string, Facet>();
  for (const item of packages) {
    if (inSection(item, section)) {
      const previous = counts.get(item.namespace);
      counts.set(item.namespace, { value: item.namespace, label: byline(item), count: (previous?.count ?? 0) + 1 });
    }
  }

  return [...counts.values()].sort(byCount);
}

/** The tags used in a section, most used first, for quick filters. */
export function tagFacets(packages: readonly CatalogPackage[], section: Section, limit = 12): Facet[] {
  const counts = new Map<string, number>();
  for (const item of packages) {
    if (inSection(item, section)) {
      for (const tag of item.tags) {
        counts.set(tag, (counts.get(tag) ?? 0) + 1);
      }
    }
  }

  return [...counts]
    .map(([tag, count]) => ({ value: tag, label: tag, count }))
    .sort(byCount)
    .slice(0, limit);
}

function plural(count: number, one: string, many: string): string {
  return `${String(count)} ${count === 1 ? one : many}`;
}

/** What a bundle holds, in one line: "3 skills · 2 MCP servers". */
export function compositionText(composition: Composition): string {
  const parts = [composition.skills > 0 ? plural(composition.skills, "skill", "skills") : null, composition.mcpServers > 0 ? plural(composition.mcpServers, "MCP server", "MCP servers") : null].filter(
    (part) => part !== null
  );
  return parts.length === 0 ? "Empty" : parts.join(" · ");
}

/** A composition counted from the catalog entries of a bundle's members, for an editor that has no server count yet. */
export function countComposition(members: readonly string[], packages: readonly CatalogPackage[]): Composition {
  let skills = 0;
  let mcpServers = 0;
  for (const id of members) {
    const item = packages.find((candidate) => candidate.id === id);
    skills += item?.components.filter((component) => component.kind === "skill").length ?? 0;
    mcpServers += item?.components.filter((component) => component.kind === "mcp").length ?? 0;
  }

  return { skills, mcpServers };
}

/** "Skill", "MCP server", or "Skill + MCP server", in words non-developers know. */
export function kindLabel(item: Pick<CatalogPackage, "kind">): string {
  switch (item.kind) {
    case "skill":
      return "Skill";
    case "mcp":
      return "MCP server";
    case "mixed":
      return "Skill + MCP server";
  }
}

/** The same words from a version's component kinds (`skill`, `mcpServer`), for lists that carry those. */
export function describeKinds(kinds: readonly string[]): string {
  const words = [...new Set(kinds.map((kind) => (kind === "mcpServer" || kind === "mcp" ? "MCP server" : kind === "skill" ? "Skill" : kind)))];
  return words.length === 0 ? "Package" : words.join(" + ");
}

/** A deprecated package's replacement in the catalog, if it names one the caller can see. */
export function replacementFor(item: Pick<CatalogPackage, "deprecated">, packages: readonly CatalogPackage[]): CatalogPackage | null {
  const replacedBy = item.deprecated?.replacedBy ?? null;
  return replacedBy === null ? null : (packages.find((candidate) => candidate.id === replacedBy) ?? null);
}

export interface Recommended {
  readonly bundle: CatalogBundle;
  readonly heading: string;
}

/** The caller's teams' starter kits, then the onboarding bundle, each once. */
export function recommended(catalog: {
  readonly bundles: readonly CatalogBundle[];
  readonly starterKits: readonly { readonly teamName: string; readonly bundle: string }[];
  readonly onboardingBundle?: string | null | undefined;
}): Recommended[] {
  const found = (id: string): CatalogBundle | undefined => catalog.bundles.find((bundle) => bundle.id === id);
  const kits = catalog.starterKits.flatMap((kit) => {
    const bundle = found(kit.bundle);
    return bundle === undefined ? [] : [{ bundle, heading: `Recommended for ${kit.teamName}` }];
  });
  const onboarding = catalog.onboardingBundle === null || catalog.onboardingBundle === undefined ? undefined : found(catalog.onboardingBundle);
  const welcome = onboarding === undefined || kits.some((kit) => kit.bundle.id === onboarding.id) ? [] : [{ bundle: onboarding, heading: "New here? Start with this" }];
  return [...kits.filter((kit, index) => kits.findIndex((other) => other.bundle.id === kit.bundle.id) === index), ...welcome];
}

/**
 * The folder a Git-managed package is published from, in the repository's own web view: GitHub and Gitea
 * use `/tree/<branch>/<path>`, GitLab `/-/tree/...`, Azure DevOps `?path=&version=GB<branch>`.
 */
export function repoFolderUrl(provenance: Pick<Provenance, "sourceRepoUrl" | "sourceBranch" | "sourcePath">): string | null {
  if (provenance.sourceRepoUrl === null || provenance.sourceRepoUrl === "") {
    return null;
  }

  const repo = provenance.sourceRepoUrl.replace(/\.git$/u, "").replace(/\/+$/u, "");
  const branch = provenance.sourceBranch ?? "";
  const path = (provenance.sourcePath ?? "").replace(/^\/+|\/+$/gu, "");
  if (branch === "" && path === "") {
    return repo;
  }

  if (repo.includes("/_git/")) {
    const query = [...(path === "" ? [] : [`path=/${encodeURI(path)}`]), ...(branch === "" ? [] : [`version=GB${encodeURIComponent(branch)}`])];
    return `${repo}?${query.join("&")}`;
  }

  const tree = /\bgitlab\b/iu.test(repo) ? "/-/tree/" : "/tree/";
  return `${repo}${tree}${encodeURI(branch === "" ? "HEAD" : branch)}${path === "" ? "" : `/${encodeURI(path)}`}`;
}
