import type { CatalogPackage, Taxonomy } from "#api/client.ts";

/** What people and agents search by. The marketplace keeps it in a `discovery.yaml` file beside the plugin. */
export interface SearchDetails {
  readonly summary: string;
  readonly category: string;
  readonly capabilities: string;
  readonly systems: string;
  readonly roles: string;
  readonly sideEffects: readonly string[];
}

export const sideEffectLabels = {
  read: "Reads data",
  write: "Changes data",
  delete: "Deletes data",
  execute: "Runs commands",
  unknown: "Not sure",
};

export const slug = (value: string) =>
  value
    .toLowerCase()
    .replace(/[^a-z0-9]+/gu, "-")
    .slice(0, 64)
    .replace(/^-|-$/gu, "");

/** The details of the version people have now, so that publishing again keeps them. */
export function savedDetails(pkg?: CatalogPackage): SearchDetails {
  return {
    summary: pkg?.summary ?? "",
    category: pkg?.category ?? "",
    capabilities: pkg?.capabilities?.join(", ") ?? "",
    systems: pkg?.systems?.join(", ") ?? "",
    roles: pkg?.roles?.join(", ") ?? "",
    sideEffects: pkg?.sideEffects ?? [],
  };
}

const ids = (value: string) => [...new Set(value.split(",").map(slug).filter(Boolean))];

/** What is still missing, or nothing when the details are complete. */
export function missingDetails(details: SearchDetails): string[] {
  return [
    !details.summary.trim() && "a summary",
    !details.category && "a category",
    !ids(details.capabilities).length && "a capability",
    !ids(details.systems).length && "a system",
    !ids(details.roles).length && "a role",
    !details.sideEffects.length && "its side effects",
  ].filter((name) => name !== false);
}

/** The listing file for these details. JSON is valid YAML. An MCP file can hold several servers, each with a listing. */
export function listingFile(
  details: SearchDetails,
  taxonomy: Taxonomy | undefined,
  mcp?: { readonly path: string; readonly servers: readonly string[] },
): { path: string; content: string } {
  const known = new Map(
    taxonomy?.systems.flatMap((system) =>
      [system.name, ...system.aliases].map((name) => [slug(name), system.id]),
    ),
  );
  const listing = {
    summary: details.summary.trim(),
    category: details.category,
    capabilities: ids(details.capabilities),
    systems: [...new Set(ids(details.systems).map((id) => known.get(id) ?? id))],
    audience: { roles: ids(details.roles) },
    behavior: { sideEffects: details.sideEffects },
  };
  const file = mcp
    ? { version: 1, servers: Object.fromEntries(mcp.servers.map((id) => [id, listing])) }
    : { version: 1, ...listing };
  return {
    path: mcp ? mcp.path.replace(/(\.mcp)?\.json$/iu, ".discovery.yaml") : "discovery.yaml",
    content: JSON.stringify(file, null, 2),
  };
}
