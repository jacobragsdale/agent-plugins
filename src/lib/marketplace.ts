import type { AgentProfile, AppState, BundleState, CatalogComponent, CatalogItem, DeepLink, ItemStatus, TargetId } from "../ipc/schemas";

/** "2 skills", "1 MCP server": what a package's parts are, in plain words. */
export function partCounts(components: readonly CatalogComponent[]): readonly string[] {
  const skills = components.filter((component) => component.kind === "skill").length;
  const servers = components.filter((component) => component.kind === "mcpServer").length;
  const parts: string[] = [];
  if (skills > 0) {
    parts.push(`${String(skills)} skill${skills === 1 ? "" : "s"}`);
  }
  if (servers > 0) {
    parts.push(`${String(servers)} MCP server${servers === 1 ? "" : "s"}`);
  }
  return parts;
}

/** "A", "A and B", "A, B and C". */
export function listPhrase(names: readonly string[]): string {
  return names.length <= 1 ? (names[0] ?? "") : `${names.slice(0, -1).join(", ")} and ${names.at(-1) ?? ""}`;
}

function supported(level: string): boolean {
  return level === "native" || level === "losslessTranslation" || level === "lossyTranslation";
}

/** The apps here that get `item` (or one of its parts), by display name, in the window's app order. */
export function appsFor(item: CatalogItem, profiles: readonly AgentProfile[], componentId?: string | null): readonly string[] {
  const targets = new Set(
    item.compatibility
      .filter((report) => (componentId ?? null) === null || report.componentId === componentId)
      .filter((report) => supported(report.capability.level))
      .map((report) => report.targetId)
  );
  return profiles.filter((profile) => targets.has(profile.targetId)).map((profile) => profile.displayName);
}

/** The AI apps an install lands in, as a phrase. */
export function appsPhrase(apps: readonly string[]): string {
  return apps.length === 0 ? "the AI apps Agent Plugins finds" : listPhrase(apps);
}

/**
 * Why none of the apps here can take `item`, in the first app's own words,
 * or null when at least one can (or nothing was planned yet).
 */
export function unusableReason(item: CatalogItem): string | null {
  if (item.compatibility.length === 0 || item.compatibility.some((report) => supported(report.capability.level))) {
    return null;
  }
  for (const report of item.compatibility) {
    if (report.capability.level === "unsupported" || report.capability.level === "blocked") {
      return report.capability.reason;
    }
  }
  return null;
}

/** How to use a newly installed skill in each app, where `name` is what the app lists it as. */
const USAGE: Readonly<Record<TargetId, (name: string) => string>> = {
  "github-copilot": () => "reload VS Code (or start a new Copilot CLI session); Copilot uses it when your request fits",
  cursor: (name) => `reload the window, then type /${name} or just ask`,
  "claude-code": (name) => `start a new session and type /${name}`,
  "claude-desktop": () => "quit and reopen it",
  opencode: () => "start a new session; it uses the skill when your request fits",
  pi: (name) => `start a new session and type /skill:${name}`,
  codex: (name) => `start a new session and type $${name}`,
  chatgpt: (name) => `switch to Codex and type $${name}`,
  "grok-build": () => "start a new session"
};

/**
 * One line per app that got the install: what to do there to use it. An MCP
 * server only needs its app restarted.
 */
export function usageLines(item: CatalogItem, profiles: readonly AgentProfile[], componentId?: string | null): readonly string[] {
  const parts = item.components.filter((component) => (componentId ?? null) === null || component.id === componentId);
  const skill = parts.find((component) => component.kind === "skill");
  const name = skill === undefined ? item.packageId : `${item.namespace}-${skill.id}`;
  const targets = new Set(
    item.compatibility
      .filter((report) => parts.some((component) => component.id === report.componentId))
      .filter((report) => supported(report.capability.level))
      .map((report) => report.targetId)
  );
  return profiles.filter((profile) => targets.has(profile.targetId)).map((profile) => `In ${profile.displayName}: ${skill === undefined ? "restart it to connect" : USAGE[profile.targetId](name)}.`);
}

/** A page of the marketplace portal, such as `/p/ns/id`. */
export function portalUrl(marketplaceUrl: string, path: string): string {
  return `${marketplaceUrl.replace(/\/+$/, "")}${path}`;
}

/** The portal page of a package, where teams, sharing, and versions are managed. */
export function packagePath(item: Pick<CatalogItem, "namespace" | "packageId">): string {
  return `/p/${encodeURIComponent(item.namespace)}/${encodeURIComponent(item.packageId)}`;
}

/** The portal page of a bundle. */
export function bundlePath(bundle: Pick<BundleState, "namespace" | "bundleId">): string {
  return `/b/${encodeURIComponent(bundle.namespace)}/${encodeURIComponent(bundle.bundleId)}`;
}

/** Whether a status means the package (or part) is on this computer. */
export function isInstalled(status: ItemStatus): boolean {
  return status !== "available" && status !== "conflict";
}

/** What an install link may do with a package (or part) in `status`. A link never uninstalls. */
export function linkAction(status: ItemStatus): "install" | "installed" {
  switch (status) {
    case "available":
    case "updateAvailable":
    case "partiallyInstalled":
    case "conflict":
      return "install";
    case "installed":
    case "removed":
    case "missing":
      return "installed";
  }
}

/** A bundle's members this window can show, in the bundle's order. */
export function bundleMembers(bundle: BundleState, items: readonly CatalogItem[]): readonly CatalogItem[] {
  const byId = new Map(items.map((item) => [item.id, item]));
  return bundle.members.flatMap((id) => {
    const item = byId.get(id);
    return item === undefined ? [] : [item];
  });
}

/** How far a bundle is installed, and so which button its card shows. */
export type BundleSummary = Readonly<{ members: readonly CatalogItem[]; installed: number; missing: number; action: "install" | "installRest" | "installed" | "empty" }>;

export function bundleSummary(bundle: BundleState, items: readonly CatalogItem[]): BundleSummary {
  const members = bundleMembers(bundle, items);
  const installed = members.filter((item) => isInstalled(item.status)).length;
  const missing = bundle.members.length - members.length;
  let action: BundleSummary["action"] = "installRest";
  if (members.length === 0) {
    action = "empty";
  } else if (installed === 0) {
    action = "install";
  } else if (installed === members.length) {
    action = "installed";
  }
  return { members, installed, missing, action };
}

/** What a link points at in this window's catalog, or null when it isn't here (yet, or for this person). */
export type LinkTarget = Readonly<{ kind: "item"; item: CatalogItem; componentId: string | null }> | Readonly<{ kind: "bundle"; bundle: BundleState; members: readonly CatalogItem[] }>;

export function resolveLink(link: DeepLink, state: AppState): LinkTarget | null {
  const id = `${link.namespace}/${link.id}`;
  const item = state.items.find((candidate) => candidate.id === id);
  if (item !== undefined) {
    if (link.component === null) {
      return { kind: "item", item, componentId: null };
    }
    return item.components.some((component) => component.id === link.component) ? { kind: "item", item, componentId: link.component } : null;
  }
  const bundle = state.bundles.find((candidate) => candidate.id === id);
  return bundle === undefined || link.component !== null ? null : { kind: "bundle", bundle, members: bundleMembers(bundle, state.items) };
}

/** The element id a card carries, so a link can scroll to it. */
export function cardDomId(id: string): string {
  return `card-${id.replace(/[^a-z0-9-]/g, "_")}`;
}

/** The file name a Claude Cowork export suggests: `<ns>-<id>-cowork.zip`, as the portal names it. */
export function coworkFileName(id: string): string {
  return `${id.replace(/[^A-Za-z0-9-]+/g, "-")}-cowork.zip`;
}
