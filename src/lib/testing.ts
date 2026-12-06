import fixture from "../ipc/fixtures/app-state.json";
import { appStateSchema } from "../ipc/schemas";
import type { AppState, CatalogItem, Connector, ItemStatus } from "../ipc/schemas";

/** The Rust-generated state the tests start from. Only tests import this module. */
export const fixtureState: AppState = appStateSchema.parse(fixture);

const template = fixtureState.items.find((item) => item.id === "official/review");
if (template === undefined) {
  throw new Error("The fixture needs official/review.");
}
const skill: CatalogItem = template;

export type ItemSpec = Readonly<{
  name: string;
  status?: ItemStatus;
  tags?: readonly string[];
  publisher?: string;
  description?: string;
  activeUsers?: number;
  kind?: CatalogItem["kind"];
  sharedWithYou?: boolean;
  teamName?: string;
  deprecated?: CatalogItem["deprecated"];
  connectors?: readonly Connector[];
}>;

/** A marketplace package `namespace/packageId` built from the fixture's plain skill. */
export function makeItem(id: string, spec: ItemSpec): CatalogItem {
  const [namespace = "", packageId = ""] = id.split("/");
  return {
    ...skill,
    id,
    namespace,
    packageId,
    name: spec.name,
    description: spec.description ?? `${spec.name}.`,
    kind: spec.kind ?? "skill",
    tags: spec.tags ?? [],
    status: spec.status ?? "available",
    deprecated: spec.deprecated ?? null,
    connectors: spec.connectors ?? [],
    marketplace: {
      publisher: spec.publisher ?? namespace,
      publisherAccount: `CONTOSO\\${namespace}`,
      teamName: spec.teamName ?? null,
      publishedAt: null,
      installs: spec.activeUsers ?? 0,
      activeUsers: spec.activeUsers ?? 0,
      restricted: false,
      sharedWithYou: spec.sharedWithYou ?? false
    }
  };
}

/** The fixture's remote MCP server, with the changes a test needs. */
export function makeConnector(changes: Partial<Connector>): Connector {
  const connector = fixtureState.items.find((item) => item.id === "data-team/warehouse")?.connectors[0];
  if (connector === undefined) {
    throw new Error("The fixture's warehouse needs an MCP server.");
  }
  return { ...connector, ...changes };
}
