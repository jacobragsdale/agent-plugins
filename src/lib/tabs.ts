import type { BundleState, CatalogItem } from "../ipc/schemas";
import { isInstalled } from "./marketplace";
import { missingRequired } from "./mcp";

/** The window's four sections. */
export type CatalogTab = "installed" | "skills" | "mcp" | "bundles";

export const TABS: readonly Readonly<{ value: CatalogTab; label: string }>[] = [
  { value: "installed", label: "Installed" },
  { value: "skills", label: "Skills" },
  { value: "mcp", label: "MCP Servers" },
  { value: "bundles", label: "Bundles" }
];

export function asTab(value: string): CatalogTab {
  return TABS.find((tab) => tab.value === value)?.value ?? "skills";
}

/**
 * Whether a tab lists `item`. A package holding both skills and MCP servers
 * shows under both. A deprecated package stays out of browsing and search
 * unless it is installed, where it offers its replacement.
 */
export function inTab(item: CatalogItem, tab: CatalogTab): boolean {
  const installed = isInstalled(item.status);
  switch (tab) {
    case "installed":
      return installed;
    case "skills":
      return item.kind !== "mcp" && (installed || item.deprecated === null);
    case "mcp":
      return item.kind !== "skill" && (installed || item.deprecated === null);
    case "bundles":
      return false;
  }
}

/**
 * An installed package a person should look at: an update or a part not yet
 * installed, files being restored, withdrawn from the marketplace,
 * deprecated, or an MCP server that still needs a required setting.
 */
export function needsAttention(item: CatalogItem): boolean {
  if (!isInstalled(item.status)) {
    return false;
  }
  return item.status !== "installed" || item.deprecated !== null || item.connectors.some((connector) => connector.installedApps.length > 0 && missingRequired(connector).length > 0);
}

/** The count each tab's label carries; Installed counts what needs attention, the badge the plan calls Updates / Needs attention. */
export function tabBadges(items: readonly CatalogItem[], bundles: readonly BundleState[]): Readonly<Record<CatalogTab, number>> {
  return {
    installed: items.filter(needsAttention).length,
    skills: items.filter((item) => inTab(item, "skills")).length,
    mcp: items.filter((item) => inTab(item, "mcp")).length,
    bundles: bundles.length
  };
}

/** The tab a link or notice opens to show `item`. */
export function tabFor(item: CatalogItem): CatalogTab {
  if (isInstalled(item.status)) {
    return "installed";
  }
  return item.kind === "mcp" ? "mcp" : "skills";
}
